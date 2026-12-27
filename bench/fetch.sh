#!/usr/bin/env bash
# Fetches the C sources the benchmark compiles, each pinned to a commit.
set -euo pipefail
cd "$(dirname "$0")"

fetch() { # name url commit
    local dir="vendor/$1"
    if [ "$(git -C "$dir" rev-parse HEAD 2>/dev/null || true)" = "$3" ]; then return; fi
    rm -rf "$dir"
    git init -q "$dir"
    git -C "$dir" fetch -q --depth 1 "$2" "$3"
    git -C "$dir" -c advice.detachedHead=false checkout -q FETCH_HEAD
}

# hiredis v1.5.1
fetch hiredis https://github.com/redis/hiredis.git 644e39907c7722a992a51e54f892f4d416a910bd
# mimalloc v3.7.3, the version that the Rust crate builds
fetch mimalloc https://github.com/microsoft/mimalloc.git b6d7aea7fb5715860553ed358d8beccab6de7902
