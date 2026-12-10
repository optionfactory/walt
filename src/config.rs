use serde::Deserialize;
use std::path::PathBuf;

/// The Google OAuth client the site signs in with.
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct LoginConfig {
    pub client_id: String,
    pub client_secret: String,
    /// `https://<host>`, where Google sends the browser back after the login.
    pub public_url: String,
    /// Google Workspace domain: Google offers only its accounts (`hd`), and only its ID tokens are accepted. Required:
    /// without it any Google account would sign in.
    pub domain: String,
}

/// Unknown fields are refused, so that a misspelled or renamed `login` cannot serve the site without it.
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub address: Option<String>,
    pub port: Option<u16>,
    /// Holds the published sites and the link to the one being served.
    #[serde(default = "default_data_dir")]
    pub data_dir: PathBuf,
    /// Without it, the site is served to anyone who reaches it.
    pub login: Option<LoginConfig>,
    /// Token a publication must present; publishing is refused when absent.
    pub publish_token: Option<String>,
}

fn default_data_dir() -> PathBuf {
    "data".into()
}
