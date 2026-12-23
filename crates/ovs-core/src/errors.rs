//! The core's HTTP error: `{ error: { code, message, item? } }` with a status (port of `errors.ts` and the routes'
//! error handler).
use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use ovs_project::OpError;
use serde_json::{Map, Value, json};

/// Error with an HTTP status and an error code, sent as `{ error: { code, message, item? } }`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {message}")]
pub struct ApiError {
    pub status: StatusCode,
    pub code: String,
    pub message: String,
    pub item: Option<String>,
    /// Where the user goes to fix it (boxed: errors are returned everywhere and stay small).
    pub link: Option<Box<ErrorLink>>,
    /// More fields of `error`, for a client to act on (e.g. `whyCode`).
    pub fields: Option<Box<Map<String, Value>>>,
}

/// A page to open and a settings section to go to, sent with an error (`url`, `settings`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorLink {
    /// A page the user should open (a model's Hugging Face page).
    pub url: Option<String>,
    /// The settings section that fixes it (`accounts`).
    pub settings: Option<String>,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &str, message: impl Into<String>) -> Self {
        ApiError {
            status,
            code: code.to_string(),
            message: message.into(),
            item: None,
            link: None,
            fields: None,
        }
    }

    /// Adds the fields of object `v` to the `error` body (anything else is ignored).
    pub fn with_fields(mut self, v: Value) -> Self {
        if let Value::Object(m) = v {
            self.fields = Some(Box::new(m));
        }
        self
    }

    pub fn with_item(mut self, item: Option<String>) -> Self {
        self.item = item;
        self
    }

    /// Says which page to open and which settings section to go to.
    pub fn with_link(mut self, url: Option<String>, settings: Option<&str>) -> Self {
        self.link = Some(Box::new(ErrorLink {
            url,
            settings: settings.map(str::to_string),
        }));
        self
    }

    /// 400 Invalid (request validation).
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "Invalid", message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "NotFound", message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, "Forbidden", message)
    }

    pub fn no_project() -> Self {
        Self::new(StatusCode::BAD_REQUEST, "NoProject", "no project is open")
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "Internal", message)
    }

    /// P8: a tool (ffmpeg, ffprobe, Chrome, esbuild, the scene runtime) is absent. The message names it.
    pub fn missing_tool(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "MissingTool", message)
    }

    /// An op batch rejected by the engine: 409 with the op's code.
    pub fn from_op(e: OpError) -> Self {
        ApiError {
            status: StatusCode::CONFLICT,
            code: e.code,
            message: e.message,
            item: e.item,
            link: None,
            fields: None,
        }
    }

    /// The `{ error: {...} }` body.
    pub fn body(&self) -> Value {
        let mut e = Map::new();
        e.insert("code".into(), json!(self.code));
        e.insert("message".into(), json!(self.message));
        if let Some(item) = &self.item {
            e.insert("item".into(), json!(item));
        }
        if let Some(more) = &self.fields {
            for (k, v) in more.iter() {
                e.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        if let Some(link) = &self.link {
            if let Some(url) = &link.url {
                e.insert("url".into(), json!(url));
            }
            if let Some(s) = &link.settings {
                e.insert("settings".into(), json!(s));
            }
        }
        json!({ "error": e })
    }
}

impl From<ovs_media::MediaError> for ApiError {
    fn from(e: ovs_media::MediaError) -> Self {
        match e {
            ovs_media::MediaError::MissingTool { .. } => ApiError::missing_tool(e.to_string()),
            ovs_media::MediaError::NoHevcEncoder => {
                ApiError::new(StatusCode::CONFLICT, "NoH265", e.to_string())
            }
            ovs_media::MediaError::HevcTooSmall { .. } => {
                ApiError::new(StatusCode::CONFLICT, "H265TooSmall", e.to_string())
            }
            ovs_media::MediaError::NoEncoder => {
                ApiError::new(StatusCode::CONFLICT, "NoEncoder", e.to_string())
                    .with_link(Some(ovs_media::MEDIA_FEATURE_PACK.into()), None)
            }
            other => ApiError::internal(other.to_string()),
        }
    }
}

impl From<ovs_render::RenderError> for ApiError {
    fn from(e: ovs_render::RenderError) -> Self {
        match e {
            ovs_render::RenderError::MissingTool { .. } => ApiError::missing_tool(e.to_string()),
            ovs_render::RenderError::Media(m) => m.into(),
            // An effect page failed (stage 3): its path and the clip frame it was drawing go with the message.
            ovs_render::RenderError::Effect {
                ref path, frame, ..
            } => ApiError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "EffectError",
                e.to_string(),
            )
            .with_fields(json!({ "path": path, "frame": frame })),
            other => ApiError::internal(other.to_string()),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(self.body())).into_response()
    }
}

pub type ApiResult<T> = Result<T, ApiError>;
