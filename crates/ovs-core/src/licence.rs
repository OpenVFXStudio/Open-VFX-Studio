//! One table for what a Hugging Face licence means to OVS: commercial use fine, non-commercial, or "check the
//! licence", and whether the licence asks for credit. Used by add-on cards, the store's badges and the render warning.

use serde::{Deserialize, Serialize};

use crate::models::recipe::Recipe;

/// What a licence allows. Ordered strictest first: `NonCommercial < Check < Commercial`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Use {
    NonCommercial,
    Check,
    Commercial,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    #[serde(rename = "use")]
    pub use_: Use,
    /// The licence asks for attribution (every `cc-by*`).
    pub credit: bool,
}

const COMMERCIAL: [&str; 17] = [
    "apache-2.0",
    "mit",
    "bsd",
    "bsd-2-clause",
    "bsd-3-clause",
    "isc",
    "cc0-1.0",
    "unlicense",
    "openrail",
    "openrail++",
    "creativeml-openrail-m",
    "bigscience-openrail-m",
    "cc-by-2.0",
    "cc-by-3.0",
    "cc-by-4.0",
    "cc-by-sa-3.0",
    "cc-by-sa-4.0",
];

fn is_nc(s: &str) -> bool {
    s.contains("-nc") || s.contains("noncommercial") || s.contains("non-commercial")
}

/// The label for a card's `license` id and `license_name` (both optional, case ignored).
pub fn label(license: Option<&str>, license_name: Option<&str>) -> Label {
    let id = license.map(|s| s.trim().to_lowercase());
    let name = license_name.map(|s| s.trim().to_lowercase());
    let credit = [&id, &name]
        .iter()
        .any(|s| s.as_deref().is_some_and(|s| s.starts_with("cc-by")));
    let nc = [&id, &name].iter().any(|s| s.as_deref().is_some_and(is_nc));
    let use_ = if nc {
        Use::NonCommercial
    } else if id.as_deref().is_some_and(|s| COMMERCIAL.contains(&s)) {
        Use::Commercial
    } else {
        Use::Check
    };
    Label { use_, credit }
}

/// The strictest of several labels (an empty set is commercial, no credit); credit if any asks for it.
pub fn strictest<I: IntoIterator<Item = Label>>(labels: I) -> Label {
    labels.into_iter().fold(
        Label {
            use_: Use::Commercial,
            credit: false,
        },
        |a, b| Label {
            use_: a.use_.min(b.use_),
            credit: a.credit || b.credit,
        },
    )
}

/// A recipe's label. `commercial: true` is Commercial; `commercial: false` follows the licence but never reads
/// Commercial (a contradiction reads as Check).
pub fn recipe_label(r: &Recipe) -> Label {
    let l = label(Some(&r.license), r.license_name.as_deref());
    let use_ = if r.commercial {
        Use::Commercial
    } else {
        l.use_.min(Use::Check)
    };
    Label {
        use_,
        credit: l.credit,
    }
}

