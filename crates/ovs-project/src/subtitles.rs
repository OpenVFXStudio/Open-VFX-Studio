//! Subtitle files: SubRip (`.srt`) and WebVTT (`.vtt`), read and written (spec 2026-12-23-subtitle-files in
//! Open-VFX-Studio-dev). Files people have are rarely what the formats say, so reading goes by the lines with times and
//! takes the rest as it comes. Letters are the caller's: here a file is text already.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubtitleFormat {
    Srt,
    Vtt,
}

/// One line of a subtitle file, in milliseconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cue {
    pub start: i64,
    pub end: i64,
    pub text: String,
}

/// One caption line, in frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleLine {
    pub start: i64,
    pub end: i64,
    pub text: String,
}

/// How long a line shows whose end is missing or before its start.
const UNSAID_MS: i64 = 2000;
/// Two lines that overlap by no more than this were meant to follow each other.
const SLIP_MS: i64 = 100;

/// A time and what follows it: `1:02:03,500`, `02:03.5`, also with spaces around the signs. None for anything else.
fn time(s: &str) -> Option<(i64, &str)> {
    let mut groups: Vec<i64> = vec![];
    let mut rest = s.trim_start();
    let minus = rest.starts_with('-');
    rest = rest.trim_start_matches('-');
    let mut fraction = None;
    loop {
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits == 0 {
            return None;
        }
        let (number, after) = rest.split_at(digits);
        rest = after;
        let sign = after.trim_start();
        let next = sign.chars().next();
        if fraction.is_some() || groups.len() == 3 {
            // `,5` is half a second.
            let ms: String = number.chars().chain("000".chars()).take(3).collect();
            fraction = ms.parse().ok();
            break;
        }
        groups.push(number.parse().ok()?);
        match next {
            Some(':') if groups.len() < 4 => rest = sign[1..].trim_start(),
            Some(',' | '.') if groups.len() > 1 => {
                fraction = Some(0);
                rest = sign[1..].trim_start();
                if !rest.starts_with(|c: char| c.is_ascii_digit()) {
                    break;
                }
            }
            _ => break,
        }
    }
    if groups.len() < 2 {
        return None;
    }
    let secs = groups
        .iter()
        .try_fold(0i64, |a, b| a.checked_mul(60)?.checked_add(*b))?;
    let ms = secs.checked_mul(1000)?.checked_add(fraction.unwrap_or(0))?;
    // Moved too far by some tool: the video starts at 0.
    Some((if minus { 0 } else { ms }, rest))
}

/// The start and end of a line with times.
fn timing(line: &str) -> Option<(i64, i64)> {
    if !line.contains(['>', '→']) {
        return None;
    }
    // As written on a Chinese or Japanese keyboard.
    let line = line.replace('：', ":").replace(['，', '．'], ",");
    let (start, rest) = time(&line)?;
    let rest = rest.trim_start();
    let to = ["-->", "->", "—>", "–>", "→"]
        .iter()
        .find_map(|a| rest.strip_prefix(a))?;
    let (end, _) = time(to)?;
    Some((start, end))
}

/// The number a line consists of.
fn number(line: &str) -> Option<i64> {
    let l = line.trim();
    (!l.is_empty() && l.bytes().all(|b| b.is_ascii_digit()))
        .then(|| l.parse().ok())
        .flatten()
}

/// Takes the number of the next line off the end of what stands before its times. `last`: the number before it; `first`:
/// these are the file's first times.
fn take_number(before: &mut Vec<&str>, last: Option<i64>, first: bool) -> Option<i64> {
    let at = before.iter().rposition(|l| !l.trim().is_empty())?;
    let n = number(before[at])?;
    let next = last.is_some_and(|l| l + 1 == n);
    let apart = at == 0 || before[at - 1].trim().is_empty();
    let beside = at + 1 == before.len();
    // Without an empty line before it, it may be what is said ("1984"): in a file with numbers, the last of several lines
    // is the number.
    let is = if beside {
        next || (apart && (at > 0 || last.is_none())) || (last.is_some() && at > 0)
    } else {
        // Every line has an empty one after it. Before the first times nothing is said, so there it is the number.
        apart && (next || first)
    };
    if is {
        before.truncate(at);
    }
    is.then_some(n)
}

