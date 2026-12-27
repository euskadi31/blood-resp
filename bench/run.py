#!/usr/bin/env python3
"""Builds every benchmark program, runs them in turns, and prints the results as Markdown.

Usage: run.py [--rounds N] [--ms MS] [--no-build]
"""
import argparse
import json
import os
import pathlib
import platform
import statistics
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
OUT = HERE / "out"
CPU = "apple-m1" if platform.machine() == "arm64" else "x86-64-v3"  # Blood's default
STREAMS = ["status", "integer", "bulk-16", "bulk-4k", "bulk-1m", "mget-100", "resp3-map"]

# name: (command, extra environment)
PROGRAMS = {
    "hiredis": ([OUT / "hiredis"], {}),
    "hiredis + mimalloc": ([OUT / "hiredis-mimalloc"], {}),
    "redis-rs": ([OUT / "rust", "redis"], {}),
    "redis-rs + mimalloc": ([OUT / "rust-mimalloc", "redis"], {}),
    "redis-protocol": ([OUT / "rust", "redis-protocol"], {}),
    "redis-protocol + mimalloc": ([OUT / "rust-mimalloc", "redis-protocol"], {}),
    "blood-resp": ([OUT / "blood"], {}),
    "blood-resp, no cache": ([OUT / "blood"], {"BLOOD_RT_NOCACHE": "1"}),
}
SCANNERS = ["hiredis", "redis-protocol", "blood-resp"]


def sh(*args, **env):
    subprocess.run([str(a) for a in args], cwd=HERE, check=True, env=os.environ | env)


def build():
    sh("./fetch.sh")
    sh(sys.executable, "gen.py")
    OUT.mkdir(exist_ok=True)
    hiredis = [HERE / "vendor/hiredis" / f"{f}.c" for f in ("hiredis", "read", "sds", "alloc", "net", "async")]
    arch = f"-mcpu={CPU}" if platform.machine() == "arm64" else f"-march={CPU}"
    clang = ["clang", "-O3", "-flto", arch, "-DNDEBUG", "-Ivendor/hiredis", "c/bench.c", *hiredis]
    libs = [] if sys.platform == "darwin" else ["-lm", "-lpthread"]
    sh(*clang, "-o", OUT / "hiredis", *libs)
    sh(*clang, "-DUSE_MIMALLOC", "-Ivendor/mimalloc/include", "vendor/mimalloc/src/static.c",
       "-o", OUT / "hiredis-mimalloc", *libs)
    for name, features in (("rust", []), ("rust-mimalloc", ["--features", "mimalloc"])):
        sh("cargo", "build", "--release", "--locked", "--quiet", "--manifest-path", "rust/Cargo.toml", *features,
           RUSTFLAGS=f"-C target-cpu={CPU}")
        (OUT / name).write_bytes((HERE / "rust/target/release/resp-bench").read_bytes())
        (OUT / name).chmod(0o755)
    sh("blood", "build", "resp_bench.main", "--opt", "3", "-o", OUT / "blood")


def run(program, op, stream, ms):
    command, env = PROGRAMS[program]
    file = "-" if stream is None else HERE / "data" / f"{stream}.resp"
    done = subprocess.run([str(a) for a in (*command, op, file, ms)], capture_output=True, text=True, env=os.environ | env)
    if done.returncode != 0:
        sys.exit(f"{program} {op} {stream}: {done.stderr}")
    return json.loads(done.stdout)


def compare(programs, op, stream, rounds, ms):
    """Each program's fastest pass, in ns per reply: the work is the same every time, so anything slower
    is the machine. The programs take turns in every round, so that a slow spell hits them all.
    Also gives how far apart the rounds were, at worst."""
    times, checks = {p: [] for p in programs}, {}
    for r in range(rounds):
        for p in programs[r % len(programs):] + programs[:r % len(programs)]:
            result = run(p, op, stream, ms)
            times[p].append(result["min_ns"] / result["replies"])
            checks[p] = result["check"]
    if len(set(checks.values())) != 1:
        sys.exit(f"{op} {stream}: the programs disagree: {checks}")
    return {p: min(t) for p, t in times.items()}, max(statistics.median(t) / min(t) - 1 for t in times.values())


def number(ns):
    return f"{ns:,.0f}" if ns >= 100 else f"{ns:.1f}"


def table(title, programs, rows):
    print(f"\n### {title}\n\n| | " + " | ".join(programs) + " |\n|---|" + "---:|" * len(programs))
    for name, times in rows:
        best = number(min(times.values()))
        cells = [f"**{number(times[p])}**" if number(times[p]) == best else number(times[p]) for p in programs]
        print(f"| `{name}` | " + " | ".join(cells) + " |")


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--rounds", type=int, default=10)
    args.add_argument("--ms", type=int, default=200)
    args.add_argument("--no-build", action="store_true")
    args = args.parse_args()
    if not args.no_build:
        build()

    results, everyone, spread = {}, list(PROGRAMS), 0.0
    jobs = [("decode", s, everyone) for s in STREAMS] + [("encode", None, everyone)]
    jobs += [("scan", s, SCANNERS) for s in STREAMS if s not in ("bulk-4k", "bulk-1m")]
    for op, stream, programs in jobs:
        print(f"{op} {stream or ''}", file=sys.stderr)
        times, wobble = compare(programs, op, stream, args.rounds, args.ms)
        results[f"{op} {stream or 'SET'}"] = times
        spread = max(spread, wobble)
    (OUT / "results.json").write_text(json.dumps(results, indent=2))

    table("Decode: ns per reply", everyone, [(s, results[f"decode {s}"]) for s in STREAMS])
    table("Encode: ns per command", everyone, [("SET key value EX 60", results["encode SET"])])
    table("Scan: ns per reply", SCANNERS, [(s, results[f"scan {s}"]) for s in STREAMS if f"scan {s}" in results])
    print(f"\nAt worst, a program's median round was {spread:.0%} slower than its best.")


main()
