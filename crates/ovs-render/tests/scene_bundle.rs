//! Task 9: the scene bundler. Structure only (P4); mounting in Chrome is proven in Task 10. When `node` and the
//! scene package's jsdom are present, one extra test evaluates the page and checks all four React import forms (P23).
use ovs_render::scene::{SceneError, bundle_scene, resolve_esbuild, sha};
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

/// P24: never a silent skip when the prebuilt runtime is missing.
fn runtime_js() -> PathBuf {
    let p = repo_root().join("packages/scene/dist/scene-runtime.js");
    assert!(
        p.is_file(),
        "scene runtime not found at {}: run `pnpm --filter @ovs/scene build` first",
        p.display()
    );
    p
}

struct TempDir(PathBuf);
impl TempDir {
    fn new(name: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "ovs-t9-{}-{:08x}",
            std::process::id(),
            fastrand::u32(..)
        ));
        let p = p.join(name);
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
    fn path(&self) -> &Path {
        &self.0
    }
    fn write(&self, rel: &str, text: &str) {
        let f = self.0.join(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text).unwrap();
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0.parent().unwrap());
    }
}

const SCENE: &str = r#"import { useFrame } from '@ovs/scene'
import { label } from './lib/util'
import data from './lib/data.json'
import './style.css'

export const meta = { durationInFrames: 12, transparent: true }

export default function Scene() {
  const frame = useFrame()
  return <div className="t9">{label}-{data.n}-{frame}</div>
}
"#;

fn project(name: &str) -> TempDir {
    let t = TempDir::new(name);
    t.write("scenes/intro.tsx", SCENE);
    t.write(
        "scenes/lib/util.ts",
        "export const label: string = 'hello'\n",
    );
    t.write("scenes/lib/data.json", "{\"n\": 7}\n");
    t.write("scenes/style.css", ".t9 { color: red }\n");
    t
}

fn variants(p: &Path) -> Vec<String> {
    let s = p.to_string_lossy().to_string();
    vec![
        s.replace('\\', "/"),
        s.replace('/', "\\"),
        s.replace('\\', "\\\\"),
    ]
}

/// The page must not leak where this machine keeps things.
fn assert_no_machine_paths(html: &str, project_dir: &Path) {
    let mut paths = vec![project_dir.to_path_buf(), std::env::temp_dir(), repo_root()];
    for var in ["USERPROFILE", "HOME"] {
        if let Some(h) = std::env::var_os(var) {
            paths.push(PathBuf::from(h));
        }
    }
    for p in paths {
        for v in variants(&p) {
            if v.len() > 3 {
                assert!(!html.contains(&v), "bundle leaks the path {v}");
            }
        }
    }
}

fn maps_to_runtime(html: &str, spec: &str) -> bool {
    let quoted = serde_json::to_string(spec).unwrap();
    html.contains(&format!("__ovs_modules[{quoted}]"))
        || html.contains(&format!("__ovs_modules.{spec}"))
}

