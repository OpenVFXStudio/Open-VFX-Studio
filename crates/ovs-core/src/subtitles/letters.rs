//! The letters of a subtitle file. Unicode is known; anything older only guessed, from which letters its bytes would be:
//! the person sees the first lines and chooses (`sure` is false).
use axum::http::StatusCode;

use crate::errors::{ApiError, ApiResult};

/// A way letters were written before Unicode: how the API calls it, and Windows' code page.
#[derive(Debug, PartialEq, Eq)]
pub struct Old {
    pub id: &'static str,
    page: u32,
}

pub const OLD: [Old; 5] = [
    Old {
        id: "korean",
        page: 949,
    },
    Old {
        id: "japanese",
        page: 932,
    },
    Old {
        id: "chinese",
        page: 936,
    },
    Old {
        id: "chinese-traditional",
        page: 950,
    },
    Old {
        id: "western",
        page: 1252,
    },
];

fn old(id: &str) -> &'static Old {
    OLD.iter().find(|o| o.id == id).unwrap_or(&OLD[4])
}

#[derive(Debug, PartialEq, Eq)]
pub struct Letters {
    pub text: String,
    pub encoding: &'static str,
    /// It is what the file says of itself; else a guess, or what was asked for.
    pub sure: bool,
}

/// The text of a file, read as `encoding` when one is named.
pub fn read(bytes: &[u8], encoding: Option<&str>) -> ApiResult<Letters> {
    if let Some(want) = encoding.filter(|e| !matches!(*e, "utf-8" | "utf-16")) {
        let Some(o) = OLD.iter().find(|o| o.id == want) else {
            let ids = OLD.map(|o| o.id).join(", ");
            return Err(ApiError::invalid(format!(
                "encoding: one of {ids} (Unicode is found by itself)"
            )));
        };
        return by_page(bytes, o);
    }
    let unicode = |text: String, encoding| Letters {
        text,
        encoding,
        sure: true,
    };
    if let Some(big) = utf16(bytes) {
        return Ok(unicode(from_utf16(bytes, big), "utf-16"));
    }
    if let Some(text) = utf8(bytes) {
        return Ok(unicode(text, "utf-8"));
    }
    by_page(bytes, guess(bytes))
}

fn by_page(bytes: &[u8], o: &'static Old) -> ApiResult<Letters> {
    if ovs_signature::decode(o.page, b"x").is_none() {
        return Err(ApiError::new(
            StatusCode::BAD_REQUEST,
            "OldLetters",
            "the file is not in Unicode, and only OVS on Windows can read older ones: save it as UTF-8 and bring it in again",
        ));
    }
    // By lines, so that a broken letter spoils only its own. In none of these is a line's end part of a letter.
    let line = |l: &[u8]| {
        ovs_signature::decode(o.page, l).unwrap_or_else(|| {
            let shown = |b: &u8| match b {
                0..0x80 => *b as char,
                _ => char::REPLACEMENT_CHARACTER,
            };
            l.iter().map(shown).collect()
        })
    };
    let lines: Vec<String> = bytes.split(|b| *b == b'\n').map(line).collect();
    Ok(Letters {
        text: lines.join("\n"),
        encoding: o.id,
        sure: false,
    })
}

/// Whether a file is UTF-16, and with the big end first: by its mark, or by the zeros that digits and line ends have there.
fn utf16(bytes: &[u8]) -> Option<bool> {
    match bytes {
        [0xff, 0xfe, ..] => return Some(false),
        [0xfe, 0xff, ..] => return Some(true),
        _ => {}
    }
    let head = &bytes[..bytes.len().min(4096)];
    let zeros = |at: usize| head.iter().skip(at).step_by(2).filter(|b| **b == 0).count();
    let (first, second) = (zeros(0), zeros(1));
    let many = head.len() / 10;
    if first.max(second) <= many {
        return None;
    }
    Some(first > second)
}

fn from_utf16(bytes: &[u8], big: bool) -> String {
    let (pairs, _) = bytes.as_chunks::<2>();
    let read = if big {
        u16::from_be_bytes
    } else {
        u16::from_le_bytes
    };
    let units: Vec<u16> = pairs.iter().map(|p| read(*p)).collect();
    String::from_utf16_lossy(&units)
}

/// UTF-8, also with a letter broken here and there.
fn utf8(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let broken = text.matches(char::REPLACEMENT_CHARACTER).count();
    let whole = text.chars().filter(|c| !c.is_ascii()).count() - broken;
    (broken == 0 || whole >= broken * 10).then(|| text.into_owned())
}

/// Of the letters `bytes` hold when each is one byte, or two where `lead` says so: how many there are beyond ASCII, and
/// how many of them `is` counts.
fn share(bytes: &[u8], lead: impl Fn(u8) -> bool, is: impl Fn(u8, Option<u8>) -> bool) -> f64 {
    let (mut all, mut hit, mut i) = (0, 0, 0);
    while i < bytes.len() {
        let b = bytes[i];
        let two = lead(b).then(|| bytes.get(i + 1).copied()).flatten();
        if b >= 0x80 {
            all += 1;
            hit += usize::from(is(b, two));
        }
        i += if two.is_some() { 2 } else { 1 };
    }
    if all == 0 {
        return 0.0;
    }
    f64::from(hit as u32) / f64::from(all)
}

/// Letters that stand on every page of Chinese, in the way each half writes them.
const SIMPLE: &str =
    "的一是不了我你在有他这个们来说到时会就没为对吗么还过后样谁让给请问见现开关东车学国";
const TRADITIONAL: &str =
    "的一是不了我你在有他這個們來說到時會就沒為對嗎麼還過後樣誰讓給請問見現開關東車學國";

