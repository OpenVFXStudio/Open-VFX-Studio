use crate::bin::{ffmpeg_path, os, run};
use crate::probe::{MediaKind, probe};
use crate::{Result, RunOpts, js_num, with_temp_output};
use serde::{Serialize, Serializer};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const COLS: u32 = 10;
const MAX_SHEET_ROWS: u32 = 600;
const MAX_SHEET_PX: u32 = 60000; // JPEG is limited to 65,535 px per side

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetPlan {
    pub index: u32,
    pub first_tile: u32,
    pub tiles: u32,
    pub rows: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThumbPlan {
    pub count: u32,
    pub cols: u32,
    pub rows_per_sheet: u32,
    pub tiles_per_sheet: u32,
    pub sheets: Vec<SheetPlan>,
}

/// Pure sheet layout: tiles are split over several sprite sheets so no sheet exceeds the JPEG size limit.
pub fn plan_sheets(duration_sec: f64, every_sec: f64, tile_height: u32) -> ThumbPlan {
    let count = (duration_sec / every_sec).ceil().max(1.0) as u32;
    let cols = count.min(COLS);
    let rows_per_sheet = (MAX_SHEET_PX / tile_height.max(1)).clamp(1, MAX_SHEET_ROWS);
    let tiles_per_sheet = rows_per_sheet * COLS;
    let sheet_count = count.div_ceil(tiles_per_sheet);
    let sheets = (0..sheet_count)
        .map(|i| {
            let first = i * tiles_per_sheet;
            let tiles = tiles_per_sheet.min(count - first);
            SheetPlan {
                index: i,
                first_tile: first,
                tiles,
                rows: tiles.div_ceil(cols),
            }
        })
        .collect();
    ThumbPlan {
        count,
        cols,
        rows_per_sheet,
        tiles_per_sheet,
        sheets,
    }
}

fn ser_js_num<S: Serializer>(n: &f64, s: S) -> std::result::Result<S::Ok, S::Error> {
    crate::js::js_json_number(*n).serialize(s)
}

/// The `<name>.json` written beside the sprite sheets (field order and names match the TS).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbSheet {
    pub count: u32,
    pub cols: u32,
    pub tile_width: u32,
    pub tile_height: u32,
    #[serde(serialize_with = "ser_js_num")]
    pub every_sec: f64,
    pub tiles_per_sheet: u32,
    /// Sprite sheet file names (beside the .json), in time order; sheet i holds tiles [i*tilesPerSheet, (i+1)*tilesPerSheet).
    pub sheets: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ThumbOpts {
    /// Default 1.
    pub every_sec: Option<f64>,
    /// Default 160.
    pub width: Option<u32>,
}

/// JPEG sprite sheets of tiles every `every_sec`. Sheet 0 is `dest`, later ones `<name>-<n>.jpg`; `<name>.json` describes them.
pub async fn make_thumbs(src: &Path, dest: &Path, opts: ThumbOpts) -> Result<()> {
    let every = opts.every_sec.unwrap_or(1.0);
    let width = opts.width.unwrap_or(160);
    let info = probe(src).await?;
    let h = f64::from(info.height.unwrap_or(9));
    let w = f64::from(info.width.unwrap_or(16));
    let tile_height = ((((f64::from(width) * h / w) / 2.0).round() as u32) * 2).max(2);
    let plan = plan_sheets(info.duration_sec, every, tile_height);
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let stem = dest.with_extension("");
    let ext = dest.extension().map(|e| e.to_owned());
    let files: Vec<PathBuf> = plan
        .sheets
        .iter()
        .map(|s| {
            if s.index == 0 {
                return dest.to_path_buf();
            }
            let mut n = stem.clone().into_os_string();
            n.push(format!("-{}", s.index));
            if let Some(e) = &ext {
                n.push(".");
                n.push(e);
            }
            PathBuf::from(n)
        })
        .collect();
    let ffmpeg = &ffmpeg_path()?;
    // A picture is one frame with no time to sample: one tile, its first (only) frame scaled.
    let picture = info.kind == MediaKind::Image;
    for s in &plan.sheets {
        let vf = if picture {
            format!("scale={width}:{tile_height}")
        } else {
            format!(
                "fps=1/{},scale={width}:{tile_height},tile={}x{}",
                js_num(every),
                plan.cols,
                s.rows
            )
        };
        let src_os = src.as_os_str().to_owned();
        let (ss, t) = (
            js_num(f64::from(s.first_tile) * every),
            js_num(f64::from(s.tiles) * every),
        );
        with_temp_output(&files[s.index as usize], |tmp| async move {
            let mut args: Vec<OsString> = ["-y", "-hide_banner"].map(os).into();
            if !picture {
                args.extend(["-ss", &ss, "-t", &t].map(os));
            }
            args.push(os("-i"));
            args.push(src_os);
            args.extend(
                [
                    "-an",
                    "-vf",
                    &vf,
                    "-frames:v",
                    "1",
                    "-q:v",
                    "5",
                    "-update",
                    "1",
                ]
                .map(os),
            );
            args.push(tmp.into_os_string());
            run(ffmpeg, &args, RunOpts::default()).await.map(|_| ())
        })
        .await?;
    }
    let sheet = ThumbSheet {
        count: plan.count,
        cols: plan.cols,
        tile_width: width,
        tile_height,
        every_sec: every,
        tiles_per_sheet: plan.tiles_per_sheet,
        sheets: files
            .iter()
            .map(|f| {
                f.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect(),
    };
    let mut json = stem.into_os_string();
    json.push(".json");
    tokio::fs::write(
        PathBuf::from(json),
        serde_json::to_vec(&sheet).expect("serializable"),
    )
    .await?;
    Ok(())
}
