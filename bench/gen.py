#!/usr/bin/env python3
"""Writes the reply streams that every benchmark program decodes: about 1 MiB each, always the same."""
import pathlib
import random

SIZE = 1 << 20
out = pathlib.Path(__file__).parent / "data"
out.mkdir(exist_ok=True)
rng = random.Random(20261227)


def bulk(data: bytes) -> bytes:
    return b"$%d\r\n%s\r\n" % (len(data), data)


def text(n: int) -> bytes:
    return bytes(rng.choice(b"abcdefghijklmnopqrstuvwxyz0123456789") for _ in range(n))


def integer() -> bytes:
    return b":%d\r\n" % (rng.getrandbits(rng.randrange(1, 64)) * rng.choice((1, 1, 1, -1)))


def user(i: int) -> bytes:
    """What a RESP3 client gets for a small record: a map with every common type in it."""
    return b"".join((
        b"%7\r\n",
        bulk(b"id"), b":%d\r\n" % i,
        bulk(b"name"), bulk(text(12)),
        bulk(b"score"), b",%s\r\n" % repr(round(rng.uniform(0, 1000), 4)).encode(),
        bulk(b"active"), rng.choice((b"#t\r\n", b"#f\r\n")),
        bulk(b"deleted_at"), b"_\r\n",
        bulk(b"tags"), b"~3\r\n", bulk(b"a" + text(5)), bulk(b"b" + text(5)), bulk(b"c" + text(5)),
        bulk(b"history"), b"*4\r\n", integer(), integer(), integer(), integer(),
    ))


streams = {
    "status": lambda i: b"+OK\r\n",
    "integer": lambda i: integer(),
    "bulk-16": lambda i: bulk(text(16)),
    "bulk-4k": lambda i: bulk(text(4096)),
    "mget-100": lambda i: b"*100\r\n" + b"".join(bulk(text(32)) for _ in range(100)),
    "resp3-map": user,
}
for name, make in streams.items():
    stream, i = bytearray(), 0
    while len(stream) < SIZE:
        stream += make(i)
        i += 1
    (out / f"{name}.resp").write_bytes(stream)
(out / "bulk-1m.resp").write_bytes(bulk(text(SIZE)) * 4)
