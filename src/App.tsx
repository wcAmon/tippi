import { useEffect } from "react";
import {
  capabilities as capabilitiesApi,
  chat as chatApi,
  onChatTurn,
  onChatDelta,
  onMlxLog,
  onMlxStatus,
  onScreenshotRequest,
  workspace as workspaceApi,
} from "./api/tauri";
import { FileTree } from "./components/FileTree";
import { MainArea } from "./components/MainArea";
import { StatusBar } from "./components/StatusBar";
import { TippiPanel } from "./components/TippiPanel";
import { TitleBar } from "./components/TitleBar";
import { useStore } from "./store";
import { captureTerminal, getTerminalEl } from "./terminalRegistry";

export default function App() {
  // Select per-field, not the whole store. A bare useStore() subscribes App to
  // every state change — including applyChatDelta on every streaming token —
  // which would re-render the entire tree (and the terminal) tens of times a
  // second. Zustand action identities are stable, so these never re-render.
  const setMlx = useStore((s) => s.setMlx);
  const setMlxProgress = useStore((s) => s.setMlxProgress);
  const setCapabilities = useStore((s) => s.setCapabilities);
  const setChatTurns = useStore((s) => s.setChatTurns);
  const appendChatTurn = useStore((s) => s.appendChatTurn);
  const applyChatDelta = useStore((s) => s.applyChatDelta);
  const setFileRoot = useStore((s) => s.setFileRoot);
  const setWorkspaceBootstrapped = useStore((s) => s.setWorkspaceBootstrapped);
  const toggleTippi = useStore((s) => s.toggleTippi);
  const theme = useStore((s) => s.theme);

  // Apply current theme to root element on mount + whenever it changes.
  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
  }, [theme]);

  // Bootstrap: MLX status, capabilities, chat history, then wire live events.
  useEffect(() => {
    // StrictMode (and any effect re-run) mounts → unmounts → remounts. The
    // listeners below are awaited, so a naive `unsub?.()` cleanup runs while
    // unsub is still undefined — leaking the first subscription and stacking a
    // second one (every chat-delta then applied twice → doubled text). Track a
    // cancelled flag and a live list so a listener that resolves *after*
    // cleanup unsubscribes itself immediately.
    let cancelled = false;
    const unsubs: Array<() => void> = [];
    const track = async (p: Promise<() => void>) => {
      const u = await p;
      if (cancelled) u();
      else unsubs.push(u);
    };
    (async () => {
      try {
        const [startupWorkspace, status, caps, history] = await Promise.all([
          workspaceApi.startup().catch(() => null),
          chatApi.mlxStatus().catch(() => ({ kind: "idle" as const })),
          capabilitiesApi.get().catch(() => null),
          chatApi.history().catch(() => []),
        ]);
        if (startupWorkspace?.root) {
          setFileRoot(startupWorkspace.root);
        }
        setWorkspaceBootstrapped(true);
        setMlx(status);
        if (caps) setCapabilities(caps);
        setChatTurns(history);
      } catch (e) {
        console.warn("bootstrap failed", e);
        setWorkspaceBootstrapped(true);
      }
      await track(onChatTurn((turn) => appendChatTurn(turn)));
      await track(
        onChatDelta((e) => applyChatDelta(e.turn_id, e.delta, e.content)),
      );
      await track(onMlxStatus((s) => setMlx(s)));
      await track(
        onMlxLog((line) => {
          const trimmed = line.trim();
          if (trimmed) setMlxProgress(trimmed);
        }),
      );
    })();
    return () => {
      cancelled = true;
      unsubs.forEach((u) => u());
    };
  }, [
    setMlx,
    setMlxProgress,
    setCapabilities,
    setChatTurns,
    appendChatTurn,
    applyChatDelta,
    setFileRoot,
    setWorkspaceBootstrapped,
  ]);

  // Screenshot tool plumbing: Rust emits a request, we composite the xterm
  // canvases and ship the PNG back as a data URL. Whole round-trip is in RAM.
  useEffect(() => {
    // Same await-vs-cleanup race as the bootstrap effect: guard with a flag.
    let cancelled = false;
    let unsub: (() => void) | undefined;
    (async () => {
      const u = await onScreenshotRequest(async ({ request_id, session_id }) => {
        try {
          const el = getTerminalEl(session_id);
          if (!el) {
            await chatApi.screenshotResponse(request_id, null, `no terminal ${session_id}`);
            return;
          }
          const dataUrl = captureTerminal(el);
          await chatApi.screenshotResponse(request_id, dataUrl, null);
        } catch (e) {
          await chatApi.screenshotResponse(request_id, null, e instanceof Error ? e.message : String(e));
        }
      });
      if (cancelled) u();
      else unsub = u;
    })();
    return () => {
      cancelled = true;
      unsub?.();
    };
  }, []);

  // Cmd+K toggles Tippi from anywhere.
  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        toggleTippi();
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }, [toggleTippi]);

  return (
    <div className="flex h-full flex-col bg-bg text-ink">
      <TitleBar />
      <div className="flex flex-1 overflow-hidden border-t border-line">
        <FileTree />
        <div className="relative flex flex-1 flex-col overflow-hidden">
          <MainArea />
          <TippiPanel />
        </div>
      </div>
      <StatusBar />
    </div>
  );
}
