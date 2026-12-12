//! Serves a static site, generated elsewhere, behind a Google login, and replaces it with the site a publication
//! brings.

mod config;
mod login;
mod publication;
mod serve;

use anyhow::{Context, Result};
use clap::Parser;
use config::Config;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

#[derive(Parser)]
#[command(version, about = "Serves a static site behind a Google login, replaced by a publication with a token")]
struct Cli {
    /// The configuration file
    #[arg(default_value = "walt.conf.json")]
    file: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    let file = Cli::parse().file;
    // it holds the login secret and the publish token: the group may read it, nobody else
    let mode = fs::metadata(&file).with_context(|| format!("Failed to read '{file}'"))?.permissions().mode();
    if mode & 0o007 != 0 {
        anyhow::bail!(
            "'{file}' can be read by every user of this machine (mode {:o}): chmod o-rwx {file}",
            mode & 0o777
        );
    }
    let config: Config = fs::read(&file)
        .with_context(|| format!("Failed to read '{file}'"))
        .and_then(|bytes| serde_json::from_slice(&bytes).map_err(Into::into))
        .with_context(|| format!("Failed to parse '{file}'"))?;

    let address = format!("{}:{}", config.address.as_deref().unwrap_or("127.0.0.1"), config.port.unwrap_or(8000));
    if config.login.is_none() {
        eprintln!("No login configured: the site is served to anyone who reaches {address}.");
    }
    let state = Arc::new(serve::AppState::new(config)?);
    if !state.current_site().exists() {
        eprintln!("Nothing is published yet: every page is missing until a publication arrives.");
    }
    let listener = tokio::net::TcpListener::bind(&address)
        .await
        .with_context(|| format!("Failed to listen on {address}"))?;
    eprintln!("Serving on http://{address}");
    axum::serve(listener, serve::router(state)).await?;
    Ok(())
}
