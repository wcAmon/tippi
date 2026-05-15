import { useEffect, useRef, useState } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { chat as chatApi, type ChatTurn } from "../api/tauri";
import { useStore } from "../store";

const MAX_IMAGE_BYTES = 8 * 1024 * 1024; // ~8MB after base64

function fileToDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const r = new FileReader();
    r.onload = () => resolve(r.result as string);
    r.onerror = () => reject(r.error ?? new Error("file read failed"));
    r.readAsDataURL(file);
  });
}

async function imagesFromDataTransfer(dt: DataTransfer): Promise<string[]> {
  const out: string[] = [];
  // Prefer `items` (preserves type info even for pasted images without filenames).
  const items = Array.from(dt.items ?? []);
  for (const it of items) {
    if (it.kind === "file" && it.type.startsWith("image/")) {
      const f = it.getAsFile();
      if (f && f.size < MAX_IMAGE_BYTES) out.push(await fileToDataUrl(f));
    }
  }
  if (out.length === 0 && dt.files) {
    for (const f of Array.from(dt.files)) {
      if (f.type.startsWith("image/") && f.size < MAX_IMAGE_BYTES) {
        out.push(await fileToDataUrl(f));
      }
    }
  }
  return out;
}

export function TippiPanel() {
  const {
    chatTurns,
    chatBusy,
    setChatBusy,
    appendChatTurn,
    tippiOpen,
    tippiHeight,
    closeTippi,
    consumePendingContext,
    mlx,
  } = useStore();
  const [draft, setDraft] = useState("");
  const [attachments, setAttachments] = useState<string[]>([]);
  const [dragHover, setDragHover] = useState(false);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  const fileRef = useRef<HTMLInputElement>(null);
  const bottomRef = useRef<HTMLDivElement>(null);
  const pendingCtx = useRef<string | null>(null);
  const composingRef = useRef(false);
  const compositionEndedAtRef = useRef(0);

  useEffect(() => {
    if (tippiOpen) {
      pendingCtx.current = consumePendingContext();
      requestAnimationFrame(() => inputRef.current?.focus());
    }
  }, [tippiOpen, consumePendingContext]);

  useEffect(() => {
    bottomRef.current?.scrollIntoView({ behavior: "smooth", block: "end" });
  }, [chatTurns.length]);

  useEffect(() => {
    if (!tippiOpen) return;
    const handler = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        closeTippi();
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [tippiOpen, closeTippi]);

  async function send() {
    const text = draft.trim();
    if ((!text && attachments.length === 0) || chatBusy) return;
    const imagesSnapshot = attachments;
    setDraft("");
    setAttachments([]);
    setChatBusy(true);
    try {
      await chatApi.send(text, {
        context: pendingCtx.current ?? undefined,
        images: imagesSnapshot,
      });
      pendingCtx.current = null;
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      appendChatTurn({
        id: `local-${Date.now()}`,
        role: "assistant",
        content: `（嗚哇～Tippi 卡到了：${msg}）`,
        images: [],
        tool_uses: [],
        created_at: new Date().toISOString(),
        error: msg,
      });
    } finally {
      setChatBusy(false);
      requestAnimationFrame(() => inputRef.current?.focus());
    }
  }

  async function handlePaste(e: React.ClipboardEvent) {
    const imgs = await imagesFromDataTransfer(e.clipboardData);
    if (imgs.length > 0) {
      e.preventDefault();
      setAttachments((a) => [...a, ...imgs]);
    }
  }

  async function handleDrop(e: React.DragEvent) {
    e.preventDefault();
    setDragHover(false);
    const imgs = await imagesFromDataTransfer(e.dataTransfer);
    if (imgs.length > 0) {
      setAttachments((a) => [...a, ...imgs]);
    }
  }

  async function handleFileInput(e: React.ChangeEvent<HTMLInputElement>) {
    const files = e.target.files;
    if (!files) return;
    const urls: string[] = [];
    for (const f of Array.from(files)) {
      if (f.type.startsWith("image/") && f.size < MAX_IMAGE_BYTES) {
        urls.push(await fileToDataUrl(f));
      }
    }
    if (urls.length > 0) setAttachments((a) => [...a, ...urls]);
    e.target.value = "";
  }

  const offline = mlx.kind !== "ready";
  const effectiveHeight = tippiOpen ? tippiHeight : 0;

  return (
    <section
      aria-hidden={!tippiOpen}
      onDragEnter={(e) => {
        if (tippiOpen) {
          e.preventDefault();
          setDragHover(true);
        }
      }}
      onDragOver={(e) => {
        if (tippiOpen) e.preventDefault();
      }}
      onDragLeave={(e) => {
        // Only clear when leaving the section, not its children.
        if (e.currentTarget === e.target) setDragHover(false);
      }}
      onDrop={handleDrop}
      className="relative shrink-0 overflow-hidden border-t border-line bg-bg-panel transition-[max-height] duration-200 ease-out"
      style={{ maxHeight: `${effectiveHeight}px` }}
    >
      <ResizeHandle disabled={!tippiOpen} />
      {dragHover && (
        <div className="pointer-events-none absolute inset-0 z-10 flex items-center justify-center bg-tippi-pink/10 outline outline-2 outline-dashed outline-tippi-pink">
          <div className="rounded-md bg-bg-panel px-4 py-2 text-sm text-tippi-rose shadow">
            鬆手把圖丟給 Tippi 看 °˘°
          </div>
        </div>
      )}
      <div className="flex flex-col" style={{ height: `${tippiHeight}px` }}>
        <header className="flex shrink-0 items-center justify-between border-b border-line px-5 py-2.5">
          <div className="flex items-center gap-2">
            <span className="tippi-breath text-lg font-medium text-tippi-pink">
              Tippi °˘°
            </span>
            <span className="text-sm text-ink-dim">
              {mlx.kind === "ready"
                ? `· ${mlx.model.split("/").pop()}`
                : mlx.kind === "starting"
                  ? "· 啟動中…"
                  : mlx.kind === "error"
                    ? "· 離線"
                    : "· 睡覺中"}
            </span>
          </div>
          <div className="flex items-center gap-4 text-sm text-ink-dim">
            <button
              onClick={async () => {
                await chatApi.clear();
                useStore.getState().setChatTurns([]);
              }}
              className="hover:text-ink"
            >
              清除
            </button>
            <button
              onClick={closeTippi}
              className="hover:text-ink"
              title="Esc 也可以"
            >
              ✕
            </button>
          </div>
        </header>

        <div className="flex-1 overflow-y-auto px-5 py-3">
          {chatTurns.length === 0 ? (
            <Empty offline={offline} />
          ) : (
            chatTurns.map((t) => <Turn key={t.id} turn={t} />)
          )}
          {chatBusy && (
            <div className="my-2 flex items-center gap-2 text-sm text-ink-muted">
              <span className="tippi-breath">Tippi 在想…</span>
            </div>
          )}
          <div ref={bottomRef} />
        </div>

        <footer className="shrink-0 border-t border-line bg-bg-elevated p-3">
          {attachments.length > 0 && (
            <div className="mb-2 flex flex-wrap gap-2">
              {attachments.map((url, i) => (
                <div
                  key={i}
                  className="group relative h-14 w-14 overflow-hidden rounded border border-line bg-bg"
                >
                  <img
                    src={url}
                    alt={`attachment ${i + 1}`}
                    className="h-full w-full object-cover"
                  />
                  <button
                    onClick={() =>
                      setAttachments((a) => a.filter((_, j) => j !== i))
                    }
                    className="absolute right-0 top-0 hidden h-5 w-5 items-center justify-center rounded-bl bg-bg/90 text-xs text-tippi-rose group-hover:flex"
                    title="移除"
                  >
                    ×
                  </button>
                </div>
              ))}
            </div>
          )}
          <div className="flex items-end gap-2">
            <button
              onClick={() => fileRef.current?.click()}
              disabled={chatBusy}
              className="flex h-10 w-10 shrink-0 items-center justify-center rounded-lg border border-line bg-bg text-base text-ink-muted hover:bg-bg-panel hover:text-ink disabled:opacity-40"
              title="附加圖片"
            >
              📎
            </button>
            <input
              ref={fileRef}
              type="file"
              accept="image/*"
              multiple
              onChange={handleFileInput}
              className="hidden"
            />
            <textarea
              ref={inputRef}
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
              onCompositionStart={() => {
                composingRef.current = true;
              }}
              onCompositionEnd={() => {
                composingRef.current = false;
                compositionEndedAtRef.current = performance.now();
              }}
              onPaste={handlePaste}
              onKeyDown={(e) => {
                const native = e.nativeEvent as KeyboardEvent & {
                  isComposing?: boolean;
                  keyCode?: number;
                };
                if (e.key === "Enter" && !e.shiftKey) {
                  const justEndedComposition =
                    performance.now() - compositionEndedAtRef.current < 150;
                  if (
                    composingRef.current ||
                    native.isComposing ||
                    native.keyCode === 229
                  ) {
                    return;
                  }
                  if (justEndedComposition) {
                    e.preventDefault();
                    return;
                  }
                  e.preventDefault();
                  void send();
                }
              }}
              placeholder={
                offline
                  ? "MLX 還沒啟動，等他熱身一下…"
                  : "問 Tippi…  (Enter 送出 · Shift+Enter 換行 · 可以貼/拖圖)"
              }
              rows={1}
              className="flex-1 resize-none rounded-lg border border-line bg-bg px-3 py-2 text-base text-ink caret-tippi-pink placeholder-ink-dim outline-none ring-tippi-pink/30 focus:ring-2"
              style={{ minHeight: 40, maxHeight: 200 }}
            />
            <button
              onClick={() => void send()}
              disabled={chatBusy || (!draft.trim() && attachments.length === 0)}
              className="rounded-lg bg-tippi-pink px-4 py-2 text-base font-medium text-bg shadow-sm transition hover:bg-tippi-rose disabled:opacity-40"
            >
              送出
            </button>
          </div>
        </footer>
      </div>
    </section>
  );
}

function ResizeHandle({ disabled }: { disabled: boolean }) {
  const setTippiHeight = useStore((s) => s.setTippiHeight);
  const tippiHeight = useStore((s) => s.tippiHeight);
  const [dragging, setDragging] = useState(false);

  function onMouseDown(e: React.MouseEvent) {
    if (disabled) return;
    e.preventDefault();
    const startY = e.clientY;
    const startH = tippiHeight;
    setDragging(true);
    const onMove = (ev: MouseEvent) => {
      const dy = ev.clientY - startY;
      setTippiHeight(startH - dy);
    };
    const onUp = () => {
      setDragging(false);
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  }

  return (
    <div
      onMouseDown={onMouseDown}
      className={`resize-handle-row ${dragging ? "dragging" : ""}`}
      title="拖曳調整 Tippi 高度"
    />
  );
}

function Empty({ offline }: { offline: boolean }) {
  return (
    <div className="flex h-full flex-col items-center justify-center gap-3 py-8 text-center text-base text-ink-muted">
      <div className="tippi-breath text-4xl">°˘°</div>
      <div className="text-lg font-medium text-ink">嗨～Tippi 在這裡</div>
      <div className="max-w-md text-base text-ink-dim">
        我是輕量本機小助手，可以陪你聊天、看圖、偷瞄你的 terminal、幫你存筆記。
        <br />
        遇到複雜工作會幫你叫 Claude 或 Codex 來支援。
      </div>
      {offline && (
        <div className="mt-2 rounded-md border border-tippi-peach/30 bg-tippi-peach/10 px-3 py-2 text-sm text-tippi-peach">
          MLX server 還沒準備好。試試看 <code className="rounded bg-bg px-1 py-0.5">uv tool install --python 3.12 mlx-vlm</code>
        </div>
      )}
    </div>
  );
}

function Turn({ turn }: { turn: ChatTurn }) {
  const isUser = turn.role === "user";
  return (
    <div className={`mb-3 flex ${isUser ? "justify-end" : "justify-start"}`}>
      <div
        className={`max-w-[80%] rounded-2xl px-4 py-2.5 text-base leading-relaxed ${
          isUser ? "bg-tippi-pink/15 text-ink" : "bg-bg-elevated text-ink"
        }`}
      >
        {!isUser && turn.tool_uses.length > 0 && (
          <div className="mb-1.5 text-sm text-ink-dim">
            {turn.tool_uses.map((t, i) => (
              <span key={i} className="mr-2">
                🛠 {t.name}
              </span>
            ))}
          </div>
        )}
        {turn.images.length > 0 && (
          <div className="mb-2 flex flex-wrap gap-1.5">
            {turn.images.map((url, i) => (
              <img
                key={i}
                src={url}
                alt={`image ${i + 1}`}
                className="max-h-40 rounded border border-line object-contain"
              />
            ))}
          </div>
        )}
        {turn.content && (
          <div className="markdown">
            <ReactMarkdown remarkPlugins={[remarkGfm]}>{turn.content}</ReactMarkdown>
          </div>
        )}
      </div>
    </div>
  );
}
