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
  const {
    setMlx,
    setMlxProgress,
    setCapabilities,
    setChatTurns,
    appendChatTurn,
    applyChatDelta,
    setFileRoot,
    setWorkspaceBootstrapped,
    toggleTippi,
    theme,
  } = useStore();

  // Apply current theme to root element on mount + whenever it changes.
  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
  }, [theme]);

  // Bootstrap: MLX status, capabilities, chat history, then wire live events.
  useEffect(() => {
    let chatUnsub: (() => void) | undefined;
    let chatDeltaUnsub: (() => void) | undefined;
    let mlxUnsub: (() => void) | undefined;
    let mlxLogUnsub: (() => void) | undefined;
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
      chatUnsub = await onChatTurn((turn) => appendChatTurn(turn));
      chatDeltaUnsub = await onChatDelta((e) =>
        applyChatDelta(e.turn_id, e.delta, e.content),
      );
      mlxUnsub = await onMlxStatus((s) => setMlx(s));
      mlxLogUnsub = await onMlxLog((line) => {
        const trimmed = line.trim();
        if (trimmed) setMlxProgress(trimmed);
      });
    })();
    return () => {
      chatUnsub?.();
      chatDeltaUnsub?.();
      mlxUnsub?.();
      mlxLogUnsub?.();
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
    let unsub: (() => void) | undefined;
    (async () => {
      unsub = await onScreenshotRequest(async ({ request_id, session_id }) => {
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
    })();
    return () => {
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
