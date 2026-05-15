import { checkpoints, pty } from "../api/tauri";
import { useStore } from "../store";

/// Compact list of terminal sessions, sitting beneath the file tree in the
/// sidebar. Mirrors the tab bar but stays visible even when the user has
/// non-terminal tabs (file viewers, etc.) in focus.
export function Sessions() {
  const { tabs, activeTabId, setActive, closeTab, bumpCheckpointRefresh } = useStore();
  const sessions = tabs.filter((t) => t.kind === "terminal");

  async function handleClose(id: string, sessionId: string) {
    await pty.close(sessionId).catch(() => {});
    closeTab(id);
  }

  async function handleCheckpoint(sessionId: string, title: string) {
    await checkpoints
      .saveFromSession({
        session_id: sessionId,
        title,
        next_step: "回來時先看這張工作卡和 terminal tail，再決定下一步。",
      })
      .then(() => bumpCheckpointRefresh())
      .catch((e) => console.warn("checkpoint save failed", e));
  }

  return (
    <div className="flex shrink-0 flex-col border-t border-line bg-bg-panel">
      <div className="flex shrink-0 items-center justify-between px-3 pb-1 pt-2 text-xs uppercase tracking-wider text-ink-dim">
        <span>終端 ({sessions.length})</span>
      </div>
      {sessions.length === 0 ? (
        <div className="px-3 pb-2 text-sm text-ink-dim">沒有開啟的終端</div>
      ) : (
        <ul className="max-h-56 overflow-y-auto pb-2">
          {sessions.map((t) => {
            const active = t.id === activeTabId;
            return (
              <li key={t.id}>
                <div
                  className={`group flex w-full items-center gap-2 px-3 py-1 text-sm transition ${
                    active
                      ? "bg-tippi-pink/15 text-ink"
                      : "text-ink hover:bg-bg-elevated"
                  }`}
                >
                  <button
                    onClick={() => setActive(t.id)}
                    className="flex min-w-0 flex-1 items-center gap-2 text-left"
                    title={`${t.commandKind} · ${t.cwd}`}
                  >
                    <span
                      className={`h-2 w-2 shrink-0 rounded-full ${
                        t.alive ? "bg-tippi-mint" : "bg-ink-dim"
                      }`}
                    />
                    <span className="min-w-0 flex-1">
                      <span className="block truncate">{t.title}</span>
                      <span className="block truncate text-xs text-ink-dim">
                        {t.commandKind}
                      </span>
                    </span>
                  </button>
                  <button
                    onClick={(e) => {
                      e.stopPropagation();
                      void handleCheckpoint(t.sessionId, t.title);
                    }}
                    className="text-ink-dim opacity-0 transition group-hover:opacity-100 hover:text-tippi-rose"
                    title="記下這個 terminal"
                  >
                    記
                  </button>
                  <button
                    onClick={(e) => {
                      e.stopPropagation();
                      void handleClose(t.id, t.sessionId);
                    }}
                    className="text-ink-dim opacity-0 transition group-hover:opacity-100 hover:text-tippi-rose"
                    title="關閉終端"
                  >
                    ×
                  </button>
                </div>
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
