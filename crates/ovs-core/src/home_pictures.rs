//! The pictures of the recent projects, for the home screen (Open-VFX-Studio-dev specs/2026-12-23-home-screen.md): one
//! cover, three moments, and for the newest few a loop of some seconds without sound.
//!
//! They are made when nobody needs the computer: when a project was left, when it lies open untouched, and for the
//! projects that have none yet (those of an OVS before 0.2.0) while the home screen is shown. One project at a time, with
//! the lowest priority, and whatever anybody starts ends it at once. Nothing is written into a project: the files are in
//! `<OVS home>/pictures/<key>/`, a new key for every set, and go with the entry of `recent.json` that names them.
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{Path as UrlPath, State as AxState};
use axum::http::{HeaderMap, HeaderValue, header};
use axum::response::Response;
use axum::routing::get;
use ovs_project::{Item, State, TrackKind};
use ovs_render::effects::FrameRig;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{broadcast, watch};
use tokio::time::Instant;

use crate::errors::{ApiError, ApiResult};
use crate::events::CoreEvent;
use crate::frame::{FrameReq, render_frame_rgb, render_loop, size_at};
use crate::jobs::Job;
use crate::recent::RecentProject;
use crate::server::{AppState, WsListener};

mod choose;
use choose::Shot;

/// The longest side of the cover, of the loop, and of the small pictures.
const COVER: i64 = 1920;
const LOOP: i64 = 1280;
const SMALL: i64 = 480;
/// How wide a loop is at least: an upright one fills the wide wall too.
const LOOP_WIDE: i64 = 1080;
/// How long a loop is, and how short a video still gets one, in seconds.
const LOOP_SEC: f64 = 4.0;
const LOOP_LEAST: f64 = 1.0;
/// How many of the newest projects get pictures without having been opened, and how many get a loop.
const LOOK_AT: usize = 8;
const LOOPS: usize = 4;
/// From this place in the list on, a loop is given up.
const LOOPS_KEPT: usize = 12;
/// The longest that stills, or a loop, may take: a project that needs longer does without.
const STILLS_LIMIT: Duration = Duration::from_secs(120);
const LOOP_LIMIT: Duration = Duration::from_secs(180);

/// The pictures an entry of the list has.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Pictures {
    /// The folder they are in.
    pub key: String,
    /// What the timeline was when they were made ([`stamp`]).
    pub of: String,
    /// The cover's size.
    pub width: i64,
    pub height: i64,
    /// The length of the timeline they are of.
    pub seconds: f64,
    /// The frame that is the cover.
    pub at: i64,
    /// Where in the loop the cover's frame is, in seconds. None: there is no loop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loop_from: Option<f64>,
}

const COVER_FILE: &str = "cover.jpg";
const SMALL_FILE: &str = "small.jpg";
const MOMENT_FILES: [&str; 3] = ["1.jpg", "2.jpg", "3.jpg"];
const LOOP_FILE: &str = "loop.webm";

fn folder(home: &Path) -> PathBuf {
    home.join("pictures")
}

