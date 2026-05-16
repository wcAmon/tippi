import { invoke, listen, convertFileSrc, wsSend } from "./transport";

export { convertFileSrc };

type UnlistenFn = () => void;

// ===== Types =====

export interface SessionSummary {
  id: string;
  title: string;
  cwd: string;
  command_line: string;
  command_kind: CommandKind;
  created_at: string;
  last_activity_at: string;
  rows: number;
  cols: number;
  alive: boolean;
}

export type CommandKind = "bash" | "ssh" | "claude" | "codex" | "custom";

export interface FileEntry {
  name: string;
  path: string;
  is_dir: boolean;
  size: number;
  modified_secs: number | null;
}

export type MlxStatus =
  | { kind: "idle" }
  | { kind: "starting"; model: string }
  | { kind: "ready"; endpoint: string; model: string }
  | { kind: "error"; message: string }
  | { kind: "stopped" };

export interface CliCapability {
  name: string;
  command: string;
  installed: boolean;
  version: string | null;
  how_to_install: string;
}

export interface Capabilities {
  claude: CliCapability;
  codex: CliCapability;
}

export type Role = "user" | "assistant" | "system";

export interface ToolUse {
  name: string;
  arguments: unknown;
  result: unknown;
}

export interface ChatTurn {
  id: string;
  role: Role;
  content: string;
  images: string[];
  tool_uses: ToolUse[];
  created_at: string;
  error: string | null;
}

export interface NoteSummary {
  id: string;
  title: string;
  updated_at: string;
  size: number;
  preview: string;
}

export interface Note {
  id: string;
  title: string;
  content: string;
  updated_at: string;
}

export interface CheckpointSummary {
  id: string;
  title: string;
  session_id: string;
  cwd: string;
  command_kind: CommandKind;
  updated_at: string;
  preview: string;
}

export interface Checkpoint {
  id: string;
  title: string;
  session_id: string;
  cwd: string;
  command_kind: CommandKind;
  command_line: string;
  content: string;
  updated_at: string;
}

export interface Config {
  mlx: {
    model: string;
    port: number;
    host: string;
    auto_start: boolean;
    python: string | null;
    extra_args: string[];
  };
  tippi: { name: string; temperature: number; max_tool_iterations: number; max_tokens: number };
  search: { tavily_api_key: string | null; max_results: number };
}

export type ShellSafety = "read_only" | "needs_approval";

export interface ShellCommandResult {
  command: string;
  cwd: string;
  safety: ShellSafety;
  exit_code: number | null;
  stdout: string;
  stderr: string;
  timed_out: boolean;
}

export interface StartupWorkspace {
  root: string;
  source: "cli" | string;
}

// ===== Commands =====

export const pty = {
  list: () => invoke<SessionSummary[]>("pty_list"),
  open: (args: { cwd?: string; rows?: number; cols?: number; title?: string; command?: string }) =>
    invoke<SessionSummary>("pty_open", { args }),
  write: (session_id: string, data: string) => {
    if ("__TAURI_INTERNALS__" in window) {
      return invoke<void>("pty_write", { args: { session_id, data } });
    }
    wsSend({ op: "pty_write", session_id, data });
    return Promise.resolve();
  },
  resize: (session_id: string, rows: number, cols: number) => {
    if ("__TAURI_INTERNALS__" in window) {
      return invoke<void>("pty_resize", { args: { session_id, rows, cols } });
    }
    wsSend({ op: "pty_resize", session_id, rows, cols });
    return Promise.resolve();
  },
  close: (session_id: string) =>
    invoke<void>("pty_close", { args: { session_id } }),
  rename: (session_id: string, title: string) =>
    invoke<void>("pty_rename", { args: { session_id, title } }),
  replay: (session_id: string) =>
    invoke<{ session_id: string; data_b64: string }>("pty_replay", { args: { session_id } }),
};

