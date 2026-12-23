//! HTTP routes. Each module returns a `Router<AppState>`; [`router`] merges them. The auth/deny-by-default layers
//! are applied by `server.rs` around the merged router, so a new module (Task 13: comments, agents, runs, undo,
//! export-otio) is one more `.merge(...)` line here and is covered by them automatically.
pub mod api;
pub mod media;
pub mod scene_page;

use axum::Router;
use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{Method, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use ovs_project::{Actor, ActorKind};
use serde_json::{Map, Value};

use crate::errors::{ApiError, ApiResult};
use crate::server::AppState;

/// A body's keys must be among `keys` (400 naming the first other one).
pub(crate) fn only(b: &Value, keys: &[&str]) -> ApiResult<()> {
    match b
        .as_object()
        .into_iter()
        .flat_map(|o| o.keys())
        .find(|k| !keys.contains(&k.as_str()))
    {
        Some(k) => Err(ApiError::invalid(format!("{k}: Unrecognized key"))),
        None => Ok(()),
    }
}

pub fn router() -> Router<AppState> {
    Router::new()
        .merge(api::router())
        .merge(media::router())
        .merge(crate::media_library::router())
        .merge(scene_page::router())
        .merge(crate::comments::router())
        .merge(crate::chat::routes::router())
        .merge(crate::accounts::router())
        .merge(crate::runs::router())
        .merge(crate::agent_work::router())
        .merge(crate::status::router())
        .merge(crate::work::router())
        .merge(crate::usage::router())
        .merge(crate::claude_connect::router())
        .merge(crate::chains::router())
        .merge(crate::dev::router())
        .merge(crate::recovery::router())
        .merge(crate::export_otio::router())
        .merge(crate::timelines::router())
        .merge(crate::project_copy::router())
        .merge(crate::models::routes::router())
        .merge(crate::models::said::router())
        .merge(crate::models::folder_routes::router())
        .merge(crate::looks::router())
        .merge(crate::pipelines::router())
        .merge(crate::presets_route::router())
        .merge(crate::colour::router())
        .merge(crate::techniques::router())
        .merge(crate::effects::router())
        .merge(crate::styles::router())
        .merge(crate::scene_packages::router())
        .merge(crate::scene_examples::router())
        .merge(crate::guide::router())
        .merge(crate::home_pictures::router())
        .merge(crate::audio_info::router())
        .merge(crate::audio_level::router())
        .merge(crate::vfx::routes::router())
        .merge(crate::speed_routes::router())
        .merge(crate::track::routes::router())
        .merge(crate::noise::router())
        .merge(crate::smooth::router())
        .merge(crate::subtitles::router())
        .merge(crate::stills::router())
        .merge(crate::controls::routes::router())
        .merge(crate::controls::image::router())
        .merge(crate::recording::routes::router())
}

/// The parsed request body, put in the request extensions by [`body_parser`].
#[derive(Clone)]
struct ParsedBody(Value);

/// The request body as parsed by [`body_parser`], with `req.body ?? {}` applied: no body (or JSON `null`) is `{}`.
/// A `text/plain` body is a JSON string (so it fails object validation like zod's "received string").
pub struct Body(pub Value);

impl<S: Send + Sync> FromRequestParts<S> for Body {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Body(match parts.extensions.get::<ParsedBody>() {
            Some(ParsedBody(v)) if !v.is_null() => v.clone(),
            _ => Value::Object(Map::new()),
        }))
    }
}

const JSON_EMPTY: &str = "Body cannot be empty when content-type is set to 'application/json'";
const JSON_INVALID: &str = "Body is not valid JSON but content-type is set to 'application/json'";

/// secure-json-parse (Fastify's default `onProtoPoisoning`/`onConstructorPoisoning: 'error'`): a `__proto__` key
/// anywhere, or a `constructor` key whose value is an object with a `prototype` key.
fn poisoned(v: &Value) -> bool {
    match v {
        Value::Object(m) => {
            m.contains_key("__proto__")
                || m.get("constructor")
                    .and_then(Value::as_object)
                    .is_some_and(|c| c.contains_key("prototype"))
                || m.values().any(poisoned)
        }
        Value::Array(a) => a.iter().any(poisoned),
        _ => false,
    }
}

