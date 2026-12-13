//! A publication is the whole site, generated elsewhere, as a gzipped tar: it replaces the site being served in one
//! step, so that nobody is served half of the old site and half of the new one.

use crate::serve::AppState;
use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use flate2::read::GzDecoder;
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Component, Path};
use std::sync::Arc;

/// The site of a few hundred pages with their images is a few MB: the bounds leave room for growth and keep a
/// publication from filling the disk of the server.
pub const MOST_ARCHIVE_BYTES: usize = 64 * 1024 * 1024;
const MOST_SITE_BYTES: u64 = 512 * 1024 * 1024;
const MOST_FILES: usize = 20_000;

/// The token is checked before the body is read, so that a request without it costs the server nothing.
pub async fn receive(State(state): State<Arc<AppState>>, request: Request) -> Response {
    let Some(expected) = state.config.publish_token.as_deref().filter(|t| !t.is_empty()) else {
        return (StatusCode::FORBIDDEN, "Publishing is not enabled on this server").into_response();
    };
    let presented = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .unwrap_or_default();
    // Compares every byte, so the response time does not reveal how much of the token matched.
    let token_matches = presented.len() == expected.len() && presented.bytes().zip(expected.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0;
    if !token_matches {
        eprintln!("[Publish] Refused a publication with an invalid token.");
        return (StatusCode::UNAUTHORIZED, "Invalid publish token").into_response();
    }
    let Ok(archive) = axum::body::to_bytes(request.into_body(), MOST_ARCHIVE_BYTES).await else {
        return (StatusCode::PAYLOAD_TOO_LARGE, "The publication is larger than the server takes").into_response();
    };
    let _one_at_a_time = state.publishing.lock().await;
    let data_dir = state.config.data_dir.clone();
    match tokio::task::spawn_blocking(move || replace_site(&data_dir, &archive)).await {
        Ok(Ok(files)) => {
            eprintln!("[Publish] Published a site of {files} files.");
            (StatusCode::OK, format!("Published {files} files\n")).into_response()
        }
        Ok(Err(reason)) => {
            eprintln!("[Publish] Refused a publication: {reason}");
            (StatusCode::BAD_REQUEST, format!("Invalid publication: {reason}\n")).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, format!("Failed to publish: {e}\n")).into_response(),
    }
}

/// Unpacks the archive next to the published sites and, only once it is whole, points `current` to it. The site served
/// until now stays on disk for the requests still reading it; the ones before it are removed.
fn replace_site(data_dir: &Path, archive: &[u8]) -> Result<usize, String> {
    let failed = |what: &'static str| move |e: io::Error| format!("{what}: {e}");
    let sites = data_dir.join("sites");
    private_dir(&sites).map_err(failed("cannot create the directory of the sites"))?;
    // millisecond timestamps, all of the same length: their order as names is their order in time
    let name = format!("{:013}", jiff::Timestamp::now().as_millisecond());
    let incoming = sites.join(format!("{name}.incoming"));
    let files = unpack(archive, &incoming).and_then(|files| match incoming.join("index.html").is_file() {
        true => Ok(files),
        false => Err("no index.html at the root of the archive".to_string()),
    });
    let files = match files {
        Ok(files) => files,
        Err(reason) => {
            let _ = fs::remove_dir_all(&incoming);
            return Err(reason);
        }
    };
    fs::rename(&incoming, sites.join(&name)).map_err(failed("cannot keep the site"))?;

    // a rename replaces the link in one step; relative, so that the data directory can be moved
    let link = data_dir.join("current.new");
    let _ = fs::remove_file(&link);
    std::os::unix::fs::symlink(Path::new("sites").join(&name), &link).map_err(failed("cannot link the site"))?;
    fs::rename(&link, data_dir.join("current")).map_err(failed("cannot serve the site"))?;

    let mut published: Vec<_> = fs::read_dir(&sites)
        .map_err(failed("cannot list the sites"))?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .collect();
    published.sort();
    for old in published.iter().rev().skip(2) {
        let _ = fs::remove_dir_all(old);
    }
    Ok(files)
}

/// Writes the files and the directories of the archive under `into` and nothing else: an entry that names a path
/// outside it, or that is a link or a device, refuses the whole archive.
fn unpack(archive: &[u8], into: &Path) -> Result<usize, String> {
    let failed = |e: io::Error| format!("cannot unpack the archive: {e}");
    let mut room = MOST_SITE_BYTES;
    let mut files = 0;
    private_dir(into).map_err(failed)?;
    for entry in tar::Archive::new(GzDecoder::new(archive)).entries().map_err(failed)? {
        let mut entry = entry.map_err(failed)?;
        let path = entry.path().map_err(failed)?.into_owned();
        let mut target = into.to_path_buf();
        for component in path.components() {
            match component {
                Component::CurDir => {}
                Component::Normal(part) => target.push(part),
                _ => return Err(format!("{} is outside the site", path.display())),
            }
        }
        match entry.header().entry_type() {
            tar::EntryType::Directory => private_dir(&target).map_err(failed)?,
            tar::EntryType::Regular => {
                files += 1;
                if files > MOST_FILES {
                    return Err(format!("more than {MOST_FILES} files"));
                }
                if let Some(parent) = target.parent() {
                    private_dir(parent).map_err(failed)?;
                }
                let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&target).map_err(failed)?;
                let written = io::copy(&mut (&mut entry).take(room + 1), &mut file).map_err(failed)?;
                if written > room {
                    return Err(format!("larger than {MOST_SITE_BYTES} bytes unpacked"));
                }
                room -= written;
            }
            _ => return Err(format!("{} is neither a file nor a directory", path.display())),
        }
    }
    Ok(files)
}

