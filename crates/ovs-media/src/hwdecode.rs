//! GPU decoding for the jobs that read a whole source (proxies, thumbnail sheets): NVDEC through ffmpeg's `cuda`
//! hwaccel, the frames scaled with `scale_cuda` without leaving the card. On a 4K 60 fps H.264 game recording this
//! takes the CPU from every core busy to almost idle. Anything NVDEC cannot do falls back to the CPU path.

use crate::bin::{KEEP_FILTERS, rebuilt_filters};
use crate::encoders::detect_encoders;
use crate::probe::Probe;
use crate::{MediaError, Result};
use std::future::Future;

/// Where a source is decoded and scaled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decode {
    Cpu,
    /// NVDEC; the decoded frames stay on the GPU (`-hwaccel_output_format cuda`).
    Cuda,
}

impl Decode {
    /// The input options (before `-i`) for this decode.
    pub(crate) fn input_args(self) -> &'static [&'static str] {
        match self {
            Decode::Cpu => &KEEP_FILTERS,
            Decode::Cuda => &[
                KEEP_FILTERS[0],
                KEEP_FILTERS[1],
                "-hwaccel",
                "cuda",
                "-hwaccel_output_format",
                "cuda",
            ],
        }
    }
}

/// CUDA when the source can use it: an NVIDIA card (NVENC works here, so the driver is there) and a picture that
/// needs no turning. ffmpeg does not apply a rotation to frames that stay on the GPU, so a phone clip filmed upright
/// would come out on its side.
pub(crate) fn cuda_if(nvidia: bool, info: &Probe) -> Decode {
    if nvidia && !info.rotated {
        Decode::Cuda
    } else {
        Decode::Cpu
    }
}

/// [`cuda_if`] with the NVIDIA check done here (the encoder detection, cached after its first run).
pub(crate) async fn nvidia_decode(info: &Probe) -> Decode {
    let nvidia = detect_encoders()
        .await
        .is_ok_and(|e| e.available.iter().any(|a| a == "h264_nvenc"));
    cuda_if(nvidia, info)
}

/// Runs `attempt` with `decode`. When the GPU attempt fails inside ffmpeg (a codec NVDEC cannot read, a driver
/// problem), hangs there, or built its filters again part-way (see [`KEEP_FILTERS`], which the GPU does not follow),
/// runs it again on the CPU; a cancel or any other error is returned as it is. `attempt` gives what ffmpeg wrote to
/// stderr. Gives the decode that worked, so a caller with several runs on one source stops trying the GPU after it failed once.
pub(crate) async fn with_cpu_fallback<F, Fut>(decode: Decode, mut attempt: F) -> Result<Decode>
where
    F: FnMut(Decode) -> Fut,
    Fut: Future<Output = Result<String>>,
{
    if decode == Decode::Cuda {
        match attempt(Decode::Cuda).await {
            Ok(stderr) if rebuilt_filters(&stderr).is_none() => return Ok(Decode::Cuda),
            Ok(_) | Err(MediaError::Failed { .. } | MediaError::Stalled { .. }) => {}
            Err(e) => return Err(e),
        }
    }
    attempt(Decode::Cpu).await.map(|_| Decode::Cpu)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn failed() -> MediaError {
        MediaError::Failed {
            bin: "ffmpeg".into(),
            code: "1".into(),
            stderr_tail: "scale_cuda: unsupported input".into(),
        }
    }

    #[tokio::test]
    async fn a_failed_gpu_run_is_made_again_on_the_cpu() {
        let tried = RefCell::new(Vec::new());
        let used = with_cpu_fallback(Decode::Cuda, |d| {
            tried.borrow_mut().push(d);
            async move {
                if d == Decode::Cuda {
                    Err(failed())
                } else {
                    Ok(String::new())
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(used, Decode::Cpu);
        assert_eq!(*tried.borrow(), [Decode::Cuda, Decode::Cpu]);
    }

    /// A hung NVDEC run is ended by the stall guard; the CPU may still read the file.
    #[tokio::test]
    async fn a_gpu_run_that_hung_is_made_again_on_the_cpu() {
        let used = with_cpu_fallback(Decode::Cuda, |d| async move {
            match d {
                Decode::Cuda => Err(MediaError::Stalled {
                    tool: "ffmpeg".into(),
                    limit: crate::STALL_LIMIT,
                }),
                Decode::Cpu => Ok(String::new()),
            }
        })
        .await
        .unwrap();
        assert_eq!(used, Decode::Cpu);
    }

    /// On the GPU a change of the pictures part-way builds the filters again whatever [`KEEP_FILTERS`] says: ffmpeg
    /// calls it a success, but the tiles or frames before the change may be lost.
    #[tokio::test]
    async fn a_gpu_run_that_built_its_filters_again_is_made_again_on_the_cpu() {
        let used = with_cpu_fallback(Decode::Cuda, |_| async {
            Ok("[fc#0] Reconfiguring filter graph because hwaccel changed".into())
        })
        .await
        .unwrap();
        assert_eq!(used, Decode::Cpu);
    }

    #[tokio::test]
    async fn a_cancel_is_not_retried() {
        let tried = RefCell::new(0);
        let r = with_cpu_fallback(Decode::Cuda, |_| {
            *tried.borrow_mut() += 1;
            async { Err(MediaError::Cancelled) }
        })
        .await;
        assert!(matches!(r, Err(MediaError::Cancelled)));
        assert_eq!(*tried.borrow(), 1);
    }

    #[tokio::test]
    async fn the_cpu_path_runs_once() {
        let tried = RefCell::new(Vec::new());
        let used = with_cpu_fallback(Decode::Cpu, |d| {
            tried.borrow_mut().push(d);
            async { Ok(String::new()) }
        })
        .await
        .unwrap();
        assert_eq!((used, tried.into_inner()), (Decode::Cpu, vec![Decode::Cpu]));
    }
}
