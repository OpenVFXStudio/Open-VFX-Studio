//! Port of `packages/render/src/scene/bundle.ts` on top of the prebuilt scene runtime (Task 8).
//!
//! The page is `<script>{scene-runtime.js}</script><script>{scene IIFE}</script>`. The runtime defines
//! `globalThis.__ovs_modules` (React, react-dom, @ovs/scene); the scene IIFE is the project's scene module bundled by
//! the esbuild binary with the five runtime specifiers aliased to tiny CommonJS shims that read `__ovs_modules`, so the
//! page carries exactly one React. Packages come from the project's `node_modules` (motion graphics 2, goal 4); the
//! checked libraries (`SCENE_LIBS`) need no install: OVS's own build of each is used when the project has no copy.
//! Every import that resolves outside the project folder is refused with the importing file and the specifier; a
//! missing package says how to install it.
//!
//! Bundler: the esbuild executable (not the `rolldown` crate, whose dependency tree needs BSL-1.0 via `xxhash-rust`,
//! outside our license allow-list). It runs through `tokio::process` with `kill_on_drop`.
use super::{SceneError, sha};
use ovs_media::platform::strip_verbatim;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// The checked scene libraries: one ES module each in `scene-libs/` next to the scene runtime (`packages/scene`'s
/// build), used when the project has not installed its own copy.
pub const SCENE_LIBS: [&str; 5] = ["three", "lottie-web", "d3", "animejs", "motion"];

/// The import map an HTML scene gets: each checked library's name → `{base}{name}.js{query}`, so
/// `import * as THREE from 'three'` works with nothing installed (and a CDN module that imports 'three' gets OVS's).
pub fn import_map(base: &str, query: &str) -> String {
    let imports: serde_json::Map<String, serde_json::Value> = SCENE_LIBS
        .iter()
        .map(|n| ((*n).to_string(), format!("{base}{n}.js{query}").into()))
        .collect();
    let json = serde_json::json!({ "imports": imports })
        .to_string()
        .replace('<', "\\u003c");
    format!("<script type=\"importmap\">{json}</script>")
}