fn is_key(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Removes the files of a set. Blocking.
pub(crate) fn forget(home: &Path, key: &str) {
    if is_key(key) {
        ovs_media::remove_dir_soon(&folder(home).join(key));
    }
}

/// Removes the loop of a set. Blocking.
pub(crate) fn forget_loop(home: &Path, key: &str) {
    if is_key(key) {
        let _ = std::fs::remove_file(folder(home).join(key).join(LOOP_FILE));
    }
}

/// `picture` of an entry of `GET /api/recent`; null when there is none. Blocking (one look at a file).
pub(crate) fn wire(home: &Path, media_token: &str, p: Option<&Pictures>) -> Value {
    let Some(p) = p.filter(|p| is_key(&p.key)) else {
        return Value::Null;
    };
    if !folder(home).join(&p.key).join(COVER_FILE).is_file() {
        return Value::Null;
    }
    let url = |f: &str| format!("/media/project-picture/{}/{f}?mt={media_token}", p.key);
    json!({
        "cover": url(COVER_FILE), "small": url(SMALL_FILE), "moments": MOMENT_FILES.map(url),
        "loop": p.loop_from.map(|_| url(LOOP_FILE)), "loopFrom": p.loop_from,
        "width": p.width, "height": p.height, "seconds": p.seconds, "stamp": p.key,
    })
}

pub fn router() -> Router<AppState> {
    Router::new().route(crate::auth::PROJECT_PICTURE_ROUTE, get(file))
}

/// A file of a set. They show other projects than the open one, so only the core's own page gets them: no CORS header,
/// and a page of another origin (a scene, an effect) is refused.
async fn file(
    AxState(app): AxState<AppState>,
    UrlPath((key, name)): UrlPath<(String, String)>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    crate::routes::media::own_page(&headers)?;
    let site = headers.get("sec-fetch-site").map(HeaderValue::as_bytes);
    if !matches!(site, None | Some(b"same-origin" | b"none")) {
        return Err(ApiError::forbidden("cross-origin request refused"));
    }
    let known = [COVER_FILE, SMALL_FILE, LOOP_FILE].contains(&name.as_str())
        || MOMENT_FILES.contains(&name.as_str());
    if !known || !is_key(&key) {
        return Err(ApiError::not_found("file not found"));
    }
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let mut answer =
        crate::routes::media::send_file(&folder(&app.home).join(key).join(name), range).await?;
    // Another set has another address.
    answer.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=86400, immutable"),
    );
    Ok(answer)
}

/// How long nobody may have done anything before pictures are made.
#[derive(Debug, Clone, Copy)]
pub struct Pace {
    /// After the core has started, whatever comes.
    pub start: Duration,
    /// After a project was left, for that project.
    pub left: Duration,
    /// While a project is open, for that project.
    pub open: Duration,
    /// On the home screen, for the projects that have none.
    pub home: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Pace {
            // The opening is over and the home screen's film hangs.
            start: Duration::from_secs(8),
            left: Duration::from_secs(2),
            open: Duration::from_secs(30),
            // They look at it, and it has no picture.
            home: Duration::from_secs(3),
        }
    }
}

/// When somebody last did something: a person at the studio, an agent, anyone who changes anything through the API.
pub struct Activity {
    last: watch::Sender<Instant>,
    /// The timeline last shown and the frame the playhead was at.
    shown: Mutex<Option<(String, i64)>>,
}

impl Default for Activity {
    fn default() -> Self {
        Activity {
            last: watch::Sender::new(Instant::now()),
            shown: Mutex::default(),
        }
    }
}

impl Activity {
    pub fn touch(&self) {
        self.last.send_replace(Instant::now());
    }

    fn playhead(&self, seq: &str) -> Option<i64> {
        let shown = self.shown.lock().unwrap_or_else(|e| e.into_inner());
        shown.as_ref().filter(|(s, _)| s == seq).map(|(_, at)| *at)
    }
}

impl WsListener for Activity {
    /// `{type: "here", sequence, at}`: somebody works in the studio, or plays, with the playhead there.
    fn on_text(&self, _conn: u64, text: &str) {
        let Ok(m) = serde_json::from_str::<Value>(text) else {
            return;
        };
        if m["type"] != "here" {
            return;
        }
        if let (Some(seq), Some(at)) = (m["sequence"].as_str(), m["at"].as_f64()) {
            let mut shown = self.shown.lock().unwrap_or_else(|e| e.into_inner());
            *shown = Some((seq.to_string(), at as i64));
        }
        self.touch();
    }
    fn on_close(&self, _conn: u64) {}
}

/// What pictures are made of.
struct Subject {
    dir: PathBuf,
    state: Arc<State>,
    seq: String,
}

/// The longest side of the loop of a video of this shape.
fn loop_long(width: i64, height: i64) -> i64 {
    let (w, h) = (width.max(1), height.max(1));
    LOOP.max(LOOP_WIDE * h / w).min(COVER)
}

impl Subject {
    /// The project in `dir` as it is on disk. Blocking.
    fn read(dir: &Path) -> ApiResult<Subject> {
        let state = Arc::new(crate::service::read_project_file(dir)?);
        let seq = crate::timelines::remembered(dir)
            .filter(|s| state.sequences.contains_key(s))
            .unwrap_or_else(|| state.project.main_sequence.clone());
        Ok(Subject {
            dir: dir.to_path_buf(),
            state,
            seq,
        })
    }

