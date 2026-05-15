import { create } from "zustand";
import type {
  Capabilities,
  ChatTurn,
  CommandKind,
  MlxStatus,
  SessionSummary,
} from "./api/tauri";

export type Theme = "warm-light" | "dark";
export type FileKind = "text" | "image" | "audio" | "video";

export interface TerminalTab {
  kind: "terminal";
  id: string;
  title: string;
  sessionId: string;
  cwd: string;
  commandLine: string;
  commandKind: CommandKind;
  lastActivityAt: string;
  alive: boolean;
}

export interface FileTab {
  kind: "file";
  id: string;
  title: string;
  path: string;
  fileType: FileKind;
  dirty: boolean;
}

export type Tab = TerminalTab | FileTab;

const LS_THEME = "tippi.theme";
const LS_TIPPI_HEIGHT = "tippi.panelHeight";
const LS_FILE_ROOT = "tippi.fileRoot";
const LS_SIDEBAR = "tippi.sidebarOpen";
const LS_SIDEBAR_WIDTH = "tippi.sidebarWidth";

function readTheme(): Theme {
  const v = localStorage.getItem(LS_THEME);
  return v === "dark" ? "dark" : "warm-light";
}
function readPanelHeight(): number {
  const v = Number(localStorage.getItem(LS_TIPPI_HEIGHT));
  return Number.isFinite(v) && v > 120 && v < 1200 ? v : 360;
}
function readFileRoot(): string | null {
  return localStorage.getItem(LS_FILE_ROOT);
}
function readSidebarOpen(): boolean {
  const v = localStorage.getItem(LS_SIDEBAR);
  return v == null ? true : v === "1";
}
function readSidebarWidth(): number {
  const v = Number(localStorage.getItem(LS_SIDEBAR_WIDTH));
  return Number.isFinite(v) && v > 160 && v < 800 ? v : 288;
}

interface State {
  tabs: Tab[];
  activeTabId: string | null;

  mlx: MlxStatus;
  /// Last line emitted by mlx_lm.server's stderr — used to surface download
  /// progress (huggingface_hub prints tqdm to stderr) before the server is Ready.
  mlxProgress: string | null;
  capabilities: Capabilities | null;
  chatTurns: ChatTurn[];
  chatBusy: boolean;
  tippiOpen: boolean;
  tippiHeight: number;
  pendingChatContext: string | null;

  theme: Theme;
  fileRoot: string | null;
  workspaceBootstrapped: boolean;
  sidebarOpen: boolean;
  sidebarWidth: number;
  checkpointRefreshToken: number;

  // Tab actions
  setTabs: (t: Tab[]) => void;
  addTerminalTab: (s: SessionSummary) => void;
  syncTerminalTabs: (sessions: SessionSummary[]) => void;
  addFileTab: (path: string, fileType: FileKind) => void;
  closeTab: (id: string) => void;
  setActive: (id: string | null) => void;
  setTabDirty: (id: string, dirty: boolean) => void;
  setTabTitle: (id: string, title: string) => void;

  setMlx: (s: MlxStatus) => void;
  setMlxProgress: (line: string | null) => void;
  setCapabilities: (c: Capabilities) => void;

  setChatTurns: (turns: ChatTurn[]) => void;
  appendChatTurn: (turn: ChatTurn) => void;
  applyChatDelta: (turnId: string, delta?: string, content?: string) => void;
  setChatBusy: (b: boolean) => void;
  openTippi: (context?: string) => void;
  closeTippi: () => void;
  toggleTippi: () => void;
  setTippiHeight: (h: number) => void;
  consumePendingContext: () => string | null;

  setTheme: (t: Theme) => void;
  toggleTheme: () => void;

  setFileRoot: (path: string) => void;
  setWorkspaceBootstrapped: (ready: boolean) => void;
  toggleSidebar: () => void;
  setSidebarWidth: (w: number) => void;
  bumpCheckpointRefresh: () => void;
}

