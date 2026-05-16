type UnlistenFn = () => void;
type Listener<T> = (payload: T) => void;

const isTauri =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

// ─── Invoke (command calls) ───────────────────────────────────────────────

async function webInvoke<T>(
  cmd: string,
  payload?: Record<string, unknown>,
): Promise<T> {
  const resp = await fetch(`/api/cmd/${cmd}`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: payload ? JSON.stringify(payload) : undefined,
  });
  if (!resp.ok) {
    const text = await resp.text();
    throw new Error(text || `${cmd} failed (${resp.status})`);
  }
  const text = await resp.text();
  if (!text) return null as unknown as T;
  return JSON.parse(text) as T;
}

let _tauriInvoke: typeof webInvoke | null = null;

export async function invoke<T>(
  cmd: string,
  payload?: Record<string, unknown>,
): Promise<T> {
  if (isTauri) {
    if (!_tauriInvoke) {
      const mod = await import("@tauri-apps/api/core");
      _tauriInvoke = mod.invoke as typeof webInvoke;
    }
    return _tauriInvoke<T>(cmd, payload);
  }
  return webInvoke<T>(cmd, payload);
}

// ─── Listen (server→client events) ───────────────────────────────────────

interface ServerEvent {
  event: string;
  payload: unknown;
}

let ws: WebSocket | null = null;
const listeners = new Map<string, Set<Listener<unknown>>>();

function ensureWs() {
  if (ws && ws.readyState <= WebSocket.OPEN) return;
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  ws = new WebSocket(`${proto}//${location.host}/api/ws`);
  ws.onmessage = (ev) => {
    try {
      const msg: ServerEvent = JSON.parse(ev.data);
      const set = listeners.get(msg.event);
      if (set) set.forEach((fn) => fn(msg.payload));
    } catch {
      /* ignore non-JSON */
    }
  };
  ws.onclose = () => {
    setTimeout(ensureWs, 2000);
  };
}

function webListen<T>(event: string, fn: Listener<T>): UnlistenFn {
  ensureWs();
  if (!listeners.has(event)) listeners.set(event, new Set());
  const set = listeners.get(event)!;
  set.add(fn as Listener<unknown>);
  return () => {
    set.delete(fn as Listener<unknown>);
  };
}

let _tauriListen:
  | ((event: string, fn: Listener<unknown>) => Promise<UnlistenFn>)
  | null = null;

export async function listen<T>(
  event: string,
  fn: Listener<T>,
): Promise<UnlistenFn> {
  if (isTauri) {
    if (!_tauriListen) {
      const mod = await import("@tauri-apps/api/event");
      _tauriListen = (evt, cb) =>
        mod.listen(evt, (e: { payload: unknown }) => cb(e.payload));
    }
    return _tauriListen(event, fn as Listener<unknown>);
  }
  return webListen(event, fn);
}

// ─── WS Control Frames (low-latency PTY input) ───────────────────────────

export function wsSend(msg: Record<string, unknown>): void {
  if (!isTauri) {
    ensureWs();
    if (ws && ws.readyState === WebSocket.OPEN) {
      ws.send(JSON.stringify(msg));
    }
  }
}

// ─── File URL ─────────────────────────────────────────────────────────────

export function convertFileSrc(path: string): string {
  if (isTauri) {
    return `asset://localhost/${encodeURIComponent(path)}`;
  }
  return `/api/file?path=${encodeURIComponent(path)}`;
}
