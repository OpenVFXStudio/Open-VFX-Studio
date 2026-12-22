//! The core as a [`ovs_tools::Core`] to itself: tool calls of a chain go through the app's own router (every layer,
//! the agent's token), in process, so a step behaves exactly as the same call over HTTP.
use std::sync::{Arc, OnceLock};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, header};
use ovs_tools::{ClientError, to_error};
use serde_json::Value;
use tower::ServiceExt;

#[derive(Clone)]
pub struct SelfClient {
    router: Arc<OnceLock<Router>>,
    port: u16,
    token: String,
    /// The agent it acts for (the chain's): the jobs it starts are that agent's.
    agent: Option<String>,
}

impl SelfClient {
    pub fn new(
        router: Arc<OnceLock<Router>>,
        port: u16,
        token: String,
        agent: Option<String>,
    ) -> SelfClient {
        SelfClient {
            router,
            port,
            token,
            agent,
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<(u16, Vec<u8>), ClientError> {
        let router = self
            .router
            .get()
            .cloned()
            .ok_or_else(|| ClientError::Conn("the core is not serving yet".into()))?;
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, format!("127.0.0.1:{}", self.port))
            .header(header::AUTHORIZATION, format!("Bearer {}", self.token));
        if let Some(a) = &self.agent {
            req = req.header(crate::jobs::AGENT_HEADER, a);
        }
        let body = match body {
            Some(v) => {
                req = req.header(header::CONTENT_TYPE, "application/json");
                Body::from(v.to_string())
            }
            None => Body::empty(),
        };
        let req = req
            .body(body)
            .map_err(|e| ClientError::Other(e.to_string()))?;
        let Ok(resp) = router.oneshot(req).await;
        let status = resp.status().as_u16();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
            .await
            .map_err(|e| ClientError::Other(e.to_string()))?;
        Ok((status, bytes.to_vec()))
    }
}

impl ovs_tools::Core for SelfClient {
    async fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, ClientError> {
        let (status, bytes) = self.send(method, path, body).await?;
        if !(200..300).contains(&status) {
            return Err(ClientError::Core(to_error(status, &bytes)));
        }
        serde_json::from_slice(&bytes).map_err(|e| ClientError::Other(e.to_string()))
    }

    async fn bytes(&self, path: &str) -> Result<Vec<u8>, ClientError> {
        let (status, bytes) = self.send("GET", path, None).await?;
        if !(200..300).contains(&status) {
            return Err(ClientError::Core(to_error(status, &bytes)));
        }
        Ok(bytes)
    }

    async fn frame(
        &self,
        sequence: Option<&str>,
        at: i64,
        width: Option<u32>,
    ) -> Result<Vec<u8>, ClientError> {
        let query = {
            let mut q = form_urlencoded::Serializer::new(String::new());
            q.append_pair("at", &at.to_string());
            if let Some(s) = sequence.filter(|s| !s.is_empty()) {
                q.append_pair("sequence", s);
            }
            if let Some(w) = width.filter(|w| *w > 0) {
                q.append_pair("width", &w.to_string());
            }
            q.finish()
        };
        self.bytes(&format!("/api/frame?{query}")).await
    }

    /// Unknown: every step claims control, so a handover between steps is seen at once.
    fn control_owner(&self) -> Option<String> {
        None
    }

    fn set_control_owner(&self, _owner: Option<String>) {}
}
