//! Captions with a look (`ovs_project::CaptionLook`): each is drawn once, by the same code the studio's preview runs
//! (`packages/scene/src/caption.ts`, built as `caption-runtime.js`), in one page of a headless Chrome, and kept as a
//! small transparent PNG in `<project>/cache/captions`, which the graph lays on the picture for as long as the caption
//! shows. A caption without a look never comes here: the graph writes it with `drawtext` as it always did.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine as _;
use chromiumoxide::Page;
use chromiumoxide::cdp::browser_protocol::dom::Rgba;
use chromiumoxide::cdp::browser_protocol::emulation::{
    SetDefaultBackgroundColorOverrideParams, SetDeviceMetricsOverrideParams,
};
use chromiumoxide::cdp::browser_protocol::page::{
    CaptureScreenshotFormat, CaptureScreenshotParams, Viewport,
};
use chromiumoxide::cdp::js_protocol::runtime::EvaluateParams;
use ovs_media::{CancellationToken, with_temp_output};
use ovs_project::CaptionLook;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::caption_sheet::{Sheet, pieces};
use crate::caption_stack::StackBox;
use crate::compose::resolve::{Layer, LayerSource};
use crate::scene::{RenderError, SceneBrowser, sha};

/// A drawn caption: its PNG and where its top left corner goes in the output. No file: there is nothing to see.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptionFile {
    pub file: Option<String>,
    pub x: i64,
    pub y: i64,
    /// Where its letters are in the project's frame, which other captions keep clear of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<StackBox>,
    /// Drawn for a look that shows which word is said: the pictures for each of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<Sheet>,
}

/// Pages drawing at once: a caption is a few milliseconds of layout and a screenshot.
const PAGES: usize = 4;

/// What a drawn caption is found by in `GraphOptions::caption_files`: its words and its look.
pub fn caption_key(text: &str, look: &CaptionLook) -> String {
    format!(
        "{}\n{text}",
        serde_json::to_string(look).unwrap_or_default()
    )
}

/// The key of a caption that is drawn, with the words it is said in when its look shows them; `None` for what is not
/// drawn here.
pub fn key_of(source: &LayerSource) -> Option<String> {
    let LayerSource::Text {
        text,
        look: Some(look),
        words,
        ..
    } = source
    else {
        return None;
    };
    let key = caption_key(text, look);
    Some(match words {
        Some(w) => format!("{}\n{key}", json!(pieces(w))),
        None => key,
    })
}

/// The project's size and the output's.
#[derive(Debug, Clone, Copy)]
pub struct CaptionSizes {
    pub width: u32,
    pub height: u32,
    pub out_width: u32,
    pub out_height: u32,
}

impl CaptionSizes {
    fn scale(&self) -> f64 {
        (self.out_width as f64 / self.width as f64).min(self.out_height as f64 / self.height as f64)
    }
    /// Where the frame's corner is in the output (a preset of another shape has bars), on even pixels.
    fn offset(&self) -> (i64, i64) {
        let s = self.scale();
        let at = |out: u32, own: u32| (((out as f64 - own as f64 * s) / 4.0).round() * 2.0) as i64;
        (
            at(self.out_width, self.width),
            at(self.out_height, self.height),
        )
    }
}

/// `caption-runtime.js`, which ships next to `scene-runtime.js`.
async fn runtime(scene_runtime: &Path) -> Result<String, RenderError> {
    let file = scene_runtime.with_file_name("caption-runtime.js");
    tokio::fs::read_to_string(&file)
        .await
        .map_err(|_| RenderError::MissingTool {
            tool: "caption-runtime.js".into(),
            hint: format!(" (looked at {})", file.display()),
        })
}

async fn cached(png: &Path) -> Option<CaptionFile> {
    let meta = tokio::fs::read_to_string(png.with_extension("json"))
        .await
        .ok()?;
    let made: CaptionFile = serde_json::from_str(&meta).ok()?;
    match made.file {
        None => Some(made),
        Some(_) => {
            let more = made.sheet.as_ref().map_or(0, |s| s.more.len());
            let files: Vec<PathBuf> = (0..=more).map(|n| part_file(png, n)).collect();
            for f in &files {
                if !tokio::fs::try_exists(f).await.unwrap_or(false) {
                    return None;
                }
            }
            Some(at_files(made, &files))
        }
    }
}

