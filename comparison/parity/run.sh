#!/bin/sh
# run.sh <name> <port> <start command...>: fresh SQLite DB, server on <port>, transcript to <name>.txt.
# The start command sees DATABASE_URL, ADMIN_TOKEN and APP_PORT; "$MIGRATE" runs before it.
set -e
HERE=$(cd "$(dirname "$0")" && pwd); NAME=$1; PORT=$2; shift 2
if lsof -nP -iTCP:$PORT -sTCP:LISTEN >/dev/null; then echo "port $PORT is busy" >&2; exit 1; fi
D=$(mktemp -d)
export DATABASE_URL="${DB_URL:-sqlite://$D/app.db?mode=rwc}" ADMIN_TOKEN=demo-token APP_PORT=$PORT RUST_LOG=warn
[ -n "$MIGRATE" ] && sh -c "$MIGRATE"
sh -c "exec $*" > "$HERE/$NAME.log" 2>&1 & PID=$!
for i in $(seq 100); do curl -s "localhost:$PORT/api/health" >/dev/null && break; sleep 0.2; done
python3 "$HERE/parity.py" "http://localhost:$PORT" > "$HERE/$NAME.txt" || true
pkill -P $PID 2>/dev/null || true; kill $PID; wait $PID 2>/dev/null || true
