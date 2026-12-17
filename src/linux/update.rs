//! An AppImage replaces itself. Packages belong to the package manager, so for
//! those only the download page is opened.
use super::{REPO, VERSION};
use crate::{platform, tray};
use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::time::Duration;

fn appimage() -> Option<PathBuf> {
    std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file())
}

pub fn wanted(file: &str) -> bool {
    // Written by the packages, for example "deb".
    let kind = fs::read_to_string("/usr/lib/omen-control/package").unwrap_or_default();
    let end = match kind.trim() {
        _ if appimage().is_some() => ".AppImage",
        "deb" => ".deb",
        "rpm" => ".rpm",
        "archlinux" => ".pkg.tar.zst",
        _ => ".tar.gz",
    };
    file.starts_with("omen-control") && file.ends_with(end)
}

pub fn installs_itself() -> bool {
    appimage().is_some()
}

pub fn open_download_page() {
    platform::open_link(&format!("https://github.com/{REPO}/releases/latest"));
}

/// Returns only when something went wrong.
pub fn install(data: Vec<u8>) -> String {
    let Some(target) = appimage() else { return "this is not an AppImage".into() };
    let new = target.with_extension("AppImage.new");
    let replace = fs::write(&new, data)
        .and_then(|_| fs::set_permissions(&new, fs::Permissions::from_mode(0o755)))
        .and_then(|_| fs::rename(&new, &target));
    if let Err(e) = replace {
        let _ = fs::remove_file(&new);
        return format!("{}: {e}", target.display());
    }
    tray::release();
    let error = std::process::Command::new(&target).exec();
    // The old version is already shutting down, so there is no way back.
    eprintln!("restart after the update: {error}");
    std::process::exit(1);
}

pub fn get(url: &str, limit: u64, mut progress: impl FnMut(u64)) -> Result<Vec<u8>, String> {
    if !url.starts_with("https://") && !cfg!(feature = "test-hooks") {
        return Err("only secure links are allowed".into());
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(!cfg!(feature = "test-hooks"))
        .user_agent(format!("omen-control/{VERSION}"))
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .build()
        .into();
    let response = agent.get(url).call().map_err(|e| match e {
        ureq::Error::StatusCode(404) => format!("no release was found at github.com/{REPO}"),
        ureq::Error::StatusCode(403 | 429) => "GitHub is limiting requests, try again in an hour".into(),
        ureq::Error::StatusCode(code) => format!("GitHub answered with code {code}"),
        e => format!("GitHub could not be reached ({e})"),
    })?;
    let mut body = response.into_body().into_reader();
    let mut data = vec![];
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let n = body.read(&mut chunk).map_err(|e| format!("the download was interrupted ({e})"))?;
        if n == 0 {
            return Ok(data);
        }
        data.extend_from_slice(&chunk[..n]);
        if data.len() as u64 > limit {
            return Err("the download is larger than announced".into());
        }
        progress(data.len() as u64);
    }
}