/// The specifiers the prebuilt runtime provides through `globalThis.__ovs_modules`.
const RUNTIME_SPECIFIERS: [&str; 5] = [
    "react",
    "react/jsx-runtime",
    "react-dom",
    "react-dom/client",
    "@ovs/scene",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneBundle {
    pub html: String,
    /// `sha(html)`: depends only on the page (code + runtime), never on render config or the project's location.
    pub hash: String,
    /// Where the page is served, relative to the project: an HTML scene that OVS seeks itself lives at its own path,
    /// so its relative URLs (`style.css`, `main.js`) resolve inside its folder. `None`: the fixed scene page URL.
    pub page_path: Option<String>,
    /// A page written by hand (`.html`): it opens as fast as what it is made of arrives ([`opened_when_ready`]).
    pub markup: bool,
}

/// Bundles `src_rel` (relative to `project_dir`) into one self-contained page. `.tsx/.ts/.jsx/.js` scenes get the
/// runtime inlined and a stub that calls `mountScene(Mod.default, Mod.meta, globalThis.__OVS_CONFIG__)`. An `.html`
/// scene (or a folder, meaning its `index.html`) that mentions `__ovs` drives the page protocol itself and passes
/// through unchanged; any other gets the HTML scene runtime (`scene-html-runtime.js`, next to `runtime_js`) as the
/// first thing in its head, which makes it seekable by itself. `runtime_js` is the prebuilt `scene-runtime.js` (the
/// caller resolves it, P6).
pub async fn bundle_scene(
    project_dir: &Path,
    src_rel: &str,
    runtime_js: &Path,
) -> Result<SceneBundle, SceneError> {
    let project = tokio::fs::canonicalize(project_dir)
        .await
        .map(strip_verbatim)
        .map_err(|e| {
            SceneError::Bundle(format!(
                "project folder {} cannot be read: {e}",
                project_dir.display()
            ))
        })?;
    let entry = tokio::fs::canonicalize(project.join(src_rel))
        .await
        .map(strip_verbatim)
        .map_err(|_| SceneError::Bundle(format!("scene {src_rel} not found")))?;
    let folder = tokio::fs::metadata(&entry)
        .await
        .is_ok_and(|m| m.is_dir())
        .then(|| entry.clone());
    let entry = if folder.is_some() {
        tokio::fs::canonicalize(entry.join("index.html"))
            .await
            .map(strip_verbatim)
            .map_err(|_| {
                SceneError::Bundle(format!("scene {src_rel} is a folder without an index.html"))
            })?
    } else {
        entry
    };
    let Ok(inner) = entry.strip_prefix(&project) else {
        return Err(SceneError::Bundle(format!(
            "scene {src_rel} is outside the project folder"
        )));
    };
    let inner = slash(inner);

    let ext = entry
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    if matches!(ext.as_deref(), Some("html" | "htm")) {
        let html = tokio::fs::read_to_string(&entry)
            .await
            .map_err(|e| SceneError::Bundle(format!("scene {src_rel} cannot be read: {e}")))?;
        // A folder scene's own files (main.js, style.css, images) are part of it: they go into its hash, and so
        // into the render cache key.
        let files = match &folder {
            Some(dir) => {
                let dir = dir.clone();
                tokio::task::spawn_blocking(move || folder_digest(&dir))
                    .await
                    .map_err(|e| SceneError::Bundle(format!("cannot read the scene folder: {e}")))?
            }
            None => String::new(),
        };
        if html.contains("__ovs") {
            return finish(html, None, files, true).await;
        }
        let html_runtime = runtime_js.with_file_name("scene-html-runtime.js");
        let rt = tokio::fs::read_to_string(&html_runtime)
            .await
            .map_err(|_| SceneError::MissingTool {
                tool: "HTML scene runtime".into(),
                hint: format!(
                    " at {} (run `pnpm --filter @ovs/scene build`)",
                    html_runtime.display()
                ),
            })?;
        let script = format!("<script>{}</script>", escape_script(rt.trim_end()));
        return finish(at_head_start(&html, &script), Some(inner), files, true).await;
    }

    let runtime =
        tokio::fs::read_to_string(runtime_js)
            .await
            .map_err(|_| SceneError::MissingTool {
                tool: "scene runtime".into(),
                hint: format!(
                    " at {} (run `pnpm --filter @ovs/scene build`, or set OVS_SCENE_RUNTIME)",
                    runtime_js.display()
                ),
            })?;
    let esbuild = tokio::task::spawn_blocking(esbuild_path)
        .await
        .map_err(|e| SceneError::Bundle(format!("esbuild lookup failed: {e}")))??;

    let entry_dir = entry.parent().unwrap_or(&project).to_path_buf();
    let libs = libs_for(
        &runtime_js.with_file_name("scene-libs"),
        &project,
        &entry_dir,
    )
    .await;
    let work = WorkDir::create().await?;
    let out = run_esbuild(&esbuild, &project, &inner, &work.path, &libs).await;
    work.remove().await;
    let (js, css) = out?;

    let style = match css {
        Some(css) if !css.trim().is_empty() => {
            format!("<style>{}</style>", css.trim_end().replace("</", "<\\/"))
        }
        _ => String::new(),
    };
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">{style}</head><body><div id=\"root\"></div>\
         <script>{}</script><script>{}</script></body></html>",
        escape_script(runtime.trim_end()),
        escape_script(js.trim_end()),
    );
    finish(html, None, String::new(), false).await
}