fn guess(bytes: &[u8]) -> &'static Old {
    // Hangul lies in one stretch of Korean's table, the kana in two of Japanese's.
    let hangul = |a: u8, b: Option<u8>| {
        (0xb0..=0xc8).contains(&a) && b.is_some_and(|b| (0xa1..=0xfe).contains(&b))
    };
    if share(bytes, |b| b >= 0x81, hangul) > 0.85 {
        return old("korean");
    }
    let kana = |a: u8, b: Option<u8>| match (a, b) {
        (0x82, Some(b)) => (0x9f..=0xf1).contains(&b),
        (0x83, Some(b)) => (0x40..=0x96).contains(&b),
        _ => false,
    };
    let two = |b: u8| matches!(b, 0x81..=0x9f | 0xe0..=0xfc);
    if share(bytes, two, kana) > 0.25 {
        return old("japanese");
    }
    // An é stands between plain letters; what takes two bytes a letter never stands so alone for long.
    let plain = |i: usize| bytes.get(i).is_none_or(|b| *b < 0x80);
    let high: Vec<usize> = (0..bytes.len()).filter(|i| bytes[*i] >= 0x80).collect();
    let alone = high
        .iter()
        .filter(|i| (**i == 0 || plain(**i - 1)) && plain(**i + 1));
    if alone.count() * 2 > high.len() {
        return old("western");
    }
    let known = |id: &str, letters: &str| {
        let text = by_page(bytes, old(id)).map(|l| l.text).unwrap_or_default();
        text.chars().filter(|c| letters.contains(*c)).count()
    };
    if known("chinese-traditional", TRADITIONAL) > known("chinese", SIMPLE) {
        old("chinese-traditional")
    } else {
        old("chinese")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIMES: &str = "1\r\n00:00:01,000 --> 00:00:02,000\r\n";

    fn told(bytes: &[u8]) -> (String, &'static str, bool) {
        let l = read(bytes, None).unwrap();
        (l.text, l.encoding, l.sure)
    }

    #[test]
    fn unicode_needs_no_question() {
        let text = format!("{TIMES}안녕, 日本 é\r\n");
        assert_eq!(told(text.as_bytes()), (text.clone(), "utf-8", true));
        assert_eq!(told(b"abc"), ("abc".into(), "utf-8", true));
        assert_eq!(told(b""), (String::new(), "utf-8", true));
        let units: Vec<u16> = text.encode_utf16().collect();
        let little: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        let big: Vec<u8> = units.iter().flat_map(|u| u.to_be_bytes()).collect();
        assert_eq!(told(&little), (text.clone(), "utf-16", true));
        assert_eq!(told(&big), (text.clone(), "utf-16", true));
        let marked = [&[0xff, 0xfe], little.as_slice()].concat();
        assert_eq!(told(&marked), (format!("\u{feff}{text}"), "utf-16", true));
        // Cut in the middle of a letter.
        let long = text.repeat(5);
        let (read, encoding, sure) = told(&[long.as_bytes(), &[0xec, 0x95]].concat());
        assert_eq!((encoding, sure), ("utf-8", true));
        assert_eq!(read, format!("{long}\u{fffd}"));
    }

    #[cfg(windows)]
    #[test]
    fn older_letters_are_guessed_and_can_be_chosen() {
        // 안녕하세요 여러분, 그건 뭐예요?
        let korean = b"\xbe\xc8\xb3\xe7\xc7\xcf\xbc\xbc\xbf\xe4 \xbf\xa9\xb7\xaf\xba\xd0, \xb1\xd7\xb0\xc7 \xb9\xb9\xbf\xb9\xbf\xe4?";
        // こんにちは、日本のテレビ
        let japanese =
            b"\x82\xb1\x82\xf1\x82\xc9\x82\xbf\x82\xcd\x81A\x93\xfa\x96{\x82\xcc\x83e\x83\x8c\x83r";
        // 你好,我是学生 and 你好,我是學生
        let simple = b"\xc4\xe3\xba\xc3,\xce\xd2\xca\xc7\xd1\xa7\xc9\xfa";
        let traditional = b"\xa7A\xa6n,\xa7\xda\xacO\xbe\xc7\xa5\xcd";
        let western = b"Voil\xe0 l'\xe9t\xe9 \xe0 No\xebl";
        for (bytes, id, text) in [
            (
                korean.as_slice(),
                "korean",
                "안녕하세요 여러분, 그건 뭐예요?",
            ),
            (japanese, "japanese", "こんにちは、日本のテレビ"),
            (simple, "chinese", "你好,我是学生"),
            (traditional, "chinese-traditional", "你好,我是學生"),
            (western, "western", "Voilà l'été à Noël"),
        ] {
            let file = [TIMES.as_bytes(), bytes, b"\r\n"].concat();
            let want = format!("{TIMES}{text}\r\n");
            assert_eq!(told(&file), (want.clone(), id, false));
            let asked = read(&file, Some(id)).unwrap();
            assert_eq!((asked.text, asked.encoding), (want, id));
        }
        // One broken letter spoils its own line only.
        let file = [korean.as_slice(), b"\n\xbe\n", korean].concat();
        let l = read(&file, None).unwrap();
        assert_eq!(l.encoding, "korean");
        assert_eq!(l.text.lines().nth(1), Some("\u{fffd}"));
        assert_eq!(
            l.text.lines().nth(2),
            Some("안녕하세요 여러분, 그건 뭐예요?")
        );
    }

    #[test]
    fn an_unknown_name_is_told() {
        let e = read(b"x", Some("klingon")).unwrap_err();
        assert!(e.message.contains("korean, japanese"), "{}", e.message);
    }
}
