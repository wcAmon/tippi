import { useEffect, useState } from "react";
import { capabilities as capabilitiesApi, pty } from "../api/tauri";
import { useStore, type Tab } from "../store";
import { FileViewer } from "./FileViewer";
import { TerminalView } from "./TerminalView";

// Stable identity: the backend keeps the dead session (alive=false) until the
// next syncTerminalTabs, so on-exit needs no per-tab work here. A module-level
// constant avoids handing TerminalView a fresh function every render.
const noopOnExit = () => {};

interface LaunchOption {
  key: "shell" | "claude" | "codex";
  label: string;
  hint: string;
  command?: string;
  title: string;
}

function NewTabMenu({
  onPick,
  onClose,
}: {
  onPick: (opt: LaunchOption) => void;
  onClose: () => void;
}) {
  const caps = useStore((s) => s.capabilities);
  const options: LaunchOption[] = [
    { key: "shell", label: "Shell", hint: "$SHELL (zsh)", title: "zsh" },
    {
      key: "claude",
      label: "Claude Code TUI",
      hint: caps?.claude.installed ? "claude" : "未安裝 — 點了會給你提示",
      command: "claude",
      title: "claude",
    },
    {
      key: "codex",
      label: "Codex TUI",
      hint: caps?.codex.installed ? "codex" : "未安裝 — 點了會給你提示",
      command: "codex",
      title: "codex",
    },
  ];
  return (
    <div className="absolute right-2 top-10 z-20 w-60 rounded-md border border-line bg-bg-elevated p-1 shadow-xl">
      {options.map((opt) => (
        <button
          key={opt.key}
          onClick={() => {
            onPick(opt);
            onClose();
          }}
          className="block w-full rounded px-3 py-2 text-left hover:bg-bg-panel"
        >
          <div className="text-base text-ink">{opt.label}</div>
          <div className="text-sm text-ink-dim">{opt.hint}</div>
        </button>
      ))}
    </div>
  );
}