function terminalTabIdFromSession(sessionId: string) {
  return `term-${sessionId}`;
}
function fileTabIdFromPath(path: string) {
  return `file-${path}`;
}

export const useStore = create<State>((set, get) => ({
  tabs: [],
  activeTabId: null,

  mlx: { kind: "idle" },
  mlxProgress: null,
  capabilities: null,
  chatTurns: [],
  chatBusy: false,
  tippiOpen: false,
  tippiHeight: readPanelHeight(),
  pendingChatContext: null,

  theme: readTheme(),
  fileRoot: readFileRoot(),
  workspaceBootstrapped: false,
  sidebarOpen: readSidebarOpen(),
  sidebarWidth: readSidebarWidth(),
  checkpointRefreshToken: 0,

  setTabs: (tabs) => set({ tabs }),

  addTerminalTab: (s) =>
    set((state) => {
      const id = terminalTabIdFromSession(s.id);
      if (state.tabs.some((t) => t.id === id)) {
        return { activeTabId: id };
      }
      const tab: TerminalTab = {
        kind: "terminal",
        id,
        title: s.title || "terminal",
        sessionId: s.id,
        cwd: s.cwd,
        commandLine: s.command_line,
        commandKind: s.command_kind,
        lastActivityAt: s.last_activity_at,
        alive: s.alive,
      };
      return { tabs: [...state.tabs, tab], activeTabId: id };
    }),

  syncTerminalTabs: (sessions) =>
    set((state) => {
      // Insert tabs for any session that doesn't already have one.
      const existing = new Map(
        state.tabs
          .filter((t): t is TerminalTab => t.kind === "terminal")
          .map((t) => [t.sessionId, t]),
      );
      let tabs = [...state.tabs];
      for (const s of sessions) {
        if (!existing.has(s.id)) {
          tabs.push({
            kind: "terminal",
            id: terminalTabIdFromSession(s.id),
            title: s.title || "terminal",
            sessionId: s.id,
            cwd: s.cwd,
            commandLine: s.command_line,
            commandKind: s.command_kind,
            lastActivityAt: s.last_activity_at,
            alive: s.alive,
          });
        } else {
          // Refresh title + alive flag.
          tabs = tabs.map((t) =>
            t.kind === "terminal" && t.sessionId === s.id
              ? {
                  ...t,
                  title: s.title || t.title,
                  cwd: s.cwd,
                  commandLine: s.command_line,
                  commandKind: s.command_kind,
                  lastActivityAt: s.last_activity_at,
                  alive: s.alive,
                }
              : t,
          );
        }
      }
      // Remove terminal tabs whose backend session is gone.
      const ids = new Set(sessions.map((s) => s.id));
      tabs = tabs.filter((t) => t.kind !== "terminal" || ids.has(t.sessionId));

      const stillActive = tabs.find((t) => t.id === state.activeTabId);
      const activeTabId = stillActive
        ? stillActive.id
        : (tabs[0]?.id ?? null);
      return { tabs, activeTabId };
    }),

  addFileTab: (path, fileType) =>
    set((state) => {
      const id = fileTabIdFromPath(path);
      if (state.tabs.some((t) => t.id === id)) {
        return { activeTabId: id };
      }
      const title = path.split("/").pop() || path;
      const tab: FileTab = {
        kind: "file",
        id,
        title,
        path,
        fileType,
        dirty: false,
      };
      return { tabs: [...state.tabs, tab], activeTabId: id };
    }),

  closeTab: (id) =>
    set((state) => {
      const tabs = state.tabs.filter((t) => t.id !== id);
      const activeTabId =
        state.activeTabId === id ? (tabs[tabs.length - 1]?.id ?? null) : state.activeTabId;
      return { tabs, activeTabId };
    }),

  setActive: (id) => set({ activeTabId: id }),

  setTabDirty: (id, dirty) =>
    set((state) => ({
      tabs: state.tabs.map((t) =>
        t.id === id && t.kind === "file" ? { ...t, dirty } : t,
      ),
    })),

  setTabTitle: (id, title) =>
    set((state) => ({
      tabs: state.tabs.map((t) => (t.id === id ? { ...t, title } : t)),
    })),

  setMlx: (s) =>
    set((state) => ({
      mlx: s,
      // Clear progress hint once the server is Ready — keeps status bar tidy.
      mlxProgress: s.kind === "ready" ? null : state.mlxProgress,
    })),
  setMlxProgress: (line) => set({ mlxProgress: line }),
  setCapabilities: (c) => set({ capabilities: c }),

  setChatTurns: (turns) => set({ chatTurns: turns }),
  appendChatTurn: (turn) =>
    set((s) => ({
      chatTurns: s.chatTurns.some((t) => t.id === turn.id)
        ? s.chatTurns.map((t) => (t.id === turn.id ? turn : t))
        : [...s.chatTurns, turn],
    })),
  applyChatDelta: (turnId, delta, content) =>
    set((s) => ({
      chatTurns: s.chatTurns.map((t) => {
        if (t.id !== turnId) return t;
        if (content != null) return { ...t, content };
        if (delta != null) return { ...t, content: t.content + delta };
        return t;
      }),
    })),
  setChatBusy: (b) => set({ chatBusy: b }),
  openTippi: (context) =>
    set({ tippiOpen: true, pendingChatContext: context ?? null }),
  closeTippi: () => set({ tippiOpen: false }),
  toggleTippi: () =>
    set((s) => ({ tippiOpen: !s.tippiOpen, pendingChatContext: null })),
  setTippiHeight: (h) => {
    const clamped = Math.max(160, Math.min(900, Math.round(h)));
    localStorage.setItem(LS_TIPPI_HEIGHT, String(clamped));
    set({ tippiHeight: clamped });
  },
  consumePendingContext: () => {
    const ctx = get().pendingChatContext;
    set({ pendingChatContext: null });
    return ctx;
  },

  setTheme: (t) => {
    localStorage.setItem(LS_THEME, t);
    document.documentElement.setAttribute("data-theme", t);
    set({ theme: t });
  },
  toggleTheme: () => {
    const next: Theme = get().theme === "dark" ? "warm-light" : "dark";
    get().setTheme(next);
  },

  setFileRoot: (path) => {
    localStorage.setItem(LS_FILE_ROOT, path);
    set({ fileRoot: path });
  },

  setWorkspaceBootstrapped: (ready) => set({ workspaceBootstrapped: ready }),

  toggleSidebar: () =>
    set((s) => {
      const next = !s.sidebarOpen;
      localStorage.setItem(LS_SIDEBAR, next ? "1" : "0");
      return { sidebarOpen: next };
    }),

  setSidebarWidth: (w) => {
    const clamped = Math.max(180, Math.min(640, Math.round(w)));
    localStorage.setItem(LS_SIDEBAR_WIDTH, String(clamped));
    set({ sidebarWidth: clamped });
  },

  bumpCheckpointRefresh: () =>
    set((state) => ({ checkpointRefreshToken: state.checkpointRefreshToken + 1 })),
}));

/// File-extension based classifier. Defaults to "text" for unknown — most
/// dev files (Dockerfile, .env, no-extension scripts) are text.
export function classifyFile(path: string): FileKind {
  const lower = path.toLowerCase();
  const ext = lower.split(".").pop() ?? "";
  const imageExts = ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "ico", "heic", "avif"];
  const audioExts = ["mp3", "wav", "m4a", "ogg", "flac", "aac", "opus"];
  const videoExts = ["mp4", "webm", "mov", "mkv", "m4v"];
  if (imageExts.includes(ext)) return "image";
  if (audioExts.includes(ext)) return "audio";
  if (videoExts.includes(ext)) return "video";
  return "text";
}
