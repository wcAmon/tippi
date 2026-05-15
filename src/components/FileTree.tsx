import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { useEffect, useState } from "react";
import { files as filesApi, type FileEntry } from "../api/tauri";
import { classifyFile, useStore } from "../store";
import { Checkpoints } from "./Checkpoints";
import { Sessions } from "./Sessions";

interface FolderNodeProps {
  path: string;
  name: string;
  depth: number;
  showHidden: boolean;
  isRoot?: boolean;
}

function FolderNode({ path, name, depth, showHidden, isRoot }: FolderNodeProps) {
  const [open, setOpen] = useState(!!isRoot);
  const [children, setChildren] = useState<FileEntry[] | null>(null);
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    if (!open) return;
    setLoading(true);
    filesApi
      .list(path, showHidden)
      .then(setChildren)
      .catch(() => setChildren([]))
      .finally(() => setLoading(false));
  }, [open, path, showHidden]);

  return (
    <div>
      <button
        onClick={() => setOpen((v) => !v)}
        className="group flex w-full items-center gap-1.5 rounded px-2 py-1 text-left text-base text-ink hover:bg-bg-elevated"
        style={{ paddingLeft: depth * 14 + 8 }}
      >
        <span className="text-sm text-ink-muted">{open ? "▾" : "▸"}</span>
        <span className="truncate">{name}</span>
      </button>
      {open && (
        <div>
          {loading && (
            <div className="px-3 py-1 text-sm text-ink-dim">載入中…</div>
          )}
          {children?.map((entry) =>
            entry.is_dir ? (
              <FolderNode
                key={entry.path}
                path={entry.path}
                name={entry.name}
                depth={depth + 1}
                showHidden={showHidden}
              />
            ) : (
              <FileNode key={entry.path} entry={entry} depth={depth + 1} />
            ),
          )}
        </div>
      )}
    </div>
  );
}

function FileNode({ entry, depth }: { entry: FileEntry; depth: number }) {
  const addFileTab = useStore((s) => s.addFileTab);
  const onOpen = () => addFileTab(entry.path, classifyFile(entry.path));
  return (
    <button
      onClick={onOpen}
      onDoubleClick={onOpen}
      className="flex w-full items-center gap-1.5 rounded px-2 py-1 text-left text-base text-ink-muted hover:bg-bg-elevated hover:text-ink"
      style={{ paddingLeft: depth * 14 + 22 }}
      title={entry.path}
    >
      <span className="truncate">{entry.name}</span>
    </button>
  );
}

interface QuickRoot {
  label: string;
  resolve: (home: string) => string;
}

const QUICK_ROOTS: QuickRoot[] = [
  { label: "桌面", resolve: (h) => `${h}/Desktop` },
  { label: "家目錄", resolve: (h) => h },
  { label: "文件", resolve: (h) => `${h}/Documents` },
  { label: "下載", resolve: (h) => `${h}/Downloads` },
];

