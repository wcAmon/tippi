import { useEffect, useRef, useState } from "react";
import { convertFileSrc, files as filesApi } from "../api/tauri";
import { useStore, type FileTab } from "../store";

interface Props {
  tab: FileTab;
  active: boolean;
}

export function FileViewer({ tab, active }: Props) {
  switch (tab.fileType) {
    case "image":
      return <ImageView path={tab.path} />;
    case "audio":
      return <AudioView path={tab.path} title={tab.title} active={active} />;
    case "video":
      return <VideoView path={tab.path} active={active} />;
    case "text":
    default:
      return <TextEditor tab={tab} active={active} />;
  }
}

function TextEditor({ tab, active }: { tab: FileTab; active: boolean }) {
  const setTabDirty = useStore((s) => s.setTabDirty);
  const [content, setContent] = useState("");
  const [loaded, setLoaded] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const originalRef = useRef("");

  useEffect(() => {
    let cancelled = false;
    filesApi
      .readText(tab.path, 4 * 1024 * 1024)
      .then((text) => {
        if (cancelled) return;
        setContent(text);
        originalRef.current = text;
        setLoaded(true);
      })
      .catch((e) => {
        if (cancelled) return;
        setError(typeof e === "string" ? e : String(e));
        setLoaded(true);
      });
    return () => {
      cancelled = true;
    };
  }, [tab.path]);

  const dirty = loaded && content !== originalRef.current;

  useEffect(() => {
    setTabDirty(tab.id, dirty);
  }, [dirty, tab.id, setTabDirty]);

  async function save() {
    if (!dirty || saving) return;
    setSaving(true);
    try {
      await filesApi.writeText(tab.path, content);
      originalRef.current = content;
      setTabDirty(tab.id, false);
    } catch (e) {
      setError(typeof e === "string" ? e : String(e));
    } finally {
      setSaving(false);
    }
  }

  // ⌘S to save (only when this tab is active so we don't fight other editors).
  useEffect(() => {
    if (!active) return;
    const handler = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        void save();
      }
    };
    window.addEventListener("keydown", handler);
    return () => window.removeEventListener("keydown", handler);
  }); // re-bind each render so closure captures latest `content`

  return (
    <div className="flex h-full flex-col bg-bg">
      <div className="flex shrink-0 items-center gap-3 border-b border-line bg-bg-panel px-3 py-2 text-sm text-ink-muted">
        <span className="truncate" title={tab.path}>
          {tab.path}
        </span>
        <span className="ml-auto flex items-center gap-2 text-xs">
          {error && <span className="text-tippi-rose">{error}</span>}
          <button
            onClick={() => void save()}
            disabled={!dirty || saving}
            className="rounded border border-line bg-bg px-2 py-0.5 disabled:opacity-40 hover:bg-bg-elevated"
          >
            {saving ? "存中…" : dirty ? "儲存  ⌘S" : "已存"}
          </button>
        </span>
      </div>
      <textarea
        value={content}
        onChange={(e) => setContent(e.target.value)}
        spellCheck={false}
        className="flex-1 resize-none bg-bg p-3 font-mono text-base text-ink outline-none"
        style={{ fontSize: 15, lineHeight: 1.55, tabSize: 2 }}
        placeholder={loaded ? "" : "載入中…"}
      />
    </div>
  );
}

function ImageView({ path }: { path: string }) {
  const url = convertFileSrc(path);
  return (
    <div className="flex h-full flex-col">
      <div className="shrink-0 border-b border-line bg-bg-panel px-3 py-2 text-sm text-ink-muted">
        {path}
      </div>
      <div className="flex flex-1 items-center justify-center overflow-auto bg-bg p-4">
        <img src={url} className="max-h-full max-w-full object-contain" alt={path} />
      </div>
    </div>
  );
}

function AudioView({
  path,
  title,
  active,
}: {
  path: string;
  title: string;
  active: boolean;
}) {
  const url = convertFileSrc(path);
  const audioRef = useRef<HTMLAudioElement>(null);

  useEffect(() => {
    if (!active && audioRef.current && !audioRef.current.paused) {
      audioRef.current.pause();
    }
  }, [active]);

  return (
    <div className="flex h-full flex-col">
      <div className="shrink-0 border-b border-line bg-bg-panel px-3 py-2 text-sm text-ink-muted">
        {path}
      </div>
      <div className="flex flex-1 flex-col items-center justify-center gap-5 bg-bg p-6">
        <div className="text-4xl">🎵</div>
        <div className="text-base text-ink">{title}</div>
        <audio
          ref={audioRef}
          src={url}
          controls
          className="w-full max-w-md"
          preload="metadata"
        />
      </div>
    </div>
  );
}

function VideoView({ path, active }: { path: string; active: boolean }) {
  const url = convertFileSrc(path);
  const videoRef = useRef<HTMLVideoElement>(null);

  useEffect(() => {
    if (!active && videoRef.current && !videoRef.current.paused) {
      videoRef.current.pause();
    }
  }, [active]);

  return (
    <div className="flex h-full flex-col">
      <div className="shrink-0 border-b border-line bg-bg-panel px-3 py-2 text-sm text-ink-muted">
        {path}
      </div>
      <div className="flex flex-1 items-center justify-center bg-black p-2">
        <video
          ref={videoRef}
          src={url}
          controls
          className="max-h-full max-w-full"
          preload="metadata"
        />
      </div>
    </div>
  );
}