    /// The length of what is seen, in frames.
    fn length(&self) -> i64 {
        let tracks = (self.state.sequences.get(&self.seq)).map_or(&[][..], |s| &s.tracks);
        let seen = tracks.iter().filter(|t| t.kind != TrackKind::Audio);
        (seen.flat_map(|t| &t.items).map(Item::end).max()).unwrap_or(0)
    }

    /// Changes when what the timeline shows does: it, the timelines in it, their footage and scenes. Blocking.
    fn stamp(&self) -> String {
        let p = &self.state.project;
        let size = self.state.frame_of(&self.seq);
        let mut said = format!("1 {} {} {} {}", self.seq, size.width, size.height, p.fps);
        let mut ids = vec![self.seq.clone()];
        let mut i = 0;
        while let Some(s) = ids.get(i).and_then(|id| self.state.sequences.get(id)) {
            for item in s.tracks.iter().flat_map(|t| &t.items) {
                match item {
                    Item::Sequence(q) if !ids.contains(&q.sequence) => {
                        ids.push(q.sequence.clone());
                    }
                    Item::Scene(c) => {
                        let m = std::fs::metadata(self.dir.join(&c.src)).ok();
                        let when = m.as_ref().and_then(|m| m.modified().ok());
                        said += &format!("\n{} {:?} {when:?}", c.src, m.map(|m| m.len()));
                    }
                    _ => {}
                }
            }
            let mut tracks = serde_json::to_value(&s.tracks).unwrap_or_default();
            without_versions(&mut tracks);
            said += &format!("\n{tracks}");
            i += 1;
        }
        for a in p
            .assets
            .values()
            .filter(|a| said.contains(&json!(a.id).to_string()))
            .collect::<Vec<_>>()
        {
            said += &format!("\n{} {} {:?}", a.id, a.path, a.missing);
        }
        ovs_render::scene::sha(&[said.as_bytes()])
    }

    fn frame(&self, app: &AppState, rig: &Arc<FrameRig>, at: i64, long: i64) -> FrameReq {
        let size = self.state.frame_of(&self.seq);
        let (w, h) = (size.width.max(1), size.height.max(1));
        let long = long.min(w.max(h));
        FrameReq {
            project_dir: self.dir.clone(),
            state: self.state.clone(),
            sequence_id: self.seq.clone(),
            at,
            width: Some((w * long / w.max(h)).max(2)),
            scene_runtime: app.svc.scene_runtime().to_path_buf(),
            effect_rig: rig.clone(),
        }
    }
}

/// An item's version counts its edits, also those taken back.
fn without_versions(v: &mut Value) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(without_versions),
        Value::Object(o) => {
            o.remove("version");
            o.values_mut().for_each(without_versions);
        }
        _ => {}
    }
}

struct Maker {
    app: AppState,
    rig: Arc<FrameRig>,
    /// What cannot be made, until something in it changes: `<stamp>` for the stills, `<stamp> loop`.
    failed: Mutex<HashSet<String>>,
    /// The projects of the list looked at since they were last open, for a cover and (true) for a loop.
    looked: Mutex<HashSet<(PathBuf, bool)>>,
}

fn io(e: std::io::Error) -> ApiError {
    ApiError::internal(e.to_string())
}

async fn blocking<R: Send + 'static>(f: impl FnOnce() -> R + Send + 'static) -> ApiResult<R> {
    let done = tokio::task::spawn_blocking(f).await;
    done.map_err(|e| ApiError::internal(e.to_string()))
}

