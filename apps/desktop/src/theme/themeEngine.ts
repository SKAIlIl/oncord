import { ThemePreset } from "../types";

export const BUILTIN_THEME_PRESETS: ThemePreset[] = [
  {
    schema_version: 1,
    id: "oncord-obsidian",
    name: "Oncord Obsidian (Tối Mặc Định)",
    mode: "dark",
    primary_color: "#38bdf8",
    accent_color: "#22c55e",
    bg_primary: "#0f172a",
    bg_secondary: "#1e293b",
    bg_tertiary: "#090d16",
    text_primary: "#f8fafc",
    text_muted: "#94a3b8",
    radius_px: 8,
    density: "cozy",
    font_size_px: 14,
    window_opacity: 1.0,
    reduce_motion: false,
  },
  {
    schema_version: 1,
    id: "oncord-daylight",
    name: "Oncord Daylight (Sáng Sắc Nét)",
    mode: "light",
    primary_color: "#0369a1",
    accent_color: "#15803d",
    bg_primary: "#ffffff",
    bg_secondary: "#f1f5f9",
    bg_tertiary: "#e2e8f0",
    text_primary: "#0f172a",
    text_muted: "#475569",
    radius_px: 8,
    density: "cozy",
    font_size_px: 14,
    window_opacity: 1.0,
    reduce_motion: false,
  },
  {
    schema_version: 1,
    id: "oncord-emerald-minimal",
    name: "Emerald Minimal (Gọn Nhẹ)",
    mode: "dark",
    primary_color: "#34d399",
    accent_color: "#38bdf8",
    bg_primary: "#091410",
    bg_secondary: "#11221c",
    bg_tertiary: "#050b09",
    text_primary: "#ecfdf5",
    text_muted: "#86efac",
    radius_px: 4,
    density: "compact",
    font_size_px: 13,
    window_opacity: 1.0,
    reduce_motion: true,
  },
];

export function parseHexRgb(hex: string): [number, number, number] | null {
  const clean = hex.trim().replace(/^#/, "");
  if (!/^[0-9a-fA-F]{6}$/.test(clean)) return null;
  return [
    parseInt(clean.slice(0, 2), 16),
    parseInt(clean.slice(2, 4), 16),
    parseInt(clean.slice(4, 6), 16),
  ];
}

function channelToLinear(c: number): number {
  const s = c / 255;
  return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
}

export function relativeLuminance(rgb: [number, number, number]): number {
  return (
    0.2126 * channelToLinear(rgb[0]) +
    0.7152 * channelToLinear(rgb[1]) +
    0.0722 * channelToLinear(rgb[2])
  );
}

export function computeContrastRatio(hexA: string, hexB: string): number {
  const a = parseHexRgb(hexA);
  const b = parseHexRgb(hexB);
  if (!a || !b) return 1;
  const l1 = relativeLuminance(a);
  const l2 = relativeLuminance(b);
  const lighter = Math.max(l1, l2);
  const darker = Math.min(l1, l2);
  return (lighter + 0.05) / (darker + 0.05);
}

export function validateThemePreset(preset: ThemePreset): string | null {
  if (preset.schema_version !== 1) {
    return `Phiên bản schema theme không hợp lệ (${preset.schema_version}).`;
  }
  if (!preset.name || preset.name.trim().length === 0 || preset.name.length > 48) {
    return "Tên theme phải từ 1 đến 48 ký tự.";
  }
  if (!["dark", "light", "system"].includes(preset.mode)) {
    return "Chế độ màu phải là dark, light hoặc system.";
  }
  if (!["compact", "cozy", "spacious"].includes(preset.density)) {
    return "Mật độ giao diện phải là compact, cozy hoặc spacious.";
  }
  if (preset.radius_px < 0 || preset.radius_px > 20) {
    return "Độ bo góc phải từ 0 đến 20 px.";
  }
  if (preset.font_size_px < 12 || preset.font_size_px > 20) {
    return "Kích thước chữ phải từ 12 đến 20 px.";
  }
  if (preset.window_opacity < 0.8 || preset.window_opacity > 1.0) {
    return "Độ trong suốt phải từ 0.80 đến 1.00.";
  }
  const fields: Array<[string, string]> = [
    ["Màu chủ đạo", preset.primary_color],
    ["Màu nhấn", preset.accent_color],
    ["Nền chính", preset.bg_primary],
    ["Nền phụ", preset.bg_secondary],
    ["Nền thanh bên", preset.bg_tertiary],
    ["Chữ chính", preset.text_primary],
    ["Chữ phụ", preset.text_muted],
  ];
  for (const [label, val] of fields) {
    if (!parseHexRgb(val)) return `${label} không đúng định dạng #RRGGBB (${val}).`;
  }

  const mainContrast = computeContrastRatio(preset.bg_primary, preset.text_primary);
  if (mainContrast < 4.5) {
    return `Tương phản chữ chính / nền chính quá thấp (${mainContrast.toFixed(2)}:1 < 4.5:1 WCAG AA).`;
  }
  const secContrast = computeContrastRatio(preset.bg_secondary, preset.text_primary);
  if (secContrast < 4.5) {
    return `Tương phản chữ chính / nền phụ quá thấp (${secContrast.toFixed(2)}:1 < 4.5:1 WCAG AA).`;
  }
  const mutedContrast = computeContrastRatio(preset.bg_primary, preset.text_muted);
  if (mutedContrast < 3.0) {
    return `Tương phản chữ phụ / nền chính quá thấp (${mutedContrast.toFixed(2)}:1 < 3.0:1).`;
  }
  return null;
}

export function applyThemeTokensToDom(preset: ThemePreset): void {
  if (typeof document === "undefined") return;
  let effective = preset;
  if (preset.mode === "system" && typeof window !== "undefined" && window.matchMedia) {
    const prefersLight = window.matchMedia("(prefers-color-scheme: light)").matches;
    if (prefersLight && computeContrastRatio(preset.bg_primary, "#ffffff") > 10) {
      effective = { ...BUILTIN_THEME_PRESETS[1], ...preset, mode: "system" };
    }
  }

  const root = document.documentElement;
  root.style.setProperty("--brand-primary", effective.primary_color);
  root.style.setProperty("--brand-accent", effective.accent_color);
  root.style.setProperty("--bg-primary", effective.bg_primary);
  root.style.setProperty("--bg-secondary", effective.bg_secondary);
  root.style.setProperty("--bg-tertiary", effective.bg_tertiary);
  root.style.setProperty("--text-primary", effective.text_primary);
  root.style.setProperty("--text-muted", effective.text_muted);
  root.style.setProperty("--radius-md", `${effective.radius_px}px`);
  root.style.setProperty("--font-size-base", `${effective.font_size_px}px`);
  root.style.setProperty("--window-opacity", `${effective.window_opacity}`);
  root.setAttribute("data-density", effective.density);
  root.setAttribute("data-reduce-motion", effective.reduce_motion ? "true" : "false");
}
