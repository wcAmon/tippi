#!/usr/bin/env bash
# Tippi first-time setup helper.
set -euo pipefail

cd "$(dirname "$0")/.."

echo "[1/4] checking python + pip…"
if ! command -v python3 >/dev/null; then
  echo "  ✗ python3 not found. Install Python 3.10+ first."
  exit 1
fi

echo "[2/4] installing mlx-vlm…"
if command -v mlx_vlm.server >/dev/null 2>&1; then
  echo "  ✓ mlx_vlm.server already on PATH"
elif command -v uv >/dev/null 2>&1; then
  echo "  using uv to install in isolated Python 3.12 env…"
  uv tool install --python 3.12 mlx-vlm
else
  echo "  (uv not found, falling back to pip — may fail on very new Python)"
  python3 -m pip install --user mlx-vlm
fi

echo "[3/4] installing frontend deps…"
if ! command -v pnpm >/dev/null; then
  echo "  ✗ pnpm not found. Install: brew install pnpm"
  exit 1
fi
if [ ! -d node_modules ]; then
  pnpm install
else
  echo "  ✓ node_modules present"
fi

echo "[4/4] checking optional CLIs…"
for cli in claude codex; do
  if command -v "$cli" >/dev/null; then
    echo "  ✓ $cli installed"
  else
    echo "  · $cli not installed (optional — Tippi 用它做難題 delegate)"
  fi
done

echo ""
echo "✓ setup done. 接下來："
echo "  pnpm tauri dev         # 開發模式（hot reload）"
echo "  pnpm tauri build       # 打包成 .app"
