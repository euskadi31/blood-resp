# blood-resp

RESP, the [Redis serialization protocol](https://redis.io/docs/latest/develop/reference/protocol-spec/), for [Blood](https://github.com/anomalyco/blood): every type of RESP2 and RESP3, for clients and servers. It does no I/O, so it works with any socket or event loop.

```sh
blood pkg add github:euskadi31/blood-resp@<tag or commit> --name resp
```

## Use

Build a command, send it, and decode what comes back. `Decoder` takes the stream in pieces of any size and picks up where it stopped:

```blood
let out = std.bytes.Bytes.new()
resp.Command.new("SET").arg("greeting").arg("hello").arg("EX").arg_i64(60).encode_into(mut out)
resp.push_command(mut out, ["GET", "greeting"])
// ... send `out`, and receive `chunk` ...

let decoder = resp.Decoder.new()
decoder.feed(chunk)
while decoder.next()? is .Some(reply) {
    if reply.as_error() is .Some(message) { report(message) }
    if reply.to_text() is .Some(text) { show(text) }
}
```

`Hello` builds the command that switches a connection to RESP3, and `ServerInfo.from_value` reads the reply. In RESP3, pushes such as Pub/Sub messages come out among the replies: check `is_push()` first.

A server reads requests, inline commands included, and answers in the version each client speaks:

```blood
let requests = resp.RequestDecoder.new()
let replies = resp.Encoder.new(.Resp2)
requests.feed(chunk)
while requests.next()? is .Some(args) {
    if std.bytes.eq(args[0], b"PING") { replies.simple("PONG") } else { replies.error("ERR unknown command") }
}
// ... send `replies.view_of()`, then `replies.clear()` ...
```

| To | Use |
|---|---|
| convert one whole value | `decode`, `encode` |
| decode a stream | `Decoder` |
| read tokens without allocating | `Lexer` |
| write replies, whole or piece by piece | `Encoder` |
| build requests | `Command`, `push_command`, `Hello` |
| read requests | `RequestDecoder`, `split_inline` |

`blood map 'resp.*' --docs` lists everything.

## Behavior worth knowing

- **Strict.** Anything outside the grammar is an `Error` with its kind and its offset in the stream. The one exception is NaN, which Redis before 7.2 spells in several ways. After an error the stream can't be trusted, so every later call fails too.
- **Limits.** `Limits` caps payloads (512 MB), lines (64 KiB), elements (2³² − 1) and nesting (128). A header that claims a huge length reserves almost nothing until the data arrives.
- **No injection.** Text with a CR or LF in a simple string or an error can't forge a reply. It goes out as a bulk string or a bulk error, or with spaces in RESP2 errors.
- **RESP2 clients get what Redis sends them.** For `Encoder.new(.Resp2)`, maps become flat arrays, booleans become 0 or 1, and doubles become strings. `as_bool`, `as_f64` and `get_view` read both forms.
- **Kept as sent.** Maps and sets keep their order and duplicates, and attributes stay on the value they describe. `bare()` and the other accessors look past attributes.
- **Bytes, not `str`.** The protocol promises no encoding. `to_text()` checks for UTF-8.

## Performance

Time to decode one reply, or encode one command, in nanoseconds on an Apple M2 Ultra. Lower is better:

| | hiredis (C) | redis-rs (Rust) | redis-protocol (Rust) | blood-resp |
|---|---:|---:|---:|---:|
| `+OK` | 55.1 | 28.7 | 47.3 | **22.1** |
| 16-byte string | 60.4 | 68.1 | 58.5 | **24.7** |
| 4 KiB string | 285 | 288 | **136** | 151 |
| array of 100 strings | 5,494 | 6,583 | 5,721 | **2,011** |
| RESP3 map | 1,170 | 1,559 | 2,530 | **526** |
| encode `SET` | 195 | 253 | 143 | **49.4** |

**Much of the decoding lead is Blood's allocator, not this package.** With mimalloc in place of the system's `malloc`, hiredis is up to 15% faster than blood-resp on short strings and maps. [bench/](bench/) has the full results, the method and its caveats.

## Develop

```sh
blood check && blood test && blood lint
./live/run.sh      # against a real Redis, in both versions; needs redis-server
./bench/run.py     # needs clang, cargo, git and python3
```

## License

[MIT](LICENSE)
