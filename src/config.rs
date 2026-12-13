use serde::Deserialize;
use std::path::PathBuf;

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
    pub login: Option<oidc_login::Config>,
    /// Token a publication must present; publishing is refused when absent.
    pub publish_token: Option<String>,
}

fn default_data_dir() -> PathBuf {
    "data".into()
}