/// The text of a file without the byte order mark, by lines, however they end.
fn lines_of(text: &str) -> Vec<&str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out = vec![];
    for l in text.split('\n') {
        out.extend(l.strip_suffix('\r').unwrap_or(l).split('\r'));
    }
    out
}

/// Every line of a subtitle file, as it stands there. Empty when it is none.
pub fn read_subtitles(text: &str) -> Vec<Cue> {
    let lines = lines_of(text);
    let vtt = lines.iter().find(|l| !l.trim().is_empty());
    let raw = match vtt {
        Some(l) if l.trim_start().starts_with("WEBVTT") => vtt_cues(&lines),
        _ => srt_cues(&lines),
    };
    raw.into_iter()
        .map(|(start, end, lines)| Cue {
            start,
            end,
            text: said(&lines.join("\n")),
        })
        .collect()
}

type Raw<'a> = (i64, i64, Vec<&'a str>);

fn srt_cues<'a>(lines: &[&'a str]) -> Vec<Raw<'a>> {
    let mut out: Vec<Raw> = vec![];
    let mut head = vec![];
    let mut last = None;
    for &l in lines {
        let first = out.is_empty();
        let before = out.last_mut().map_or(&mut head, |c| &mut c.2);
        if let Some((start, end)) = timing(l) {
            last = take_number(before, last, first);
            out.push((start, end, vec![]));
        } else {
            before.push(l);
        }
    }
    out
}

fn vtt_cues<'a>(lines: &[&'a str]) -> Vec<Raw<'a>> {
    let mut out: Vec<Raw> = vec![];
    for block in lines.split(|l| l.trim().is_empty()) {
        let Some(first) = block.first() else { continue };
        let word = first.split_whitespace().next().unwrap_or_default();
        if matches!(word, "NOTE" | "STYLE" | "REGION") {
            continue;
        }
        let mut open = false;
        for &l in block {
            if let Some((start, end)) = timing(l) {
                out.push((start, end, vec![]));
                open = true;
            } else if open && let Some(c) = out.last_mut() {
                c.2.push(l);
            }
        }
    }
    out
}

/// The tags the two formats and their makers use; anything else in `<>` is what is said.
const TAGS: [&str; 15] = [
    "i", "b", "u", "s", "em", "strong", "font", "span", "p", "c", "v", "lang", "ruby", "rt", "br",
];

/// The tag at the start of `s` (which begins with `<`): its name, in small letters with a `/` before it when it closes, and its length.
fn tag(s: &str) -> Option<(String, usize)> {
    let end = s.find('>')?;
    let inside = &s[1..end];
    // A time inside a line of a WebVTT file: when the word after it is said.
    if inside.starts_with(|c: char| c.is_ascii_digit()) {
        return time(inside)
            .is_some_and(|(_, rest)| rest.is_empty())
            .then(|| (String::new(), end + 1));
    }
    let (slash, name) = match inside.strip_prefix('/') {
        Some(n) => ("/", n),
        None => ("", inside),
    };
    let to = name
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(name.len());
    let rest = &name[to..];
    let name = name[..to].to_ascii_lowercase();
    let ends = rest.is_empty() || rest.starts_with([' ', '\t', '\n', '.', '/']);
    (ends && TAGS.contains(&name.as_str())).then(|| (format!("{slash}{name}"), end + 1))
}

/// The letter an entity at the start of `s` (which begins with `&`) stands for, and its length.
fn entity(s: &str) -> Option<(char, usize)> {
    let end = s.char_indices().take(12).find(|(_, c)| *c == ';')?.0;
    let name = &s[1..end];
    let c = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{a0}',
        "lrm" => '\u{200e}',
        "rlm" => '\u{200f}',
        _ => {
            let n = name.strip_prefix('#')?;
            let n = match n.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(n).filter(|c| !c.is_control())?
        }
    };
    Some((c, end + 1))
}

