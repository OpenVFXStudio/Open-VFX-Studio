//! Tells the studio when a scene or effect file of the open project changes on disk, however it changed:
//! `write_scene` or `write_effect`, an agent's own file tools, a text editor. Each change under `scenes/` is a `scene`
//! event (`src`, `version`), so the preview reloads that scene (a folder scene's file reloads the folder's scene,
//! `store.ts`); each change under `effects/` an `effect` event (`path`, `version`), so a preview running that effect
//! reloads it. The render needs no event: its cache keys on the scene's content and checks the files it loaded
//! (`ovs-render`'s `render_scene`), and on each effect page's content.
//!
//! The `scenes/` and `effects/` folders are polled (sizes and modification times, every [`INTERVAL`]) rather than
//! watched with OS notifications: they hold a few small text files, polling needs no new dependency, and it sees
//! files replaced by a rename (how editors and `write_scene` save) and folders that report changes late (synced or
//! network drives).
//! A file's `version` comes from its path, size and modification time, so `write_scene` and the poll name the same
//! version for one write and the preview reloads once.
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::events::CoreEvent;
use crate::service::ProjectService;

/// How often `scenes/` and `effects/` are looked at.
pub const INTERVAL: Duration = Duration::from_millis(500);

/// The version of a scene or effect file as it is on disk now (`rel`: project-relative, `scenes/…` or `effects/…`);
/// `None` when it is gone.
pub fn version_of(project: &Path, rel: &str) -> Option<String> {
    let stamp = ovs_render::scene::file_stamp(&project.join(rel))?;
    Some(version(rel, &stamp))
}

fn version(rel: &str, stamp: &str) -> String {
    ovs_render::scene::sha(&[rel.as_bytes(), stamp.as_bytes()])[..16].to_string()
}

