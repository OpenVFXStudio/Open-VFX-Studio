//! A full check of a `.safetensors` file's header, and file hashes, for add-ons (LoRAs and the like). Only the header
//! is read into memory, never the tensor data.

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

const MAX_HEADER: u64 = 100_000_000;
const PREFIX: &str = "not a valid safetensors file: ";

fn bad<T>(why: &str) -> Result<T, String> {
    Err(format!("{PREFIX}{why}"))
}

/// A tensor name is untrusted and can be huge: cut it for messages, every character that can break a line or reorder
/// or hide text ([`unsafe_in_text`]) a `?`.
fn short(name: &str) -> String {
    let cut: String = name
        .chars()
        .take(64)
        .map(|c| if unsafe_in_text(c) { '?' } else { c })
        .collect();
    if name.chars().count() <= 64 {
        cut
    } else {
        format!("{cut}…")
    }
}

/// Control characters (C0, DEL, C1: newlines, terminal escapes), the line and paragraph separators, and the format
/// characters of Unicode's `Cf` category (bidi embeddings, overrides and isolates, zero-width marks, the soft hyphen,
/// tag characters and the like).
fn unsafe_in_text(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{2028}'
                | '\u{2029}'
                | '\u{ad}'
                | '\u{600}'..='\u{605}'
                | '\u{61c}'
                | '\u{6dd}'
                | '\u{70f}'
                | '\u{890}'..='\u{891}'
                | '\u{8e2}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{206f}'
                | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{110bd}'
                | '\u{110cd}'
                | '\u{13430}'..='\u{1343f}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0001}'
                | '\u{e0020}'..='\u{e007f}'
        )
}

fn dtype_size(dtype: &str) -> Option<u64> {
    Some(match dtype {
        "F64" | "I64" => 8,
        "F32" | "I32" => 4,
        "F16" | "BF16" | "I16" => 2,
        "F8_E4M3" | "F8_E5M2" | "I8" | "U8" | "BOOL" => 1,
        _ => return None,
    })
}

/// Checks that `path` is a well-formed safetensors file and returns its size. Every refusal starts with
/// "not a valid safetensors file: ". Only the header is read into memory.
pub fn check_file(path: &Path) -> Result<u64, String> {
    let mut file = File::open(path).map_err(|e| format!("{PREFIX}cannot open it ({e})"))?;
    let size = file
        .metadata()
        .map_err(|e| format!("{PREFIX}cannot read it ({e})"))?
        .len();
    if size < 8 {
        return bad("the file is shorter than 8 bytes");
    }
    let mut len_bytes = [0u8; 8];
    file.read_exact(&mut len_bytes)
        .map_err(|e| format!("{PREFIX}cannot read it ({e})"))?;
    let n = u64::from_le_bytes(len_bytes);
    if n == 0 || n > MAX_HEADER {
        return bad("the header length is out of range");
    }
    if n > size - 8 {
        return bad("the header runs past the end of the file");
    }
    let mut raw = vec![0u8; n as usize];
    file.read_exact(&mut raw)
        .map_err(|e| format!("{PREFIX}cannot read it ({e})"))?;
    let header: Value = match serde_json::from_slice(&raw) {
        Ok(v) => v,
        Err(_) => return bad("the header is not UTF-8 JSON"),
    };
    let Some(entries) = header.as_object() else {
        return bad("the header is not a JSON object");
    };
    let data_len = size - 8 - n;
    let mut ranges: Vec<(u64, u64)> = Vec::new();
    let mut tensors = 0usize;
    for (full_name, entry) in entries {
        if full_name == "__metadata__" {
            let ok = entry
                .as_object()
                .is_some_and(|m| m.values().all(Value::is_string));
            if !ok {
                return bad("__metadata__ is not an object of strings");
            }
            continue;
        }
        tensors += 1;
        let name = short(full_name);
        let Some(obj) = entry.as_object() else {
            return bad(&format!("tensor {name} is not an object"));
        };
        let Some(unit) = obj
            .get("dtype")
            .and_then(Value::as_str)
            .and_then(dtype_size)
        else {
            return bad(&format!("tensor {name} has an unknown dtype"));
        };
        let Some(shape) = obj.get("shape").and_then(Value::as_array) else {
            return bad(&format!("tensor {name} has no shape"));
        };
        let mut count: u64 = 1;
        for d in shape {
            let Some(d) = d.as_u64() else {
                return bad(&format!("tensor {name} has a bad shape"));
            };
            let Some(c) = count.checked_mul(d) else {
                return bad(&format!("tensor {name} is too large"));
            };
            count = c;
        }
        let Some(want) = count.checked_mul(unit) else {
            return bad(&format!("tensor {name} is too large"));
        };
        let offsets = obj
            .get("data_offsets")
            .and_then(Value::as_array)
            .filter(|o| o.len() == 2);
        let (Some(begin), Some(end)) = (
            offsets.and_then(|o| o[0].as_u64()),
            offsets.and_then(|o| o[1].as_u64()),
        ) else {
            return bad(&format!("tensor {name} has bad data_offsets"));
        };
        if begin > end {
            return bad(&format!("tensor {name} has data_offsets out of order"));
        }
        if end - begin != want {
            return bad(&format!(
                "tensor {name} has {} bytes but its shape and dtype need {want}",
                end - begin
            ));
        }
        if end > data_len {
            return bad(&format!("tensor {name} reaches past the end of the file"));
        }
        if begin < end {
            ranges.push((begin, end));
        }
    }
    if tensors == 0 {
        return bad("the file holds no tensors");
    }
    ranges.sort_unstable();
    if ranges.windows(2).any(|w| w[1].0 < w[0].1) {
        return bad("two tensors share the same bytes");
    }
    Ok(size)
}