/// A digest of every file in a folder scene (paths and bytes, sorted; `node_modules` left out).
fn folder_digest(dir: &Path) -> String {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                if e.file_name() != "node_modules" {
                    walk(root, &p, out);
                }
            } else if let Ok(bytes) = std::fs::read(&p) {
                let rel = p.strip_prefix(root).map(slash).unwrap_or_default();
                out.push((rel, bytes));
            }
        }
    }
    let mut files = Vec::new();
    walk(dir, dir, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let parts: Vec<&[u8]> = files
        .iter()
        .flat_map(|(p, b)| [p.as_bytes(), b.as_slice()])
        .collect();
    sha(&parts)
}

/// Where an effect page's header ends: after the `-->` closing the comment its first line opens, read as
/// `ovs_project::effect_page::parse_effect_header` reads it (a byte order mark and spaces before `<!--` ignored); 0 when
/// the page does not start with a comment.
pub fn effect_header_end(page: &str) -> usize {
    let lead = page.len()
        - page
            .trim_start_matches('\u{feff}')
            .trim_start_matches([' ', '\t', '\r'])
            .len();
    if !page[lead..].starts_with("<!--") {
        return 0;
    }
    page[lead + 4..].find("-->").map_or(0, |i| lead + 4 + i + 3)
}

/// An effect page with `snippets` first in its head, in their order: after its header (`effect_header_end`), so
/// nothing in the header is taken for the page's `<head>` or `<html>`, then as [`at_head_start`] places them. The
/// render's effect pages and the preview's (the core) both go through it.
pub fn effect_page_with_head(page: &str, snippets: &[&str]) -> String {
    let (header, mut rest) = {
        let (h, r) = page.split_at(effect_header_end(page));
        (h, r.to_string())
    };
    // `at_head_start` puts each snippet first: the last goes in first.
    for snippet in snippets.iter().rev() {
        rest = at_head_start(&rest, snippet);
    }
    format!("{header}{rest}")
}

/// The page that opens `html` (a finished scene page) piece by piece, no script of it before the fonts and pictures above
/// it are there (`open_when_ready.js`). The last step of the preview and of the render: both open a scene the same way.
/// `__ovsOpened` resolves once the page is written.
pub fn opened_when_ready(html: &str) -> String {
    let page = serde_json::to_string(html)
        .unwrap_or_default()
        .replace('<', "\\u003c");
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><script>{}\novsOpenWhenReady({page})</script></head><body></body></html>",
        include_str!("open_when_ready.js")
    )
}

/// `snippet` inserted as the first thing in the page's head: after `<head …>`, else after `<html …>`, else after
/// the doctype, else at the very start (never before the doctype, which would switch the page to quirks mode).
pub fn at_head_start(html: &str, snippet: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let after_tag = |name: &str| {
        let open = format!("<{name}");
        let mut from = 0;
        while let Some(i) = lower[from..].find(&open).map(|i| i + from) {
            let next = lower.as_bytes().get(i + open.len()).copied();
            if matches!(next, Some(b'>' | b' ' | b'\t' | b'\n' | b'\r' | b'/')) {
                return lower[i..].find('>').map(|j| i + j + 1);
            }
            from = i + open.len();
        }
        None
    };
    let at = after_tag("head")
        .or_else(|| after_tag("html"))
        .or_else(|| after_tag("!doctype"))
        .unwrap_or(0);
    format!("{}{snippet}{}", &html[..at], &html[at..])
}

/// The bundle and its hash: `sha(html)`, plus `files` (a folder scene's digest) when there is one.
async fn finish(
    html: String,
    page_path: Option<String>,
    files: String,
    markup: bool,
) -> Result<SceneBundle, SceneError> {
    tokio::task::spawn_blocking(move || {
        let hash = if files.is_empty() {
            sha(&[html.as_bytes()])
        } else {
            sha(&[html.as_bytes(), files.as_bytes()])
        };
        SceneBundle {
            html,
            hash,
            page_path,
            markup,
        }
    })
    .await
    .map_err(|e| SceneError::Bundle(format!("hashing failed: {e}")))
}

