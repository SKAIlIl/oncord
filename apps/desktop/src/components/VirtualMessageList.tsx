import { createMemo, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { MessageDto } from "../types";

const ESTIMATED_ROW_HEIGHT = 72;
const OVERSCAN_ROWS = 6;

export function VirtualMessageList(props: {
  messages: MessageDto[];
  currentUserId: string;
  serverBaseUrl: string;
  hasMoreOlder: boolean;
  loadingOlder: boolean;
  onLoadOlder: () => void;
  onReply: (msg: MessageDto) => void;
  onEdit: (msg: MessageDto, newContent: string) => void;
  onDelete: (msg: MessageDto) => void;
}) {
  let containerRef: HTMLDivElement | undefined;
  const [scrollTop, setScrollTop] = createSignal(0);
  const [viewportHeight, setViewportHeight] = createSignal(560);
  const [editingId, setEditingId] = createSignal<string | null>(null);
  const [editDraft, setEditDraft] = createSignal("");

  const updateViewportSize = () => {
    if (containerRef) {
      setViewportHeight(containerRef.clientHeight || 560);
    }
  };

  onMount(() => {
    updateViewportSize();
    window.addEventListener("resize", updateViewportSize);
    queueMicrotask(() => {
      if (containerRef) containerRef.scrollTop = containerRef.scrollHeight;
    });
  });

  onCleanup(() => {
    window.removeEventListener("resize", updateViewportSize);
  });

  // Virtual window calculation: mounts ONLY visible rows + overscan when list grows long
  const virtualSlice = createMemo(() => {
    const total = props.messages.length;
    if (total <= 35) {
      return {
        topSpacerPx: 0,
        bottomSpacerPx: 0,
        visible: props.messages,
      };
    }
    const startIdx = Math.max(
      0,
      Math.floor(scrollTop() / ESTIMATED_ROW_HEIGHT) - OVERSCAN_ROWS
    );
    const visibleCount =
      Math.ceil(viewportHeight() / ESTIMATED_ROW_HEIGHT) + OVERSCAN_ROWS * 2;
    const endIdx = Math.min(total, startIdx + visibleCount);

    return {
      topSpacerPx: startIdx * ESTIMATED_ROW_HEIGHT,
      bottomSpacerPx: Math.max(0, (total - endIdx) * ESTIMATED_ROW_HEIGHT),
      visible: props.messages.slice(startIdx, endIdx),
    };
  });

  return (
    <div
      ref={containerRef}
      class="chat-viewport"
      onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
    >
      <Show when={props.hasMoreOlder}>
        <div style={{ "text-align": "center", "margin-bottom": "10px" }}>
          <button
            class="btn-ghost"
            disabled={props.loadingOlder}
            onClick={() => props.onLoadOlder()}
          >
            {props.loadingOlder ? "Đang tải..." : "Tải thêm tin nhắn cũ hơn"}
          </button>
        </div>
      </Show>

      <Show when={props.messages.length === 0}>
        <div
          style={{
            color: "var(--text-muted)",
            "text-align": "center",
            "margin-top": "36px",
          }}
        >
          Chưa có tin nhắn nào trong kênh này. Hãy bắt đầu cuộc trò chuyện!
        </div>
      </Show>

      <div style={{ height: `${virtualSlice().topSpacerPx}px` }} />

      <For each={virtualSlice().visible}>
        {(msg) => {
          const isMine = () => msg.author_id === props.currentUserId;
          const isMentioned = () => msg.mentions.includes(props.currentUserId);
          const repliedTarget = () =>
            msg.reply_to_id
              ? props.messages.find((m) => m.id === msg.reply_to_id)
              : undefined;

          return (
            <div class={`msg-item ${isMentioned() ? "mentioned" : ""}`}>
              <Show when={msg.reply_to_id}>
                <div
                  style={{
                    "font-size": "0.76rem",
                    color: "var(--text-muted)",
                    "margin-bottom": "3px",
                  }}
                >
                  ↳ Trả lời{" "}
                  <strong>
                    {repliedTarget()?.author_display_name ?? "tin nhắn trước"}
                  </strong>
                  :{" "}
                  {repliedTarget()?.content.slice(0, 64) ?? `#${msg.reply_to_id?.slice(-6)}`}
                </div>
              </Show>

              <div class="msg-header">
                <div>
                  <span class="msg-author">{msg.author_display_name}</span>{" "}
                  <span class="msg-meta">@{msg.author_username}</span>
                </div>
                <div style={{ display: "flex", gap: "6px", "align-items": "center" }}>
                  <span class="msg-meta">
                    {new Date(msg.created_at).toLocaleTimeString("vi-VN", {
                      hour: "2-digit",
                      minute: "2-digit",
                    })}
                    {msg.edited_at ? " (đã sửa)" : ""}
                    {msg.pending ? " • Đang gửi..." : ""}
                    {msg.failed ? " • Lỗi gửi" : ""}
                  </span>
                  <button
                    class="btn-ghost"
                    style={{ padding: "2px 6px", "font-size": "0.74rem" }}
                    onClick={() => props.onReply(msg)}
                  >
                    Trả lời
                  </button>
                  <Show when={isMine()}>
                    <button
                      class="btn-ghost"
                      style={{ padding: "2px 6px", "font-size": "0.74rem" }}
                      onClick={() => {
                        setEditingId(msg.id);
                        setEditDraft(msg.content);
                      }}
                    >
                      Sửa
                    </button>
                  </Show>
                  <button
                    class="btn-ghost"
                    style={{
                      padding: "2px 6px",
                      "font-size": "0.74rem",
                      color: "var(--danger)",
                    }}
                    onClick={() => props.onDelete(msg)}
                  >
                    Xóa
                  </button>
                </div>
              </div>

              <Show
                when={editingId() === msg.id}
                fallback={<div class="msg-content">{msg.content}</div>}
              >
                <div style={{ display: "flex", gap: "6px", "margin-top": "4px" }}>
                  <input
                    type="text"
                    style={{ flex: 1 }}
                    value={editDraft()}
                    onInput={(e) => setEditDraft(e.currentTarget.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" && editDraft().trim()) {
                        props.onEdit(msg, editDraft().trim());
                        setEditingId(null);
                      } else if (e.key === "Escape") {
                        setEditingId(null);
                      }
                    }}
                  />
                  <button
                    class="btn-primary"
                    onClick={() => {
                      if (editDraft().trim()) {
                        props.onEdit(msg, editDraft().trim());
                        setEditingId(null);
                      }
                    }}
                  >
                    Lưu
                  </button>
                  <button class="btn-ghost" onClick={() => setEditingId(null)}>
                    Hủy
                  </button>
                </div>
              </Show>

              <Show when={msg.attachments.length > 0}>
                <div
                  style={{
                    display: "flex",
                    "flex-wrap": "wrap",
                    gap: "8px",
                    "margin-top": "6px",
                  }}
                >
                  <For each={msg.attachments}>
                    {(att) => (
                      <a
                        href={`${props.serverBaseUrl}${att.url}`}
                        target="_blank"
                        rel="noopener noreferrer"
                        class="pill"
                        style={{ color: "var(--brand-primary)", "text-decoration": "none" }}
                      >
                        📎 {att.filename} ({(att.size_bytes / 1024).toFixed(1)} KB)
                      </a>
                    )}
                  </For>
                </div>
              </Show>
            </div>
          );
        }}
      </For>

      <div style={{ height: `${virtualSlice().bottomSpacerPx}px` }} />
    </div>
  );
}
