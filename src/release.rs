//! Reads GitHub's release description and decides whether it is an update.
use serde::Deserialize;

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
    size: u64,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    assets: Vec<Asset>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

const MAX_SIZE: u64 = 100 * 1024 * 1024;

fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    let mut out = [0; 3];
    for slot in &mut out {
        *slot = parts.next()?.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

/// `Ok(None)` means the running version is current.
/// `download_base` is the only place an installer may come from.
pub fn find_update(
    json: &[u8],
    current: &str,
    download_base: &str,
    wanted: impl Fn(&str) -> bool,
) -> Result<Option<Update>, String> {
    let release: Release = serde_json::from_slice(json).map_err(|_| "GitHub sent an unexpected answer")?;
    let latest = version(&release.tag_name).ok_or("the latest release has no valid version number")?;
    if latest <= version(current).ok_or("this build has no valid version number")? {
        return Ok(None);
    }
    let asset =
        release.assets.iter().find(|a| wanted(&a.name)).ok_or("the latest release has no file for this system")?;
    if !asset.browser_download_url.starts_with(download_base) || asset.browser_download_url.contains("..") {
        return Err("the installer link points to another site".into());
    }
    let sha256 = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("the installer has no checksum")?
        .to_ascii_lowercase();
    if asset.size == 0 || asset.size > MAX_SIZE {
        return Err("the installer has an impossible size".into());
    }
    let [a, b, c] = latest;
    Ok(Some(Update {
        version: format!("{a}.{b}.{c}"),
        url: asset.browser_download_url.clone(),
        sha256,
        size: asset.size,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    const BASE: &str = "https://github.com/me/app/releases/download/";

    fn exe(name: &str) -> bool {
        name.ends_with(".exe")
    }

    fn json(tag: &str, url: &str, digest: &str) -> Vec<u8> {
        format!(
            r#"{{"tag_name":"{tag}","assets":[{{"name":"source.zip","browser_download_url":"x","digest":null,"size":1}},
            {{"name":"omen-control-setup-{tag}.exe","browser_download_url":"{url}","digest":{digest},"size":5}}]}}"#
        )
        .into_bytes()
    }

    #[test]
    fn newer_only() {
        let url = format!("{BASE}v0.10.0/omen-control-setup.exe");
        let digest = format!("\"sha256:{}\"", "AB".repeat(32));
        let u = find_update(&json("v0.10.0", &url, &digest), "0.9.9", BASE, exe).unwrap().unwrap();
        assert_eq!((u.version.as_str(), u.sha256), ("0.10.0", "ab".repeat(32)));
        assert_eq!(find_update(&json("v0.9.9", &url, &digest), "0.9.9", BASE, exe), Ok(None));
        assert_eq!(find_update(&json("v0.2.0", &url, &digest), "0.10.0", BASE, exe), Ok(None));
    }

    #[test]
    fn refuses_untrustworthy_releases() {
        let good = format!("{BASE}v1.0.0/omen-control-setup.exe");
        let digest = format!("\"sha256:{}\"", "0".repeat(64));
        for (tag, url, digest) in [
            ("v1.0.0", good.as_str(), "null"),
            ("v1.0.0", good.as_str(), "\"sha256:12\""),
            ("v1.0.0", "https://example.com/omen-control-setup.exe", digest.as_str()),
            ("nightly", good.as_str(), digest.as_str()),
        ] {
            assert!(find_update(&json(tag, url, digest), "0.1.0", BASE, exe).is_err(), "{tag} {url} {digest}");
        }
        assert!(find_update(b"<html>", "0.1.0", BASE, exe).is_err());
    }
}
