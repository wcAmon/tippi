import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { Terminal, type ITheme } from "@xterm/xterm";
import { useEffect, useRef } from "react";
import { onPtyClosed, onPtyOutput, pty } from "../api/tauri";
import { useStore } from "../store";
import { registerTerminal, unregisterTerminal } from "../terminalRegistry";

interface Props {
  sessionId: string;
  active: boolean;
  onExit?: (sessionId: string) => void;
}

/// xterm theme palette derived from the current CSS variables so terminals
/// re-tint instantly when the user flips light/dark.
function readThemeFromCss(): ITheme {
  const cs = getComputedStyle(document.documentElement);
  const v = (name: string, fallback: string) =>
    (cs.getPropertyValue(name).trim() || fallback);
  return {
    background: v("--terminal-bg", "#0f1014"),
    foreground: v("--terminal-fg", "#e8e9ed"),
    cursor: v("--terminal-cursor", "#ffafd2"),
    cursorAccent: v("--terminal-bg", "#0f1014"),
    selectionBackground: v("--terminal-selection", "rgba(255,175,210,0.25)"),
  };
}

/// Decode base64 -> bytes for xterm. We use Uint8Array to preserve raw byte
/// sequences (some ANSI / UTF-8 multibyte chars don't survive atob -> string).
function decodeB64(s: string): Uint8Array {
  const bin = atob(s);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

export function TerminalView({ sessionId, active, onExit }: Props) {
  const ref = useRef<HTMLDivElement>(null);
  const termRef = useRef<Terminal | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const theme = useStore((s) => s.theme);

  // The heavy effect below builds an xterm + PTY subscription and must only
  // rebuild when the *session identity* changes. onExit is a per-render
  // callback from the parent; reading it through a ref keeps it out of the
  // effect deps so a parent re-render (e.g. chat streaming) can't tear the
  // terminal down and recreate it mid-stream.
  const onExitRef = useRef(onExit);
  onExitRef.current = onExit;

  useEffect(() => {
    const node = ref.current;
    if (!node) return;

    const term = new Terminal({
      theme: readThemeFromCss(),
      fontFamily: '"JetBrains Mono", "SF Mono", Menlo, monospace',
      fontSize: 16,
      lineHeight: 1.3,
      cursorBlink: true,
      allowProposedApi: true,
      scrollback: 10000,
      macOptionIsMeta: true,
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.loadAddon(new WebLinksAddon());
    term.open(node);
    requestAnimationFrame(() => {
      try {
        fit.fit();
        const { rows, cols } = term;
        pty.resize(sessionId, rows, cols).catch(() => {});
      } catch {
        /* container hidden */
      }
    });
    termRef.current = term;
    fitRef.current = fit;
    registerTerminal(sessionId, node);

    pty
      .replay(sessionId)
      .then((r) => {
        if (r.data_b64) term.write(decodeB64(r.data_b64));
      })
      .catch(() => {});

    const outputPromise = onPtyOutput((e) => {
      if (e.session_id !== sessionId) return;
      term.write(decodeB64(e.data_b64));
    });
    const closedPromise = onPtyClosed((e) => {
      if (e.session_id !== sessionId) return;
      term.writeln(
        `\r\n\x1b[2m[session exited${e.exit_code != null ? `: ${e.exit_code}` : ""}]\x1b[0m`,
      );
      onExitRef.current?.(sessionId);
    });

    const onData = term.onData((data) => {
      pty.write(sessionId, data).catch(() => {});
    });

    const resizeObserver = new ResizeObserver(() => {
      requestAnimationFrame(() => {
        try {
          fit.fit();
          const { rows, cols } = term;
          pty.resize(sessionId, rows, cols).catch(() => {});
        } catch {
          /* container hidden */
        }
      });
    });
    resizeObserver.observe(node);

    return () => {
      onData.dispose();
      resizeObserver.disconnect();
      outputPromise.then((u) => u());
      closedPromise.then((u) => u());
      term.dispose();
      unregisterTerminal(sessionId);
      termRef.current = null;
      fitRef.current = null;
    };
  }, [sessionId]);

  // Re-tint xterm when the user toggles theme.
  useEffect(() => {
    if (termRef.current) {
      termRef.current.options.theme = readThemeFromCss();
    }
  }, [theme]);

  useEffect(() => {
    if (!active) return;
    requestAnimationFrame(() => {
      try {
        fitRef.current?.fit();
        termRef.current?.focus();
      } catch {
        /* layout not ready */
      }
    });
  }, [active]);

  return (
    <div
      ref={ref}
      className="h-full w-full p-2"
      style={{ display: active ? "block" : "none" }}
    />
  );
}
