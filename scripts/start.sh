#!/usr/bin/env bash
# Start the Tippi headless web server.
# Usage: ./scripts/start.sh [PORT]
# The server runs in background; use stop.sh to kill it.
# NOTE: Must be run from a terminal session (not launchd) because the Tauri
# binary's linked frameworks require an interactive WindowServer connection.
set -euo pipefail

PORT="${1:-1421}"
PROJECT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
BINARY="$PROJECT_DIR/src-tauri/target/debug/tippi"
PIDFILE="/tmp/tippi-serve.pid"
LOG="/tmp/tippi-serve.log"

if [ -f "$PIDFILE" ] && kill -0 "$(cat "$PIDFILE")" 2>/dev/null; then
  echo "tippi serve already running (PID $(cat "$PIDFILE"), port $PORT)"
  exit 0
fi

if ! [ -x "$BINARY" ]; then
  echo "Binary not found at $BINARY — run: cd src-tauri && cargo build"
  exit 1
fi

cd "$PROJECT_DIR"
"$BINARY" serve --port "$PORT" > "$LOG" 2>&1 &
echo $! > "$PIDFILE"
echo "tippi serve started (PID $!, port $PORT, log $LOG)"