/// The `n`th file of a caption: its own, and those after it.
fn part_file(png: &Path, n: usize) -> PathBuf {
    let stem = png.file_stem().unwrap_or_default().to_string_lossy();
    match n {
        0 => png.to_path_buf(),
        n => png.with_file_name(format!("{stem}-{n}.png")),
    }
}

/// `made` with its pictures in `files` (the project may have moved since they were drawn).
fn at_files(mut made: CaptionFile, files: &[PathBuf]) -> CaptionFile {
    let mut names = files.iter().map(|f| f.to_string_lossy().into_owned());
    made.file = names.next();
    if let Some(s) = &mut made.sheet {
        s.more = names.collect();
    }
    made
}

/// A caption to draw: its text and look, and the words it is said in.
struct Asked {
    caption: Value,
    words: Option<Value>,
}

/// Draws every caption with a look among `layers`, each different one once; what is in the cache is not drawn again,
/// and Chrome is started only when something is left to draw.
pub async fn draw_captions(
    layers: impl IntoIterator<Item = &Layer>,
    project_dir: &Path,
    sizes: CaptionSizes,
    scene_runtime: &Path,
    cancel: &CancellationToken,
) -> Result<HashMap<String, CaptionFile>, RenderError> {
    let mut wanted: HashMap<String, Asked> = HashMap::new();
    for l in layers {
        if let (
            Some(key),
            LayerSource::Text {
                text,
                look: Some(look),
                words,
                ..
            },
        ) = (key_of(&l.source), &l.source)
        {
            let words = words.as_deref().map(|w| json!(pieces(w)));
            let caption = json!([text, look]);
            wanted.entry(key).or_insert(Asked { caption, words });
        }
    }
    let mut out = HashMap::new();
    if wanted.is_empty() {
        return Ok(out);
    }
    let js = runtime(scene_runtime).await?;
    let dir = ovs_media::cache_of(project_dir).join("captions");
    tokio::fs::create_dir_all(&dir).await?;
    let sized = format!("{sizes:?}");
    let mut left: Vec<(String, Asked, PathBuf)> = Vec::new();
    for (key, asked) in wanted {
        let name = sha(&[js.as_bytes(), key.as_bytes(), sized.as_bytes()]);
        let png = dir.join(format!("{name}.png"));
        match cached(&png).await {
            Some(made) => {
                out.insert(key, made);
            }
            None => left.push((key, asked, png)),
        }
    }
    if left.is_empty() {
        return Ok(out);
    }
    let browser = tokio::select! {
        b = SceneBrowser::launch() => Arc::new(b?),
        () = cancel.cancelled() => return Err(RenderError::Cancelled),
    };
    let each = left.len().div_ceil(PAGES);
    let work = left.chunks(each).map(|part| {
        let (browser, js) = (&browser, &js);
        async move {
            let page = open(browser, js, sizes).await?;
            let mut made = Vec::with_capacity(part.len());
            for (key, caption, png) in part {
                if cancel.is_cancelled() {
                    return Err(RenderError::Cancelled);
                }
                made.push((
                    key.clone(),
                    draw(browser, &page, caption, png, sizes).await?,
                ));
            }
            Ok::<_, RenderError>(made)
        }
    });
    let made = futures::future::try_join_all(work).await;
    if let Ok(b) = Arc::try_unwrap(browser) {
        b.close().await;
    }
    out.extend(made?.into_iter().flatten());
    Ok(out)
}

/// An empty page of the project's size with the caption script in it, drawn at the output's scale on nothing.
async fn open(browser: &SceneBrowser, js: &str, sizes: CaptionSizes) -> Result<Page, RenderError> {
    let page = browser.new_page().await?;
    let err = |e: chromiumoxide::error::CdpError| {
        browser.err(format!("cannot open the caption page: {e}"))
    };
    resize(browser, &page, sizes, sizes.height as i64).await?;
    page.execute(SetDefaultBackgroundColorOverrideParams {
        color: Some(Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: Some(0.0),
        }),
    })
    .await
    .map_err(err)?;
    eval(browser, &page, js.to_string()).await?;
    Ok(page)
}

/// Makes the page `height` project pixels high (a sheet of pictures is taller than the frame).
async fn resize(
    browser: &SceneBrowser,
    page: &Page,
    sizes: CaptionSizes,
    height: i64,
) -> Result<(), RenderError> {
    let size =
        SetDeviceMetricsOverrideParams::new(sizes.width as i64, height, sizes.scale(), false);
    let done = page.execute(size).await;
    done.map(|_| ())
        .map_err(|e| browser.err(format!("cannot size the caption page: {e}")))
}

