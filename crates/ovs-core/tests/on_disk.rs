//! Files that hold someone's work reach the disk before they get their name (`ovs_disk`), and nobody forgets it: a
//! write or a rename in the code that keeps files goes through `ovs_disk`, or says why it need not.
use std::path::{Path, PathBuf};

use crate::common;
use common::*;
use ovs_disk::watch::Watch;
use serde_json::json;

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            sources(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// `// Not flushed: <why>` within the three lines above (or on the line) is the reason. What `ovs-media` and
/// `ovs-render` make goes through `with_temp_output`, which flushes; the rest there is scratch of one render.
#[test]
fn every_write_goes_through_ovs_disk_or_says_why_not() {
    let mut files = Vec::new();
    for c in ["ovs-core", "ovs-project", "ovs-mcp", "ovs-tools", "ovs"] {
        sources(&repo_root().join("crates").join(c).join("src"), &mut files);
    }
    let mut bare = Vec::new();
    for f in files {
        let text = std::fs::read_to_string(&f).unwrap();
        // Unit tests are at the end of a file.
        let code = text.split("#[cfg(test)]\nmod tests").next().unwrap();
        let code = code.split("#[cfg(test)]\r\nmod tests").next().unwrap();
        let lines: Vec<&str> = code.lines().collect();
        for (i, l) in lines.iter().enumerate() {
            let writes = [
                "fs::write(",
                "fs::rename(",
                "File::create(",
                ".append(true)",
                ".create_new(true)",
            ]
            .iter()
            .any(|w| l.contains(w));
            let why = lines[i.saturating_sub(3)..=i]
                .iter()
                .any(|l| l.contains("Not flushed: ") || l.contains("Flushed: "));
            if writes && !why && !l.trim_start().starts_with("//") {
                bare.push(format!("{}:{}: {}", f.display(), i + 1, l.trim()));
            }
        }
    }
    assert!(bare.is_empty(), "\n{}", bare.join("\n"));
}

/// What the routes keep in OVS's home and in the project.
#[tokio::test(flavor = "multi_thread")]
async fn what_the_person_made_is_flushed_before_it_gets_its_name() {
    let core = Core::boot().await;
    let (dir, _, _) = core.with_project().await;
    let home = core.home.path().to_path_buf();
    let (h, p) = (Watch::below(&home), Watch::below(&dir));
    let r = core
        .api(
            "PUT",
            "/api/settings",
            Some(json!({ "developerMode": true })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(
        h.flushed_then_renamed(&home.join("settings.json")),
        "{:?}",
        h.steps()
    );
    let r = core.post("/api/project/open", json!({ "dir": dir })).await;
    assert_eq!(r.status, 200, "{}", r.text());
    until("recent.json", || {
        h.flushed_then_renamed(&home.join("recent.json"))
    })
    .await;
    let r = core
        .post(
            "/api/scenes",
            json!({ "path": "scenes/title.html", "source": "<h1>제목</h1>" }),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(
        p.steps().iter().any(
            |s| matches!(s, ovs_disk::watch::Step::Rename { to, .. } if to.ends_with("title.html"))
        ),
        "{:?}",
        p.steps()
    );
}
