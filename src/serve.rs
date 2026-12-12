use crate::config::Config;
use crate::{login, publication};
use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::services::{ServeDir, ServeFile};

pub struct AppState {
    pub config: Config,
    pub http_client: reqwest::Client,
    /// Signs the session cookies; new at every start, which signs everyone out.
    pub session_key: aws_lc_rs::hmac::Key,
    /// One publication at a time.
    pub publishing: tokio::sync::Mutex<()>,
}

impl AppState {
    pub fn new(config: Config) -> anyhow::Result<Self> {
        let session_key = aws_lc_rs::hmac::Key::generate(aws_lc_rs::hmac::HMAC_SHA256, &aws_lc_rs::rand::SystemRandom::new())
            .map_err(|_| anyhow::anyhow!("No randomness for the session key"))?;
        Ok(Self {
            config,
            http_client: reqwest::Client::new(),
            session_key,
            publishing: tokio::sync::Mutex::new(()),
        })
    }

    /// A link to the published site being served: a publication replaces the link, never the files under it.
    pub fn current_site(&self) -> PathBuf {
        self.config.data_dir.join("current")
    }
}

/// Everything is behind the login except the publications (their own token) and the login itself.
pub fn router(state: Arc<AppState>) -> Router {
    let site = ServeDir::new(state.current_site()).not_found_service(ServeFile::new(state.current_site().join("404.html")));
    let behind_login = Router::new()
        .fallback_service(site)
        .layer(middleware::from_fn_with_state(Arc::clone(&state), login::require_session));

    let mut public = Router::new().route(
        "/api/site",
        put(publication::receive).layer(DefaultBodyLimit::max(publication::MOST_ARCHIVE_BYTES)),
    );
    if state.config.login.is_some() {
        public = public
            .route("/login", get(login::sign_in))
            .route("/oidc/callback", get(login::callback))
            .route("/logout", get(login::sign_out));
    }
    public.merge(behind_login).layer(middleware::from_fn(add_security_headers)).with_state(state)
}

/// On every response: no sniffing of the content type, no referrer, and no copy kept by anything but the browser, which
/// asks again before showing one. On a page, a Content-Security-Policy that runs only the site's own scripts and, by
/// their hash, the inline scripts of that very page: markup that ever reached a page from its markdown could not run.
async fn add_security_headers(request: axum::extract::Request, next: middleware::Next) -> Response {
    let api = request.uri().path().starts_with("/api/");
    let (mut parts, body) = next.run(request).await.into_parts();
    parts.headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    parts.headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    parts.headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static(if api { "no-store" } else { "private, no-cache" }),
    );
    let page = parts.status != StatusCode::NOT_MODIFIED
        && parts
            .headers
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("text/html"));
    if !page {
        return Response::from_parts(parts, body);
    }
    // the page is held in memory to hash its scripts: one larger than this is not served
    let Ok(bytes) = axum::body::to_bytes(body, 32 * 1024 * 1024).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let hashes: String = inline_scripts(&String::from_utf8_lossy(&bytes))
        .map(|script| {
            let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, script.as_bytes());
            format!(" 'sha256-{}'", base64::Engine::encode(&base64::engine::general_purpose::STANDARD, digest))
        })
        .collect();
    let policy = format!(
        "default-src 'self'; script-src 'self'{hashes}; style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
         font-src 'self'; object-src 'none'; frame-ancestors 'none'; base-uri 'self'; form-action 'self'"
    );
    if let Ok(policy) = HeaderValue::from_str(&policy) {
        parts.headers.insert(header::CONTENT_SECURITY_POLICY, policy);
    }
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, axum::body::Body::from(bytes))
}

/// The text of the `<script>` elements without a `src`, exactly as the browser hashes it.
fn inline_scripts(page: &str) -> impl Iterator<Item = &str> {
    page.split("<script").skip(1).filter_map(|rest| {
        let (tag, after) = rest.split_once('>')?;
        if tag.contains("src=") {
            return None;
        }
        after.split_once("</script>").map(|(script, _)| script)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_inline_scripts_are_hashed_with_their_exact_text() {
        let page = "<script>\n  theme();\n</script><script src=\"site.js\"></script>";
        assert_eq!(inline_scripts(page).collect::<Vec<_>>(), ["\n  theme();\n"]);
    }
}
