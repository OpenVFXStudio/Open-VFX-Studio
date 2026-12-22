//! JSON lines from an agent's program, read as untrusted input: one message per line, a limit on a line's length, and
//! anything that is not a JSON object skipped. What was skipped is counted and never repeated, since it may hold the
//! person's work.
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, BufReader};

use crate::process::BoxRead;

/// The longest line taken. A step that returns pictures sends them in one line, so this is generous.
pub const MAX_LINE: usize = 64 * 1024 * 1024;

pub struct JsonLines {
    from: BufReader<BoxRead>,
    max: usize,
    /// Lines that were too long, or not a JSON object.
    skipped: u64,
}

enum Line {
    End,
    TooLong,
    Whole(Vec<u8>),
}

impl JsonLines {
    pub fn new(from: BoxRead) -> JsonLines {
        JsonLines::with_limit(from, MAX_LINE)
    }

    pub fn with_limit(from: BoxRead, max: usize) -> JsonLines {
        JsonLines {
            from: BufReader::new(from),
            max,
            skipped: 0,
        }
    }

    pub fn skipped(&self) -> u64 {
        self.skipped
    }

    /// The next message; `None` when the program closed its output (or reading failed).
    pub async fn next(&mut self) -> Option<Value> {
        loop {
            match read_line(&mut self.from, self.max).await {
                Line::End => return None,
                Line::TooLong => self.skipped += 1,
                Line::Whole(line) => {
                    if line.iter().all(u8::is_ascii_whitespace) {
                        continue;
                    }
                    // serde_json refuses deep nesting by itself, so a hostile line cannot use up the stack.
                    match serde_json::from_slice::<Value>(&line) {
                        Ok(v) if v.is_object() => return Some(v),
                        _ => self.skipped += 1,
                    }
                }
            }
        }
    }
}

/// One line without its `\n`. Past `max` bytes the rest is read and thrown away, so memory stays bounded.
async fn read_line(r: &mut (impl AsyncBufRead + Unpin), max: usize) -> Line {
    let mut line = Vec::new();
    let mut too_long = false;
    loop {
        let chunk = match r.fill_buf().await {
            Ok(c) if !c.is_empty() => c,
            // The end: a last line without `\n` counts.
            _ if too_long => return Line::TooLong,
            _ if line.is_empty() => return Line::End,
            _ => return Line::Whole(line),
        };
        let end = chunk.iter().position(|b| *b == b'\n');
        let part = &chunk[..end.unwrap_or(chunk.len())];
        if !too_long && line.len() + part.len() > max {
            too_long = true;
            line = Vec::new();
        }
        if !too_long {
            line.extend_from_slice(part);
        }
        let used = end.map_or(chunk.len(), |e| e + 1);
        r.consume(used);
        if end.is_some() {
            return if too_long {
                Line::TooLong
            } else {
                Line::Whole(line)
            };
        }
    }
}