fn assert_common_structure(html: &str, runtime: &str) {
    assert!(html.starts_with("<!doctype html>"), "{}", &html[..80]);
    assert!(html.contains("</head>"));
    assert!(html.contains(r#"<div id="root"></div>"#));
    // The runtime is inlined verbatim (after </script escaping) before the scene.
    let runtime_escaped = runtime.replace("</script", "<\\/script");
    let at_runtime = html.find(runtime_escaped.trim()).expect("runtime inlined");
    let at_mount = html.rfind("mountScene").expect("mount call");
    assert!(at_mount > at_runtime + runtime_escaped.trim().len() - 1);
    assert!(html.contains("globalThis.__OVS_CONFIG__"));
    assert!(!html.contains("require("), "bundle must not call require(");
}

fn runtime_text() -> String {
    std::fs::read_to_string(runtime_js()).unwrap()
}

#[tokio::test]
async fn bundles_a_tsx_scene_with_local_ts_json_and_css_imports() {
    let t = project("proj");
    let b = bundle_scene(t.path(), "scenes/intro.tsx", &runtime_js())
        .await
        .unwrap();
    assert_common_structure(&b.html, &runtime_text());
    assert!(maps_to_runtime(&b.html, "@ovs/scene"));
    assert!(maps_to_runtime(&b.html, "react/jsx-runtime"));
    assert!(b.html.contains("hello"), "local ts import bundled");
    // CSS is inlined in the head.
    let head = &b.html[..b.html.find("</head>").unwrap()];
    assert!(
        head.contains("<style>") && head.contains("color:red"),
        "{head}"
    );
    assert_no_machine_paths(&b.html, t.path());
    assert_eq!(b.hash, sha(&[b.html.as_bytes()]));
    assert_eq!(b.hash.len(), 64);
}

#[tokio::test]
async fn react_default_import_maps_to_the_runtime() {
    let t = TempDir::new("p");
    t.write(
        "s.tsx",
        "import React from 'react'\nexport default function S() { return React.createElement('i', null, 'd') }\n",
    );
    let b = bundle_scene(t.path(), "s.tsx", &runtime_js())
        .await
        .unwrap();
    assert_common_structure(&b.html, &runtime_text());
    assert!(maps_to_runtime(&b.html, "react"));
    // Interop: the shim marks itself __esModule and exposes default = ns.default ?? ns.
    assert!(b.html.contains("__esModule"));
    assert!(
        b.html.contains(".default.createElement"),
        "default import goes through .default"
    );
}

/// People and agents write `import React` by habit; JSX does not need it, so nothing uses it and esbuild drops it.
#[tokio::test]
async fn an_allowed_import_nobody_uses_is_no_error() {
    let t = TempDir::new("p");
    t.write(
        "s.tsx",
        "import React from 'react'\nimport * as THREE from 'three'\nexport default function S() { return <i>x</i> }\n",
    );
    let b = bundle_scene(t.path(), "s.tsx", &runtime_js())
        .await
        .unwrap();
    assert_common_structure(&b.html, &runtime_text());
    // One a scene may not have is still named, used or not.
    t.write(
        "t.tsx",
        "import _ from 'lodash'\nexport default function S() { return <i>x</i> }\n",
    );
    let e = bundle_scene(t.path(), "t.tsx", &runtime_js())
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains("cannot import \"lodash\""), "{e}");
}

#[tokio::test]
async fn react_namespace_import_maps_to_the_runtime() {
    let t = TempDir::new("p");
    t.write(
        "s.tsx",
        "import * as React from 'react'\nexport default function S() { return React.createElement('i', null, 'n') }\n",
    );
    let b = bundle_scene(t.path(), "s.tsx", &runtime_js())
        .await
        .unwrap();
    assert_common_structure(&b.html, &runtime_text());
    assert!(maps_to_runtime(&b.html, "react"));
    assert!(b.html.contains(".createElement("));
}

#[tokio::test]
async fn react_named_imports_map_to_the_runtime() {
    let t = TempDir::new("p");
    t.write(
        "s.tsx",
        "import { useState, createElement } from 'react'\nimport { flushSync } from 'react-dom'\nimport { createRoot } from 'react-dom/client'\n\
         export default function S() { const [v] = useState('m'); return createElement('i', null, v + typeof flushSync + typeof createRoot) }\n",
    );
    let b = bundle_scene(t.path(), "s.tsx", &runtime_js())
        .await
        .unwrap();
    assert_common_structure(&b.html, &runtime_text());
    for spec in ["react", "react-dom", "react-dom/client"] {
        assert!(maps_to_runtime(&b.html, spec), "{spec}");
    }
    assert!(b.html.contains(".useState)("));
}

#[tokio::test]
async fn automatic_jsx_runtime_maps_to_the_runtime() {
    let t = TempDir::new("p");
    t.write("s.jsx", "export default function S() { return <i>j</i> }\n");
    let b = bundle_scene(t.path(), "s.jsx", &runtime_js())
        .await
        .unwrap();
    assert_common_structure(&b.html, &runtime_text());
    assert!(maps_to_runtime(&b.html, "react/jsx-runtime"));
    assert!(b.html.contains(".jsx)("));
    assert!(!maps_to_runtime(&b.html, "react"), "no classic runtime");
}

/// Motion graphics 2, goal 4: a package installed in the project is bundled into the scene.
#[tokio::test]
async fn a_package_installed_in_the_project_is_bundled() {
    let t = TempDir::new("p");
    t.write(
        "scenes/s.tsx",
        "import x from 'tiny-pkg'
export default function S() { return <i>{x}</i> }
",
    );
    t.write(
        "node_modules/tiny-pkg/package.json",
        "{\"name\":\"tiny-pkg\",\"main\":\"i.js\"}",
    );
    t.write(
        "node_modules/tiny-pkg/i.js",
        "module.exports = 'TINY_PKG_OK'",
    );
    let b = bundle_scene(t.path(), "scenes/s.tsx", &runtime_js())
        .await
        .unwrap();
    assert!(b.html.contains("TINY_PKG_OK"));
    assert_no_machine_paths(&b.html, t.path());
}

/// A missing package names itself, the importer, and how to install it (Review Focus 5).
#[tokio::test]
async fn a_missing_package_says_how_to_install_it() {
    let t = TempDir::new("p");
    t.write(
        "scenes/s.tsx",
        "import x from 'left-pad-xyz'
export default function S() { return <i>{String(x)}</i> }
",
    );
    let e = bundle_scene(t.path(), "scenes/s.tsx", &runtime_js())
        .await
        .unwrap_err();
    let SceneError::Bundle(msg) = &e else {
        panic!("{e:?}")
    };
    assert!(msg.contains("\"left-pad-xyz\""), "{msg}");
    assert!(msg.contains("scenes/s.tsx"), "{msg}");
    assert!(msg.contains("install_scene_package"), "{msg}");
}

/// The checked libraries need no install; a project's own copy wins over OVS's.
#[tokio::test]
async fn a_checked_library_needs_no_install_and_the_projects_own_copy_wins() {
    let t = TempDir::new("p");
    t.write(
        "scenes/s.tsx",
        "import { REVISION } from 'three'
export default function S() { return <i>{REVISION}</i> }
",
    );
    let shipped = bundle_scene(t.path(), "scenes/s.tsx", &runtime_js())
        .await
        .unwrap();
    let rev: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            repo_root().join("packages/scene/node_modules/three/package.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let rev = rev["version"]
        .as_str()
        .unwrap()
        .split('.')
        .nth(1)
        .unwrap()
        .to_string();
    assert!(
        shipped.html.contains(&format!("\"{rev}\"")),
        "OVS's three is bundled"
    );
    t.write(
        "node_modules/three/package.json",
        "{\"name\":\"three\",\"main\":\"i.js\"}",
    );
    t.write(
        "node_modules/three/i.js",
        "exports.REVISION = 'PROJECT_THREE'",
    );
    let own = bundle_scene(t.path(), "scenes/s.tsx", &runtime_js())
        .await
        .unwrap();
    assert!(own.html.contains("PROJECT_THREE"));
    assert_ne!(own.hash, shipped.hash);
}

/// node_modules above the project folder are not the project's: refused.
#[tokio::test]
async fn a_package_above_the_project_folder_is_refused() {
    let root = TempDir::new("outer");
    root.write(
        "node_modules/up-pkg/package.json",
        "{\"name\":\"up-pkg\",\"main\":\"i.js\"}",
    );
    root.write("node_modules/up-pkg/i.js", "module.exports = 'UP'");
    root.write(
        "proj/scenes/s.tsx",
        "import x from 'up-pkg'
export default function S() { return <i>{x}</i> }
",
    );
    let e = bundle_scene(&root.path().join("proj"), "scenes/s.tsx", &runtime_js())
        .await
        .unwrap_err();
    let msg = e.to_string();
    assert!(
        msg.contains("up-pkg") && msg.contains("outside the project"),
        "{msg}"
    );
}

#[tokio::test]
async fn a_nested_bare_import_names_the_nested_file() {
    let t = TempDir::new("p");
    t.write(
        "s.tsx",
        "import { a } from './lib/a'\nexport default function S() { return <i>{a}</i> }\n",
    );
    t.write(
        "lib/a.ts",
        "import fs from 'fs'\nexport const a = String(fs)\n",
    );
    let e = bundle_scene(t.path(), "s.tsx", &runtime_js())
        .await
        .unwrap_err();
    let msg = e.to_string();
    assert!(msg.contains("lib/a.ts") && msg.contains("\"fs\""), "{msg}");
}

#[tokio::test]
async fn an_import_escaping_the_project_is_an_error() {
    let root = TempDir::new("outer");
    root.write("outside.ts", "export const o = 1\n");
    root.write(
        "a/proj/scenes/s.tsx",
        "import { o } from '../../outside.ts'\nexport default function S() { return <i>{o}</i> }\n",
    );
    // '../../outside.ts' from <root>/a/proj/scenes resolves to <root>/a/outside.ts: put it there too.
    root.write("a/outside.ts", "export const o = 1\n");
    let proj = root.path().join("a/proj");
    let e = bundle_scene(&proj, "scenes/s.tsx", &runtime_js())
        .await
        .unwrap_err();
    let SceneError::Bundle(msg) = &e else {
        panic!("{e:?}")
    };
    assert!(msg.contains("../../outside.ts"), "{msg}");
    assert!(msg.contains("scenes/s.tsx"), "{msg}");
    assert_no_machine_paths(msg, &proj);
}

#[tokio::test]
async fn an_unresolvable_relative_import_is_an_error_naming_it() {
    let t = TempDir::new("p");
    t.write(
        "s.tsx",
        "import { o } from './nope'\nexport default function S() { return <i>{o}</i> }\n",
    );
    let msg = bundle_scene(t.path(), "s.tsx", &runtime_js())
        .await
        .unwrap_err()
        .to_string();
    assert!(msg.contains("./nope") && msg.contains("s.tsx"), "{msg}");
}

#[tokio::test]
async fn a_syntax_error_is_a_bundle_error_with_the_file() {
    let t = TempDir::new("p");
    t.write("s.tsx", "export default function S( { return <i/> }\n");
    let e = bundle_scene(t.path(), "s.tsx", &runtime_js())
        .await
        .unwrap_err();
    assert!(
        matches!(&e, SceneError::Bundle(m) if m.contains("s.tsx")),
        "{e:?}"
    );
}

#[tokio::test]
async fn a_scene_path_outside_the_project_is_an_error() {
    let root = TempDir::new("outer");
    root.write("x.tsx", "export default function S() { return null }\n");
    std::fs::create_dir_all(root.path().join("proj")).unwrap();
    let e = bundle_scene(&root.path().join("proj"), "../x.tsx", &runtime_js())
        .await
        .unwrap_err();
    assert!(
        matches!(&e, SceneError::Bundle(m) if m.contains("../x.tsx")),
        "{e:?}"
    );
}

#[tokio::test]
async fn hash_is_stable_across_runs_and_changes_when_any_imported_file_changes() {
    let t = project("proj");
    let rt = runtime_js();
    let a = bundle_scene(t.path(), "scenes/intro.tsx", &rt)
        .await
        .unwrap();
    let b = bundle_scene(t.path(), "scenes/intro.tsx", &rt)
        .await
        .unwrap();
    assert_eq!(a.hash, b.hash);
    assert_eq!(a.html, b.html);

    let mut seen = vec![a.hash.clone()];
    for (rel, text) in [
        (
            "scenes/lib/util.ts",
            "export const label: string = 'changed'\n",
        ),
        ("scenes/lib/data.json", "{\"n\": 8}\n"),
        ("scenes/style.css", ".t9 { color: blue }\n"),
    ] {
        t.write(rel, text);
        let c = bundle_scene(t.path(), "scenes/intro.tsx", &rt)
            .await
            .unwrap();
        assert!(
            !seen.contains(&c.hash),
            "hash did not change after editing {rel}"
        );
        seen.push(c.hash);
    }
}

#[tokio::test]
async fn same_scene_in_two_project_dirs_has_the_same_hash() {
    let a = project("one");
    let b = project("two two");
    let rt = runtime_js();
    let x = bundle_scene(a.path(), "scenes/intro.tsx", &rt)
        .await
        .unwrap();
    let y = bundle_scene(b.path(), "scenes/intro.tsx", &rt)
        .await
        .unwrap();
    assert_eq!(x.hash, y.hash);
}

/// Review Focus 2: spaces and Korean characters in the project dir.
#[tokio::test]
async fn bundles_from_a_project_dir_with_spaces_and_korean() {
    let t = project("내 영상 프로젝트");
    t.write(
        "scenes/한글 장면.tsx",
        "import { label } from './lib/util'\nexport default function S() { return <i>{label}</i> }\n",
    );
    let rt = runtime_js();
    let b = bundle_scene(t.path(), "scenes/한글 장면.tsx", &rt)
        .await
        .unwrap();
    assert_common_structure(&b.html, &runtime_text());
    assert!(b.html.contains("hello"));
    assert_no_machine_paths(&b.html, t.path());
    let c = bundle_scene(t.path(), "scenes/intro.tsx", &rt)
        .await
        .unwrap();
    assert!(c.html.contains("color:red"));
}

#[tokio::test]
async fn an_html_scene_with_its_own_page_protocol_passes_through_unchanged() {
    let t = TempDir::new("p");
    let page =
        "<!doctype html><html><body><p>plain</p><script>window.__ovs = {}</script></body></html>";
    t.write("scenes/plain.html", page);
    let b = bundle_scene(t.path(), "scenes/plain.html", &runtime_js())
        .await
        .unwrap();
    assert_eq!(b.html, page);
    assert_eq!(b.hash, sha(&[page.as_bytes()]));
}

#[tokio::test]
async fn script_and_style_close_tags_are_escaped() {
    let t = TempDir::new("p");
    t.write(
        "s.tsx",
        "import './s.css'\nexport default function S() { return <i>{'</script><b>'}</i> }\n",
    );
    t.write("s.css", ".a::after { content: '</style></head>' }\n");
    let b = bundle_scene(t.path(), "s.tsx", &runtime_js())
        .await
        .unwrap();
    assert_eq!(
        b.html.matches("</script").count(),
        2,
        "only the two real closers"
    );
    assert_eq!(b.html.matches("</style").count(), 1);
    assert_eq!(b.html.matches("</head>").count(), 1);
}

#[tokio::test]
async fn a_missing_runtime_is_an_error_naming_its_path() {
    let t = project("proj");
    let missing = t.path().join("no-runtime.js");
    let e = bundle_scene(t.path(), "scenes/intro.tsx", &missing)
        .await
        .unwrap_err();
    assert!(e.to_string().contains("no-runtime.js"), "{e}");
}

#[test]
fn esbuild_resolution_env_override_must_exist() {
    let e = resolve_esbuild(Some("C:/definitely/not/here/esbuild.exe"), &[]).unwrap_err();
    assert!(
        matches!(&e, SceneError::MissingTool { tool, .. } if tool == "esbuild"),
        "{e:?}"
    );
    assert!(e.to_string().contains("OVS_ESBUILD"), "{e}");
}

#[test]
fn esbuild_resolution_finds_the_workspace_binary_in_the_root() {
    let p = resolve_esbuild(None, &[repo_root()]).unwrap();
    assert!(p.is_file(), "{}", p.display());
    assert!(p.to_string_lossy().contains("@esbuild"), "{}", p.display());
}

/// The dev lookup probes the workspace root itself (and the node_modules inside it), never the folders above it: a
/// hoisted esbuild planted one level above the root is not used.
#[test]
fn esbuild_resolution_never_looks_above_the_workspace_root() {
    let t = TempDir::new("decoy");
    for pkg in [
        "win32-x64",
        "win32-arm64",
        "darwin-arm64",
        "darwin-x64",
        "linux-x64",
        "linux-arm64",
    ] {
        for bin in ["esbuild.exe", "bin/esbuild"] {
            t.write(&format!("node_modules/@esbuild/{pkg}/{bin}"), "decoy");
        }
    }
    let root = t.path().join("workspace");
    std::fs::create_dir_all(&root).unwrap();
    let e = resolve_esbuild(None, &[root]).unwrap_err();
    assert!(matches!(e, SceneError::MissingTool { .. }), "{e:?}");
    // The same file inside the root is found.
    let p = resolve_esbuild(None, &[t.path().to_path_buf()]);
    assert!(p.is_ok(), "{p:?}");
}

#[test]
fn esbuild_resolution_with_nothing_found_is_missing_tool() {
    let t = TempDir::new("empty");
    let e = resolve_esbuild(None, &[t.path().to_path_buf()]).unwrap_err();
    assert!(matches!(e, SceneError::MissingTool { .. }));
}

/// Optional (P4): evaluate the page in node + jsdom when both are available, proving the four import forms mount.
#[tokio::test]
async fn page_mounts_in_jsdom_with_all_four_import_forms() {
    let jsdom = repo_root().join("packages/scene/node_modules/jsdom");
    let node_ok = std::process::Command::new("node")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !node_ok || !jsdom.exists() {
        eprintln!("skipping jsdom check: node or packages/scene/node_modules/jsdom not available");
        return;
    }
    let t = TempDir::new("p");
    t.write(
        "s.tsx",
        "import React from 'react'\nimport * as NS from 'react'\nimport { useState } from 'react'\nimport { useFrame } from '@ovs/scene'\n\
         export const meta = { durationInFrames: 5 }\n\
         export default function S() { const [v] = useState('named'); const f = useFrame();\n\
           return <div id=\"out\">{React.createElement('b', null, 'default')}{NS.createElement('b', null, 'ns')}{v}<b>jsx</b>{f}</div> }\n",
    );
    let b = bundle_scene(t.path(), "s.tsx", &runtime_js())
        .await
        .unwrap();
    let page = t.path().join("page.html");
    std::fs::write(&page, &b.html).unwrap();
    let script = t.path().join("check.cjs");
    std::fs::write(
        &script,
        r#"const { createRequire } = require('node:module')
const [jsdomDir, pagePath] = process.argv.slice(2)
const { JSDOM } = createRequire(jsdomDir + '/package.json')('jsdom')
const html = require('node:fs').readFileSync(pagePath, 'utf8')
const dom = new JSDOM(html, { runScripts: 'dangerously', pretendToBeVisual: true })
const w = dom.window
const errs = []
w.addEventListener('error', (e) => errs.push(String(e.error || e.message)))
setTimeout(async () => {
  try {
    if (!w.__ovs) throw new Error('window.__ovs not defined; errors: ' + errs.join('; '))
    await w.__ovs.ready
    await w.__ovs.seek(3)
    console.log(JSON.stringify({ text: w.document.getElementById('out').textContent, d: w.__ovs.durationInFrames }))
    process.exit(0)
  } catch (e) { console.error(String(e)); process.exit(1) }
}, 50)
"#,
    )
    .unwrap();
    let out = tokio::process::Command::new("node")
        .arg(&script)
        .arg(&jsdom)
        .arg(&page)
        .output()
        .await
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "node failed: {}{}",
        stdout,
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.contains(r#""text":"defaultnsnamedjsx3""#),
        "{stdout}"
    );
    assert!(stdout.contains(r#""d":5"#), "{stdout}");
}

// ---------------------------------------------------------------------------------------------------------------
// Motion graphics 2: HTML scenes that seek by themselves
// ---------------------------------------------------------------------------------------------------------------

fn html_runtime_text() -> String {
    let p = repo_root().join("packages/scene/dist/scene-html-runtime.js");
    std::fs::read_to_string(&p).unwrap_or_else(|_| {
        panic!(
            "HTML scene runtime not found at {}: run `pnpm --filter @ovs/scene build` first",
            p.display()
        )
    })
}

#[tokio::test]
async fn an_html_scene_that_drives_window_ovs_itself_is_used_as_is() {
    let t = project("own seek");
    let src = "<!doctype html><html><head></head><body><script>window.__ovs = { seek: async () => {} }</script></body></html>";
    t.write("scenes/own.html", src);
    let b = bundle_scene(t.path(), "scenes/own.html", &runtime_js())
        .await
        .unwrap();
    assert_eq!(b.html, src);
    assert_eq!(b.page_path, None);
}

#[tokio::test]
async fn a_plain_html_scene_gets_the_html_runtime_before_its_own_scripts() {
    let t = project("내 HTML 씬");
    let src = "<!doctype html><html><HEAD lang=\"en\"><link rel=\"stylesheet\" href=\"a.css\"><script src=\"a.js\"></script></HEAD><body>hi</body></html>";
    t.write("scenes/auto.html", src);
    let b = bundle_scene(t.path(), "scenes/auto.html", &runtime_js())
        .await
        .unwrap();
    let rt = html_runtime_text();
    let at = b.html.find(rt.trim()).expect("HTML runtime inlined");
    assert!(at > b.html.find("<HEAD lang=\"en\">").unwrap());
    assert!(at < b.html.find("<link").unwrap());
    assert!(b.html.starts_with("<!doctype html>"));
    assert!(b.html.ends_with("<body>hi</body></html>"));
    assert_eq!(b.page_path.as_deref(), Some("scenes/auto.html"));
    assert_eq!(b.hash, sha(&[b.html.as_bytes()]));
}

#[tokio::test]
async fn a_folder_scene_is_its_index_html() {
    let t = project("folder");
    t.write("scenes/my title/index.html", "<p>no head</p>");
    let b = bundle_scene(t.path(), "scenes/my title", &runtime_js())
        .await
        .unwrap();
    assert_eq!(b.page_path.as_deref(), Some("scenes/my title/index.html"));
    assert!(b.html.ends_with("<p>no head</p>"));
    assert!(b.html.contains(html_runtime_text().trim()));
    let missing = bundle_scene(t.path(), "scenes/lib", &runtime_js()).await;
    assert!(
        matches!(&missing, Err(SceneError::Bundle(m)) if m.contains("index.html")),
        "{missing:?}"
    );
}

/// Review fix: a folder scene's own files (main.js, style.css, images) are part of what it is, so changing one
/// changes the bundle's hash, and with it the render cache key (write → get_frame → fix sees the fix).
#[tokio::test]
async fn a_folder_scenes_files_are_in_its_hash() {
    let t = project("folder hash");
    t.write(
        "scenes/fx/index.html",
        "<!doctype html><html><head></head><body><script src=\"main.js\"></script></body></html>",
    );
    t.write("scenes/fx/main.js", "document.body.textContent = 'one'");
    t.write("scenes/fx/node_modules/x/i.js", "ignored");
    let a = bundle_scene(t.path(), "scenes/fx", &runtime_js())
        .await
        .unwrap();
    t.write("scenes/fx/main.js", "document.body.textContent = 'two'");
    let b = bundle_scene(t.path(), "scenes/fx", &runtime_js())
        .await
        .unwrap();
    assert_ne!(a.hash, b.hash);
    assert_eq!(a.html, b.html);
    t.write("scenes/fx/node_modules/x/i.js", "still ignored");
    let c = bundle_scene(t.path(), "scenes/fx", &runtime_js())
        .await
        .unwrap();
    assert_eq!(b.hash, c.hash);
}
