use crate::bin::{ffmpeg_path, os, run};
use crate::colour::hdr_to_jpeg;
use crate::hwdecode::{Decode, nvidia_decode, with_cpu_fallback};
use crate::probe::{MediaKind, Probe, probe};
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

/// The filter of one sheet: a frame every `every` seconds, scaled to a tile, tiled `cols`×`rows`. On CUDA the scale
/// runs on the GPU and only the small tiles come back to memory for `tile`.
fn sheet_filter(
    every: f64,
    width: u32,
    tile_height: u32,
    cols: u32,
    rows: u32,
    decode: Decode,
    info: &Probe,
) -> Result<String> {
    let every = js_num(every);
    let hdr = hdr_to_jpeg(info, width, tile_height)?;
    Ok(match (decode, hdr) {
        (Decode::Cpu, None) => {
            format!("fps=1/{every},scale={width}:{tile_height},tile={cols}x{rows}")
        }
        (Decode::Cpu, Some(hdr)) => format!("fps=1/{every},{hdr},tile={cols}x{rows}"),
        // HDR keeps its ten bits on the way to memory.
        (Decode::Cuda, Some(hdr)) => format!(
            "fps=1/{every},scale_cuda={width}:{tile_height}:format=p010le,hwdownload,format=p010le,{hdr},tile={cols}x{rows}"
        ),
        (Decode::Cuda, None) => format!(
            "fps=1/{every},scale_cuda={width}:{tile_height}:format=nv12,hwdownload,format=nv12,tile={cols}x{rows}"
        ),
    })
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
    // A sheet decodes every frame of its span: on an NVIDIA card NVDEC does it (see hwdecode).
    let mut decode = if picture {
        Decode::Cpu
    } else {
        nvidia_decode(&info).await
    };
    for s in &plan.sheets {
        let (ss, t) = (
            js_num(f64::from(s.first_tile) * every),
            js_num(f64::from(s.tiles) * every),
        );
        let file = &files[s.index as usize];
        let attempt = |d: Decode| {
            let vf = if picture {
                Ok(format!("scale={width}:{tile_height}"))
            } else {
                sheet_filter(every, width, tile_height, plan.cols, s.rows, d, &info)
            };
            let src_os = src.as_os_str().to_owned();
            let (ss, t) = (ss.clone(), t.clone());
            with_temp_output(file, move |tmp| async move {
                let vf = vf?;
                let mut args: Vec<OsString> = ["-y", "-hide_banner"].map(os).into();
                args.extend(d.input_args().iter().copied().map(os));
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
                run(ffmpeg, &args, RunOpts::default())
                    .await
                    .map(|r| r.stderr)
            })
        };
        // After one failed GPU sheet the rest go straight to the CPU.
        decode = with_cpu_fallback(decode, attempt).await?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::probe::parse_probe;

    fn video(says: &str) -> Probe {
        parse_probe(&format!(r#"{{"streams":[{{"codec_type":"video","codec_name":"hevc","r_frame_rate":"30/1","avg_frame_rate":"30/1","width":3840,"height":2160{says}}}],"format":{{"duration":"1"}}}}"#)).unwrap()
    }

    #[test]
    fn a_sheet_samples_and_scales_on_the_gpu_then_tiles_in_memory() {
        let sheet = |every, rows, d, says: &str| {
            sheet_filter(every, 160, 90, 10, rows, d, &video(says)).unwrap()
        };
        assert_eq!(
            sheet(1.0, 37, Decode::Cuda, ""),
            "fps=1/1,scale_cuda=160:90:format=nv12,hwdownload,format=nv12,tile=10x37"
        );
        assert_eq!(
            sheet(2.0, 3, Decode::Cpu, ""),
            "fps=1/2,scale=160:90,tile=10x3"
        );
        // HDR comes to memory small, in its ten bits, and is converted there.
        let hdr = r#","color_space":"bt2020nc","color_primaries":"bt2020","color_transfer":"arib-std-b67""#;
        let s = sheet(1.0, 37, Decode::Cuda, hdr);
        assert!(
            s.starts_with("fps=1/1,scale_cuda=160:90:format=p010le,hwdownload,format=p010le,scale=160:90:in_color_matrix=bt2020:"),
            "{s}"
        );
        assert!(s.contains("lut3d=file="), "{s}");
    }
}
