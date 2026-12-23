//! The makers' documents of a model, whole ([`ovs_core::models::documents`]): what is listed, what is given, and what notes
//! say of the reading behind them.
use std::io;
use std::sync::Arc;

use ovs_core::agent_install::Fetch;
use serde_json::{Value, json};

use crate::agent_models::{ScriptedEngine, core_with};
use crate::common::Core;

const EXAMPLE: &str = "A red fox runs across the deep snow at dawn, slow dolly in.";

struct Hub;

impl Fetch for Hub {
    fn get(&self, url: &str) -> io::Result<Vec<u8>> {
        let file = |f: &str| json!({ "rfilename": f, "size": 100 });
        let repo = |id: &str, base: Value, files: &[&str]| {
            let files: Vec<Value> = files.iter().map(|f| file(f)).collect();
            json!({ "id": id, "sha": "abc", "cardData": { "base_model": base }, "siblings": files })
                .to_string()
        };
        let card =
            "Code: https://github.com/Org/Model\n".to_string() + &"A line about it.\n".repeat(1500);
        Ok(match url {
            "https://huggingface.co/api/models/small/model-fp8?blobs=true" => {
                repo("small/model-fp8", json!("Org/Model"), &["README.md", "model.safetensors"])
            }
            "https://huggingface.co/api/models/Org/Model?blobs=true" => {
                repo("Org/Model", json!([]), &["README.md", "docs/PROMPT_GUIDE_en.md", "docs/PROMPT_GUIDE_zh.md"])
            }
            "https://huggingface.co/small/model-fp8/raw/main/README.md" => "FP8 of Org/Model.".into(),
            "https://huggingface.co/Org/Model/raw/main/README.md" => card,
            "https://huggingface.co/Org/Model/raw/main/docs/PROMPT_GUIDE_en.md" => format!("# Guide\n> {EXAMPLE}\n"),
            "https://api.github.com/repos/Org/Model/git/trees/HEAD?recursive=1" => json!({ "tree": [
                { "path": "README.md", "type": "blob", "size": 9 }, { "path": "docs", "type": "tree" },
                { "path": "docs/PROMPT_GUIDE_en.md", "type": "blob", "size": 9 },
                { "path": "examples/README.md", "type": "blob", "size": 9 },
            ] })
            .to_string(),
            _ => return Err(io::Error::other(format!("404 {url}"))),
        }
        .into_bytes())
    }
}

async fn read(core: &Core, url: &str, part: usize) -> Value {
    let url: String = url.bytes().map(|b| format!("%{b:02X}")).collect();
    let r = core
        .get(&format!("/api/models/documents/text?url={url}&part={part}"))
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

#[tokio::test(flavor = "multi_thread")]
async fn notes_are_whole_when_the_documents_were() {
    let (core, models) = core_with(ScriptedEngine::new(), Arc::new(Hub)).await;
    let list = core
        .get("/api/models/documents?repo=small%2Fmodel-fp8")
        .await
        .json();
    let docs = list["documents"].as_array().unwrap();
    let hf = "https://huggingface.co/Org/Model/raw/main";
    let got: Vec<(&str, bool)> = docs
        .iter()
        .map(|d| (d["url"].as_str().unwrap(), d["needed"].as_bool().unwrap()))
        .collect();
    assert_eq!(
        got,
        [
            (
                "https://huggingface.co/small/model-fp8/raw/main/README.md",
                true
            ),
            (&*format!("{hf}/README.md"), true),
            (&*format!("{hf}/docs/PROMPT_GUIDE_en.md"), true),
            (
                "https://raw.githubusercontent.com/Org/Model/HEAD/README.md",
                false
            ),
        ],
        "{list}"
    );
    // The card is long: its parts together are its text.
    let card = got[1].0;
    let one = read(&core, card, 1).await;
    assert_eq!((&one["parts"], &one["left"]), (&json!(2), &json!([2])));

    let notes = |p: &str| {
        let n =
            json!({ "prompting": "Say the camera.", "examples": [{ "inputs": { "prompt": p } }] });
        ovs_core::models::notes::patched(None, &n, &["prompt"]).unwrap()
    };
    let (n, odd) = models
        .check_notes(
            Some("small/model-fp8"),
            notes("Nobody wrote this long prompt, never."),
        )
        .await;
    let missing = json!(n.checked.unwrap())["missing"].clone();
    assert_eq!(
        missing[1],
        json!({ "url": card, "parts": [2] }),
        "{missing}"
    );
    assert_eq!((missing.as_array().unwrap().len(), odd.len()), (3, 0));

    read(&core, card, 2).await;
    for url in [got[0].0, got[2].0] {
        read(&core, url, 1).await;
    }
    let (n, odd) = models
        .check_notes(
            Some("small/model-fp8"),
            notes("Nobody wrote this long prompt, never."),
        )
        .await;
    assert_eq!(
        (
            json!(n.checked.unwrap())["whole"].as_array().unwrap().len(),
            odd
        ),
        (3, vec![0])
    );
    let (_, odd) = models
        .check_notes(Some("small/model-fp8"), notes(EXAMPLE))
        .await;
    assert!(odd.is_empty());

    let r = core.get("/api/models/documents/text?url=https%3A%2F%2Fexample.com%2Fa%2Fb%2Fraw%2Fmain%2FREADME.md").await;
    assert_eq!(r.status, 400);
    assert!(
        r.text().contains("huggingface.co and GitHub only"),
        "{}",
        r.text()
    );
}
