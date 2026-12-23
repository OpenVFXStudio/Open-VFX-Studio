//! The recording state machine: pure, no clock and no timer. Every transition gets `now` (ms since epoch).
use ovs_project::Actor;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// How long an agent's request waits for the user's answer before it is refused (`noAnswer`).
pub const ASK_TIMEOUT_MS: i64 = 120_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Asking,
    Countdown,
    Recording,
    Paused,
    Saving,
    Done,
    Failed,
    Refused,
}

impl Phase {
    /// Not yet finished: anything but Done, Failed and Refused.
    pub fn is_live(self) -> bool {
        !matches!(self, Phase::Done | Phase::Failed | Phase::Refused)
    }

    pub fn name(self) -> &'static str {
        match self {
            Phase::Asking => "asking",
            Phase::Countdown => "countdown",
            Phase::Recording => "recording",
            Phase::Paused => "paused",
            Phase::Saving => "saving",
            Phase::Done => "done",
            Phase::Failed => "failed",
            Phase::Refused => "refused",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SourceKind {
    Screen,
    SystemSound,
    Webcam,
    Mic,
}

impl SourceKind {
    pub const ALL: [SourceKind; 4] = [
        SourceKind::Screen,
        SourceKind::SystemSound,
        SourceKind::Webcam,
        SourceKind::Mic,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sources {
    pub screen: Option<Source>,
    pub system_sound: bool,
    pub webcam: Option<Source>,
    pub mic: Option<Source>,
}

/// A voice recorded while the timeline plays: the microphone alone, put where it began.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Voice {
    /// The frame of the sequence it plays from.
    pub at: i64,
    /// Epoch ms at which the timeline began to play (the studio says it); none until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub played_at: Option<f64>,
}

/// A transition that the current phase does not allow; the text names the phase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransitionError(pub String);

impl std::fmt::Display for TransitionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TransitionError {}

#[derive(Debug, Clone)]
pub struct Recording {
    pub id: String,
    pub phase: Phase,
    pub by: Actor,
    pub note: Option<String>,
    pub sources: Sources,
    pub timeline: bool,
    pub sequence: String,
    /// Project-relative, forward slashes.
    pub dir: String,
    pub asked_at: i64,
    pub started_at: Option<i64>,
    /// Total time spent paused so far (closed pauses only).
    paused_ms: i64,
    /// When the current pause began, or when recording ended (stop), whichever applies.
    since: Option<i64>,
    /// Refused only: `denied`, `noAnswer` or `cancelled`.
    pub reason: Option<String>,
    /// Failed only: `{code, message}`.
    pub error: Option<Value>,
    pub utc_offset_min: i32,
    pub result: Option<Value>,
    /// The absolute folder of the project it records into (set by the hub): the recorder opens its files there, and
    /// a recorder adopting it after a restart says it again.
    pub project: Option<String>,
    /// A voice recorded while the timeline plays.
    pub voice: Option<Voice>,
}

impl Recording {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: String,
        by: Actor,
        sources: Sources,
        note: Option<String>,
        timeline: bool,
        sequence: String,
        dir: String,
        utc_offset_min: i32,
        now: i64,
        asks: bool,
    ) -> Recording {
        Recording {
            id,
            phase: if asks {
                Phase::Asking
            } else {
                Phase::Countdown
            },
            by,
            note,
            sources,
            timeline,
            sequence,
            dir,
            asked_at: now,
            started_at: None,
            paused_ms: 0,
            since: None,
            reason: None,
            error: None,
            utc_offset_min,
            result: None,
            project: None,
            voice: None,
        }
    }

    pub fn with_voice(mut self, voice: Option<Voice>) -> Recording {
        self.voice = voice;
        self
    }

    /// The studio began to play for this voice, at `at` (epoch ms). The first word counts.
    pub fn played(&mut self, at: f64) -> Result<(), TransitionError> {
        match (&mut self.voice, self.phase) {
            (Some(v), Phase::Recording | Phase::Saving) => {
                v.played_at.get_or_insert(at);
                Ok(())
            }
            (Some(_), _) => Err(self.wrong("play")),
            (None, _) => Err(TransitionError(
                "this recording is not a voice recorded while the timeline plays".into(),
            )),
        }
    }

    /// A recording that was already running in the recorder (adopted after a core restart): Recording, or Paused when
    /// `paused`, started at `started_at` with `elapsed_ms` recorded as of `now`.
    pub fn adopted(
        mut self,
        started_at: i64,
        paused: bool,
        elapsed_ms: i64,
        now: i64,
    ) -> Recording {
        self.phase = if paused {
            Phase::Paused
        } else {
            Phase::Recording
        };
        self.started_at = Some(started_at);
        self.paused_ms = (now - started_at - elapsed_ms.max(0)).max(0);
        self.since = paused.then_some(now);
        self
    }

    fn wrong(&self, what: &str) -> TransitionError {
        TransitionError(format!("cannot {what} while {}", self.phase.name()))
    }

    /// The user's answer to an agent's request.
    pub fn answer(&mut self, allow: bool, _now: i64) -> Result<(), TransitionError> {
        if self.phase != Phase::Asking {
            return Err(self.wrong("answer"));
        }
        if allow {
            self.phase = Phase::Countdown;
        } else {
            self.refuse("denied");
        }
        Ok(())
    }

    /// The countdown ended and capture began.
    pub fn started(&mut self, now: i64) -> Result<(), TransitionError> {
        if self.phase != Phase::Countdown {
            return Err(self.wrong("start"));
        }
        self.phase = Phase::Recording;
        self.started_at = Some(now);
        Ok(())
    }

    pub fn pause(&mut self, now: i64) -> Result<(), TransitionError> {
        if self.phase != Phase::Recording {
            return Err(self.wrong("pause"));
        }
        if self.voice.is_some() {
            return Err(TransitionError(
                "a voice recorded while the timeline plays has no pause: the picture goes on. Stop it instead.".into(),
            ));
        }
        self.phase = Phase::Paused;
        self.since = Some(now);
        Ok(())
    }

    pub fn resume(&mut self, now: i64) -> Result<(), TransitionError> {
        if self.phase != Phase::Paused {
            return Err(self.wrong("resume"));
        }
        self.paused_ms += now - self.since.unwrap_or(now);
        self.since = None;
        self.phase = Phase::Recording;
        Ok(())
    }

    /// Asking: cancelled. Countdown, Recording or Paused: saving.
    pub fn stop(&mut self, now: i64) -> Result<(), TransitionError> {
        match self.phase {
            Phase::Asking => self.refuse("cancelled"),
            Phase::Countdown => self.phase = Phase::Saving,
            Phase::Recording => {
                self.since = Some(now);
                self.phase = Phase::Saving;
            }
            // `since` already holds when the pause began, which is when recording ended.
            Phase::Paused => self.phase = Phase::Saving,
            _ => return Err(self.wrong("stop")),
        }
        Ok(())
    }

    pub fn saved_ok(&mut self, result: Value) -> Result<(), TransitionError> {
        if self.phase != Phase::Saving {
            return Err(self.wrong("finish saving"));
        }
        self.phase = Phase::Done;
        self.result = Some(result);
        Ok(())
    }

    /// Anything live can fail.
    pub fn fail(&mut self, code: &str, message: &str, now: i64) -> Result<(), TransitionError> {
        if !self.phase.is_live() {
            return Err(self.wrong("fail"));
        }
        if self.phase == Phase::Recording {
            self.since = Some(now);
        }
        self.phase = Phase::Failed;
        self.error = Some(json!({ "code": code, "message": message }));
        Ok(())
    }

    /// Refuses an unanswered request once [`ASK_TIMEOUT_MS`] has passed.
    pub fn time_out(&mut self, now: i64) -> Result<(), TransitionError> {
        if self.phase != Phase::Asking {
            return Err(self.wrong("time out"));
        }
        if now - self.asked_at < ASK_TIMEOUT_MS {
            return Err(TransitionError(
                "cannot time out while asking: the answer is still awaited".into(),
            ));
        }
        self.refuse("noAnswer");
        Ok(())
    }

    fn refuse(&mut self, reason: &str) {
        self.phase = Phase::Refused;
        self.reason = Some(reason.into());
    }

    /// Time spent in Recording, pauses excluded; frozen once recording has ended.
    pub fn elapsed_ms(&self, now: i64) -> i64 {
        let Some(started) = self.started_at else {
            return 0;
        };
        let end = match self.phase {
            Phase::Recording => now,
            _ => self.since.unwrap_or(now),
        };
        (end - started - self.paused_ms).max(0)
    }

    pub fn view(&self, now: i64) -> Value {
        json!({
            "id": self.id,
            "phase": self.phase,
            "by": self.by,
            "note": self.note,
            "sources": self.sources,
            "timeline": self.timeline,
            "sequence": self.sequence,
            "dir": self.dir,
            "askedAt": self.asked_at,
            "startedAt": self.started_at,
            "reason": self.reason,
            "error": self.error,
            "utcOffsetMin": self.utc_offset_min,
            "result": self.result,
            "project": self.project,
            "voice": self.voice,
            "elapsedMs": self.elapsed_ms(now),
            "at": now,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ovs_project::{Actor, ActorKind};

    fn agent() -> Actor {
        Actor {
            kind: ActorKind::Agent,
            name: "claude".into(),
        }
    }

    fn rec(asks: bool) -> Recording {
        Recording::new(
            "r1".into(),
            agent(),
            Sources {
                screen: Some(Source {
                    id: "s1".into(),
                    name: "Screen 1".into(),
                }),
                system_sound: true,
                webcam: None,
                mic: None,
            },
            Some("demo".into()),
            true,
            "seq1".into(),
            "recordings/r1".into(),
            -540,
            1000,
            asks,
        )
    }

    #[test]
    fn agent_start_asks_and_user_start_counts_down() {
        assert_eq!(rec(true).phase, Phase::Asking);
        assert_eq!(rec(false).phase, Phase::Countdown);
    }

    #[test]
    fn allow_counts_down_and_deny_refuses() {
        let mut a = rec(true);
        a.answer(true, 2000).unwrap();
        assert_eq!(a.phase, Phase::Countdown);
        let mut b = rec(true);
        b.answer(false, 2000).unwrap();
        assert_eq!(b.phase, Phase::Refused);
        assert_eq!(b.reason.as_deref(), Some("denied"));
        assert!(!b.phase.is_live());
    }

    #[test]
    fn no_answer_in_two_minutes_refuses() {
        let mut r = rec(true);
        assert!(r.time_out(r.asked_at + 119_999).is_err());
        assert_eq!(r.phase, Phase::Asking);
        r.time_out(r.asked_at + 120_000).unwrap();
        assert_eq!(r.phase, Phase::Refused);
        assert_eq!(r.reason.as_deref(), Some("noAnswer"));
    }

    #[test]
    fn elapsed_excludes_pauses() {
        let mut r = rec(false);
        r.started(1000).unwrap();
        r.pause(4000).unwrap();
        assert_eq!(r.elapsed_ms(8000), 3000);
        r.resume(9000).unwrap();
        assert_eq!(r.elapsed_ms(10_000), 4000);
    }

    #[test]
    fn stop_while_asking_is_cancelled_and_stop_while_recording_saves() {
        let mut a = rec(true);
        a.stop(2000).unwrap();
        assert_eq!(a.phase, Phase::Refused);
        assert_eq!(a.reason.as_deref(), Some("cancelled"));
        let mut b = rec(false);
        b.started(1000).unwrap();
        b.stop(5000).unwrap();
        assert_eq!(b.phase, Phase::Saving);
        assert_eq!(b.elapsed_ms(9000), 4000);
        b.saved_ok(serde_json::json!({"ok": true})).unwrap();
        assert_eq!(b.phase, Phase::Done);
    }

    #[test]
    fn wrong_transitions_are_refused() {
        let mut c = rec(false);
        assert!(c.pause(1).is_err());
        assert!(c.saved_ok(serde_json::json!({})).is_err());
        c.started(1).unwrap();
        assert!(c.resume(2).is_err());
        assert!(c.answer(true, 2).is_err());
        let mut a = rec(true);
        assert!(a.started(1).is_err());
        let err = a.pause(1).unwrap_err();
        assert!(err.0.contains("asking"));
    }

    #[test]
    fn view_has_elapsed_and_camel_case() {
        let mut r = rec(false);
        r.started(1000).unwrap();
        let v = r.view(3000);
        assert_eq!(v["elapsedMs"], 2000);
        assert_eq!(v["at"], 3000);
        assert_eq!(v["utcOffsetMin"], -540);
        assert_eq!(v["phase"], "recording");
        for k in ["askedAt", "startedAt", "elapsedMs"] {
            assert!(v.get(k).is_some(), "{k}");
        }
        assert!(v["sources"].get("systemSound").is_some());
    }

    #[test]
    fn fail_freezes_the_clock_and_shapes_the_error() {
        let mut r = rec(false);
        r.started(1000).unwrap();
        r.fail("encoder", "ffmpeg died", 6000).unwrap();
        assert_eq!(r.phase, Phase::Failed);
        assert_eq!(r.elapsed_ms(7000), 5000);
        assert_eq!(r.elapsed_ms(99_000), 5000);
        let v = r.view(99_000);
        assert_eq!(v["error"]["code"], "encoder");
        assert_eq!(v["error"]["message"], "ffmpeg died");
        assert!(r.fail("x", "y", 1).is_err());
    }

    #[test]
    fn stop_from_paused_and_countdown() {
        let mut r = rec(false);
        r.started(1000).unwrap();
        r.pause(4000).unwrap();
        r.stop(9000).unwrap();
        assert_eq!(r.phase, Phase::Saving);
        assert_eq!(r.elapsed_ms(20_000), 3000);
        r.saved_ok(serde_json::json!({})).unwrap();
        assert_eq!(r.phase, Phase::Done);
        let mut c = rec(false);
        c.stop(1500).unwrap();
        assert_eq!(c.phase, Phase::Saving);
        assert_eq!(c.elapsed_ms(5000), 0);
    }

    #[test]
    fn an_adopted_recording_keeps_its_start_and_elapsed() {
        let r = rec(false).adopted(1000, false, 7000, 20_000);
        assert_eq!(r.phase, Phase::Recording);
        assert_eq!(r.started_at, Some(1000));
        assert_eq!(r.elapsed_ms(20_000), 7000);
        assert_eq!(r.elapsed_ms(21_000), 8000);
        let mut p = rec(false).adopted(1000, true, 4000, 20_000);
        assert_eq!(p.phase, Phase::Paused);
        assert_eq!(p.elapsed_ms(90_000), 4000);
        p.resume(30_000).unwrap();
        assert_eq!(p.elapsed_ms(31_000), 5000);
    }

    #[test]
    fn time_out_outside_asking_is_refused() {
        let mut r = rec(false);
        assert!(r.time_out(10_000_000).is_err());
        assert_eq!(r.phase, Phase::Countdown);
    }
}