async fn eval(browser: &SceneBrowser, page: &Page, expr: String) -> Result<Value, RenderError> {
    let params = EvaluateParams::builder()
        .expression(expr)
        .return_by_value(true)
        .build()
        .map_err(RenderError::Browser)?;
    let res = page
        .execute(params)
        .await
        .map_err(|e| browser.err(format!("cannot draw a caption: {e}")))?;
    if let Some(d) = &res.result.exception_details {
        return Err(RenderError::Browser(format!(
            "cannot draw a caption: {}",
            d.text
        )));
    }
    Ok(res.result.result.value.clone().unwrap_or(Value::Null))
}

/// Keeps a part of the page (`[x, y, w, h]` in output pixels) as `png`.
async fn capture(
    browser: &SceneBrowser,
    page: &Page,
    part: [f64; 4],
    scale: f64,
    png: &Path,
) -> Result<(), RenderError> {
    let [x, y, width, height] = part.map(|v| v / scale);
    let shot = CaptureScreenshotParams {
        format: Some(CaptureScreenshotFormat::Png),
        capture_beyond_viewport: Some(false),
        from_surface: Some(true),
        clip: Some(Viewport {
            x,
            y,
            width,
            height,
            scale: 1.0,
        }),
        ..Default::default()
    };
    let res = page
        .execute(shot)
        .await
        .map_err(|e| browser.err(format!("cannot capture a caption: {e}")))?;
    let data: &str = res.result.data.as_ref();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|e| RenderError::Browser(format!("bad screenshot data: {e}")))?;
    with_temp_output(png, |tmp| async move {
        tokio::fs::write(tmp, bytes)
            .await
            .map_err(RenderError::from)
    })
    .await
}

async fn draw(
    browser: &SceneBrowser,
    page: &Page,
    asked: &Asked,
    png: &Path,
    sizes: CaptionSizes,
) -> Result<CaptionFile, RenderError> {
    let scale = sizes.scale();
    let caption = &asked.caption;
    let sized = format!("{}, {}, {scale}", sizes.width, sizes.height);
    let words = asked.words.as_ref();
    let more = words.map_or(String::new(), |w| format!(", {w}"));
    let call = format!("globalThis.__ovsCaption(...{caption}, {sized}{more})");
    let at = eval(browser, page, call).await?;
    let n = |k: &str| at[k].as_f64().unwrap_or_default();
    let (dx, dy) = sizes.offset();
    let made = if at.is_null() {
        CaptionFile {
            file: None,
            x: 0,
            y: 0,
            area: None,
            sheet: None,
        }
    } else {
        let (w, h) = (n("w"), n("h"));
        let mut files = vec![];
        let sheet = match words {
            None => {
                capture(browser, page, [n("x"), n("y"), w, h], scale, png).await?;
                files.push(png.to_path_buf());
                None
            }
            Some(words) => {
                let each = h as i64;
                let states = words.as_array().map_or(0, Vec::len) + 1;
                let per = Sheet::per_file(each);
                for (i, first) in (0..states).step_by(per).enumerate() {
                    let count = per.min(states - first);
                    let tall = h * count as f64;
                    let height = (tall / scale).ceil() as i64;
                    resize(browser, page, sizes, height.max(sizes.height as i64)).await?;
                    // States count from the one before any word, words from 0.
                    let (from, to) = (first as i64 - 1, (first + count) as i64 - 1);
                    let call = format!(
                        "globalThis.__ovsCaptionSheet(...{caption}, {sized}, {words}, {at}, {from}, {to})"
                    );
                    eval(browser, page, call).await?;
                    files.push(part_file(png, i));
                    capture(browser, page, [0.0, 0.0, w, tall], scale, &files[i]).await?;
                }
                resize(browser, page, sizes, sizes.height as i64).await?;
                Some(Sheet {
                    each,
                    states,
                    more: vec![],
                })
            }
        };
        let made = CaptionFile {
            file: None,
            x: n("x") as i64 + dx,
            y: n("y") as i64 + dy,
            area: serde_json::from_value(at["box"].clone()).ok(),
            sheet,
        };
        at_files(made, &files)
    };
    // Last: a caption counts as drawn once this says where it goes.
    let meta = serde_json::to_string(&made).map_err(std::io::Error::other)?;
    with_temp_output(&png.with_extension("json"), |tmp| async move {
        tokio::fs::write(tmp, meta).await.map_err(RenderError::from)
    })
    .await?;
    Ok(made)
}
