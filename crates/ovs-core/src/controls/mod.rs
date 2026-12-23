//! Control pictures (Open-VFX-Studio-dev plans/2026-12-10-model-engine-stage-2d-control-editor.md, Decisions 1, 2, 6):
//! the kinds of picture a ControlNet or IP-Adapter takes as a guide, which shipped recipes detect them, and which
//! installed add-on serves a kind for a family.
pub mod image;
pub mod make;
pub mod routes;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::models::Models;
use crate::models::addons::{Addon, AddonKind, AddonSupport, controlnet_pairs, fits};
use crate::models::family::Family;

/// What a guide picture is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ControlKind {
    Pose,
    Depth,
    /// Canny edges.
    Edges,
    /// Soft, scribble-like edges.
    Softedge,
    /// Surface normals (from the depth map).
    Normal,
    /// The picture itself, for an IP-Adapter.
    Reference,
}

/// The recipes that make a map of `kind`, the default first. Edges and soft edges need no model, and a reference is
/// the picture itself. Normals come from the depth model.
pub fn detectors(kind: ControlKind) -> &'static [&'static str] {
    match kind {
        ControlKind::Pose => &["vitpose", "dwpose"],
        ControlKind::Depth | ControlKind::Normal => &["depth-anything-v2-small"],
        ControlKind::Edges | ControlKind::Softedge | ControlKind::Reference => &[],
    }
}

/// Whether recipe `id` is one of the detectors above: it makes control maps (`make_control_map`), not media, so
/// `generate` refuses it and the models list marks it `controlDetector`.
pub fn is_detector(id: &str) -> bool {
    [ControlKind::Pose, ControlKind::Depth]
        .iter()
        .any(|k| detectors(*k).contains(&id))
}

/// The settings a map of `kind` is made with unless the user changes them.
pub fn default_settings(kind: ControlKind) -> Value {
    match kind {
        ControlKind::Edges => json!({"low": 100, "high": 200}),
        ControlKind::Softedge => json!({"strength": 0.5}),
        _ => json!({}),
    }
}

/// The control-mode names of a union ControlNet that stand for `kind`, best first (lowercase).
fn mode_names(kind: ControlKind) -> &'static [&'static str] {
    match kind {
        ControlKind::Pose => &["openpose", "pose"],
        ControlKind::Depth => &["depth"],
        ControlKind::Edges => &["canny"],
        ControlKind::Softedge => &["scribble", "soft edge", "softedge", "hed"],
        ControlKind::Normal => &["normal"],
        ControlKind::Reference => &[],
    }
}

/// Words in a single-kind ControlNet's id, name or class that say what it takes.
fn single_words(kind: ControlKind) -> &'static [&'static str] {
    match kind {
        ControlKind::Pose => &["openpose", "-pose", "_pose", " pose"],
        ControlKind::Depth => &["depth"],
        ControlKind::Edges => &["canny"],
        ControlKind::Softedge => &["scribble", "softedge", "soft-edge", "soft edge"],
        ControlKind::Normal => &["normal"],
        ControlKind::Reference => &[],
    }
}

const SINGLE_KINDS: [ControlKind; 5] = [
    ControlKind::Pose,
    ControlKind::Depth,
    ControlKind::Edges,
    ControlKind::Softedge,
    ControlKind::Normal,
];

/// The mode of a union ControlNet that takes `kind`, in the entry's own spelling.
pub fn mode_for(addon: &Addon, kind: ControlKind) -> Option<String> {
    let modes = addon.modes.as_ref()?;
    mode_names(kind).iter().find_map(|name| {
        modes
            .iter()
            .find(|m| m.trim().eq_ignore_ascii_case(name))
            .cloned()
    })
}

