import { useStore } from "../store";

export function TitleBar() {
  const { theme, toggleTheme } = useStore();
  return (
    <div
      data-tauri-drag-region
      className="flex h-10 select-none items-center bg-bg-panel pl-24 pr-3 text-sm text-ink-muted"
    >
      <span className="tippi-breath font-medium tracking-wide text-ink">
        tippi · °˘°
      </span>
      <div className="ml-auto flex items-center gap-2">
        <button
          onClick={(e) => {
            e.stopPropagation();
            toggleTheme();
          }}
          className="rounded-md px-2 py-1 text-sm hover:bg-bg-elevated"
          title={theme === "dark" ? "切到溫暖淺色" : "切到深色"}
        >
          {theme === "dark" ? "☀︎ 淺色" : "☾ 深色"}
        </button>
      </div>
    </div>
  );
}
