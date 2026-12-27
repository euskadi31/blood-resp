//! redis-rs and redis-protocol: decodes a file of replies, or encodes commands, and prints how
//! long one pass takes.
//!
//! Usage: `resp-bench redis|redis-protocol decode|scan FILE MIN_MS`, or `... encode - MIN_MS`.
//! See `../README.md`.

use std::hint::black_box;
use std::io::Read;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use bytes::BytesMut;
use redis::Value;
use redis_protocol::resp3::decode::complete::{decode_bytes_mut, decode_range};
use redis_protocol::resp3::encode::complete::extend_encode_borrowed;
use redis_protocol::resp3::types::{BorrowedFrame, BytesFrame};

#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

const CHUNK: usize = 16 * 1024;
const COMMANDS: u64 = 10_000;

/// What a pass decoded, to compare between programs.
#[derive(Debug, Default)]
struct Check {
    replies: u64,
    leaves: u64,
    bytes: u64,
    sum: u64,
}

impl Check {
    fn leaf(&mut self, bytes: usize, number: u64) {
        self.leaves += 1;
        self.bytes += bytes as u64;
        self.sum = self.sum.wrapping_add(number);
    }

    fn double(&mut self, value: f64) {
        // Rounded and in range by construction, so the float to integer cast is exact.
        self.leaf(0, ((value * 10_000.0).round() as i64).cast_unsigned());
    }

    fn redis(&mut self, value: &Value) -> Result<()> {
        match value {
            Value::Nil => self.leaf(0, 0),
            Value::Int(n) => self.leaf(0, n.cast_unsigned()),
            Value::Boolean(b) => self.leaf(0, u64::from(*b)),
            Value::Double(d) => self.double(*d),
            Value::BulkString(data) => self.leaf(data.len(), 0),
            Value::SimpleString(text) => self.leaf(text.len(), 0),
            Value::Okay => self.leaf(2, 0),
            Value::Array(items) | Value::Set(items) => {
                for item in items {
                    self.redis(item)?;
                }
            }
            Value::Map(entries) => {
                for (key, value) in entries {
                    self.redis(key)?;
                    self.redis(value)?;
                }
            }
            other => bail!("unexpected value {other:?}"),
        }
        Ok(())
    }

    fn redis_protocol(&mut self, frame: &BytesFrame) -> Result<()> {
        match frame {
            BytesFrame::Null => self.leaf(0, 0),
            BytesFrame::Number { data, .. } => self.leaf(0, data.cast_unsigned()),
            BytesFrame::Boolean { data, .. } => self.leaf(0, u64::from(*data)),
            BytesFrame::Double { data, .. } => self.double(*data),
            BytesFrame::BlobString { data, .. } | BytesFrame::SimpleString { data, .. } => {
                self.leaf(data.len(), 0);
            }
            BytesFrame::Array { data, .. } => {
                for item in data {
                    self.redis_protocol(item)?;
                }
            }
            BytesFrame::Set { data, .. } => {
                for item in data {
                    self.redis_protocol(item)?;
                }
            }
            BytesFrame::Map { data, .. } => {
                for (key, value) in data {
                    self.redis_protocol(key)?;
                    self.redis_protocol(value)?;
                }
            }
            other => bail!("unexpected frame {other:?}"),
        }
        Ok(())
    }
}

/// A reader that gives at most 16 KiB at a time, as a socket would.
struct Chunked<'a>(&'a [u8]);

impl Read for Chunked<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let limit = buf.len().min(CHUNK);
        let Some(buf) = buf.get_mut(..limit) else {
            return Ok(0);
        };
        self.0.read(buf)
    }
}

/// redis-rs, the way its blocking connection reads replies. Its parser can't tell a clean end from
/// a cut reply, so it needs the number of replies.
fn decode_redis(src: &[u8], replies: u64, mut check: Option<&mut Check>) -> Result<u64> {
    let mut parser = redis::Parser::new();
    let mut reader = Chunked(src);
    for _ in 0..replies {
        let value = parser.parse_value(&mut reader).context("parse value")?;
        if let Some(check) = check.as_deref_mut() {
            check.redis(&value)?;
        }
        black_box(&value);
    }
    Ok(replies)
}

/// redis-protocol, the way its Tokio codec does it. Payloads stay in the read buffer, and frames
/// share it by reference count.
fn decode_redis_protocol(
    src: &[u8],
    buf: &mut BytesMut,
    mut check: Option<&mut Check>,
) -> Result<u64> {
    let mut replies = 0;
    for chunk in src.chunks(CHUNK) {
        buf.extend_from_slice(chunk);
        while let Some((frame, _, _)) = decode_bytes_mut(buf).context("decode frame")? {
            replies += 1;
            if let Some(check) = check.as_deref_mut() {
                check.redis_protocol(&frame)?;
            }
            black_box(&frame);
        }
    }
    Ok(replies)
}

