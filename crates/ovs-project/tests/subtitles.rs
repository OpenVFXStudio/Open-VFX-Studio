//! Subtitle files as people have them, read and written.
use ovs_project::subtitles::{
    Cue, SubtitleFormat, SubtitleLine, read_subtitles, subtitle_lines, subtitle_tracks,
    write_subtitles,
};

fn cues(text: &str) -> Vec<(i64, i64, String)> {
    let of = |c: Cue| (c.start, c.end, c.text);
    read_subtitles(text).into_iter().map(of).collect()
}

fn want(list: &[(i64, i64, &str)]) -> Vec<(i64, i64, String)> {
    list.iter()
        .map(|(a, b, t)| (*a, *b, t.to_string()))
        .collect()
}

fn line(start: i64, end: i64, text: &str) -> SubtitleLine {
    SubtitleLine {
        start,
        end,
        text: text.into(),
    }
}

fn shown(list: &[(i64, i64, &str)], fps: f64) -> Vec<SubtitleLine> {
    let of = |(start, end, text): &(i64, i64, &str)| Cue {
        start: *start,
        end: *end,
        text: text.to_string(),
    };
    subtitle_lines(&list.iter().map(of).collect::<Vec<_>>(), fps)
}

#[test]
fn a_plain_file_however_its_lines_end() {
    let srt = "1\n00:00:01,000 --> 00:00:02,500\nHello\nthere\n\n2\n01:00:03,040 --> 01:00:04,000\n안녕하세요\n";
    let all = want(&[
        (1000, 2500, "Hello\nthere"),
        (3_603_040, 3_604_000, "안녕하세요"),
    ]);
    assert_eq!(cues(srt), all);
    assert_eq!(cues(&srt.replace('\n', "\r\n")), all);
    assert_eq!(cues(&srt.replace('\n', "\r")), all);
    assert_eq!(cues(&format!("\u{feff}\r\n{srt}")), all);
}

#[test]
fn times_as_people_and_tools_write_them() {
    let one = |t: &str| cues(&format!("{t}\nx\n")).first().map(|c| (c.0, c.1));
    for t in [
        "00:00:01,500 --> 00:00:02,000",
        "00:00:01.500 --> 00:00:02.000",
        "0:00:01,5 --> 0:00:02",
        "00:01.500 --> 00:02.000 align:start position:10%",
        "00:00:01,500-->00:00:02,000",
        "00:00:01,500 -> 00:00:02,000  X1:100 X2:200 Y1:10 Y2:20",
        "00: 00: 01, 500 -> 00: 00: 02, 000",
        "00：00：01，500 --> 00：00：02，000",
        "00:00:01:500 --> 00:00:02:000",
    ] {
        assert_eq!(one(t), Some((1500, 2000)), "{t}");
    }
    assert_eq!(one("-00:00:01,000 --> 00:00:02,000"), Some((0, 2000)));
    assert_eq!(
        one("100:00:00,000 --> 100:00:01,000"),
        Some((360_000_000, 360_001_000))
    );
    for t in [
        "a --> b",
        "1 --> 2",
        "00:00:01,000 00:00:02,000",
        "x 00:00:01,000 --> 00:00:02,000",
    ] {
        assert_eq!(one(t), None, "{t}");
    }
    // Absurdly big: no time, and nothing breaks.
    assert_eq!(
        one("99999999999999999:00:00 --> 99999999999999999:00:01"),
        None
    );
}