function ColumnResizeHandle() {
  const setSidebarWidth = useStore((s) => s.setSidebarWidth);
  const sidebarWidth = useStore((s) => s.sidebarWidth);
  const [dragging, setDragging] = useState(false);

  function onMouseDown(e: React.MouseEvent) {
    e.preventDefault();
    const startX = e.clientX;
    const startW = sidebarWidth;
    setDragging(true);
    document.body.style.cursor = "col-resize";
    const onMove = (ev: MouseEvent) => {
      setSidebarWidth(startW + (ev.clientX - startX));
    };
    const onUp = () => {
      setDragging(false);
      document.body.style.cursor = "";
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
  }

  return (
    <div
      onMouseDown={onMouseDown}
      className={`resize-handle-col ${dragging ? "dragging" : ""}`}
      title="拖曳調寬度"
    />
  );
}

export function FileTree() {
  const {
    fileRoot,
    setFileRoot,
    workspaceBootstrapped,
    sidebarOpen,
    toggleSidebar,
    sidebarWidth,
  } = useStore();
  const [home, setHome] = useState<string | null>(null);
  const [showHidden, setShowHidden] = useState(true);
  const [picking, setPicking] = useState(false);

  useEffect(() => {
    filesApi.home().then((h) => {
      setHome(h);
      if (workspaceBootstrapped && !fileRoot) {
        setFileRoot(`${h}/Desktop`);
      }
    });
  }, [fileRoot, setFileRoot, workspaceBootstrapped]);

  const shortRoot =
    fileRoot && home
      ? fileRoot.startsWith(home)
        ? "~" + fileRoot.slice(home.length)
        : fileRoot
      : "";

  async function pickCustom() {
    setPicking(true);
    try {
      const chosen = await openDialog({ directory: true, multiple: false });
      if (typeof chosen === "string" && chosen) {
        setFileRoot(chosen);
      }
    } catch (e) {
      console.warn("folder picker failed", e);
    } finally {
      setPicking(false);
    }
  }

  if (!sidebarOpen) {
    return (
      <aside className="flex w-10 shrink-0 flex-col items-center gap-2 border-r border-line bg-bg-panel py-3">
        <button
          onClick={toggleSidebar}
          className="rounded p-1.5 text-ink-muted hover:bg-bg-elevated hover:text-ink"
          title="展開檔案總管"
        >
          ▸
        </button>
        <div className="mt-1 text-xs text-ink-dim [writing-mode:vertical-rl]">
          檔案
        </div>
      </aside>
    );
  }

  return (
    <aside
      className="relative flex shrink-0 flex-col border-r border-line bg-bg-panel"
      style={{ width: `${sidebarWidth}px` }}
    >
      <div className="flex shrink-0 items-center justify-between px-3 pb-1 pt-3">
        <button
          onClick={toggleSidebar}
          className="rounded px-1 py-0.5 text-sm text-ink-muted hover:bg-bg-elevated hover:text-ink"
          title="收起檔案總管"
        >
          ◂
        </button>
        <span className="text-xs uppercase tracking-wider text-ink-dim">檔案</span>
        <button
          onClick={pickCustom}
          disabled={picking}
          className="rounded px-1.5 py-0.5 text-xs text-ink-muted hover:bg-bg-elevated hover:text-ink"
          title="選一個資料夾"
        >
          選…
        </button>
      </div>

      {home && (
        <div className="flex shrink-0 flex-wrap gap-1 border-b border-line px-2 py-1.5">
          {QUICK_ROOTS.map((r) => {
            const path = r.resolve(home);
            const active = fileRoot === path;
            return (
              <button
                key={r.label}
                onClick={() => setFileRoot(path)}
                className={`rounded px-2 py-1 text-sm transition ${
                  active
                    ? "bg-tippi-pink/20 text-tippi-rose"
                    : "text-ink-muted hover:bg-bg-elevated hover:text-ink"
                }`}
              >
                {r.label}
              </button>
            );
          })}
        </div>
      )}

      <div className="flex shrink-0 items-center justify-between gap-2 px-3 py-1 text-xs text-ink-dim">
        <span className="truncate" title={fileRoot ?? ""}>
          {shortRoot}
        </span>
        <label className="flex shrink-0 cursor-pointer items-center gap-1">
          <input
            type="checkbox"
            checked={showHidden}
            onChange={(e) => setShowHidden(e.target.checked)}
            className="accent-tippi-pink"
          />
          <span>隱藏檔</span>
        </label>
      </div>

      <div className="flex-1 overflow-y-auto pb-2">
        {fileRoot && (
          <FolderNode
            key={`${fileRoot}-${showHidden}`}
            path={fileRoot}
            name={shortRoot.split("/").pop() || "/"}
            depth={0}
            showHidden={showHidden}
            isRoot
          />
        )}
      </div>

      <Sessions />
      <Checkpoints />

      <ColumnResizeHandle />
    </aside>
  );
}