/// redis-protocol's range frames: a tree of offsets, no payload touched.
fn scan(src: &[u8]) -> Result<u64> {
    let mut replies = 0;
    let mut rest = src;
    while let Some((frame, len)) = decode_range(rest).context("decode range")? {
        black_box(&frame);
        replies += 1;
        rest = rest.get(len..).context("frame past the end")?;
    }
    Ok(replies)
}

type Pair = (String, String);

fn encode_redis(out: &mut Vec<u8>, pairs: &[Pair]) {
    out.clear();
    for (key, value) in pairs {
        redis::cmd("SET")
            .arg(key)
            .arg(value)
            .arg("EX")
            .arg("60")
            .write_packed_command(out);
    }
}

fn encode_redis_protocol(out: &mut BytesMut, pairs: &[Pair]) -> Result<()> {
    out.clear();
    for (key, value) in pairs {
        let args = ["SET", key, value, "EX", "60"].map(|arg| BorrowedFrame::BlobString {
            data: arg.as_bytes(),
            attributes: None,
        });
        let frame = BorrowedFrame::Array {
            data: &args,
            attributes: None,
        };
        extend_encode_borrowed(out, &frame, false).context("encode command")?;
    }
    Ok(())
}

/// Runs `pass` for `min`, after a fifth of that to warm up, and gives the sorted times.
fn measure(min: Duration, mut pass: impl FnMut() -> Result<()>) -> Result<Vec<u128>> {
    let begin = Instant::now();
    while begin.elapsed() < min / 5 {
        pass()?;
    }
    let mut times = Vec::with_capacity(100_000);
    let begin = Instant::now();
    while times.is_empty() || begin.elapsed() < min {
        let start = Instant::now();
        pass()?;
        times.push(start.elapsed().as_nanos());
    }
    times.sort_unstable();
    Ok(times)
}

fn fnv(data: &[u8]) -> u64 {
    data.iter().fold(14_695_981_039_346_656_037, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(1_099_511_628_211)
    })
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [library, op, file, min_ms] = args.as_slice() else {
        bail!("usage: resp-bench redis|redis-protocol decode|scan|encode FILE MIN_MS");
    };
    let min = Duration::from_millis(min_ms.parse().context("parse MIN_MS")?);

    let (times, replies, bytes, check) = if op == "encode" {
        let pairs: Vec<Pair> = (0..COMMANDS)
            .map(|i| (format!("key:{i:012}"), format!("{:032}", i * 7)))
            .collect();
        let (times, bytes) = if library == "redis" {
            let mut out = Vec::new();
            let times = measure(min, || {
                encode_redis(&mut out, &pairs);
                black_box(&out);
                Ok(())
            })?;
            (times, out)
        } else {
            let mut out = BytesMut::new();
            let times = measure(min, || {
                encode_redis_protocol(&mut out, &pairs)?;
                black_box(&out);
                Ok(())
            })?;
            (times, out.to_vec())
        };
        let check = format!("{}:{}", bytes.len(), fnv(&bytes));
        (times, COMMANDS, bytes.len(), check)
    } else {
        let src = std::fs::read(file).with_context(|| format!("read {file}"))?;
        let replies = scan(&src)?;
        let mut check = Check {
            replies,
            ..Check::default()
        };
        let mut buf = BytesMut::new();
        let times = match (library.as_str(), op.as_str()) {
            ("redis", "decode") => {
                decode_redis(&src, replies, Some(&mut check))?;
                measure(min, || {
                    decode_redis(&src, replies, None).map(|n| {
                        black_box(n);
                    })
                })?
            }
            ("redis-protocol", "decode") => {
                decode_redis_protocol(&src, &mut buf, Some(&mut check))?;
                measure(min, || {
                    decode_redis_protocol(&src, &mut buf, None).map(|n| {
                        black_box(n);
                    })
                })?
            }
            ("redis-protocol", "scan") => measure(min, || {
                scan(&src).map(|n| {
                    black_box(n);
                })
            })?,
            _ => bail!("{library} has no {op}"),
        };
        let text = if op == "scan" {
            replies.to_string()
        } else {
            format!(
                "{}:{}:{}:{}",
                check.replies, check.leaves, check.bytes, check.sum
            )
        };
        (times, replies, src.len(), text)
    };

    let median = times.get(times.len() / 2).context("no passes")?;
    let fastest = times.first().context("no passes")?;
    println!(
        "{{\"median_ns\":{median},\"min_ns\":{fastest},\"passes\":{},\"replies\":{replies},\"bytes\":{bytes},\"check\":\"{check}\"}}",
        times.len()
    );
    Ok(())
}