#[test]
fn numbers_may_be_missing_or_wrong_and_lines_run_together() {
    let two = want(&[(1000, 2000, "One"), (3000, 4000, "Two")]);
    let (a, b) = (
        "00:00:01,000 --> 00:00:02,000",
        "00:00:03,000 --> 00:00:04,000",
    );
    assert_eq!(cues(&format!("{a}\nOne\n\n{b}\nTwo")), two);
    assert_eq!(cues(&format!("7\n{a}\nOne\n\n7\n{b}\nTwo\n\n\n\n")), two);
    assert_eq!(cues(&format!("1\n{a}\nOne\n2\n{b}\nTwo\n")), two);
    assert_eq!(cues(&format!("1\n\n{a}\n\nOne\n\n2\n\n{b}\n\nTwo\n")), two);
    assert_eq!(
        cues(&format!("1\n{a}\n2\n{b}\nTwo\n")),
        want(&[(1000, 2000, ""), (3000, 4000, "Two")])
    );
    // A number that is said stays.
    let said = want(&[(1000, 2000, "1984"), (3000, 4000, "42")]);
    assert_eq!(cues(&format!("1\n{a}\n1984\n\n2\n{b}\n42\n")), said);
    assert_eq!(cues(&format!("{a}\n1984\n\n{b}\n42\n")), said);
    assert_eq!(cues(&format!("1\n{a}\n1984\n2\n{b}\n42")), said);
    // An empty line in the middle of what is said.
    assert_eq!(
        cues(&format!("1\n{a}\nOne\n\nmore\n\n2\n{b}\nTwo"))[0].2,
        "One\nmore"
    );
}

#[test]
fn tags_and_entities_are_not_said() {
    let said = |t: &str| {
        cues(&format!("00:01.000 --> 00:02.000\n{t}\n"))[0]
            .2
            .clone()
    };
    assert_eq!(
        said("<i>Hi</i> <B>you</B><font color=\"#fff\">!</font>"),
        "Hi you!"
    );
    assert_eq!(said("{\\an8}Up here\\Nand below"), "Up here\nand below");
    assert_eq!(said("<v Anna Lee>Hi <c.yellow.big>you</c>"), "Hi you");
    assert_eq!(said("one<00:00:01.500><c> two</c>"), "one two");
    assert_eq!(said("a<br/>b"), "a\nb");
    assert_eq!(said("<ruby>漢<rt>かん</rt>字<rt>じ</rt></ruby>"), "漢字");
    assert_eq!(
        said("Tom &amp; Jerry &lt;3 &#39;ok&#x27; &hearts; R&D"),
        "Tom & Jerry <3 'ok' &hearts; R&D"
    );
    assert_eq!(
        said("I <3 you, a < b > c, <Batman>, <in>"),
        "I <3 you, a < b > c, <Batman>, <in>"
    );
    assert_eq!(said("<i>open {x} <"), "open {x} <");
    assert_eq!(said("<i></i>"), "");
    assert_eq!(said("a\u{0}b\tc"), "ab c");
}

#[test]
fn a_webvtt_file_with_all_it_may_hold() {
    let vtt = "WEBVTT - some title\nKind: captions\n\nSTYLE\n::cue { color: red }\n\nNOTE\n00:00:09.000 --> 00:00:10.000\nnot said\n\n\
               REGION\nid:a\n\nintro\n00:01.000 --> 00:02.000 line:0 align:start\nOne\n\n12\n01:00:03.000 --> 01:00:04.000\nTwo\nlines\n\nNOTES are said\n";
    let all = want(&[(1000, 2000, "One"), (3_603_000, 3_604_000, "Two\nlines")]);
    assert_eq!(cues(vtt), all);
    assert_eq!(cues(&format!("\u{feff}{}", vtt.replace('\n', "\r\n"))), all);
    assert_eq!(
        cues("WEBVTT\n00:01.000 --> 00:02.000\nOne"),
        want(&[(1000, 2000, "One")])
    );
}

#[test]
fn what_is_no_subtitle_file_has_no_lines() {
    for t in [
        "",
        "\u{feff}",
        "WEBVTT",
        "Hello\n\nthere",
        "{0}{25}Hello",
        "[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,x",
    ] {
        assert_eq!(cues(t), [], "{t:?}");
    }
}