/// The file's SHA-256 as lowercase hex, streamed in 1 MiB chunks.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    static N: AtomicU32 = AtomicU32::new(0);

    /// A temporary folder removed when dropped.
    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp_dir() -> TempDir {
        let d = std::env::temp_dir().join(format!(
            "ovs-st-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }

    fn file_with(header: &str, data_len: usize) -> Vec<u8> {
        let mut b = (header.len() as u64).to_le_bytes().to_vec();
        b.extend_from_slice(header.as_bytes());
        b.extend(std::iter::repeat_n(0u8, data_len));
        b
    }

    /// Checks `bytes` as a file, returns the result (keeping the folder alive until the check is done).
    fn check(bytes: &[u8]) -> Result<u64, String> {
        let dir = temp_dir();
        let p = dir.0.join("x.safetensors");
        fs::write(&p, bytes).unwrap();
        check_file(&p)
    }

    fn refused(bytes: &[u8], reason: &str) -> String {
        let e = check(bytes).unwrap_err();
        assert!(e.starts_with("not a valid safetensors file: "), "{e}");
        assert!(e.contains(reason), "{e} should mention {reason}");
        e
    }

    const GOOD: &str = r#"{"__metadata__":{"format":"pt"},"a":{"dtype":"F32","shape":[2,2],"data_offsets":[0,16]},"b":{"dtype":"F16","shape":[4],"data_offsets":[16,24]}}"#;

    #[test]
    fn accepts_a_good_file() {
        let bytes = file_with(GOOD, 24);
        assert_eq!(check(&bytes).unwrap(), bytes.len() as u64);
    }

    #[test]
    fn refuses_short_file() {
        refused(&[1, 2, 3], "shorter than 8");
    }

    #[test]
    fn refuses_zero_or_huge_header() {
        refused(&0u64.to_le_bytes(), "out of range");
        let mut b = (200_000_000u64).to_le_bytes().to_vec();
        b.extend_from_slice(b"{}");
        refused(&b, "out of range");
    }

    #[test]
    fn refuses_header_past_the_end() {
        let mut b = 100u64.to_le_bytes().to_vec();
        b.extend_from_slice(b"{}");
        refused(&b, "header runs past");
    }

    #[test]
    fn refuses_non_json() {
        refused(&file_with("not json at all", 0), "not UTF-8 JSON");
        refused(&file_with("[1,2]", 0), "not a JSON object");
    }

    #[test]
    fn refuses_offsets_outside() {
        let h = r#"{"a":{"dtype":"F32","shape":[2,2],"data_offsets":[0,16]}}"#;
        refused(&file_with(h, 8), "reaches past the end");
    }

    #[test]
    fn refuses_overlap() {
        let h = r#"{"a":{"dtype":"F32","shape":[4],"data_offsets":[0,16]},"b":{"dtype":"F32","shape":[2],"data_offsets":[8,16]}}"#;
        refused(&file_with(h, 16), "share the same bytes");
    }

    #[test]
    fn refuses_wrong_byte_count() {
        let h = r#"{"a":{"dtype":"F32","shape":[2,2],"data_offsets":[0,12]}}"#;
        refused(&file_with(h, 16), "shape and dtype need");
    }

    #[test]
    fn refuses_unknown_dtype() {
        let h = r#"{"a":{"dtype":"F7","shape":[1],"data_offsets":[0,1]}}"#;
        refused(&file_with(h, 1), "unknown dtype");
    }

    #[test]
    fn refuses_no_tensors_and_bad_metadata() {
        refused(
            &file_with(r#"{"__metadata__":{"format":"pt"}}"#, 0),
            "no tensors",
        );
        let h = r#"{"__metadata__":{"n":1},"a":{"dtype":"U8","shape":[1],"data_offsets":[0,1]}}"#;
        refused(&file_with(h, 1), "__metadata__");
    }

    #[test]
    fn refuses_begin_after_end() {
        let h = r#"{"a":{"dtype":"U8","shape":[0],"data_offsets":[8,0]}}"#;
        refused(&file_with(h, 8), "out of order");
    }

    #[test]
    fn refuses_a_negative_or_fractional_shape() {
        let h = r#"{"a":{"dtype":"U8","shape":[-1],"data_offsets":[0,1]}}"#;
        refused(&file_with(h, 1), "bad shape");
        let h = r#"{"a":{"dtype":"U8","shape":[1.5],"data_offsets":[0,1]}}"#;
        refused(&file_with(h, 1), "bad shape");
    }

    #[test]
    fn a_huge_tensor_name_is_cut_in_messages() {
        let name = "ü".repeat(1000);
        let h = format!(r#"{{"{name}":{{"dtype":"F7","shape":[1],"data_offsets":[0,1]}}}}"#);
        let e = refused(&file_with(&h, 1), "unknown dtype");
        assert!(e.contains('…'), "{e}");
        assert!(e.chars().count() < 200, "{}", e.chars().count());
    }

    /// A tensor name is untrusted: control characters (a newline, an escape that recolours a terminal) never reach a
    /// message as they are.
    #[test]
    fn control_characters_in_a_tensor_name_are_replaced() {
        let h = r#"{"evil\nline\u001b[31m\r\t\u0000\u007f\u0085end":{"dtype":"F7","shape":[1],"data_offsets":[0,1]}}"#;
        let e = refused(&file_with(h, 1), "unknown dtype");
        assert!(e.contains("evil?line?[31m?????end"), "{e:?}");
        assert!(!e.chars().any(char::is_control), "{e:?}");
    }

    /// M5: line and paragraph separators, bidi controls and other format characters (Cf) can break lines or reorder
    /// text in a log or the UI: each is a `?` too.
    #[test]
    fn separators_bidi_and_format_characters_are_replaced() {
        // Written as escapes: the characters themselves would reorder this source in an editor.
        let name = "a\u{2028}b\u{2029}c\u{202a}d\u{202e}e\u{2066}f\u{2069}g\u{200b}h\u{200f}i\u{feff}j\u{ad}k\u{2060}l";
        let h = format!(r#"{{"{name}":{{"dtype":"F7","shape":[1],"data_offsets":[0,1]}}}}"#);
        let e = refused(&file_with(&h, 1), "unknown dtype");
        assert!(e.contains("a?b?c?d?e?f?g?h?i?j?k?l"), "{e:?}");
        // Plain letters of any script stay.
        let h = r#"{"가중치_ü":{"dtype":"F7","shape":[1],"data_offsets":[0,1]}}"#;
        let e = refused(&file_with(h, 1), "unknown dtype");
        assert!(e.contains("가중치_ü"), "{e:?}");
    }

    #[test]
    fn allows_a_zero_element_tensor() {
        let h = r#"{"a":{"dtype":"F32","shape":[0,3],"data_offsets":[0,0]},"b":{"dtype":"U8","shape":[2],"data_offsets":[0,2]}}"#;
        check(&file_with(h, 2)).unwrap();
    }

    #[test]
    fn refuses_a_pickle_renamed() {
        refused(b"PK\x03\x04 and some zip bytes follow here", "out of range");
        refused(
            b"\x80\x02}q\x00. pickle bytes follow here..",
            "out of range",
        );
    }

    #[test]
    fn path_with_space_and_korean() {
        let dir = temp_dir();
        let sub = dir.0.join("애드온 test");
        fs::create_dir_all(&sub).unwrap();
        let p = sub.join("lo ra.safetensors");
        let bytes = file_with(GOOD, 24);
        fs::write(&p, &bytes).unwrap();
        assert_eq!(check_file(&p).unwrap(), bytes.len() as u64);
        assert!(sha256_file(&p).is_ok());
    }

    #[test]
    fn sha256_matches_known() {
        let dir = temp_dir();
        let p = dir.0.join("abc.bin");
        fs::write(&p, b"abc").unwrap();
        assert_eq!(
            sha256_file(&p).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