/// `</script` (any case) → `<\/script`, as `bundle.ts` does, so the code cannot close its own `<script>` element.
pub(crate) fn escape_script(js: &str) -> String {
    const NEEDLE: &[u8] = b"</script";
    let bytes = js.as_bytes();
    let mut out = String::with_capacity(js.len());
    let mut last = 0;
    let mut i = 0;
    while i + NEEDLE.len() <= bytes.len() {
        if bytes[i..i + NEEDLE.len()].eq_ignore_ascii_case(NEEDLE) {
            out.push_str(&js[last..i]);
            out.push_str("<\\/script");
            i += NEEDLE.len();
            last = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&js[last..]);
    out
}

/// A CommonJS shim for one runtime specifier. Interop (P23): the export object is marked `__esModule`, carries every
/// named export of the runtime's namespace, and `default` is `ns.default ?? ns`. Through esbuild's `__toESM` that gives
/// `import React from 'react'` → `ns.default ?? ns`, `import * as React` → all named exports (+ default), and named
/// imports / the automatic JSX runtime → the namespace's members.
fn shim_source(spec: &str) -> String {
    let q = serde_json::to_string(spec).unwrap_or_default();
    format!(
        "var ns = globalThis.__ovs_modules && globalThis.__ovs_modules[{q}];\n\
         if (!ns) throw new Error(\"OVS scene runtime is missing \" + {q});\n\
         module.exports = Object.assign({{ __esModule: true }}, ns, {{ default: ns.default ?? ns }});\n"
    )
}

fn shim_file_name(spec: &str) -> String {
    let safe: String = spec
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    format!("ovs-shim-{safe}.cjs")
}

/// OVS's build of each checked library the project has not installed (in the scene's folder or the project root).
async fn libs_for(
    libs_dir: &Path,
    project: &Path,
    entry_dir: &Path,
) -> Vec<(&'static str, PathBuf)> {
    let mut out = Vec::new();
    for name in SCENE_LIBS {
        let own: Vec<PathBuf> = [entry_dir, project]
            .iter()
            .map(|d| d.join("node_modules").join(name).join("package.json"))
            .collect();
        let mut installed = false;
        for p in own {
            installed |= tokio::fs::try_exists(&p).await.unwrap_or(false);
        }
        let file = libs_dir.join(format!("{name}.js"));
        if !installed && tokio::fs::try_exists(&file).await.unwrap_or(false) {
            out.push((name, file));
        }
    }
    out
}

/// A Node.js built-in module (`fs`, `node:path`, ...), which no browser page has.
fn is_node_builtin(spec: &str) -> bool {
    const BUILTINS: &[&str] = &[
        "assert",
        "async_hooks",
        "buffer",
        "child_process",
        "cluster",
        "console",
        "constants",
        "crypto",
        "dgram",
        "diagnostics_channel",
        "dns",
        "domain",
        "events",
        "fs",
        "http",
        "http2",
        "https",
        "inspector",
        "module",
        "net",
        "os",
        "path",
        "perf_hooks",
        "process",
        "punycode",
        "querystring",
        "readline",
        "repl",
        "stream",
        "string_decoder",
        "sys",
        "timers",
        "tls",
        "trace_events",
        "tty",
        "url",
        "util",
        "v8",
        "vm",
        "wasi",
        "worker_threads",
        "zlib",
    ];
    spec.starts_with("node:") || BUILTINS.contains(&spec)
}

/// esbuild's "Could not resolve" errors for packages, with how to install them (or, for Node.js modules, why not).
fn explain_missing(stderr: &str) -> String {
    let mut missing: Vec<String> = Vec::new();
    for line in stderr.lines() {
        if let Some(rest) = line.split("Could not resolve \"").nth(1)
            && let Some(spec) = rest.split('"').next()
            && !spec.starts_with('.')
            && !spec.starts_with('/')
        {
            let pkg: String = if spec.starts_with('@') {
                spec.splitn(3, '/').take(2).collect::<Vec<_>>().join("/")
            } else {
                spec.split('/').next().unwrap_or(spec).to_string()
            };
            if !missing.contains(&pkg) {
                missing.push(pkg);
            }
        }
    }
    let mut out = stderr.to_string();
    for pkg in missing {
        if is_node_builtin(&pkg) {
            out.push_str(&format!(
                "
\"{pkg}\" is part of Node.js: a scene runs in a browser page, which has no files, processes or other Node.js modules. Put files the scene needs beside it and load them with asset() (ovs.asset() in HTML) or fetch."
            ));
            continue;
        }
        out.push_str(&format!(
            "
\"{pkg}\" is not installed in this project: install it with the install_scene_package tool (OVS asks the user first; the main module of {} is part of OVS, for another file of one name its version).",
            SCENE_LIBS.join(", ")
        ));
    }
    out
}

async fn run_esbuild(
    esbuild: &Path,
    project: &Path,
    entry_rel: &str,
    work: &Path,
    libs: &[(&'static str, PathBuf)],
) -> Result<(String, Option<String>), SceneError> {
    let io = |what: &str, e: std::io::Error| SceneError::Bundle(format!("{what}: {e}"));
    let mut shims = Vec::new();
    let mut args: Vec<std::ffi::OsString> = [
        "--bundle",
        "--format=iife",
        "--platform=browser",
        "--target=chrome120",
        "--jsx=automatic",
        // Full minify: also drops esbuild's module-path comments/keys, so the page never names a machine path and
        // the hash does not depend on where the project or the temp folder is.
        "--minify",
        "--log-level=error",
        "--color=false",
        "--define:process.env.NODE_ENV=\"production\"",
        "--tsconfig-raw={}",
        "--sourcefile=ovs-entry.ts",
        "--loader=ts",
    ]
    .iter()
    .map(Into::into)
    .collect();
    for spec in RUNTIME_SPECIFIERS {
        let file = work.join(shim_file_name(spec));
        tokio::fs::write(&file, shim_source(spec))
            .await
            .map_err(|e| io("cannot write the bundler shims", e))?;
        let mut a = std::ffi::OsString::from(format!("--alias:{spec}="));
        a.push(file.as_os_str());
        args.push(a);
        shims.push(normalize(&file));
    }
    for (name, file) in libs {
        let mut a = std::ffi::OsString::from(format!("--alias:{name}="));
        a.push(file.as_os_str());
        args.push(a);
        shims.push(normalize(file));
    }
    let out_js = work.join("scene.js");
    let meta = work.join("meta.json");
    let mut a = std::ffi::OsString::from("--outfile=");
    a.push(out_js.as_os_str());
    args.push(a);
    let mut a = std::ffi::OsString::from("--metafile=");
    a.push(meta.as_os_str());
    args.push(a);

    let entry_spec = serde_json::to_string(&format!("./{entry_rel}")).unwrap_or_default();
    let stub = format!(
        "import * as Mod from {entry_spec}\nimport {{ mountScene }} from \"@ovs/scene\"\n\
         mountScene(Mod.default, Mod.meta, globalThis.__OVS_CONFIG__)\n"
    );

    let mut cmd = Command::new(esbuild);
    cmd.args(&args)
        .current_dir(project)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(ovs_media::quiet_flags());
    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            missing_esbuild()
        } else {
            io("cannot start esbuild", e)
        }
    })?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(stub.as_bytes())
            .await
            .map_err(|e| io("cannot write to esbuild", e))?;
    }
    let output = child
        .wait_with_output()
        .await
        .map_err(|e| io("esbuild failed", e))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(SceneError::Bundle(if stderr.is_empty() {
            format!("esbuild exited with {}", output.status)
        } else {
            explain_missing(&stderr)
        }));
    }

    let meta_text = tokio::fs::read_to_string(&meta)
        .await
        .map_err(|e| io("esbuild wrote no metafile", e))?;
    let meta: Meta = serde_json::from_str(&meta_text)
        .map_err(|e| SceneError::Bundle(format!("cannot parse the esbuild metafile: {e}")))?;
    let allowed: Vec<&str> = RUNTIME_SPECIFIERS
        .into_iter()
        .chain(libs.iter().map(|(name, _)| *name))
        .collect();
    check_imports(&meta, project, &shims, &allowed)?;

    let js = tokio::fs::read_to_string(&out_js)
        .await
        .map_err(|e| io("esbuild wrote no bundle", e))?;
    let css = tokio::fs::read_to_string(work.join("scene.css")).await.ok();
    Ok((js, css))
}