impl Maker {
    /// The cover and the moments of `s` as a new set, or None when it shows nothing.
    async fn stills(&self, s: &Subject, of: String) -> ApiResult<Option<Pictures>> {
        let len = s.length();
        if len <= 0 {
            return Ok(None);
        }
        let playhead = self.app.activity.playhead(&s.seq);
        let mut shots = Vec::new();
        let mut failed = None;
        let size = s.state.frame_of(&s.seq);
        let shaped = s.state.shaped(&s.seq);
        for at in choose::places(len, playhead) {
            let req = s.frame(&self.app, &self.rig, at, SMALL);
            let wide = size_at(&shaped.project, req.width.unwrap_or(SMALL)).0 as usize;
            match render_frame_rgb(req).await {
                Ok(px) => shots.push(Shot { at, wide, px }),
                // A file that is missing there: the rest still has a picture.
                Err(e) => failed = Some(e),
            }
        }
        let Some((cover, moments)) = choose::choose(&shots, playhead) else {
            return failed.map_or(Ok(None), Err);
        };
        let mut set = ovs_media::TempDir::new_in(&folder(&self.app.home), "new")
            .await
            .map_err(io)?;
        let at = shots[cover].at;
        let req = s.frame(&self.app, &self.rig, at, COVER);
        let (width, height) = size_at(&shaped.project, req.width.unwrap_or(size.width));
        let large = render_frame_rgb(req).await?;
        let small = [cover, moments[0], moments[1], moments[2]].map(|i| &shots[i]);
        let names = [
            SMALL_FILE,
            MOMENT_FILES[0],
            MOMENT_FILES[1],
            MOMENT_FILES[2],
        ];
        let files = [(COVER_FILE, width as usize, &large)].into_iter().chain(
            names
                .into_iter()
                .zip(small)
                .map(|(f, s)| (f, s.wide, &s.px)),
        );
        for (name, wide, px) in files {
            let size = (wide as i64, (px.len() / wide) as i64);
            let jpeg = crate::frame_sheet::jpeg(&s.dir, size, px.as_flattened()).await?;
            // Not flushed: made again when it is not whole.
            tokio::fs::write(set.path().join(name), jpeg)
                .await
                .map_err(io)?;
        }
        let key = crate::jobs::hex(&crate::jobs::random_bytes(16).map_err(io)?);
        let to = folder(&self.app.home).join(&key);
        // Not flushed: as above.
        tokio::fs::rename(set.path(), &to).await.map_err(io)?;
        set.keep();
        Ok(Some(Pictures {
            key,
            of,
            width,
            height,
            seconds: len as f64 / s.state.project.fps,
            at,
            loop_from: None,
        }))
    }

    /// The loop of the set `p`; None when the video is too short for one.
    async fn moving(&self, s: &Subject, p: &Pictures) -> ApiResult<Option<Pictures>> {
        let (len, fps) = (s.length(), s.state.project.fps);
        let (start, n) = choose::stretch(p.at, len, (LOOP_SEC * fps).round() as i64);
        if (n as f64) < LOOP_LEAST * fps {
            return Ok(None);
        }
        let req = s.frame(&self.app, &self.rig, start, loop_long(p.width, p.height));
        let (_scratch, made) = render_loop(req, n).await?;
        let to = folder(&self.app.home).join(&p.key).join(LOOP_FILE);
        // Not flushed: as above.
        tokio::fs::rename(&made, &to).await.map_err(io)?;
        Ok(Some(Pictures {
            loop_from: Some((p.at - start) as f64 / fps),
            ..p.clone()
        }))
    }

    /// Does `work` within `limit`, aside from everything (what it keeps for itself goes with it).
    async fn aside<T>(
        &self,
        limit: Duration,
        work: impl Future<Output = ApiResult<T>>,
    ) -> ApiResult<T> {
        let own = ovs_media::TempDir::new_in(&folder(&self.app.home), "work")
            .await
            .map_err(io)?;
        let done = tokio::time::timeout(limit, ovs_media::aside(own.path().to_path_buf(), work));
        let r = done.await;
        self.rig.shut();
        r.map_err(|_| ApiError::internal("the pictures took too long"))?
    }

    /// Nobody waits for them, so nobody is told but the log. Being cut short is no fault.
    fn tell(&self, what: &str, dir: &Path, e: Option<ApiError>) {
        if let Some(e) = e {
            eprintln!(
                "ovs core: no {what} of {} for the home screen: {e}",
                dir.display()
            );
        }
    }

    /// Writes a set into the list, and tells the home screen.
    async fn publish(&self, dir: &Path, p: Pictures) -> ApiResult<()> {
        let (home, dir) = (self.app.home.clone(), dir.to_path_buf());
        blocking(move || crate::recent::pictured(&home, &dir, p, LOOPS_KEPT)).await?;
        self.app.svc.bus().emit(&CoreEvent::Recent {});
        Ok(())
    }

