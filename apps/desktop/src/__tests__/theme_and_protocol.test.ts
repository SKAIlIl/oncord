import { describe, expect, it } from "vitest";
import {
  MAX_ACTIVE_CHANNEL_MESSAGES_IN_RAM,
  trimMessageSlidingWindow,
} from "../api/client";
import {
  BUILTIN_THEME_PRESETS,
  computeContrastRatio,
  validateThemePreset,
} from "../theme/themeEngine";
import { MessageDto, ThemePreset } from "../types";

describe("Oncord Custom Theme Engine & Memory Budget Guards", () => {
  it("validates all built-in theme presets against WCAG 2.1 AA contrast rules", () => {
    for (const preset of BUILTIN_THEME_PRESETS) {
      expect(validateThemePreset(preset)).toBeNull();
      expect(computeContrastRatio(preset.bg_primary, preset.text_primary)).toBeGreaterThanOrEqual(
        4.5
      );
    }
  });

  it("rejects unreadable low-contrast custom themes on import", () => {
    const broken: ThemePreset = {
      ...BUILTIN_THEME_PRESETS[0],
      bg_primary: "#111827",
      text_primary: "#1f2937",
    };
    const err = validateThemePreset(broken);
    expect(err).not.toBeNull();
    expect(err).toContain("WCAG AA");
  });

  it("caps active channel in-memory message array strictly at 80 items", () => {
    const fakeHistory: MessageDto[] = Array.from({ length: 150 }, (_, idx) => ({
      id: `01JMSG${String(idx).padStart(4, "0")}`,
      channel_id: "ch1",
      author_id: "u1",
      author_username: "alice",
      author_display_name: "Alice",
      content: `Tin nhắn thử nghiệm #${idx}`,
      mentions: [],
      attachments: [],
      created_at: new Date().toISOString(),
    }));

    const trimmed = trimMessageSlidingWindow(fakeHistory);
    expect(trimmed.length).toBe(MAX_ACTIVE_CHANNEL_MESSAGES_IN_RAM);
    expect(trimmed[0].content).toBe("Tin nhắn thử nghiệm #70");
    expect(trimmed[trimmed.length - 1].content).toBe("Tin nhắn thử nghiệm #149");
  });
});