/// Route layer (inside the token check): the jobs a request starts are marked with the agent that sent it
/// ([`crate::jobs::AGENT_HEADER`]; the studio sends none, so its jobs are the user's), and the answer names that
/// agent's failed jobs ([`crate::jobs::FAILED_HEADER`]).
pub async fn agent_of(State(app): State<AppState>, req: Request, next: Next) -> Response {
    let agent = req
        .headers()
        .get(crate::jobs::AGENT_HEADER)
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    // Somebody does something, or has a frame made: no time for the pictures of the home screen.
    let works = req.method() != Method::GET || req.uri().path().starts_with("/api/frame");
    if works {
        app.activity.touch();
    }
    let mut answer = crate::jobs::started_by(agent.clone(), next.run(req)).await;
    if works {
        app.activity.touch();
    }
    let failed = agent.map_or_else(Vec::new, |a| app.svc.jobs().failed_of(&a));
    if !failed.is_empty() {
        let last = &failed[failed.len().saturating_sub(FAILED_TOLD)..];
        let ids: Vec<&str> = last.iter().map(|j| j.id.as_str()).collect();
        if let Ok(v) = header::HeaderValue::from_str(&ids.join(",")) {
            answer.headers_mut().insert(crate::jobs::FAILED_HEADER, v);
        }
    }
    answer
}

/// The most failed jobs an answer names.
const FAILED_TOLD: usize = 20;

/// Route layer (inside the token check): Fastify's body handling for every method but GET/HEAD, with the same
/// statuses and messages (P34). `application/json` (any case, any parameters) is parsed as JSON; `text/plain` is a
/// string; any other type is 415; a body without a content type is 415; over 64 MB is 413.
pub async fn body_parser(req: Request, next: Next) -> Response {
    if matches!(*req.method(), Method::GET | Method::HEAD) {
        return next.run(req).await;
    }
    let (mut parts, body) = req.into_parts();
    let unsupported = || {
        ApiError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Invalid",
            "Unsupported Media Type",
        )
        .into_response()
    };
    let has_body = parts.headers.contains_key(header::TRANSFER_ENCODING)
        || parts
            .headers
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.trim() != "0");
    #[derive(PartialEq)]
    enum Kind {
        Json,
        Text,
    }
    let kind = match parts
        .headers
        .get(header::CONTENT_TYPE)
        .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned())
    {
        None if !has_body => {
            return next
                .run(Request::from_parts(parts, axum::body::Body::empty()))
                .await;
        }
        None => return unsupported(),
        Some(ct) => {
            let base = ct
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            match base.as_str() {
                "application/json" => Kind::Json,
                "text/plain" => Kind::Text,
                _ => return unsupported(),
            }
        }
    };
    let too_large = || {
        ApiError::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Invalid",
            "Request body is too large",
        )
        .into_response()
    };
    if parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
        .is_some_and(|n| n > crate::server::BODY_LIMIT as u64)
    {
        return too_large();
    }
    let Ok(bytes) = axum::body::to_bytes(body, crate::server::BODY_LIMIT).await else {
        return too_large();
    };
    let value = if kind == Kind::Text {
        Value::String(String::from_utf8_lossy(&bytes).into_owned())
    } else if bytes.is_empty() {
        return ApiError::invalid(JSON_EMPTY).into_response();
    } else {
        match serde_json::from_slice::<Value>(&bytes) {
            Ok(v) if !poisoned(&v) => v,
            _ => return ApiError::invalid(JSON_INVALID).into_response(),
        }
    };
    let by = crate::jobs::asker(&value);
    parts.extensions.insert(ParsedBody(value));
    let req = Request::from_parts(parts, axum::body::Body::empty());
    crate::jobs::asked(by, next.run(req)).await
}

/// zod's name for a JSON value's type (`received <type>` in messages).
pub fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// zod-like validation of a JSON object; messages are `<path>: <issue>`.
pub struct Fields<'a> {
    map: &'a Map<String, Value>,
    prefix: String,
}

