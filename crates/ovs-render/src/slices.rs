//! One slice of the sound, mixed. Every sound in it is an input of ffmpeg, named with its whole path on the command line,
//! and Windows has room for 32,767 characters there (some 300 sounds): a slice with more is mixed in parts, and the
//! parts together. A mix is a sum, so the samples are the same. A child of `render_timeline`.
use super::*;
use crate::compose::graph::{Graph, GraphError};

/// The most characters the inputs of one run may take: what is left is for the rest of the command.
const ROOM: usize = 24_000;

/// The graphs that mix `layers`, each with no more inputs than fit on a command line: one, nearly always.
pub(super) fn parts(
    layers: &[Layer],
    graph: impl Fn(&[Layer]) -> Result<Graph, GraphError>,
) -> Result<Vec<Graph>, GraphError> {
    let (mut out, mut left) = (vec![], vec![layers]);
    while let Some(l) = left.pop() {
        let g = graph(l)?;
        // (Windows counts UTF-16 units; three more for a pair of quotes and a space.)
        let long = |a: &String| a.encode_utf16().count() + 3;
        if l.len() > 1 && g.inputs.iter().flatten().map(long).sum::<usize>() > ROOM {
            let (a, b) = l.split_at(l.len() / 2);
            left.extend([b, a]);
        } else {
            out.push(g);
        }
    }
    Ok(out)
}

/// Mixes the `parts` of a slice into the 32-bit float WAV `dest`. The filter graph is written to `script`; what is made on
/// the way lies beside it and goes again.
pub(super) async fn mix(
    ffmpeg: &Path,
    parts: &[Graph],
    script: &Path,
    sample_rate: &str,
    dest: &Path,
    cancel: Option<&CancellationToken>,
) -> Result<(), RenderError> {
    let one = One {
        ffmpeg,
        script,
        sample_rate,
        cancel,
    };
    let inputs = |g: &Graph| g.inputs.iter().flatten().map(os).collect();
    if let [g] = parts {
        return one.run(inputs(g), &g.filter, &g.audio_out, dest).await;
    }
    let beside = script.parent().unwrap_or(Path::new("."));
    let work = ovs_media::TempDir::new_in(beside, "parts").await?;
    let (mut files, mut labels) = (vec![], String::new());
    for (i, g) in parts.iter().enumerate() {
        let part = work.path().join(format!("{i}.wav"));
        one.run(inputs(g), &g.filter, &g.audio_out, &part).await?;
        files.extend([os("-i"), part.into_os_string()]);
        labels += &format!("[{i}:a]");
    }
    let n = parts.len();
    let sum = format!("{labels}amix=inputs={n}:duration=longest:normalize=0[aout]");
    one.run(files, &sum, "[aout]", dest).await
}

/// What the runs of one slice have in common.
struct One<'a> {
    ffmpeg: &'a Path,
    script: &'a Path,
    sample_rate: &'a str,
    cancel: Option<&'a CancellationToken>,
}

impl One<'_> {
    async fn run(
        &self,
        inputs: Vec<OsString>,
        graph: &str,
        out: &str,
        dest: &Path,
    ) -> Result<(), RenderError> {
        tokio::fs::write(self.script, graph).await?;
        let mut args: Vec<OsString> = vec![os("-y"), os("-hide_banner")];
        args.extend(inputs);
        args.extend([os("-/filter_complex"), self.script.as_os_str().to_owned()]);
        args.extend(["-map", out, "-c:a", "pcm_f32le", "-ar", self.sample_rate].map(os));
        let opts = RunOpts {
            cancel: self.cancel.cloned(),
            ..Default::default()
        };
        ffmpeg_to(self.ffmpeg, dest, args, opts).await
    }
}