/// Every file under `<project>/scenes/` and `<project>/effects/` (project-relative, `/`-separated) with its stamp;
/// `node_modules` and temporary files and folders (`write_scene`'s, `write_effect`'s, an effect copy's) left out.
/// Blocking.
fn scan(project: &Path) -> BTreeMap<String, String> {
    fn walk(dir: &Path, rel: &str, out: &mut BTreeMap<String, String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            let r = format!("{rel}/{name}");
            match e.file_type() {
                Ok(_) if name.ends_with(".tmp") => {}
                Ok(t) if t.is_dir() => {
                    if name != "node_modules" {
                        walk(&path, &r, out);
                    }
                }
                Ok(_) => {
                    if let Some(s) = ovs_render::scene::file_stamp(&path) {
                        out.insert(r, s);
                    }
                }
                Err(_) => {}
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(&project.join("scenes"), "scenes", &mut out);
    walk(&project.join("effects"), "effects", &mut out);
    out
}

/// The event of a change of file `rel`: `effect` under `effects/`, else `scene`.
fn event(rel: &str, version: String) -> CoreEvent {
    if rel.starts_with("effects/") {
        CoreEvent::Effect {
            path: rel.to_string(),
            version,
        }
    } else {
        CoreEvent::Scene {
            src: rel.to_string(),
            version,
        }
    }
}

/// The events between two looks at `scenes/` and `effects/`: files added or changed, and files gone.
fn changes(before: &BTreeMap<String, String>, now: &BTreeMap<String, String>) -> Vec<CoreEvent> {
    let mut out = Vec::new();
    for (rel, stamp) in now {
        if before.get(rel) != Some(stamp) {
            out.push(event(rel, version(rel, stamp)));
        }
    }
    for rel in before.keys().filter(|r| !now.contains_key(*r)) {
        out.push(event(rel, version(rel, "gone")));
    }
    out
}

/// Polls the open project's `scenes/` and `effects/` until `stop` (or the service is dropped). The first look at a
/// project (when it opens) only notes what is there.
pub fn start(svc: &Arc<ProjectService>, stop: CancellationToken) {
    let svc = Arc::downgrade(svc);
    tokio::spawn(async move {
        let mut seen: Option<(std::path::PathBuf, BTreeMap<String, String>)> = None;
        loop {
            tokio::select! {
                () = stop.cancelled() => break,
                () = tokio::time::sleep(INTERVAL) => {}
            }
            let Some(dir) = svc.upgrade().map(|s| s.dir()) else {
                break;
            };
            let Some(dir) = dir else {
                seen = None;
                continue;
            };
            let d = dir.clone();
            let Ok(now) = tokio::task::spawn_blocking(move || scan(&d)).await else {
                continue;
            };
            if let Some((was, before)) = &seen
                && *was == dir
            {
                let Some(s) = svc.upgrade() else { break };
                // Still the same project (it may have changed while scanning): else the next look starts over.
                if s.dir().as_deref() == Some(dir.as_path()) {
                    for e in changes(before, &now) {
                        s.emit(&e);
                    }
                }
            }
            seen = Some((dir, now));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(v: &[(&str, &str)]) -> BTreeMap<String, String> {
        v.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    fn srcs(e: &[CoreEvent]) -> Vec<String> {
        e.iter()
            .map(|e| match e {
                CoreEvent::Scene { src, .. } => src.clone(),
                _ => unreachable!(),
            })
            .collect()
    }

    #[test]
    fn added_changed_and_gone_files_are_changes_and_the_rest_not() {
        let before = map(&[
            ("scenes/a.html", "1:1"),
            ("scenes/b/index.html", "1:1"),
            ("scenes/c.tsx", "2:2"),
        ]);
        let now = map(&[
            ("scenes/a.html", "1:1"),
            ("scenes/b/index.html", "1:2"),
            ("scenes/d.html", "3:3"),
        ]);
        assert_eq!(
            srcs(&changes(&before, &now)),
            ["scenes/b/index.html", "scenes/d.html", "scenes/c.tsx"]
        );
        assert!(changes(&now, &now).is_empty());
    }

    #[test]
    fn a_version_depends_on_the_path_and_the_stamp() {
        assert_eq!(
            version("scenes/a.html", "1:1"),
            version("scenes/a.html", "1:1")
        );
        assert_ne!(
            version("scenes/a.html", "1:1"),
            version("scenes/a.html", "1:2")
        );
        assert_ne!(
            version("scenes/a.html", "1:1"),
            version("scenes/b.html", "1:1")
        );
    }

    #[test]
    fn the_scan_leaves_out_node_modules_and_temporary_files() {
        let t =
            std::env::temp_dir().join(format!("ovs-scene-watch-{}", crate::jobs::random_uuid()));
        let s = t.join("scenes");
        std::fs::create_dir_all(s.join("x").join("node_modules")).unwrap();
        std::fs::write(s.join("x").join("index.html"), "a").unwrap();
        std::fs::write(s.join("x").join("node_modules").join("m.js"), "b").unwrap();
        std::fs::write(s.join("y.html.1.2.3.tmp"), "c").unwrap();
        std::fs::write(s.join("내 장면.html"), "d").unwrap();
        let found: Vec<String> = scan(&t).into_keys().collect();
        assert_eq!(found, ["scenes/x/index.html", "scenes/내 장면.html"]);
        assert_eq!(
            version_of(&t, "scenes/x/index.html"),
            Some(version(
                "scenes/x/index.html",
                &scan(&t)["scenes/x/index.html"]
            ))
        );
        assert_eq!(version_of(&t, "scenes/none.html"), None);
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn effect_files_are_scanned_and_their_changes_are_effect_events() {
        let t =
            std::env::temp_dir().join(format!("ovs-effect-watch-{}", crate::jobs::random_uuid()));
        let fx = t.join("effects");
        std::fs::create_dir_all(fx.join("물결")).unwrap();
        std::fs::create_dir_all(fx.join(".copy-1.tmp")).unwrap();
        std::fs::write(fx.join("글리치 효과.html"), "a").unwrap();
        std::fs::write(fx.join("물결").join("index.html"), "b").unwrap();
        std::fs::write(fx.join(".copy-1.tmp").join("index.html"), "c").unwrap();
        let found: Vec<String> = scan(&t).into_keys().collect();
        assert_eq!(
            found,
            ["effects/글리치 효과.html", "effects/물결/index.html"]
        );
        let before = map(&[("effects/a.html", "1:1"), ("scenes/s.html", "1:1")]);
        let now = map(&[("effects/a.html", "1:2"), ("scenes/s.html", "1:2")]);
        let e = changes(&before, &now);
        assert!(
            matches!(&e[0], CoreEvent::Effect { path, version: v } if path == "effects/a.html" && *v == version("effects/a.html", "1:2"))
        );
        assert!(matches!(&e[1], CoreEvent::Scene { src, .. } if src == "scenes/s.html"));
        let _ = std::fs::remove_dir_all(&t);
    }
}