    /// Makes what `s`, at place `rank` of the list, lacks; the loop only if `moving`. True when anything was tried.
    async fn bring(
        &self,
        s: Subject,
        rank: usize,
        entry: &RecentProject,
        moving: bool,
    ) -> ApiResult<bool> {
        let s = Arc::new(s);
        let of = {
            let s = s.clone();
            blocking(move || s.stamp()).await?
        };
        let failed = |what: &str| {
            let mut f = self.failed.lock().unwrap_or_else(|e| e.into_inner());
            f.insert(what.to_string());
        };
        let has_failed = |what: &str| {
            let f = self.failed.lock().unwrap_or_else(|e| e.into_inner());
            f.contains(what)
        };
        let mut have = entry.pictures.clone().filter(|p| p.of == of);
        let mut tried = false;
        if have.is_none() && !has_failed(&of) {
            tried = true;
            match self
                .aside(STILLS_LIMIT, Box::pin(self.stills(&s, of.clone())))
                .await
            {
                Ok(Some(p)) => {
                    self.publish(&s.dir, p.clone()).await?;
                    have = Some(p);
                }
                r => {
                    self.tell("pictures", &s.dir, r.err());
                    failed(&of);
                }
            }
        }
        let of_loop = format!("{of} loop");
        if let Some(p) = have
            && moving
            && p.loop_from.is_none()
            && rank < LOOPS
            && !has_failed(&of_loop)
        {
            tried = true;
            match self.aside(LOOP_LIMIT, Box::pin(self.moving(&s, &p))).await {
                Ok(Some(p)) => self.publish(&s.dir, p).await?,
                r => {
                    self.tell("loop", &s.dir, r.err());
                    failed(&of_loop);
                }
            }
        }
        Ok(tried)
    }

