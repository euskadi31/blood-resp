# Benchmark

`./run.py` compares this package with the usual parsers in C and Rust. It fetches and builds everything at pinned versions, checks that all programs decode the same data, and prints the tables below.

- [hiredis](https://github.com/redis/hiredis) 1.5.1, the C client library
- [redis](https://crates.io/crates/redis) 1.8.5, better known as redis-rs, the main Rust client
- [redis-protocol](https://crates.io/crates/redis-protocol) 6.0.0, a Rust codec for RESP

## Results

Apple M2 Ultra, macOS 26, clang 23.1.6, rustc 1.100.1, Blood 0.0.24, on 27 December 2026. Lower is better, and the best of each row is in bold.

### Decode: ns per reply

| | hiredis | hiredis + mimalloc | redis-rs | redis-rs + mimalloc | redis-protocol | redis-protocol + mimalloc | blood-resp | blood-resp, no cache |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `status` | 55.1 | **19.3** | 28.7 | 28.6 | 47.3 | 46.9 | 22.1 | 68.4 |
| `integer` | 49.1 | 34.6 | 55.1 | 55.6 | 67.6 | 67.6 | **22.6** | **22.6** |
| `bulk-16` | 60.4 | **22.8** | 68.1 | 51.3 | 58.5 | 57.9 | 24.7 | 66.5 |
| `bulk-4k` | 285 | 250 | 288 | 260 | 136 | **134** | 151 | 192 |
| `bulk-1m` | 36,500 | 39,250 | 78,812 | 68,490 | 34,812 | 34,573 | 32,917 | **32,740** |
| `mget-100` | 5,494 | 2,030 | 6,583 | 4,860 | 5,721 | 5,477 | **2,011** | 6,007 |
| `resp3-map` | 1,170 | **488** | 1,559 | 1,204 | 2,530 | 2,352 | 526 | 1,183 |

### Encode: ns per command

| | hiredis | hiredis + mimalloc | redis-rs | redis-rs + mimalloc | redis-protocol | redis-protocol + mimalloc | blood-resp | blood-resp, no cache |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `SET key value EX 60` | 195 | 150 | 253 | 108 | 143 | 142 | **49.4** | 50.4 |

### Scan: ns per reply

| | hiredis | redis-protocol | blood-resp |
|---|---:|---:|---:|
| `status` | 15.3 | 25.0 | **3.3** |
| `integer` | 30.3 | 54.3 | **15.6** |
| `bulk-16` | 16.3 | 36.7 | **5.9** |
| `mget-100` | 1,513 | 3,351 | **593** |
| `resp3-map` | 369 | 1,533 | **175** |

At worst, a program's median round was 6% slower than its best.

## What they mean

- **As they come, blood-resp decodes fastest except on `bulk-4k`.** It takes between 37% and 90% of hiredis's time.
- **The allocator explains most of that on short strings, arrays and maps.** Blood's runtime keeps freed blocks for reuse, and the system's `malloc` is slower. Give hiredis mimalloc, and it is 8 to 15% faster on `status`, `bulk-16` and `resp3-map`, and level on `mget-100`. Take the cache from Blood, and it is level with hiredis on `resp3-map` and 9 to 24% slower on the other three.
- **Where little is allocated, the lead is the parser's own:** `integer`, and encoding, which reuses one buffer.
- **redis-protocol wins `bulk-4k` because it doesn't copy payloads.** Its frames share the read buffer, which stays in memory as long as any of them does.

## Method

Each stream is about 1 MiB of replies (4 MiB for `bulk-1m`), the same bytes for every program. `gen.py` describes them. `resp3-map` is a map of 7 fields: integers, strings, a double, a boolean, a null, a set and an array.

- **Decode** reads the stream in pieces of 16 KiB, as hiredis does from a socket, and builds and frees every reply through the library's usual streaming interface.
- **Encode** writes 10,000 commands to a buffer that is reused.
- Before timing, each program decodes the stream once and reports the number of replies and leaves, the bytes in all strings and the sum of all numbers. For encoding it reports a hash of the output. `run.py` stops if they differ.
- The time is that of the fastest pass out of 10 rounds of 200 ms, with a warm-up in each. The programs take turns. The work never changes, so anything slower is the machine.
- All are built with their highest optimization for the same CPU (`apple-m1`), C and Rust with link-time optimization.

## Caveats

- **Scan isn't the same work everywhere.** It is each library's cheapest way through a stream, without building replies. hiredis still copies its input and tracks nesting, redis-protocol builds a tree of offsets, and `Lexer` does neither. Compare it with decoding in the same library instead.
- redis-protocol puts maps and sets in hash tables, which costs time on `resp3-map` and saves some on lookups later. The others keep a list.
- Blood checks for integer overflow in release builds, except in functions that opt out, as the two that parse numbers here do. Rust and C don't check.
- "No cache" sets `BLOOD_RT_NOCACHE=1`, which isn't documented. Samples show that every allocation then goes to the system's `malloc`, and also some extra clearing of memory, so it may be a little harsh on Blood.
- One machine, which was also running other programs, and synthetic data. A network round trip takes far longer than any of this.
