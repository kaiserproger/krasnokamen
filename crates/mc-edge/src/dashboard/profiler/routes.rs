//! Same-origin viewer. No uploads, credentials in links or mutating GETs.

use super::super::{DashboardState, Request, http::write_response, state::token_matches};
use super::{Action, Failure, Options, Profiler};
use bytes::Bytes;
use std::sync::Arc;
use tokio::io::AsyncWrite;

const JSON: &str = "application/json";
const NOT_FOUND: (&str, &str, &[u8]) = ("404 Not Found", JSON, br#"{"error":"not found"}"#);

pub(in crate::dashboard) async fn serve<S: AsyncWrite + Unpin>(
    stream: &mut S,
    dashboard: &Arc<DashboardState>,
    request: &Request,
) {
    let Some(profiler) = &dashboard.profiler else {
        let _ = write_response(
            stream,
            "403 Forbidden",
            JSON,
            br#"{"error":"Set dashboard.profiler_token to enable profiling"}"#,
        )
        .await;
        return;
    };
    let path = request.path.as_str();
    let method = match path {
        "/profiler/start" | "/profiler/stop" => "POST",
        "/profiler"
        | "/profiler/viewer.css"
        | "/profiler/viewer.js"
        | "/profiler/status"
        | "/profiler/report" => "GET",
        _ => {
            let _ = write_response(stream, NOT_FOUND.0, NOT_FOUND.1, NOT_FOUND.2).await;
            return;
        }
    };
    if request.method != method {
        let _ =
            super::super::http::write_response_allow(stream, method, b"method not allowed").await;
        return;
    }
    let body: Bytes;
    let (status, mime, payload): (&str, &str, &[u8]) = match path {
        "/profiler" => (
            "200 OK",
            "text/html; charset=utf-8",
            include_bytes!("../viewer/index.html"),
        ),
        "/profiler/viewer.css" => (
            "200 OK",
            "text/css; charset=utf-8",
            include_bytes!("../viewer/viewer.css"),
        ),
        "/profiler/viewer.js" => (
            "200 OK",
            "text/javascript; charset=utf-8",
            include_bytes!("../viewer/viewer.js"),
        ),
        _ if !token_matches(&profiler.token, request.bearer_token.as_deref()) => (
            "401 Unauthorized",
            JSON,
            br#"{"error":"A valid profiler token is required"}"#,
        ),
        _ => {
            let (status, encoded) =
                match handle(profiler, dashboard, path, request.query.as_deref()) {
                    Ok(value) => ("200 OK", value),
                    Err(error) => {
                        let code = match &error {
                            Failure::Conflict(_) => "409 Conflict",
                            Failure::Invalid(_) => "400 Bad Request",
                            Failure::Unavailable(_) => "503 Service Unavailable",
                        };
                        (
                            code,
                            serde_json::json!({"error": error.message()})
                                .to_string()
                                .into(),
                        )
                    }
                };
            body = encoded;
            (status, JSON, &body)
        }
    };
    let _ = write_response(stream, status, mime, payload).await;
}

fn handle(
    profiler: &Profiler,
    dashboard: &Arc<DashboardState>,
    path: &str,
    query: Option<&str>,
) -> Result<Bytes, Failure> {
    if path != "/profiler/start" && query.is_some() {
        return Err(Failure::Invalid("unexpected query"));
    }
    let action = match path {
        "/profiler/start" => Action::Start(parse_options(query)?),
        "/profiler/stop" => Action::Stop,
        "/profiler/status" => Action::Status,
        "/profiler/report" => {
            return profiler
                .session
                .lock()
                .report
                .clone()
                .ok_or(Failure::Conflict("no completed profile"));
        }
        _ => unreachable!(),
    };
    serde_json::to_vec(&profiler.control(dashboard, action)?)
        .map(Bytes::from)
        .map_err(|e| Failure::Unavailable(format!("encode profiler status: {e}")))
}

fn parse_options(query: Option<&str>) -> Result<Options, Failure> {
    let (mut seconds, mut minimum) = (None, None);
    for pair in query.into_iter().flat_map(|q| q.split('&')) {
        match pair.split_once('=') {
            Some(("seconds", value)) if seconds.is_none() => seconds = Some(value),
            Some(("min_tick_ms", value)) if minimum.is_none() => minimum = Some(value),
            _ => {
                return Err(Failure::Invalid(
                    "expected seconds and min_tick_ms at most once",
                ));
            }
        }
    }
    Options::parse(seconds, minimum)
}
