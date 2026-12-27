#!/usr/bin/env bash
# Starts a throwaway Redis on a free port, checks the package against it, and stops it.
set -euo pipefail
cd "$(dirname "$0")/.."

port=${PORT:-17379}
# The checks end in FLUSHALL, so never run them on a server that was already there.
if redis-cli -p "$port" ping >/dev/null 2>&1; then
    echo "port $port already has a Redis; set PORT to a free one" >&2
    exit 1
fi
dir=$(mktemp -d)
redis-server --port "$port" --bind 127.0.0.1 --dir "$dir" --save '' --appendonly no \
    --enable-debug-command local --daemonize no --logfile "$dir/redis.log" &
server=$!
trap 'kill "$server" 2>/dev/null; wait "$server" 2>/dev/null || true; rm -rf "$dir"' EXIT

for _ in $(seq 50); do
    redis-cli -p "$port" ping >/dev/null 2>&1 && break
    sleep 0.1
done
kill -0 "$server"
blood run resp_live.main -- "$port"