fn private_dir(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::GzEncoder};

    /// A gzipped tar of the entries, with the names written as they are: `tar::Builder` would refuse the dangerous ones.
    fn archive(entries: &[(&str, tar::EntryType, &str)]) -> Vec<u8> {
        let mut builder = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::default()));
        for (name, kind, content) in entries {
            let mut header = tar::Header::new_gnu();
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_entry_type(*kind);
            header.set_mode(0o644);
            match kind {
                tar::EntryType::Symlink => {
                    header.set_link_name(content).unwrap();
                    header.set_size(0);
                    header.set_cksum();
                    builder.append(&header, io::empty()).unwrap();
                }
                _ => {
                    header.set_size(content.len() as u64);
                    header.set_cksum();
                    builder.append(&header, content.as_bytes()).unwrap();
                }
            }
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    async fn served(data_dir: &Path) -> String {
        let config = serde_json::from_value(serde_json::json!({ "data_dir": data_dir, "publish_token": "the token" })).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(axum::serve(listener, crate::serve::router(Arc::new(AppState::new(config).unwrap()))).into_future());
        url
    }

    fn http_client() -> ureq::Agent {
        ureq::Agent::config_builder().http_status_as_error(false).build().into()
    }

    #[tokio::test]
    async fn a_publication_with_the_token_replaces_the_whole_site() {
        let data_dir = tempfile::TempDir::new().unwrap();
        let url = served(data_dir.path()).await;
        let sites_dir = data_dir.path().join("sites");

        tokio::task::spawn_blocking(move || {
            let http = http_client();
            let publish = |token: &str, entries: &[(&str, tar::EntryType, &str)]| {
                http.put(&format!("{url}/api/site"))
                    .header("Authorization", &format!("Bearer {token}"))
                    .send(&archive(entries)[..])
                    .unwrap()
            };
            let page = |path: &str| http.get(&format!("{url}{path}")).call().unwrap();
            let file = tar::EntryType::Regular;

            let without_the_token = publish("another token", &[("./index.html", file, "stolen")]);
            let first = publish("the token", &[("./index.html", file, "first"), ("./old/page.html", file, "old")]);
            let first_index = page("/index.html").body_mut().read_to_string().unwrap();
            for _ in 0..3 {
                publish("the token", &[("./", tar::EntryType::Directory, ""), ("./index.html", file, "last")]);
            }

            assert_eq!((without_the_token.status(), first.status()), (StatusCode::UNAUTHORIZED, StatusCode::OK));
            assert_eq!(first_index, "first");
            assert_eq!(page("/").body_mut().read_to_string().unwrap(), "last");
            assert_eq!(page("/old/page.html").status(), StatusCode::NOT_FOUND);
            assert_eq!(fs::read_dir(&sites_dir).unwrap().count(), 2);
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn an_archive_that_writes_outside_the_site_or_links_out_of_it_is_refused_whole() {
        let data_dir = tempfile::TempDir::new().unwrap();
        let url = served(data_dir.path()).await;
        let root = data_dir.path().to_path_buf();

        tokio::task::spawn_blocking(move || {
            let http = http_client();
            let publish = |entries: &[(&str, tar::EntryType, &str)]| {
                http.put(&format!("{url}/api/site"))
                    .header("Authorization", "Bearer the token")
                    .send(&archive(entries)[..])
                    .unwrap()
            };
            let file = tar::EntryType::Regular;
            publish(&[("index.html", file, "published")]);

            let refused = [
                publish(&[("index.html", file, "new"), ("../outside.html", file, "x")]).status(),
                publish(&[("index.html", file, "new"), ("/tmp/outside.html", file, "x")]).status(),
                publish(&[("index.html", file, "new"), ("passwd", tar::EntryType::Symlink, "/etc/passwd")]).status(),
                publish(&[("page.html", file, "a site without its first page")]).status(),
                http.put(&format!("{url}/api/site"))
                    .header("Authorization", "Bearer the token")
                    .send("not an archive")
                    .unwrap()
                    .status(),
            ];

            assert_eq!(refused, [StatusCode::BAD_REQUEST; 5]);
            assert_eq!(
                http.get(&format!("{url}/index.html")).call().unwrap().body_mut().read_to_string().unwrap(),
                "published"
            );
            assert!(!root.join("outside.html").exists() && !root.join("sites/outside.html").exists());
            assert_eq!(fs::read_dir(root.join("sites")).unwrap().count(), 1);
        })
        .await
        .unwrap();
    }
}
