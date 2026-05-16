#!/usr/bin/env bash
# Stop the Tippi headless web server.
set -euo pipefail

PIDFILE="/tmp/tippi-serve.pid"

if [ ! -f "$PIDFILE" ]; then
  echo "No PID file — checking port 1421 directly..."
  PID=$(lsof -nP -iTCP:1421 -sTCP:LISTEN -t 2>/dev/null | head -1)
  if [ -n "$PID" ]; then
    kill "$PID" && echo "Killed tippi serve (PID $PID)"
  else
    echo "tippi serve is not running"
  fi
  exit 0
fi

PID=$(cat "$PIDFILE")
if kill -0 "$PID" 2>/dev/null; then
  kill "$PID"
  rm -f "$PIDFILE"
  echo "tippi serve stopped (PID $PID)"
else
  rm -f "$PIDFILE"
  echo "PID $PID already dead; cleaned up pidfile"
fi
