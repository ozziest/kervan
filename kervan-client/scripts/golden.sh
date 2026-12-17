#!/bin/sh
# Runs test/golden/golden.integration.ts against the golden app on a fresh SQLite database.
# From kervan-client/: sh scripts/golden.sh
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
root=$(cd "$here/.." && pwd)
work=$(mktemp -d)
port=${KERVAN_TEST_PORT:-3917}

cd "$root"
cargo build -q -p golden

export DATABASE_URL="sqlite://$work/golden.db?mode=rwc"
export ADMIN_TOKEN="client-test-token"
export APP_PORT="$port"
export UPLOAD_DIR="$work/uploads"
if curl -fs "http://localhost:$port/api/health" >/dev/null 2>&1; then
  echo "port $port is already in use; set KERVAN_TEST_PORT to another one" >&2
  exit 1
fi
(cd golden && "$root/target/debug/golden" migrate >/dev/null)
(cd golden && exec "$root/target/debug/golden" >"$work/server.log" 2>&1) &
server=$!
trap 'kill $server 2>/dev/null || true; wait $server 2>/dev/null || true; rm -rf "$work"' EXIT

i=0
until curl -fs "http://localhost:$port/api/health" >/dev/null 2>&1; do
  i=$((i + 1))
  if [ "$i" -gt 100 ]; then
    echo "the golden app did not start:" >&2
    cat "$work/server.log" >&2
    exit 1
  fi
  sleep 0.1
done

cd "$here"
KERVAN_URL="http://localhost:$port/api" node --test test/golden/golden.integration.ts
