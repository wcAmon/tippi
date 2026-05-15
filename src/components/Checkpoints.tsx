import { useEffect, useState } from "react";
import {
  checkpoints as checkpointsApi,
  pty,
  type CheckpointSummary,
  type CommandKind,
} from "../api/tauri";
import { useStore } from "../store";

function kindLabel(kind: CommandKind): string {
  switch (kind) {
    case "claude":
      return "Claude";
    case "codex":
      return "Codex";
    case "ssh":
      return "SSH";
    case "bash":
      return "Shell";
    default:
      return "Custom";
  }
}

function shortPath(path: string): string {
  return path.replace(/^\/Users\/[^/]+/, "~");
}

function checkpointDelimiter(id: string): string {
  return `TIPPI_CHECKPOINT_${id.replace(/[^A-Za-z0-9_]/g, "_")}`;
}

export function Checkpoints() {
  const refreshToken = useStore((s) => s.checkpointRefreshToken);
  const bumpRefresh = useStore((s) => s.bumpCheckpointRefresh);
  const addTerminalTab = useStore((s) => s.addTerminalTab);
  const [items, setItems] = useState<CheckpointSummary[]>([]);
  const [loading, setLoading] = useState(false);

  async function load() {
    setLoading(true);
    try {
      const list = await checkpointsApi.list();
      setItems(list.slice(0, 8));
    } catch (e) {
      console.warn("checkpoint list failed", e);
      setItems([]);
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    void load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [refreshToken]);

  async function resume(item: CheckpointSummary) {
    const full = await checkpointsApi.read(item.id);
    const session = await pty.open({
      cwd: full.cwd,
      title: `resume — ${full.title}`,
    });
    addTerminalTab(session);
    const delimiter = checkpointDelimiter(item.id);
    const payload = [
      `cat <<'${delimiter}'`,
      full.content,
      delimiter,
      "",
    ].join("\n");
    setTimeout(() => {
      void pty.write(session.id, payload);
    }, 150);
  }

  async function remove(id: string) {
    await checkpointsApi.remove(id).catch(() => {});
    bumpRefresh();
  }

  return (
    <div className="flex shrink-0 flex-col border-t border-line bg-bg-panel">
      <div className="flex shrink-0 items-center justify-between px-3 pb-1 pt-2 text-xs uppercase tracking-wider text-ink-dim">
        <span>工作卡 ({items.length})</span>
        <button
          onClick={() => void load()}
          className="rounded px-1 text-ink-dim hover:bg-bg-elevated hover:text-ink"
          title="重新整理"
        >
          ↻
        </button>
      </div>
      {loading ? (
        <div className="px-3 pb-2 text-sm text-ink-dim">載入中…</div>
      ) : items.length === 0 ? (
        <div className="px-3 pb-2 text-sm text-ink-dim">還沒有 checkpoint</div>
      ) : (
        <ul className="max-h-72 overflow-y-auto pb-2">
          {items.map((item) => (
            <li key={item.id} className="group px-2 py-1">
              <div className="rounded border border-transparent px-1 py-1 hover:border-line hover:bg-bg-elevated">
                <button
                  onClick={() => void resume(item)}
                  className="block w-full min-w-0 text-left"
                  title={item.preview}
                >
                  <div className="flex items-center gap-2">
                    <span className="rounded bg-bg px-1.5 py-0.5 text-[11px] text-ink-dim">
                      {kindLabel(item.command_kind)}
                    </span>
                    <span className="truncate text-sm text-ink">{item.title}</span>
                  </div>
                  <div className="mt-0.5 truncate text-xs text-ink-dim">
                    {shortPath(item.cwd)}
                  </div>
                </button>
                <div className="mt-1 flex items-center justify-between text-xs text-ink-dim">
                  <button
                    onClick={() => void resume(item)}
                    className="hover:text-tippi-rose"
                  >
                    繼續
                  </button>
                  <button
                    onClick={() => void remove(item.id)}
                    className="opacity-0 hover:text-tippi-rose group-hover:opacity-100"
                    title="刪除 checkpoint"
                  >
                    刪
                  </button>
                </div>
              </div>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