impl<'a> Fields<'a> {
    pub fn of(v: &'a Value) -> ApiResult<Fields<'a>> {
        Self::at(v, "")
    }

    /// A nested object at `prefix` (messages say `<prefix>.<key>: ...`).
    pub fn at(v: &'a Value, prefix: &str) -> ApiResult<Fields<'a>> {
        match v {
            Value::Object(map) => Ok(Fields {
                map,
                prefix: prefix.to_string(),
            }),
            other => Err(ApiError::invalid(format!(
                "{}: Expected object, received {}",
                if prefix.is_empty() { "body" } else { prefix },
                type_name(other)
            ))),
        }
    }

    /// The message path of `key`.
    pub fn path(&self, key: &str) -> String {
        if self.prefix.is_empty() {
            key.to_string()
        } else {
            format!("{}.{key}", self.prefix)
        }
    }

    pub fn raw(&self, key: &str) -> Option<&'a Value> {
        self.map.get(key)
    }

    /// An optional string (`""` allowed); `min`/`max` bound its length in UTF-16 units like zod.
    pub fn opt_str_len(
        &self,
        key: &str,
        min: usize,
        max: Option<usize>,
    ) -> ApiResult<Option<String>> {
        match self.map.get(key) {
            None => Ok(None),
            Some(Value::String(s)) => {
                let n = s.encode_utf16().count();
                if n < min {
                    return Err(ApiError::invalid(format!(
                        "{}: String must contain at least {min} character(s)",
                        self.path(key)
                    )));
                }
                if let Some(max) = max
                    && n > max
                {
                    return Err(ApiError::invalid(format!(
                        "{}: String must contain at most {max} character(s)",
                        self.path(key)
                    )));
                }
                Ok(Some(s.clone()))
            }
            Some(other) => Err(ApiError::invalid(format!(
                "{}: Expected string, received {}",
                self.path(key),
                type_name(other)
            ))),
        }
    }

    /// An optional non-empty string.
    pub fn opt_str(&self, key: &str) -> ApiResult<Option<String>> {
        self.opt_str_len(key, 1, None)
    }

    /// A required non-empty string.
    pub fn str(&self, key: &str) -> ApiResult<String> {
        self.opt_str(key)?.ok_or_else(|| self.required(key))
    }

    /// A required string (`""` allowed).
    pub fn any_str(&self, key: &str) -> ApiResult<String> {
        self.opt_str_len(key, 0, None)?
            .ok_or_else(|| self.required(key))
    }

    /// `<path>: Required`.
    pub fn required(&self, key: &str) -> ApiError {
        ApiError::invalid(format!("{}: Required", self.path(key)))
    }

    pub fn opt_bool(&self, key: &str) -> ApiResult<Option<bool>> {
        match self.map.get(key) {
            None => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(other) => Err(ApiError::invalid(format!(
                "{}: Expected boolean, received {}",
                self.path(key),
                type_name(other)
            ))),
        }
    }

    /// An optional number `> 0` (`positive`) or an integer `>= min_int`.
    pub fn opt_num(&self, key: &str, int_min: Option<i64>) -> ApiResult<Option<f64>> {
        match self.map.get(key) {
            None => Ok(None),
            Some(Value::Number(n)) => {
                let x = n.as_f64().unwrap_or(f64::NAN);
                match int_min {
                    Some(min) => {
                        if x.fract() != 0.0 || !x.is_finite() {
                            return Err(ApiError::invalid(format!(
                                "{}: Expected integer, received float",
                                self.path(key)
                            )));
                        }
                        if x < min as f64 {
                            return Err(ApiError::invalid(format!(
                                "{}: Number must be greater than or equal to {min}",
                                self.path(key)
                            )));
                        }
                    }
                    None => {
                        if x.is_nan() || x <= 0.0 {
                            return Err(ApiError::invalid(format!(
                                "{}: Number must be greater than 0",
                                self.path(key)
                            )));
                        }
                    }
                }
                Ok(Some(x))
            }
            Some(other) => Err(ApiError::invalid(format!(
                "{}: Expected number, received {}",
                self.path(key),
                type_name(other)
            ))),
        }
    }

    /// `{ kind: 'human' | 'agent', name: string(min 1) }`.
    pub fn opt_actor(&self, key: &str) -> ApiResult<Option<Actor>> {
        let Some(v) = self.map.get(key) else {
            return Ok(None);
        };
        let f = Fields::at(v, &self.path(key))?;
        let kind = match f.map.get("kind") {
            Some(Value::String(s)) if s == "human" => ActorKind::Human,
            Some(Value::String(s)) if s == "agent" => ActorKind::Agent,
            None => return Err(f.required("kind")),
            Some(other) => {
                return Err(ApiError::invalid(format!(
                    "{}: Invalid enum value. Expected 'human' | 'agent', received {other}",
                    f.path("kind")
                )));
            }
        };
        let name = f.str("name")?;
        // The core's own edits are never held by Stop; no client may act under its name.
        if kind == ActorKind::Agent && name == crate::service::system_actor().name {
            return Err(ApiError::invalid(format!(
                "{}: {name} is the core's own name",
                f.path("name")
            )));
        }
        Ok(Some(Actor { kind, name }))
    }

    pub fn actor(&self, key: &str) -> ApiResult<Actor> {
        self.opt_actor(key)?.ok_or_else(|| self.required(key))
    }

    /// A required array.
    pub fn array(&self, key: &str) -> ApiResult<&'a Vec<Value>> {
        match self.map.get(key) {
            Some(Value::Array(a)) => Ok(a),
            None => Err(self.required(key)),
            Some(other) => Err(ApiError::invalid(format!(
                "{}: Expected array, received {}",
                self.path(key),
                type_name(other)
            ))),
        }
    }

