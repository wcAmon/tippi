// Maps session_id → the DOM container that hosts a TerminalView's xterm.
// Populated by TerminalView mount/unmount; consumed by the screenshot
// listener so the Rust backend can request a picture of any open terminal
// by id without us threading refs through every parent component.

const registry = new Map<string, HTMLElement>();

export function registerTerminal(sessionId: string, el: HTMLElement): void {
  registry.set(sessionId, el);
}

export function unregisterTerminal(sessionId: string): void {
  registry.delete(sessionId);
}

export function getTerminalEl(sessionId: string): HTMLElement | undefined {
  return registry.get(sessionId);
}

/// Composite all xterm canvas layers (text, link, cursor, selection) into
/// a single PNG data URL. xterm renders to multiple overlapping <canvas>
/// elements with `preserveDrawingBuffer: true`, so they're all readable.
export function captureTerminal(container: HTMLElement): string {
  const xterm = container.querySelector(".xterm") as HTMLElement | null;
  if (!xterm) throw new Error("xterm root not found in container");
  const canvases = xterm.querySelectorAll("canvas");
  if (canvases.length === 0) throw new Error("no canvas layers to capture");

  const first = canvases[0] as HTMLCanvasElement;
  const out = document.createElement("canvas");
  out.width = first.width;
  out.height = first.height;
  const ctx = out.getContext("2d");
  if (!ctx) throw new Error("2d context unavailable");

  // Paint terminal bg first; some canvas layers are transparent except text.
  const bg =
    getComputedStyle(document.documentElement)
      .getPropertyValue("--terminal-bg")
      .trim() || "#000000";
  ctx.fillStyle = bg;
  ctx.fillRect(0, 0, out.width, out.height);

  for (const c of Array.from(canvases)) {
    try {
      ctx.drawImage(c as HTMLCanvasElement, 0, 0);
    } catch (e) {
      // A tainted or zero-sized layer — keep going with what we have.
      console.warn("[tippi] canvas layer skipped", e);
    }
  }
  return out.toDataURL("image/png");
}