#[derive(Deserialize)]
struct Meta {
    inputs: BTreeMap<String, MetaInput>,
}

#[derive(Deserialize)]
struct MetaInput {
    #[serde(default)]
    imports: Vec<MetaImport>,
}

#[derive(Deserialize)]
struct MetaImport {
    path: String,
    #[serde(default)]
    external: bool,
    original: Option<String>,
}

/// Every import must be a runtime specifier (resolved to a shim), one of OVS's checked libraries, or a file inside the
/// project folder (its `node_modules` included). esbuild's
/// metafile paths are relative to the project folder (its working dir), with `/` separators.
fn check_imports(
    meta: &Meta,
    project: &Path,
    shims: &[PathBuf],
    allowed: &[&str],
) -> Result<(), SceneError> {
    let mut errors = Vec::new();
    for (importer, input) in &meta.inputs {
        let importer = if importer == "<stdin>" {
            "ovs-entry.ts"
        } else {
            importer.as_str()
        };
        for imp in &input.imports {
            let spec = imp.original.as_deref().unwrap_or(&imp.path);
            if imp.external {
                // Each of these has a file of ours, so none is ever left outside the page. esbuild calls an import
                // "external" too when nothing in the file uses it, and drops it.
                if allowed.contains(&spec) {
                    continue;
                }
                errors.push(format!(
                    "{importer}: cannot import \"{spec}\": a scene may import only {} and files inside its project",
                    RUNTIME_SPECIFIERS.join(", ")
                ));
                continue;
            }
            let resolved = normalize(&project.join(&imp.path));
            if shims.contains(&resolved) {
                continue;
            }
            if !resolved.starts_with(project) {
                errors.push(format!(
                    "{importer}: import \"{spec}\" resolves outside the project folder"
                ));
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        errors.dedup();
        Err(SceneError::Bundle(errors.join("\n")))
    }
}

/// Lexical normalisation (`.` and `..` folded); the inputs are already real paths from esbuild.
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn slash(p: &Path) -> String {
    p.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// A private temp folder for the shims and esbuild's output; removed after the run (and, if the future is dropped
/// mid-run, by a background thread so no tokio worker blocks).
struct WorkDir {
    path: PathBuf,
    armed: bool,
}

impl WorkDir {
    async fn create() -> Result<Self, SceneError> {
        let base = std::env::temp_dir().join(format!(
            "ovs-scene-{}-{:08x}",
            std::process::id(),
            fastrand::u32(..)
        ));
        tokio::fs::create_dir_all(&base)
            .await
            .map_err(|e| SceneError::Bundle(format!("cannot create a temp folder: {e}")))?;
        let path = tokio::fs::canonicalize(&base)
            .await
            .map(strip_verbatim)
            .unwrap_or(base);
        Ok(WorkDir { path, armed: true })
    }

    async fn remove(mut self) {
        let _ = tokio::fs::remove_dir_all(&self.path).await;
        self.armed = false;
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        if self.armed {
            let p = self.path.clone();
            std::thread::spawn(move || {
                let _ = std::fs::remove_dir_all(p);
            });
        }
    }
}

fn missing_esbuild() -> SceneError {
    SceneError::MissingTool {
        tool: "esbuild".into(),
        hint: " (set OVS_ESBUILD to the esbuild executable, or run `pnpm install` in the OVS workspace)"
            .into(),
    }
}

/// The `@esbuild/<platform>` package name and the executable inside it.
fn esbuild_platform() -> Option<(&'static str, &'static str)> {
    let pkg = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "win32-x64",
        ("windows", "aarch64") => "win32-arm64",
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", "x86_64") => "darwin-x64",
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-arm64",
        _ => return None,
    };
    Some((
        pkg,
        if cfg!(windows) {
            "esbuild.exe"
        } else {
            "bin/esbuild"
        },
    ))
}

/// Pure-ish esbuild lookup: `env` (OVS_ESBUILD) must name an existing file; else look in each of `roots` (the
/// workspace root; folders above it are never probed)
/// for the workspace's esbuild (`packages/scene/node_modules/esbuild`, then `node_modules/esbuild`, following
/// pnpm's symlink to the sibling `@esbuild/<platform>` package; or a hoisted `node_modules/@esbuild/<platform>`).
pub fn resolve_esbuild(env: Option<&str>, roots: &[PathBuf]) -> Result<PathBuf, SceneError> {
    if let Some(v) = env.filter(|v| !v.is_empty()) {
        let p = PathBuf::from(v);
        return if p.is_file() {
            Ok(p)
        } else {
            Err(missing_esbuild())
        };
    }
    let Some((pkg, bin)) = esbuild_platform() else {
        return Err(missing_esbuild());
    };
    // Only the roots themselves: never the folders above them (`C:\Users\node_modules`, …).
    for dir in roots {
        for esbuild_pkg in [
            dir.join("packages/scene/node_modules/esbuild"),
            dir.join("node_modules/esbuild"),
        ] {
            if let Ok(real) = std::fs::canonicalize(&esbuild_pkg)
                && let Some(parent) = real.parent()
            {
                let cand = parent.join("@esbuild").join(pkg).join(bin);
                if cand.is_file() {
                    return Ok(strip_verbatim(cand));
                }
            }
        }
        let hoisted = dir.join("node_modules/@esbuild").join(pkg).join(bin);
        if hoisted.is_file() {
            return Ok(hoisted);
        }
    }
    Err(missing_esbuild())
}

/// esbuild for this process: env `OVS_ESBUILD`, else `esbuild[.exe]` next to the ovs executable (shipped builds),
/// else the copy in the workspace holding the executable (`dev_workspace_root`; never the working directory). Blocking
/// (file-system probes): call it from `spawn_blocking`.
pub fn esbuild_path() -> Result<PathBuf, SceneError> {
    let env = std::env::var("OVS_ESBUILD").ok();
    if env.as_deref().is_some_and(|v| !v.is_empty()) {
        return resolve_esbuild(env.as_deref(), &[]);
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf));
    if let Some(d) = &exe_dir {
        let shipped = d.join(if cfg!(windows) {
            "esbuild.exe"
        } else {
            "esbuild"
        });
        if shipped.is_file() {
            return Ok(shipped);
        }
    }
    // The dev copy only from the workspace the executable was built in; never walked up from the cwd.
    let roots: Vec<PathBuf> = super::dev_workspace_root().into_iter().collect();
    resolve_esbuild(None, &roots)
}

#[cfg(test)]
mod tests {
    use super::explain_missing;

    #[test]
    fn a_node_builtin_is_not_offered_for_install() {
        let err = "✘ [ERROR] Could not resolve \"fs\"\n✘ [ERROR] Could not resolve \"node:path\"\n✘ [ERROR] Could not resolve \"left-pad/x\"";
        let out = explain_missing(err);
        assert!(out.contains("\"fs\" is part of Node.js"), "{out}");
        assert!(out.contains("\"node:path\" is part of Node.js"), "{out}");
        assert!(!out.contains("\"fs\" is not installed"), "{out}");
        assert!(out.contains("\"left-pad\" is not installed"), "{out}");
    }
}