export function MainArea() {
  // Per-field selectors: a bare useStore() here would re-render MainArea (and
  // every TerminalView under it) on every chat streaming token.
  const tabs = useStore((s) => s.tabs);
  const activeTabId = useStore((s) => s.activeTabId);
  const addTerminalTab = useStore((s) => s.addTerminalTab);
  const syncTerminalTabs = useStore((s) => s.syncTerminalTabs);
  const closeTab = useStore((s) => s.closeTab);
  const setActive = useStore((s) => s.setActive);
  const fileRoot = useStore((s) => s.fileRoot);
  const workspaceBootstrapped = useStore((s) => s.workspaceBootstrapped);
  const [menuOpen, setMenuOpen] = useState(false);

  useEffect(() => {
    if (!workspaceBootstrapped) return;
    (async () => {
      try {
        const list = await pty.list();
        syncTerminalTabs(list);
        if (list.length === 0) {
          await openShell();
        }
      } catch (e) {
        console.warn("pty list failed", e);
      }
    })();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [workspaceBootstrapped]);

  async function openShell(opts?: { command?: string; title?: string; cwd?: string }) {
    try {
      const session = await pty.open({
        rows: 30,
        cols: 100,
        cwd: opts?.cwd ?? useStore.getState().fileRoot ?? undefined,
        command: opts?.command,
        title: opts?.title,
      });
      addTerminalTab(session);
    } catch (e) {
      console.error("open shell failed", e);
    }
  }

  async function handlePick(opt: LaunchOption) {
    if (opt.key === "claude" || opt.key === "codex") {
      const caps = await capabilitiesApi.refresh().catch(() => null);
      const c = opt.key === "claude" ? caps?.claude : caps?.codex;
      if (!c?.installed) {
        await openShell({ title: `${opt.key} — 未安裝`, cwd: fileRoot ?? undefined });
        setTimeout(() => {
          const tab = useStore
            .getState()
            .tabs.find((t) => t.id === useStore.getState().activeTabId);
          if (tab?.kind === "terminal") {
            pty.write(
              tab.sessionId,
              `echo '\\033[33m${opt.label} 找不到 — 安裝方式：${c?.how_to_install ?? opt.key}\\033[0m'\n`,
            );
          }
        }, 200);
        return;
      }
    }
    await openShell({ command: opt.command, title: opt.title, cwd: fileRoot ?? undefined });
  }

  async function handleCloseTab(id: string) {
    const tab = tabs.find((t) => t.id === id);
    if (!tab) return;
    if (tab.kind === "file" && tab.dirty) {
      if (!confirm(`「${tab.title}」還沒儲存，要關掉嗎？`)) return;
    }
    if (tab.kind === "terminal") {
      await pty.close(tab.sessionId).catch(() => {});
    }
    closeTab(id);
    const remaining = useStore.getState().tabs;
    const stillHasTerminal = remaining.some((t) => t.kind === "terminal");
    if (!stillHasTerminal) {
      await openShell();
    }
  }

  return (
    <main className="relative flex flex-1 flex-col overflow-hidden bg-bg">
      <TabBar
        tabs={tabs}
        activeId={activeTabId}
        onActivate={setActive}
        onClose={handleCloseTab}
        onAdd={() => setMenuOpen((v) => !v)}
        menuOpen={menuOpen}
      />
      {menuOpen && <NewTabMenu onPick={handlePick} onClose={() => setMenuOpen(false)} />}
      <div className="relative flex-1 overflow-hidden">
        {tabs.length === 0 ? (
          <div className="flex h-full items-center justify-center text-base text-ink-dim">
            還沒有 tab — 點右上「+」開一個
          </div>
        ) : (
          tabs.map((t) => (
            <div
              key={t.id}
              className="absolute inset-0"
              style={{ display: t.id === activeTabId ? "block" : "none" }}
            >
              {t.kind === "terminal" ? (
                <TerminalView
                  sessionId={t.sessionId}
                  active={t.id === activeTabId}
                  onExit={noopOnExit}
                />
              ) : (
                <FileViewer tab={t} active={t.id === activeTabId} />
              )}
            </div>
          ))
        )}
      </div>
    </main>
  );
}

function TabBar({
  tabs,
  activeId,
  onActivate,
  onClose,
  onAdd,
  menuOpen,
}: {
  tabs: Tab[];
  activeId: string | null;
  onActivate: (id: string) => void;
  onClose: (id: string) => void;
  onAdd: () => void;
  menuOpen: boolean;
}) {
  return (
    <div className="flex h-10 items-stretch gap-px overflow-x-auto border-b border-line bg-bg-panel">
      {tabs.map((t) => {
        const active = t.id === activeId;
        const icon = tabIcon(t);
        const dirty = t.kind === "file" && t.dirty;
        return (
          <div
            key={t.id}
            onClick={() => onActivate(t.id)}
            className={`group flex max-w-[240px] cursor-pointer items-center gap-2 px-3 text-sm transition ${
              active
                ? "bg-bg text-ink"
                : "text-ink-muted hover:bg-bg-elevated hover:text-ink"
            } ${active ? "border-b-2 border-tippi-pink" : "border-b-2 border-transparent"}`}
          >
            <span className="text-base leading-none">{icon}</span>
            <span className="truncate" title={tabTooltip(t)}>
              {t.title}
            </span>
            {dirty && <span className="text-tippi-rose">●</span>}
            <button
              onClick={(e) => {
                e.stopPropagation();
                onClose(t.id);
              }}
              className="ml-1 text-ink-dim opacity-0 transition group-hover:opacity-100 hover:text-tippi-rose"
              title="關閉"
            >
              ×
            </button>
          </div>
        );
      })}
      <button
        onClick={onAdd}
        className={`flex w-10 shrink-0 items-center justify-center text-lg text-ink-muted hover:text-ink ${
          menuOpen ? "bg-bg-elevated" : ""
        }`}
        title="新終端"
      >
        +
      </button>
    </div>
  );
}

function tabIcon(t: Tab): string {
  if (t.kind === "terminal") return t.alive ? "▮" : "▢";
  switch (t.fileType) {
    case "image":
      return "🖼";
    case "audio":
      return "🎵";
    case "video":
      return "🎬";
    default:
      return "📄";
  }
}

function tabTooltip(t: Tab): string {
  if (t.kind === "terminal") return `terminal ${t.sessionId}`;
  return t.path;
}
