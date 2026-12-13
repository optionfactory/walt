use crate::config::Config;
use crate::publication;
use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware;
use axum::response::{IntoResponse, Response};
use axum::routing::put;
use oidc_login::axum::OidcAuth;
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::services::{ServeDir, ServeFile};

pub struct AppState {
    pub config: Config,
    pub auth: OidcAuth,
    /// One publication at a time.
    pub publishing: tokio::sync::Mutex<()>,
}

impl AppState {
    pub fn new(config: Config) -> anyhow::Result<Self> {
        let auth = OidcAuth::new(config.login.clone())
            .map_err(|e| anyhow::anyhow!("Invalid login configuration: {e}"))?
            .cookie_prefix("walt")
            .title("Login");
        Ok(Self {
            config,
            auth,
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
    let behind_login = state.auth.protect(Router::new().fallback_service(site));

    Router::new()
        .route(
            "/api/site",
            put(publication::receive).layer(DefaultBodyLimit::max(publication::MOST_ARCHIVE_BYTES)),
        )
        .merge(state.auth.routes())
        .merge(behind_login)
        .layer(middleware::from_fn(add_security_headers))
        .with_state(state)
}

/// On every response: no sniffing of the content type, no referrer, and no copy kept by anything but the browser, which
/// asks again before showing one. On a page, a Content-Security-Policy that runs only the site's own scripts and, by
/// their hash, the inline scripts of that very page: markup that ever reached a page from its markdown could not run.
async fn add_security_headers(request: axum::extract::Request, next: middleware::Next) -> Response {
    let api = request.uri().path().starts_with("/api/");
    let (mut parts, body) = next.run(request).await.into_parts();
    parts.headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    parts.headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    if !parts.headers.contains_key(header::CACHE_CONTROL) {
        parts.headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static(if api { "no-store" } else { "private, no-cache" }),
        );
    }
    let page = parts.status != StatusCode::NOT_MODIFIED
        && !parts.headers.contains_key(header::CONTENT_SECURITY_POLICY)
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

    #[tokio::test]
    async fn without_a_session_every_page_goes_to_the_provider_and_with_one_it_is_served() {
        let data_dir = tempfile::TempDir::new().unwrap();
        std::fs::create_dir_all(data_dir.path().join("current/development")).unwrap();
        std::fs::write(data_dir.path().join("current/development/hardening.html"), "<h1>Hardening</h1>").unwrap();
        let config: Config = serde_json::from_value(serde_json::json!({
            "data_dir": data_dir.path(),
            "login": {
                "issuer": "https://accounts.google.com",
                "endpoints": {
                    "authorization": "https://accounts.google.com/o/oauth2/v2/auth",
                    "token": "https://oauth2.googleapis.com/token"
                },
                "client_id": "client.apps.googleusercontent.com",
                "client_secret": "",
                "public_url": "https://pages.example.com",
                "auth_params": { "hd": "example.com", "prompt": "select_account" },
                "allow": "claims.email_verified == true && 'hd' in claims && claims.hd == 'example.com'"
            }
        }))
        .unwrap();
        let state = Arc::new(AppState::new(config).unwrap());
        let cookie_name = state.auth.session_cookie_name().unwrap();
        let signed = state
            .auth
            .client()
            .unwrap()
            .seal_session(&oidc_login::Session {
                user: "mario.rossi@example.com".into(),
                expires: jiff::Timestamp::now().as_second() + 60,
                claims: Default::default(),
            })
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(axum::serve(listener, router(state)).into_future());
        let session = format!("{cookie_name}={signed}");

        tokio::task::spawn_blocking(move || {
            let http: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).build().into();

            let page = http.get(&format!("{url}/development/hardening.html")).call().unwrap();
            let mut signed_in_page = http
                .get(&format!("{url}/development/hardening.html"))
                .header(header::COOKIE, &session)
                .call()
                .unwrap();

            assert_eq!(page.status(), StatusCode::SEE_OTHER);
            assert!(page.headers()[header::LOCATION].to_str().unwrap().starts_with("https://accounts.google.com/"));
            assert_eq!(page.headers()[header::CACHE_CONTROL], "no-store");
            assert_eq!(signed_in_page.body_mut().read_to_string().unwrap(), "<h1>Hardening</h1>");
        })
        .await
        .unwrap();
    }
}