/// The words of a line without tags, entities, control characters and empty lines.
fn said(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut s = raw;
    while let Some(c) = s.chars().next() {
        if c == '<'
            && let Some((name, len)) = tag(s)
        {
            s = &s[len..];
            if name == "br" {
                out.push('\n');
            } else if name == "rt" {
                // How the letters before it are read aloud: small above them there, nothing for a caption.
                let end = ["</rt>", "</ruby>"].iter().filter_map(|e| s.find(e)).min();
                s = &s[end.unwrap_or(s.len())..];
            }
            continue;
        }
        if s.starts_with("{\\")
            && let Some(end) = s.find('}')
        {
            s = &s[end + 1..];
            continue;
        }
        if s.starts_with("\\N") {
            out.push('\n');
            s = &s[2..];
            continue;
        }
        if c == '&'
            && let Some((c, len)) = entity(s)
        {
            out.push(c);
            s = &s[len..];
            continue;
        }
        if c == '\t' {
            out.push(' ');
        } else if c == '\n' || !(c.is_control() || c == '\u{feff}') {
            out.push(c);
        }
        s = &s[c.len_utf8()..];
    }
    let lines: Vec<&str> = out
        .split('\n')
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    lines.join("\n")
}

fn frame(ms: i64, fps: f64) -> i64 {
    (ms as f64 * fps / 1000.0).round() as i64
}

/// The caption lines `cues` become, in order: those without words, and those too short to have a frame, are left out.
pub fn subtitle_lines(cues: &[Cue], fps: f64) -> Vec<SubtitleLine> {
    let mut cues: Vec<Cue> = cues
        .iter()
        .filter(|c| !c.text.is_empty())
        .cloned()
        .collect();
    cues.sort_by_key(|c| c.start);
    for i in 0..cues.len() {
        let start = cues[i].start;
        let next = cues[i + 1..].iter().map(|c| c.start).find(|s| *s > start);
        if cues[i].end <= start {
            cues[i].end = (start + UNSAID_MS).min(next.unwrap_or(i64::MAX));
        }
        if let Some(n) = cues.get(i + 1).map(|n| (n.start, n.end))
            && n.0 > start
            && n.1 >= cues[i].end
            && (1..=SLIP_MS).contains(&(cues[i].end - n.0))
        {
            cues[i].end = n.0;
        }
    }
    cues.into_iter()
        .map(|c| SubtitleLine {
            start: frame(c.start, fps),
            end: frame(c.end, fps),
            text: c.text,
        })
        .filter(|l| l.end > l.start)
        .collect()
}

/// `lines` (in order) shared out so that none lies over another: the first list is one track's, and so on.
pub fn subtitle_tracks(lines: Vec<SubtitleLine>) -> Vec<Vec<SubtitleLine>> {
    let mut out: Vec<Vec<SubtitleLine>> = vec![];
    for l in lines {
        let free = |t: &&mut Vec<SubtitleLine>| t.last().is_none_or(|x| x.end <= l.start);
        match out.iter_mut().find(free) {
            Some(t) => t.push(l),
            None => out.push(vec![l]),
        }
    }
    out
}

fn stamp(ms: i64, point: char) -> String {
    let (s, ms) = (ms / 1000, ms % 1000);
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    format!("{h:02}:{m:02}:{s:02}{point}{ms:03}")
}

/// The file for `lines`, by time. Lines without words are not in it, and a caption's empty lines neither: an empty line
/// ends a caption in both formats.
pub fn write_subtitles(lines: &[SubtitleLine], fps: f64, format: SubtitleFormat) -> String {
    let ms = |f: i64| (f.max(0) as f64 * 1000.0 / fps).round() as i64;
    let mut lines: Vec<(&SubtitleLine, String)> = lines
        .iter()
        .map(|l| {
            let rows = l.text.lines().map(str::trim).filter(|r| !r.is_empty());
            (l, rows.collect::<Vec<_>>().join("\n"))
        })
        .filter(|(l, text)| !text.is_empty() && l.end > l.start)
        .collect();
    lines.sort_by_key(|(l, _)| l.start);
    let mut out = String::new();
    if format == SubtitleFormat::Vtt {
        out.push_str("WEBVTT\n\n");
    }
    for (n, (l, text)) in lines.iter().enumerate() {
        let (start, end) = (ms(l.start), ms(l.end));
        match format {
            SubtitleFormat::Srt => {
                let (a, b) = (stamp(start, ','), stamp(end, ','));
                out.push_str(&format!("{}\n{a} --> {b}\n{text}\n\n", n + 1));
            }
            SubtitleFormat::Vtt => {
                let (a, b) = (stamp(start, '.'), stamp(end, '.'));
                let text = text
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                out.push_str(&format!("{a} --> {b}\n{text}\n\n"));
            }
        }
    }
    match format {
        // As every program that made the format writes it.
        SubtitleFormat::Srt => out.replace('\n', "\r\n"),
        SubtitleFormat::Vtt => out,
    }
}
