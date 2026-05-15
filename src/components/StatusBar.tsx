import { useStore } from "../store";

function mlxLabel(s: ReturnType<typeof useStore.getState>["mlx"]): string {
  switch (s.kind) {
    case "idle":
      return "睡覺中…";
    case "starting":
      return `正在叫醒 ${s.model.split("/").pop()}…`;
    case "ready":
      return "在看你 · ⌘K 聊天";
    case "error":
      return `腦袋掉線了：${s.message.slice(0, 60)}`;
    case "stopped":
      return "停下來了";
  }
}

function mlxColor(s: ReturnType<typeof useStore.getState>["mlx"]): string {
  switch (s.kind) {
    case "ready":
      return "bg-tippi-mint";
    case "starting":
      return "bg-tippi-peach animate-pulse";
    case "error":
      return "bg-tippi-rose";
    default:
      return "bg-ink-dim";
  }
}

/// Distill a tqdm-style stderr line into a digestible status hint.
/// Examples we'd see from huggingface_hub:
///   `Downloading model.safetensors:  62%|██████| 1.27G/2.05G [01:23<00:48, 16MB/s]`
///   `Fetching 4 files:  25%|██     | 1/4 [00:15<00:45, 15s/it]`
function distillProgress(line: string): string {
  // Pull out filename if present (the part before the first colon-percentage).
  const m = line.match(/^([^|]*?\d+%)/);
  const head = m ? m[1] : line;
  // Trim ANSI escapes if any leaked through.
  const cleaned = head.replace(/\x1b\[[0-9;]*[A-Za-z]/g, "").trim();
  return cleaned.length > 90 ? cleaned.slice(0, 87) + "…" : cleaned;
}

export function StatusBar() {
  const { mlx, mlxProgress, capabilities, toggleTippi, tippiOpen } = useStore();
  const claudeOk = !!capabilities?.claude.installed;
  const codexOk = !!capabilities?.codex.installed;

  // While starting up, prefer the live stderr line over the generic label —
  // that's where the download progress shows.
  const showProgress = mlx.kind === "starting" && !!mlxProgress;

  return (
    <div
      onClick={() => toggleTippi()}
      className="flex h-9 cursor-pointer select-none items-center gap-3 border-t border-line bg-bg-panel px-3 text-sm hover:bg-bg-elevated"
    >
      <div className="flex min-w-0 items-center gap-2">
        <span className={`h-2.5 w-2.5 shrink-0 rounded-full ${mlxColor(mlx)}`} />
        <span className="tippi-breath shrink-0 font-medium text-tippi-pink">
          tippi °˘°
        </span>
        <span className="shrink-0 text-ink-dim">‧</span>
        <span
          className="truncate text-ink-muted"
          title={showProgress ? mlxProgress! : undefined}
        >
          {showProgress ? distillProgress(mlxProgress!) : mlxLabel(mlx)}
        </span>
      </div>
      <div className="ml-auto flex shrink-0 items-center gap-2 text-ink-dim">
        <span
          className={claudeOk ? "" : "line-through"}
          title={claudeOk ? "claude CLI 可用" : "claude CLI 沒裝"}
        >
          🤖 claude
        </span>
        <span>·</span>
        <span
          className={codexOk ? "" : "line-through"}
          title={codexOk ? "codex CLI 可用" : "codex CLI 沒裝"}
        >
          🤖 codex
        </span>
        <span className="ml-2 rounded border border-line px-1.5 py-0.5 text-xs text-ink-muted">
          {tippiOpen ? "Esc 收" : "⌘K"}
        </span>
      </div>
    </div>
  );
}