#[test]
fn lines_are_mended_and_put_in_order() {
    assert_eq!(
        shown(
            &[(3000, 4000, "b"), (1000, 2000, "a"), (5000, 6000, "")],
            30.0
        ),
        [line(30, 60, "a"), line(90, 120, "b")]
    );
    // No end: two seconds, or as long as there is until the next.
    assert_eq!(
        shown(&[(1000, 1000, "a"), (2000, 500, "b"), (9000, 0, "c")], 30.0),
        [line(30, 60, "a"), line(60, 120, "b"), line(270, 330, "c")]
    );
    // A slip of the maker's, and an overlap that is meant.
    assert_eq!(
        shown(
            &[(0, 1100, "a"), (1000, 2000, "b"), (1500, 3000, "c")],
            30.0
        ),
        [line(0, 30, "a"), line(30, 60, "b"), line(45, 90, "c")]
    );
    // YouTube's own files have lines of a hundredth of a second between the others.
    assert_eq!(
        shown(
            &[(0, 1000, "a"), (1000, 1010, "a"), (1010, 2000, "b")],
            30.0
        ),
        [line(0, 30, "a"), line(30, 60, "b")]
    );
}

#[test]
fn lines_over_each_other_go_to_more_tracks() {
    let l = vec![
        line(0, 30, "a"),
        line(10, 50, "b"),
        line(30, 60, "c"),
        line(40, 45, "d"),
        line(70, 80, "e"),
    ];
    let t = subtitle_tracks(l.clone());
    assert_eq!(
        t,
        [
            vec![l[0].clone(), l[2].clone(), l[4].clone()],
            vec![l[1].clone()],
            vec![l[3].clone()]
        ]
    );
    assert!(subtitle_tracks(vec![]).is_empty());
}

#[test]
fn written_as_the_formats_say() {
    let l = [
        line(90, 120, "Tom & <b>\n\nJerry "),
        line(0, 45, "안녕"),
        line(130, 140, " \n"),
    ];
    assert_eq!(
        write_subtitles(&l, 30.0, SubtitleFormat::Srt),
        "1\r\n00:00:00,000 --> 00:00:01,500\r\n안녕\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\nTom & <b>\r\nJerry\r\n\r\n"
    );
    assert_eq!(
        write_subtitles(&l, 30.0, SubtitleFormat::Vtt),
        "WEBVTT\n\n00:00:00.000 --> 00:00:01.500\n안녕\n\n00:00:03.000 --> 00:00:04.000\nTom &amp; &lt;b&gt;\nJerry\n\n"
    );
    assert_eq!(write_subtitles(&[], 30.0, SubtitleFormat::Srt), "");
    assert_eq!(
        write_subtitles(&[], 30.0, SubtitleFormat::Vtt),
        "WEBVTT\n\n"
    );
}

#[test]
fn times_come_back_to_the_frame() {
    for fps in [
        23.976,
        24000.0 / 1001.0,
        24.0,
        25.0,
        29.97,
        30.0,
        50.0,
        59.94,
        60.0,
        120.0,
        240.0,
    ] {
        // One after another, single frames too, and one over them, up to three hours in.
        for from in [0, 1, 999, (fps * 10_800.0) as i64] {
            let mut lines: Vec<SubtitleLine> = vec![];
            let mut at = from;
            for n in 0..400 {
                let len = [1, 2, 3, 7, 30, 61][n % 6];
                lines.push(line(at, at + len, &format!("line {n}")));
                at += len + [0, 0, 1, 5][n % 4];
            }
            for f in [SubtitleFormat::Srt, SubtitleFormat::Vtt] {
                let back = subtitle_lines(&read_subtitles(&write_subtitles(&lines, fps, f)), fps);
                assert_eq!(back, lines, "{fps} {f:?}");
            }
        }
        let over = [
            line(0, 300, "a"),
            line(100, 200, "b"),
            line(150, 400, "1\n2"),
        ];
        let back = write_subtitles(&over, fps, SubtitleFormat::Srt);
        assert_eq!(subtitle_lines(&read_subtitles(&back), fps), over, "{fps}");
    }
}