/// Whether `addon` takes a guide of `kind` (Decision 6): an IP-Adapter takes the reference; a ControlNet whose
/// `modes` include the kind's mode; a single-kind ControlNet whose id, name or class says the kind; one that
/// only calls itself a union takes pose, depth, edges and soft edges. A union by its class (`…UnionModel`) that names no
/// `modes` takes none: it cannot run without one.
pub fn serves(addon: &Addon, kind: ControlKind) -> bool {
    match (addon.kind, kind) {
        (AddonKind::Ipadapter, ControlKind::Reference) => true,
        (AddonKind::Controlnet, k) if k != ControlKind::Reference => {
            if addon.modes.as_ref().is_some_and(|m| !m.is_empty()) {
                return mode_for(addon, kind).is_some();
            }
            // A union-class ControlNet needs a mode to run, and this one names none: generate refuses it.
            if addon
                .class
                .as_deref()
                .is_some_and(|c| c.ends_with("UnionModel"))
            {
                return false;
            }
            let text = format!(
                "{} {} {}",
                addon.id,
                addon.name,
                addon.class.as_deref().unwrap_or("")
            )
            .to_lowercase();
            let says = |k: ControlKind| single_words(k).iter().any(|w| text.contains(w));
            if SINGLE_KINDS.iter().any(|k| says(*k)) {
                return says(kind);
            }
            let union = text.contains("union");
            union
                && matches!(
                    kind,
                    ControlKind::Pose
                        | ControlKind::Depth
                        | ControlKind::Edges
                        | ControlKind::Softedge
                )
        }
        _ => false,
    }
}

/// Whether `a` can guide `family`'s generations with a picture of `kind`: it serves the kind, fits the family, its
/// pipeline can be built, and it is not blocked.
fn guides(
    m: &Models,
    family: &Family,
    support: &AddonSupport,
    a: &Addon,
    kind: ControlKind,
) -> bool {
    serves(a, kind)
        && fits(a, support).is_ok()
        && (a.kind != AddonKind::Controlnet
            || a.class
                .as_deref()
                .is_none_or(|c| controlnet_pairs(family.pipeline.as_deref(), c)))
        && m.addon_is_blocked(a).is_none()
}

/// The installed add-on that guides `family`'s generations with a picture of `kind`: it fits the family, is not
/// blocked, its pipeline can be built, and it serves the kind. A verified one comes first, then installed order.
pub fn guide_addon(m: &Models, family: &Family, kind: ControlKind) -> Option<Addon> {
    let support = m.addon_support(family);
    let mut found: Vec<Addon> = m
        .installed_addons()
        .into_iter()
        .filter(|a| guides(m, family, &support, a, kind))
        .collect();
    // A stable sort keeps the installed order within each group.
    found.sort_by_key(|a| a.source != crate::models::addons::AddonSource::Verified);
    found.into_iter().next()
}

const GUIDE_KINDS: [ControlKind; 6] = [
    ControlKind::Pose,
    ControlKind::Depth,
    ControlKind::Edges,
    ControlKind::Softedge,
    ControlKind::Normal,
    ControlKind::Reference,
];

/// `GET /api/controls/guides`: for each kind, the add-on that serves it for `family` (`{addon, name, kind, label,
/// mode?}`, or null), and under `install` the verified add-on, not installed yet, that would serve a kind that has
/// none (`{id, name, repo?}`), and `family` (the id install_addon takes). A family that takes no ControlNet nor IP-Adapter
/// gets nulls.
pub fn guides_for(m: &Models, family: Option<&Family>) -> Value {
    let mut out = serde_json::Map::new();
    let mut install = serde_json::Map::new();
    let have = m.installed_addons();
    for kind in GUIDE_KINDS {
        let key = serde_json::to_value(kind)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        let Some(family) = family else {
            out.insert(key, Value::Null);
            continue;
        };
        match guide_addon(m, family, kind) {
            Some(a) => {
                let mut v = json!({
                    "addon": a.id, "name": a.name, "kind": a.kind,
                    "label": crate::licence::label(Some(&a.licence), a.licence_name.as_deref()),
                });
                if a.modes.as_ref().is_some_and(|x| !x.is_empty())
                    && let Some(mode) = mode_for(&a, kind)
                {
                    v["mode"] = json!(mode);
                }
                out.insert(key, v);
            }
            None => {
                out.insert(key.clone(), Value::Null);
                let support = m.addon_support(family);
                if let Some(a) = m.verified_addons().into_iter().find(|a| {
                    !a.adult
                        && !have.iter().any(|h| h.id == a.id)
                        && guides(m, family, &support, a, kind)
                }) {
                    let mut v = json!({"id": a.id, "name": a.name});
                    if let Some(r) = &a.repo {
                        v["repo"] = json!(r);
                    }
                    install.insert(key, v);
                }
            }
        }
    }
    out.insert("install".into(), Value::Object(install));
    // The family an add-on is installed for (install_addon's `family`).
    if let Some(f) = family {
        out.insert("family".into(), json!(f.id));
    }
    Value::Object(out)
}
