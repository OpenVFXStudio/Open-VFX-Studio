//! conformance/captions/words.json (written from packages/project/src/caption-words.ts) against the Rust twin.
use ovs_project::CaptionWord;
use ovs_project::caption_words::{cut_words, even_words, retext, split_words, word_pieces};
use serde_json::{Value, json};

fn words(v: &Value) -> Vec<CaptionWord> {
    let word = |w: &Value| CaptionWord {
        text: w[0].as_str().unwrap().into(),
        start: w[1].as_i64().unwrap(),
        end: w[2].as_i64().unwrap(),
    };
    v.as_array().unwrap().iter().map(word).collect()
}

fn short(ws: &[CaptionWord]) -> Value {
    let word = |w: &CaptionWord| json!([w.text, w.start, w.end]);
    ws.iter().map(word).collect()
}

#[test]
fn the_words_of_a_caption() {
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../conformance/captions/words.json"
    );
    let cases: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let mut wrong = vec![];
    let mut check = |kind: &str, run: &dyn Fn(&Value) -> (Value, Value)| {
        let list = cases[kind].as_array().unwrap();
        assert!(!list.is_empty());
        for c in list {
            let (got, want) = run(c);
            if got != want {
                wrong.push(format!("{kind} {c}\n  got {got}"));
            }
        }
    };
    let n = |v: &Value| v.as_i64().unwrap();
    let text = |c: &Value| c["text"].as_str().unwrap().to_string();
    check("pieces", &|c| {
        (json!(word_pieces(&text(c))), c["pieces"].clone())
    });
    check("even", &|c| {
        let got = even_words(&text(c), n(&c["duration"]));
        (json!(got.map(|w| short(&w))), c["words"].clone())
    });
    check("retexts", &|c| {
        let got = retext(&words(&c["words"]), &text(c), n(&c["duration"]));
        (json!(got.map(|w| short(&w))), c["to"].clone())
    });
    check("splits", &|c| {
        let got = split_words(&words(&c["words"]), n(&c["at"]));
        let got = got.map(|(a, b)| [a, b].map(|(t, w)| json!([t, short(&w)])));
        (json!(got), c["to"].clone())
    });
    check("cuts", &|c| {
        let got = cut_words(&words(&c["words"]), n(&c["from"]), n(&c["to"]));
        (short(&got), c["left"].clone())
    });
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
