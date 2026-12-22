//! Motion graphics 2, goal 6: the agent guide's examples are scene files in `playbooks/scenes/` (a file, or a folder
//! with its index.html), and every one renders: no scene error, not blank, and the same frames on one page as on
//! three. An example that breaks fails the build.
use ovs_render::scene::{SceneBrowser, SceneRenderReq, render_scene};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

struct Example {
    /// As add_scene takes it: `scenes/<name>`.
    src: String,
    path: PathBuf,
    meta: Value,
}

/// The JSON after `ovs-example:` on the example's first line (`<!-- … -->` or `// …`).
fn meta_of(file: &Path) -> Value {
    let text = std::fs::read_to_string(file).unwrap();
    let first = text.lines().next().unwrap_or_default();
    let json = first
        .split_once("ovs-example:")
        .unwrap_or_else(|| panic!("{} has no ovs-example line", file.display()))
        .1
        .trim()
        .trim_end_matches("-->")
        .trim();
    serde_json::from_str(json).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

fn examples() -> Vec<Example> {
    let dir = repo_root().join("playbooks/scenes");
    let mut out = Vec::new();
    for e in std::fs::read_dir(&dir).unwrap() {
        let path = e.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let main = if path.is_dir() {
            path.join("index.html")
        } else {
            path.clone()
        };
        out.push(Example {
            src: format!("scenes/{name}"),
            meta: meta_of(&main),
            path,
        });
    }
    out.sort_by(|a, b| a.src.cmp(&b.src));
    out
}

#[test]
fn every_example_says_what_it_shows_and_how_long_it_runs() {
    let all = examples();
    assert!(all.len() >= 18, "{} examples", all.len());
    for e in &all {
        assert!(
            e.meta["title"].as_str().is_some_and(|t| !t.is_empty()),
            "{}",
            e.src
        );
        assert!(
            e.meta["about"].as_str().is_some_and(|t| t.len() > 20),
            "{}",
            e.src
        );
        assert!(
            e.meta["durationSec"].as_f64().is_some_and(|d| d > 0.0),
            "{}",
            e.src
        );
        assert!(e.meta["props"].is_object(), "{}", e.src);
        // A scene that mentions OVS's page protocol would skip the runtime the guide teaches.
        let text = if e.path.is_dir() {
            std::fs::read_to_string(e.path.join("index.html")).unwrap()
        } else {
            std::fs::read_to_string(&e.path).unwrap()
        };
        assert!(!text.contains("__ovs"), "{}", e.src);
    }
    let kinds: Vec<&str> = all
        .iter()
        .map(|e| {
            if e.path.is_dir() {
                "folder"
            } else if e.src.ends_with(".tsx") {
                "react"
            } else {
                "html"
            }
        })
        .collect();
    for k in ["folder", "react", "html"] {
        assert!(kinds.contains(&k), "no {k} example");
    }
}

/// The Claude Code skill is the agent guide with the skill's header.
#[test]
fn the_skill_is_the_agent_guide() {
    let guide = std::fs::read_to_string(repo_root().join("playbooks/AGENTS.md"))
        .unwrap()
        .replace("\r\n", "\n");
    let skill = std::fs::read_to_string(repo_root().join("playbooks/claude/ovs-editor/SKILL.md"))
        .unwrap()
        .replace("\r\n", "\n");
    let body = skill
        .strip_prefix("---\n")
        .and_then(|s| s.split_once("\n---\n"))
        .expect("front matter")
        .1;
    assert_eq!(body.trim_start(), guide);
}

fn copy_into(src: &Path, dest: &Path) {
    if src.is_dir() {
        std::fs::create_dir_all(dest).unwrap();
        for e in std::fs::read_dir(src).unwrap() {
            let e = e.unwrap();
            copy_into(&e.path(), &dest.join(e.file_name()));
        }
    } else {
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::copy(src, dest).unwrap();
    }
}

fn rgba_all(file: &Path) -> Vec<u8> {
    Command::new(ovs_media::ffmpeg_path().unwrap())
        .args(["-v", "error", "-i"])
        .arg(file)
        .args(["-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"])
        .output()
        .unwrap()
        .stdout
}

/// More than one colour: something is drawn.
fn drawn(frame: &[u8]) -> bool {
    let first = &frame[..4];
    frame.chunks(4).any(|p| p != first)
}

const FPS: f64 = 10.0;
const OUT: (u32, u32) = (320, 180);

fn prerequisites() {
    let runtime = repo_root().join("packages/scene/dist/scene-runtime.js");
    assert!(
        runtime.is_file(),
        "scene runtime missing: run `pnpm --filter @ovs/scene build`"
    );
    ovs_media::ffmpeg_path().expect("ffmpeg not found: set OVS_FFMPEG");
}

/// The frame in the middle of every example, in one browser. (Every frame, on one page and on three:
/// [`release_every_example_is_the_same_on_one_page_or_three`].)
#[tokio::test(flavor = "multi_thread")]
async fn every_example_draws_something_in_its_middle() {
    prerequisites();
    let browser = Arc::new(SceneBrowser::launch_gpu(false).await.unwrap());
    let tmp = std::env::temp_dir().join(format!(
        "ovs-examples-{}-{:08x}",
        std::process::id(),
        fastrand::u32(..)
    ));
    let mut failures = Vec::new();
    for e in examples() {
        let frames = (e.meta["durationSec"].as_f64().unwrap() * FPS).round() as u32;
        copy_into(&e.path, &tmp.join(&e.src));
        let mut r = SceneRenderReq::new(&tmp, &e.src, FPS, 1920, 1080, frames);
        (r.out_width, r.out_height) = OUT;
        (r.start_frame, r.frames) = (frames / 2, Some(1));
        r.props = e.meta["props"].clone();
        r.pages = Some(1);
        r.browser = Some(browser.clone());
        match render_scene(r).await {
            Ok(out) => {
                let px = rgba_all(&out.out_file);
                if px.len() != (OUT.0 * OUT.1 * 4) as usize || !drawn(&px) {
                    failures.push(format!("{}: blank ({} bytes)", e.src, px.len()));
                }
            }
            Err(err) => failures.push(format!("{}: {err}", e.src)),
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "release: every frame of every example, twice"]
async fn release_every_example_is_the_same_on_one_page_or_three() {
    prerequisites();
    // WebGL on the CPU (SwiftShader): on the GPU a few pixels of a 3D frame can differ by one level between any two
    // renders (the GPU's own rounding), whatever the page count; this compares bit for bit.
    let browser = Arc::new(SceneBrowser::launch_gpu(false).await.unwrap());
    let tmp = std::env::temp_dir().join(format!(
        "ovs-examples-{}-{:08x}",
        std::process::id(),
        fastrand::u32(..)
    ));
    let mut failures = Vec::new();
    for e in examples() {
        let frames = (e.meta["durationSec"].as_f64().unwrap() * FPS).round() as u32;
        let mut outs = Vec::new();
        for pages in [1u32, 3] {
            // Separate projects: the render cache would otherwise hand the second render the first one's file.
            let proj = tmp.join(format!("{pages} 페이지"));
            copy_into(&e.path, &proj.join(&e.src));
            let mut r = SceneRenderReq::new(&proj, &e.src, FPS, 1920, 1080, frames);
            r.out_width = OUT.0;
            r.out_height = OUT.1;
            r.props = e.meta["props"].clone();
            r.pages = Some(pages);
            r.browser = Some(browser.clone());
            match render_scene(r).await {
                Ok(out) => {
                    // OVS_EXAMPLES_OUT=<dir> keeps each render to look at.
                    if let Some(d) = std::env::var_os("OVS_EXAMPLES_OUT").filter(|_| pages == 1) {
                        let name = e.src.trim_start_matches("scenes/").replace('.', "_");
                        let _ = std::fs::create_dir_all(&d);
                        let _ =
                            std::fs::copy(&out.out_file, Path::new(&d).join(format!("{name}.mov")));
                    }
                    outs.push(rgba_all(&out.out_file))
                }
                Err(err) => {
                    failures.push(format!("{} ({pages} pages): {err}", e.src));
                    break;
                }
            }
        }
        if outs.len() < 2 {
            continue;
        }
        let size = (OUT.0 * OUT.1 * 4) as usize;
        if outs[0].len() != size * frames as usize {
            failures.push(format!("{}: {} bytes of frames", e.src, outs[0].len()));
            continue;
        }
        for (what, f) in [("middle", frames / 2), ("last", frames - 1)] {
            let at = f as usize * size;
            if !drawn(&outs[0][at..at + size]) {
                failures.push(format!("{}: the {what} frame is blank", e.src));
            }
        }
        if outs[0] != outs[1] {
            let first = (0..frames as usize)
                .find(|&f| outs[0][f * size..(f + 1) * size] != outs[1][f * size..(f + 1) * size]);
            failures.push(format!(
                "{}: 1 page and 3 pages differ (first at frame {first:?})",
                e.src
            ));
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// The main guide names every topic file in playbooks/guide, and only those; each topic says what it covers.
#[test]
fn the_guide_index_matches_the_topic_files() {
    let guide = std::fs::read_to_string(repo_root().join("playbooks/AGENTS.md"))
        .unwrap()
        .replace("\r\n", "\n");
    let index = guide
        .split_once("## Guides\n")
        .expect("a Guides section")
        .1
        .split("\n## ")
        .next()
        .unwrap();
    let mut named: Vec<String> = index
        .lines()
        .filter_map(|l| l.strip_prefix("- `"))
        .filter_map(|l| l.split('`').next())
        .map(str::to_string)
        .collect();
    named.sort();
    let mut files: Vec<String> = std::fs::read_dir(repo_root().join("playbooks/guide"))
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            let text = std::fs::read_to_string(&p).unwrap();
            assert!(
                text.lines().next().unwrap_or("").contains("ovs-guide:"),
                "{} has no ovs-guide line",
                p.display()
            );
            p.file_stem().unwrap().to_string_lossy().into_owned()
        })
        .collect();
    files.sort();
    assert_eq!(named, files);
    assert!(guide.lines().count() < 160, "the main guide stays short");
}