    /// A required array of non-empty strings.
    pub fn str_array(&self, key: &str) -> ApiResult<Vec<String>> {
        let mut out = Vec::new();
        for (i, v) in self.array(key)?.iter().enumerate() {
            match v {
                Value::String(s) if !s.is_empty() => out.push(s.clone()),
                Value::String(_) => {
                    return Err(ApiError::invalid(format!(
                        "{}.{i}: String must contain at least 1 character(s)",
                        self.path(key)
                    )));
                }
                other => {
                    return Err(ApiError::invalid(format!(
                        "{}.{i}: Expected string, received {}",
                        self.path(key),
                        type_name(other)
                    )));
                }
            }
        }
        Ok(out)
    }
}

/// The query string, Fastify style: a repeated key is not a string (400 when read).
pub struct Query {
    pairs: Vec<(String, String)>,
}

impl Query {
    pub fn of(uri: &Uri) -> Query {
        Query {
            pairs: uri
                .query()
                .map(|q| {
                    form_urlencoded::parse(q.as_bytes())
                        .map(|(k, v)| (k.into_owned(), v.into_owned()))
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    pub fn get(&self, key: &str) -> ApiResult<Option<String>> {
        let mut it = self.pairs.iter().filter(|(k, _)| k == key);
        let first = it.next().map(|(_, v)| v.clone());
        if it.next().is_some() {
            return Err(ApiError::invalid(format!(
                "{key}: Expected string, received array"
            )));
        }
        Ok(first)
    }

    /// An optional non-empty string.
    pub fn opt_str(&self, key: &str) -> ApiResult<Option<String>> {
        match self.get(key)? {
            Some(s) if s.is_empty() => Err(ApiError::invalid(format!(
                "{key}: String must contain at least 1 character(s)"
            ))),
            other => Ok(other),
        }
    }

    /// `z.coerce.number().int().min(min)`; `required` makes an absent key invalid (Number(undefined) is NaN).
    pub fn int(&self, key: &str, min: i64, required: bool) -> ApiResult<Option<i64>> {
        let Some(s) = self.get(key)? else {
            return if required {
                Err(ApiError::invalid(format!(
                    "{key}: Expected number, received nan"
                )))
            } else {
                Ok(None)
            };
        };
        let t = s.trim();
        let x: f64 = if t.is_empty() {
            0.0
        } else if t
            .chars()
            .any(|c| c.is_ascii_alphabetic() && c != 'e' && c != 'E')
        {
            f64::NAN
        } else {
            t.parse().unwrap_or(f64::NAN)
        };
        if x.is_nan() {
            return Err(ApiError::invalid(format!(
                "{key}: Expected number, received nan"
            )));
        }
        if !x.is_finite() || x.fract() != 0.0 {
            return Err(ApiError::invalid(format!(
                "{key}: Expected integer, received float"
            )));
        }
        if x < min as f64 {
            return Err(ApiError::invalid(format!(
                "{key}: Number must be greater than or equal to {min}"
            )));
        }
        Ok(Some(x as i64))
    }
}