export const chat = {
  send: (
    message: string,
    opts?: { context?: string; images?: string[] },
  ) =>
    invoke<ChatTurn>("chat_send", {
      args: {
        message,
        context: opts?.context,
        images: opts?.images ?? [],
      },
    }),
  history: () => invoke<ChatTurn[]>("chat_history"),
  clear: () => invoke<void>("chat_clear"),
  mlxStatus: () => invoke<MlxStatus>("mlx_status"),
  screenshotResponse: (request_id: string, image: string | null, error: string | null) =>
    invoke<void>("screenshot_response", { args: { request_id, image, error } }),
};

export const files = {
  list: (path: string, show_hidden = false) =>
    invoke<FileEntry[]>("fs_list", { args: { path, show_hidden } }),
  readText: (path: string, max_bytes?: number) =>
    invoke<string>("fs_read_text", { args: { path, max_bytes } }),
  writeText: (path: string, content: string) =>
    invoke<void>("fs_write_text", { args: { path, content } }),
  home: () => invoke<string>("fs_home"),
};

export const shell = {
  run: (args: {
    command: string;
    cwd?: string;
    timeout_secs?: number;
    allow_unsafe?: boolean;
  }) => invoke<ShellCommandResult>("shell_run", { args }),
};

export const notes = {
  list: () => invoke<NoteSummary[]>("notes_list"),
  read: (id: string) => invoke<Note>("notes_read", { args: { id } }),
  save: (args: { id?: string; title: string; content: string }) =>
    invoke<Note>("notes_save", { args }),
  remove: (id: string) => invoke<void>("notes_delete", { args: { id } }),
};

export const checkpoints = {
  list: () => invoke<CheckpointSummary[]>("checkpoint_list"),
  read: (id: string) => invoke<Checkpoint>("checkpoint_read", { args: { id } }),
  saveFromSession: (args: {
    session_id: string;
    title?: string;
    goal?: string;
    summary?: string;
    next_step?: string;
    max_bytes?: number;
  }) => invoke<Checkpoint>("checkpoint_save_from_session", { args }),
  remove: (id: string) => invoke<void>("checkpoint_delete", { args: { id } }),
};

export const capabilities = {
  get: () => invoke<Capabilities>("capabilities_get"),
  refresh: () => invoke<Capabilities>("capabilities_refresh"),
};

export const settings = {
  get: () => invoke<Config>("config_get"),
  set: (config: Config) => invoke<void>("config_set", { config }),
};

export const workspace = {
  startup: () => invoke<StartupWorkspace | null>("workspace_startup"),
};

// ===== Events =====

export interface PtyOutputEvent {
  session_id: string;
  data_b64: string;
}

export interface PtyClosedEvent {
  session_id: string;
  exit_code: number | null;
}

export interface ChatToolEvent {
  name: string;
  arguments: unknown;
}

export interface ChatDeltaEvent {
  turn_id: string;
  delta?: string;
  content?: string;
  done: boolean;
}

export function onPtyOutput(fn: (e: PtyOutputEvent) => void): Promise<UnlistenFn> {
  return listen<PtyOutputEvent>("pty-output", fn);
}

export function onPtyClosed(fn: (e: PtyClosedEvent) => void): Promise<UnlistenFn> {
  return listen<PtyClosedEvent>("pty-closed", fn);
}

export function onMlxStatus(fn: (status: MlxStatus) => void): Promise<UnlistenFn> {
  return listen<MlxStatus>("mlx-status", fn);
}

export function onMlxLog(fn: (line: string) => void): Promise<UnlistenFn> {
  return listen<string>("mlx-log", fn);
}

export function onChatTurn(fn: (turn: ChatTurn) => void): Promise<UnlistenFn> {
  return listen<ChatTurn>("chat-turn", fn);
}

export function onChatTool(fn: (e: ChatToolEvent) => void): Promise<UnlistenFn> {
  return listen<ChatToolEvent>("chat-tool", fn);
}

export function onChatDelta(fn: (e: ChatDeltaEvent) => void): Promise<UnlistenFn> {
  return listen<ChatDeltaEvent>("chat-delta", fn);
}

export interface ScreenshotRequestEvent {
  request_id: string;
  session_id: string;
}

export function onScreenshotRequest(
  fn: (e: ScreenshotRequestEvent) => void,
): Promise<UnlistenFn> {
  return listen<ScreenshotRequestEvent>("screenshot-request", fn);
}
