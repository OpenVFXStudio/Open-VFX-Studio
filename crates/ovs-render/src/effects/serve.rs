//! What an effect worker's page is served (stage 3 Task 7), under the scene origin through the scene sandbox
//! (`scene/sandbox.rs`: only project files, the internet through the scene proxy, nothing local):
//! - the effect host at [`EFFECT_HOST_URL`]: its config (`window.__OVS_EFFECT_HOST__`: socket mode, the pump's URL with
//!   the token, each page's URL and settings, the hold timeout) before `effect-host.js`;
//! - each effect page at its own project path (a folder effect: its `index.html`, so relative URLs resolve in the
//!   folder), with `__OVS_CONFIG__` and `effect-runtime.js` first in its head and the scene libraries' import map.
//!
//! The host loads every page in a sandboxed iframe (an opaque origin), so what a page loads itself comes from another
//! origin: the sandbox answers project files and libraries with `Access-Control-Allow-Origin: *`.
use crate::scene::bundle::escape_script;
use crate::scene::sandbox::SCENE_LIBS_URL;
use crate::scene::{SCENE_ASSET_BASE, SCENE_ORIGIN, effect_page_with_head, import_map};
use serde_json::{Value, json};

/// Where the effect host page is served; a project file cannot shadow it.
pub const EFFECT_HOST_URL: &str = "http://ovs-scene.invalid/__ovs__/effect-host.html";

/// The URL an effect page is served at: its project path under the scene origin (`rel` the page's file: a folder
/// effect's `index.html`), escaped as a URL path (spaces, Korean).
pub fn effect_page_url(rel: &str) -> String {
    let mut u = url::Url::parse(SCENE_ORIGIN).expect("the scene origin is a URL");
    u.set_path(&format!("/{}", rel.trim_start_matches('/')));
    u.to_string()
}

/// JSON that is safe inside a `<script>` element: `<` written as `<`, so no string in it can close the element.
fn script_json(v: &Value) -> String {
    v.to_string().replace('<', "\\u003c")
}

/// The host page: its config on the window, then the host script.
pub(crate) fn host_html(host_js: &str, config: &Value) -> String {
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><script>window.__OVS_EFFECT_HOST__={}</script>\
         <script>{}</script></head><body></body></html>",
        script_json(config),
        escape_script(host_js.trim_end())
    )
}

/// What an effect page reads before its own scripts: the frame size and rate, the hold timeout, where `ovs.asset`
/// points.
pub(crate) fn page_config(w: u32, h: u32, fps: f64, hold_ms: u64) -> Value {
    json!({
        "width": w,
        "height": h,
        "fps": fps,
        "holdTimeoutMs": hold_ms,
    })
}

/// An effect page as served: after its header, first in its head the config, the effect runtime and the libraries'
/// import map (never before the doctype).
pub(crate) fn effect_page_html(page: &str, runtime_js: &str, config: &Value) -> String {
    let head = format!(
        "<script>globalThis.__OVS_CONFIG__={};globalThis.__OVS_ASSET_BASE__={}</script><script>{}</script>",
        script_json(config),
        script_json(&json!(SCENE_ASSET_BASE)),
        escape_script(runtime_js.trim_end())
    );
    effect_page_with_head(page, &[&head, &import_map(SCENE_LIBS_URL, "")])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_urls_escape_spaces_and_korean() {
        assert_eq!(
            effect_page_url("effects/글리치 효과.html"),
            "http://ovs-scene.invalid/effects/%EA%B8%80%EB%A6%AC%EC%B9%98%20%ED%9A%A8%EA%B3%BC.html"
        );
        assert_eq!(
            effect_page_url("effects/glow/index.html"),
            "http://ovs-scene.invalid/effects/glow/index.html"
        );
    }

    #[test]
    fn the_runtime_comes_first_and_cannot_be_closed_early() {
        let page = "<!-- ovs-effect: {} -->\n<!doctype html>\n<html><head><title>x</title></head><body></body></html>";
        let cfg = json!({"note": "</script><b>"});
        let html = effect_page_html(page, "var a = '</script>';", &cfg);
        assert!(
            html.starts_with("<!-- ovs-effect: {} -->\n<!doctype html>"),
            "{html}"
        );
        let config = html.find("__OVS_CONFIG__").unwrap();
        let runtime = html.find("var a").unwrap();
        let map = html.find("importmap").unwrap();
        let title = html.find("<title>").unwrap();
        assert!(config < runtime && runtime < map && map < title, "{html}");
        assert!(!html.contains("'</script>'"), "{html}");
        assert!(!html.contains("</script><b>"), "{html}");
        let host = host_html("x('</script>')", &cfg);
        assert_eq!(host.matches("</script>").count(), 2, "{host}");
    }
    /// The header is split off as the header parser reads it (a byte order mark and spaces before it), so a `<head>` or
    /// `<html` written in its about is not taken for the page's: what OVS puts in goes into the page's own head.
    #[test]
    fn the_runtime_goes_after_the_header_whatever_it_says() {
        for lead in ["", "\u{feff}", "\u{feff}  \t"] {
            let page = format!(
                "{lead}<!-- ovs-effect: {{\"title\":\"T\",\"about\":\"Puts <head> and <html lang=ko> in.\",\"settings\":[]}} -->\n<!doctype html>\n<html><head><title>x</title></head><body></body></html>"
            );
            let html = effect_page_html(&page, "var a = 1;", &json!({}));
            let header_end = html.find("-->").unwrap();
            let config = html.find("__OVS_CONFIG__").unwrap();
            let head = html.rfind("<head>").unwrap();
            let title = html.find("<title>").unwrap();
            assert!(
                header_end < head && head < config && config < title,
                "{lead:?}: {html}"
            );
            assert!(
                html.starts_with(&format!("{lead}<!-- ovs-effect:")),
                "{html}"
            );
        }
    }
}
