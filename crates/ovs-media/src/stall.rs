//! Tells a program that hangs from one that is only slow, by what it does rather than how long it takes.
use std::path::PathBuf;
use std::time::Duration;

/// How long a program may do nothing. A working encode on the slowest machine decodes or writes something in this
/// time; a hung one never does (seen on 2026-12-22: 25 minutes without a tick of CPU).
pub const STALL_LIMIT: Duration = Duration::from_secs(5 * 60);

/// CPU use within the limit that counts as work, in ms. ffmpeg's main thread wakes twice a second even when its
/// encoder hangs, which adds up to a few ms.
const WORK_CPU_MS: u64 = 100;

/// What a program has done so far: its CPU time in ms and its output file's size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Done {
    cpu_ms: u64,
    written: u64,
}

/// `None` when the CPU time cannot be read (the program just ended, or this system does not tell).
fn done(pid: u32, output: Option<&PathBuf>) -> Option<Done> {
    let pid = sysinfo::Pid::from_u32(pid);
    let mut sys = sysinfo::System::new().ok()?;
    sys.refresh_processes_specifics(
        sysinfo::ProcessesToUpdate::Some(&[pid]),
        true,
        sysinfo::ProcessRefreshKind::nothing().with_cpu(),
    );
    Some(Done {
        cpu_ms: sys.process(pid)?.accumulated_cpu_time(),
        written: output
            .and_then(|o| std::fs::metadata(o).ok())
            .map_or(0, |m| m.len()),
    })
}

/// Counts the quiet time of a program from one look at it to the next.
#[derive(Default)]
struct Quiet {
    since: Option<Done>,
    time: Duration,
}

impl Quiet {
    /// A look after `step`: how long nothing has been done. Small CPU use adds up over the quiet time, so work that
    /// is merely slow ends it.
    fn look(&mut self, step: Duration, now: Option<Done>) -> Duration {
        let same = matches!((self.since, now), (Some(was), Some(now))
            if now.written == was.written && now.cpu_ms < was.cpu_ms + WORK_CPU_MS);
        if same {
            self.time += step;
        } else {
            self.since = now;
            self.time = Duration::ZERO;
        }
        self.time
    }
}

/// Resolves once `pid` has done nothing for `limit`: no CPU use and no growth of `output`. The time is counted in
/// looks, so the hours a PC sleeps are not quiet time.
pub(crate) async fn stalled(pid: Option<u32>, output: Option<PathBuf>, limit: Duration) {
    let Some(pid) = pid else {
        return std::future::pending().await;
    };
    let step = (limit / 10).min(Duration::from_secs(5));
    let mut quiet = Quiet::default();
    loop {
        tokio::time::sleep(step).await;
        let output = output.clone();
        // Reading the process list takes a few ms: not on a runtime worker.
        let now = tokio::task::spawn_blocking(move || done(pid, output.as_ref()))
            .await
            .unwrap_or(None);
        if quiet.look(step, now) >= limit {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: Duration = Duration::from_secs(5);

    fn at(cpu_ms: u64, written: u64) -> Option<Done> {
        Some(Done { cpu_ms, written })
    }

    /// The longest quiet time over looks at `n` steps.
    fn longest(n: u64, f: impl Fn(u64) -> Option<Done>) -> Duration {
        let mut q = Quiet::default();
        (0..n).map(|i| q.look(STEP, f(i))).max().unwrap()
    }

    #[test]
    fn a_hung_program_reaches_the_limit() {
        assert!(longest(61, |_| at(16_160, 0)) >= STALL_LIMIT);
        // The few ms its main thread's wake-ups cost do not hide it.
        assert!(longest(61, |i| at(16_160 + i / 2, 0)) >= STALL_LIMIT);
    }

    #[test]
    fn slow_work_never_reaches_it() {
        // A tenth of a percent of one core, nothing written for an hour (VP9 keeps its file to itself for long).
        assert!(longest(720, |i| at(i * 5, 0)) < STALL_LIMIT / 2);
        // A few bytes a minute with no CPU to speak of.
        assert!(longest(720, |i| at(0, i / 12)) < STALL_LIMIT / 2);
    }

    #[test]
    fn a_program_that_cannot_be_looked_at_is_never_quiet() {
        assert_eq!(longest(720, |_| None), Duration::ZERO);
    }
}