    /// The one next thing to do. False when there is none.
    async fn next(&self, open: Option<&Path>, left: Option<&Path>) -> ApiResult<bool> {
        let home = self.app.home.clone();
        let list = blocking(move || crate::recent::load_recent(&home)).await?;
        let place = |dir: &Path| {
            let dir = dir.to_string_lossy();
            list.iter()
                .position(|p| crate::recent::same_dir(&p.dir, &dir))
        };
        if let Some(dir) = open {
            let (now, state) = self.app.svc.require()?;
            let seq = self.app.svc.open_sequence()?;
            let Some(i) = place(dir).filter(|_| now == dir) else {
                return Ok(false);
            };
            let s = Subject {
                dir: now,
                state,
                seq,
            };
            return self.bring(s, i, &list[i], true).await;
        }
        let read = |dir: PathBuf| async move { blocking(move || Subject::read(&dir)).await? };
        if let Some(dir) = left {
            let Some(i) = place(dir) else {
                return Ok(false);
            };
            return self
                .bring(read(dir.to_path_buf()).await?, i, &list[i], true)
                .await;
        }
        let newest: Vec<RecentProject> = list.iter().take(LOOK_AT).cloned().collect();
        let there = {
            let (presence, newest) = (self.app.presence.clone(), newest.clone());
            blocking(move || presence.look(&newest, Duration::from_millis(250))).await?
        };
        // The covers of all of them first: a loop takes far longer.
        let there: Vec<bool> = (there.iter())
            .map(|s| s.as_ref().is_some_and(|s| s.exists))
            .collect();
        for n in 0..newest.len() * 2 {
            let (moving, i) = (n >= newest.len(), n % newest.len());
            let p = &newest[i];
            let lacks = match &p.pictures {
                None => !moving,
                Some(h) => moving && h.loop_from.is_none() && i < LOOPS,
            };
            let dir = PathBuf::from(&p.dir);
            let new = || {
                let looked = self.looked.lock().unwrap_or_else(|e| e.into_inner());
                !looked.contains(&(dir.clone(), moving))
            };
            if !lacks || !there[i] || !new() {
                continue;
            }
            // Once looked at, it has what it can have; not when it was cut short.
            let done = match read(dir.clone()).await {
                Ok(s) => self.bring(s, i, p, moving).await,
                Err(_) => Ok(false),
            };
            let mut looked = self.looked.lock().unwrap_or_else(|e| e.into_inner());
            looked.insert((dir, moving));
            if done.unwrap_or(false) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Whether something runs that needs the computer.
    fn busy(&self) -> bool {
        self.app.svc.jobs().list().iter().any(|j| j.state.is_live())
            || self.app.chat.working()
            || self.app.recording.active().is_some()
    }

    async fn run(
        &self,
        pace: Pace,
        mut touched: watch::Receiver<Instant>,
        mut jobs: broadcast::Receiver<Job>,
    ) {
        let began = Instant::now();
        // When a job was last seen to run.
        let mut worked = began;
        let mut open = self.app.svc.dir();
        let mut left: Option<PathBuf> = None;
        loop {
            let last = *touched.borrow_and_update();
            let now = self.app.svc.dir();
            if now != open {
                left = open.take().or(left);
                open = now;
                if let Some(d) = &open {
                    let mut looked = self.looked.lock().unwrap_or_else(|e| e.into_inner());
                    looked.retain(|(l, _)| l != d);
                }
            }
            if self.busy() {
                worked = Instant::now();
                tokio::select! {
                    _ = touched.changed() => {}
                    _ = jobs.recv() => {}
                    // The chat and the recorder do not say when they end.
                    () = tokio::time::sleep(Duration::from_secs(5)) => {}
                }
                continue;
            }
            let rest = match (&open, &left) {
                (Some(_), _) => pace.open,
                (None, Some(_)) => pace.left,
                (None, None) => pace.home,
            };
            let due = (last.max(worked) + rest).max(began + pace.start);
            if Instant::now() < due {
                tokio::select! {
                    _ = touched.changed() => {}
                    _ = jobs.recv() => {}
                    () = tokio::time::sleep_until(due) => {}
                }
                continue;
            }
            let more = tokio::select! {
                biased;
                _ = touched.changed() => None,
                () = starts(&mut jobs) => None,
                r = self.next(open.as_deref(), left.as_deref()) => Some(r.unwrap_or(false)),
            };
            let Some(more) = more else {
                // Given up half way: its browser too.
                self.rig.shut();
                continue;
            };
            if open.is_none() && left.take().is_some() || more {
                continue;
            }
            tokio::select! {
                _ = touched.changed() => {}
                _ = jobs.recv() => {}
            }
        }
    }
}

/// Waits until a job is there.
async fn starts(jobs: &mut broadcast::Receiver<Job>) {
    loop {
        match jobs.recv().await {
            Ok(j) if !j.state.is_live() => {}
            Err(broadcast::error::RecvError::Closed) => std::future::pending().await,
            _ => return,
        }
    }
}

/// Removes what no entry of the list names: sets an older OVS took off the list, and work a power cut left. Not what is
/// younger than an hour: another OVS on this home may be making it. Blocking.
fn sweep(home: &Path) {
    let list = crate::recent::load_recent(home);
    let named: HashSet<&str> = (list.iter())
        .filter_map(|p| Some(p.pictures.as_ref()?.key.as_str()))
        .collect();
    for e in std::fs::read_dir(folder(home))
        .into_iter()
        .flatten()
        .flatten()
    {
        let old = (e.metadata().and_then(|m| m.modified()).ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|d| d > Duration::from_secs(3600));
        if old && !named.contains(e.file_name().to_string_lossy().as_ref()) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Makes pictures from now on, whenever everything rests, until the core ends.
pub(crate) fn start(app: AppState, pace: Pace) {
    let touched = app.activity.last.subscribe();
    let jobs = app.svc.jobs().subscribe();
    tokio::spawn(async move {
        let stop = app.shutdown.clone();
        let m = Maker {
            rig: FrameRig::new(1, Duration::from_secs(5)),
            failed: Mutex::default(),
            looked: Mutex::default(),
            app,
        };
        let work = async {
            tokio::time::sleep(pace.start).await;
            let home = m.app.home.clone();
            let _ = blocking(move || sweep(&home)).await;
            m.run(pace, touched, jobs).await;
        };
        tokio::select! {
            () = stop.cancelled() => {}
            () = work => {}
        }
        m.rig.shut();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_upright_loop_is_as_wide_as_the_wall_needs() {
        assert_eq!(loop_long(1920, 1080), 1280);
        assert_eq!(loop_long(1080, 1080), 1280);
        assert_eq!(loop_long(1080, 1920), 1920);
        assert_eq!(loop_long(100, 5000), COVER);
    }
}