/// Why a licence is not plainly commercial, for the render warning: `bfl` (needs a commercial licence from Black
/// Forest Labs), `nc` (other non-commercial), `unknown` (check the licence); `None` when commercial.
pub fn why(license: Option<&str>, license_name: Option<&str>) -> Option<&'static str> {
    match label(license, license_name).use_ {
        Use::Commercial => None,
        Use::Check => Some("unknown"),
        Use::NonCommercial => {
            let bfl = [license, license_name]
                .iter()
                .any(|s| s.is_some_and(|s| s.to_lowercase().contains("flux-1-dev-non-commercial")));
            Some(if bfl { "bfl" } else { "nc" })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(id: Option<&str>, name: Option<&str>) -> (Use, bool) {
        let x = label(id, name);
        (x.use_, x.credit)
    }

    #[test]
    fn labels_follow_the_table() {
        for id in [
            "apache-2.0",
            "mit",
            "bsd",
            "bsd-2-clause",
            "bsd-3-clause",
            "isc",
            "cc0-1.0",
            "unlicense",
            "openrail",
            "openrail++",
            "creativeml-openrail-m",
            "bigscience-openrail-m",
        ] {
            assert_eq!(l(Some(id), None), (Use::Commercial, false), "{id}");
        }
        for id in [
            "cc-by-2.0",
            "cc-by-3.0",
            "cc-by-4.0",
            "cc-by-sa-3.0",
            "cc-by-sa-4.0",
        ] {
            assert_eq!(l(Some(id), None), (Use::Commercial, true), "{id}");
        }
        assert_eq!(l(Some("cc-by-nc-sa-4.0"), None), (Use::NonCommercial, true));
        assert_eq!(l(Some("cc-by-nc-4.0"), None), (Use::NonCommercial, true));
        assert_eq!(
            l(Some("other"), Some("flux-1-dev-non-commercial-license")),
            (Use::NonCommercial, false)
        );
        assert_eq!(l(Some("other"), Some("qwen-research")), (Use::Check, false));
        assert_eq!(l(None, None), (Use::Check, false));
        assert_eq!(l(Some("unknown"), None), (Use::Check, false));
        for id in ["llama3", "gemma", "agpl-3.0"] {
            assert_eq!(l(Some(id), None), (Use::Check, false), "{id}");
        }
        assert_eq!(l(Some("Apache-2.0"), None), (Use::Commercial, false));
    }

    #[test]
    fn credit_only_for_cc_by() {
        assert!(label(Some("CC-BY-4.0"), None).credit);
        assert!(!label(Some("cc0-1.0"), None).credit);
        assert!(!label(Some("mit"), None).credit);
    }

    #[test]
    fn strictest_wins() {
        let c = Label {
            use_: Use::Commercial,
            credit: false,
        };
        let k = Label {
            use_: Use::Check,
            credit: false,
        };
        let cc = Label {
            use_: Use::Commercial,
            credit: true,
        };
        let nc = Label {
            use_: Use::NonCommercial,
            credit: false,
        };
        assert_eq!(strictest([c, k]).use_, Use::Check);
        let s = strictest([cc, nc]);
        assert_eq!((s.use_, s.credit), (Use::NonCommercial, true));
        assert_eq!(strictest([]), c);
    }

    fn recipe(license: &str, commercial: bool) -> Recipe {
        serde_json::from_value(serde_json::json!({
            "id": "r", "name": "R", "kind": "image", "license": license, "commercial": commercial, "vramGb": 1,
            "diskGb": 1, "python": {"packages": []}, "inputs": [], "output": "image",
        }))
        .unwrap()
    }

    #[test]
    fn recipe_label_never_upgrades_a_false_commercial() {
        assert_eq!(recipe_label(&recipe("Apache-2.0", false)).use_, Use::Check);
        assert_eq!(
            recipe_label(&recipe("cc-by-nc-4.0", false)).use_,
            Use::NonCommercial
        );
        assert_eq!(recipe_label(&recipe("other", true)).use_, Use::Commercial);
        let mut flux = recipe("other", false);
        flux.license_name = Some("flux-1-dev-non-commercial-license".into());
        assert_eq!(recipe_label(&flux).use_, Use::NonCommercial);
        assert!(recipe_label(&recipe("cc-by-4.0", true)).credit);
    }

    #[test]
    fn why_codes() {
        assert_eq!(
            why(Some("other"), Some("flux-1-dev-non-commercial-license")),
            Some("bfl")
        );
        assert_eq!(why(Some("cc-by-nc-4.0"), None), Some("nc"));
        assert_eq!(why(None, None), Some("unknown"));
        assert_eq!(why(Some("mit"), None), None);
    }

    #[test]
    fn serde_shape() {
        let j = serde_json::to_value(label(Some("cc-by-nc-4.0"), None)).unwrap();
        assert_eq!(
            j,
            serde_json::json!({"use": "nonCommercial", "credit": true})
        );
    }
}
