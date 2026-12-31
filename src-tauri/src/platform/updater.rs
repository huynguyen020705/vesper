//! Opt-in GitHub Releases update checker and SHA-256-verified Windows installer
//! downloader for `huynguyen020705/vesper`.
//!
//! Explicitly configures `ureq`'s [`TlsProvider::NativeTls`] with
//! [`RootCerts::PlatformVerifier`] (Windows Schannel). Without this, `ureq 3.x`
//! defaults to `TlsProvider::Rustls` even when only `native-tls` is compiled,
//! panicking on the first `https://` request.

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::library::{LibraryError, UpdateCheckResult};

const RELEASES_LATEST_URL: &str =
    "https://api.github.com/repos/huynguyen020705/vesper/releases/latest";
const ALLOWED_DOWNLOAD_PREFIX: &str =
    "https://github.com/huynguyen020705/vesper/releases/download/";
const MAX_INSTALLER_BYTES: u64 = 128 * 1024 * 1024;
const MAX_CHECKSUMS_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

/// Builds a `ureq::Agent` configured for HTTPS via Windows Schannel (`native-tls`)
/// and the OS trusted root certificate store.
pub fn build_https_agent(timeout: Duration) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::NativeTls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .tls_config(tls)
        .build()
        .into()
}

/// Checks GitHub Releases once on user demand and compares semver against the running build.
pub fn check_github_update() -> Result<UpdateCheckResult, LibraryError> {
    let current_version = env!("CARGO_PKG_VERSION").to_owned();
    let agent = build_https_agent(Duration::from_secs(15));

    let body = agent
        .get(RELEASES_LATEST_URL)
        .header("User-Agent", concat!("Vesper/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| LibraryError::Network(format!("update check failed: {e}")))?
        .body_mut()
        .read_to_string()
        .map_err(|e| LibraryError::Network(format!("failed to read release metadata: {e}")))?;

    parse_release_json(&body, &current_version)
}

/// Parses GitHub's `/releases/latest` JSON payload into an [`UpdateCheckResult`].
pub fn parse_release_json(body: &str, current_version: &str) -> Result<UpdateCheckResult, LibraryError> {
    let rel: GithubRelease = serde_json::from_str(body)
        .map_err(|e| LibraryError::Network(format!("invalid release JSON: {e}")))?;

    let latest_version = rel.tag_name.trim_start_matches(['v', 'V']).to_owned();
    let update_available = is_newer_semver(&latest_version, current_version);

    let installer = rel.assets.iter().find(|a| {
        is_valid_installer_name(&a.name) && is_allowed_download_url(&a.browser_download_url)
    });
    let checksums = rel
        .assets
        .iter()
        .find(|a| a.name == "SHA256SUMS.txt" && is_allowed_download_url(&a.browser_download_url));

    Ok(UpdateCheckResult {
        current_version: current_version.to_owned(),
        latest_version,
        update_available,
        release_url: rel.html_url,
        notes: rel.body,
        installer_url: installer.map(|a| a.browser_download_url.clone()),
        installer_name: installer.map(|a| a.name.clone()),
        checksums_url: checksums.map(|a| a.browser_download_url.clone()),
    })
}

/// Downloads the NSIS installer and verifies its SHA-256 hash against `SHA256SUMS.txt`.
///
/// Rejects untrusted URLs and unsafe filenames, streams directly to `%TEMP%\VesperUpdate\`,
/// and deletes the downloaded file if the checksum does not match.
pub fn download_and_verify_installer(
    installer_url: &str,
    installer_name: &str,
    checksums_url: &str,
) -> Result<PathBuf, LibraryError> {
    validate_download_request(installer_url, installer_name, checksums_url)?;

    let meta_agent = build_https_agent(Duration::from_secs(15));
    let checksums_text = meta_agent
        .get(checksums_url)
        .header("User-Agent", concat!("Vesper/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| LibraryError::Network(format!("failed to download SHA256SUMS.txt: {e}")))?
        .body_mut()
        .with_config()
        .limit(MAX_CHECKSUMS_BYTES)
        .read_to_string()
        .map_err(|e| LibraryError::Network(format!("failed to read SHA256SUMS.txt: {e}")))?;

    let expected_sha = parse_expected_sha256(&checksums_text, installer_name).ok_or_else(|| {
        LibraryError::Network(format!(
            "checksum entry for {installer_name} not found in SHA256SUMS.txt"
        ))
    })?;

    let update_dir = std::env::temp_dir().join("VesperUpdate");
    fs::create_dir_all(&update_dir)?;
    cleanup_stale_update_files(&update_dir);

    let dest_path = update_dir.join(installer_name);
    let part_path = update_dir.join(format!("{installer_name}.part"));

    let dl_agent = build_https_agent(Duration::from_secs(300));
    let mut resp = dl_agent
        .get(installer_url)
        .header("User-Agent", concat!("Vesper/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| LibraryError::Network(format!("installer download failed: {e}")))?;

    let mut reader = resp
        .body_mut()
        .with_config()
        .limit(MAX_INSTALLER_BYTES)
        .reader();

    let mut file = File::create(&part_path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];

    let stream_res = (|| -> Result<(), LibraryError> {
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| LibraryError::Network(format!("installer read error: {e}")))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            file.write_all(&buf[..n])?;
        }
        file.flush()?;
        Ok(())
    })();

    drop(file);
    if let Err(err) = stream_res {
        let _ = fs::remove_file(&part_path);
        return Err(err);
    }

    let actual_sha = format_sha256_hex(&hasher.finalize());
    if actual_sha != expected_sha {
        let _ = fs::remove_file(&part_path);
        return Err(LibraryError::Network(format!(
            "SHA-256 verification failed for {installer_name}: expected {expected_sha}, got {actual_sha}"
        )));
    }

    if dest_path.exists() {
        let _ = fs::remove_file(&dest_path);
    }
    fs::rename(&part_path, &dest_path)?;

    Ok(dest_path)
}

fn cleanup_stale_update_files(dir: &std::path::Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let stale = p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| {
                ext.eq_ignore_ascii_case("part")
                    || ext.eq_ignore_ascii_case("exe")
                    || ext.eq_ignore_ascii_case("msi")
            });
        if stale {
            let _ = fs::remove_file(&p);
        }
    }
}

fn is_allowed_download_url(url: &str) -> bool {
    url.starts_with(ALLOWED_DOWNLOAD_PREFIX)
}

fn is_valid_installer_name(name: &str) -> bool {
    !name.is_empty()
        && name.starts_with("Vesper_")
        && name.ends_with("_x64-setup.exe")
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains("..")
        && !name.chars().any(char::is_control)
}

fn validate_download_request(
    installer_url: &str,
    installer_name: &str,
    checksums_url: &str,
) -> Result<(), LibraryError> {
    if !is_allowed_download_url(installer_url) {
        return Err(LibraryError::Network(
            "untrusted installer download URL".to_owned(),
        ));
    }
    if !is_allowed_download_url(checksums_url) {
        return Err(LibraryError::Network(
            "untrusted checksums download URL".to_owned(),
        ));
    }
    if !is_valid_installer_name(installer_name) {
        return Err(LibraryError::Network(
            "invalid installer filename".to_owned(),
        ));
    }
    Ok(())
}

fn parse_expected_sha256(checksums_text: &str, target_filename: &str) -> Option<String> {
    let cleaned = checksums_text.strip_prefix('\u{feff}').unwrap_or(checksums_text);
    for line in cleaned.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(file_part) = parts.next() else {
            continue;
        };
        let file_name = file_part.trim_start_matches('*');
        if file_name == target_filename
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

fn format_sha256_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

#[derive(Debug, PartialEq, Eq)]
enum PreIdent<'a> {
    Num(u64),
    Alpha(&'a str),
}

impl std::cmp::Ord for PreIdent<'_> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (self, other) {
            (Self::Num(a), Self::Num(b)) => a.cmp(b),
            (Self::Num(_), Self::Alpha(_)) => Ordering::Less,
            (Self::Alpha(_), Self::Num(_)) => Ordering::Greater,
            (Self::Alpha(a), Self::Alpha(b)) => a.cmp(b),
        }
    }
}

impl std::cmp::PartialOrd for PreIdent<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

fn parse_semver(s: &str) -> ((u32, u32, u32), Option<Vec<PreIdent<'_>>>) {
    let trimmed = s.trim().trim_start_matches(['v', 'V']);
    let without_build = trimmed.split('+').next().unwrap_or("");
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (without_build, None),
    };
    let mut parts = core.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    let triplet = (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    );
    let pre_vec = pre.filter(|p| !p.is_empty()).map(|p| {
        p.split('.')
            .map(|seg| match seg.parse::<u64>() {
                Ok(n) if !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()) => {
                    PreIdent::Num(n)
                }
                _ => PreIdent::Alpha(seg),
            })
            .collect::<Vec<_>>()
    });
    (triplet, pre_vec)
}

/// Compares `candidate` vs `current` following SemVer 2.0 core & prerelease precedence.
pub fn is_newer_semver(candidate: &str, current: &str) -> bool {
    use std::cmp::Ordering;
    let (c_core, c_pre) = parse_semver(candidate);
    let (cur_core, cur_pre) = parse_semver(current);
    match c_core.cmp(&cur_core) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => match (c_pre, cur_pre) {
            (None, Some(_)) => true,  // 0.5.0 > 0.5.0-rc.1
            (Some(_), None) => false, // 0.5.0-rc.1 < 0.5.0
            (None, None) => false,
            (Some(a), Some(b)) => a.cmp(&b) == Ordering::Greater,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_agent_uses_native_tls_and_platform_verifier() {
        let agent = build_https_agent(Duration::from_secs(5));
        assert_eq!(agent.config().tls_config().provider(), ureq::tls::TlsProvider::NativeTls);
    }

    #[test]
    fn parse_release_json_extracts_installer_and_checksums_and_semver() {
        let sample = r#"{
            "tag_name": "v0.4.3",
            "html_url": "https://github.com/huynguyen020705/vesper/releases/tag/v0.4.3",
            "body": "Hotfix notes",
            "assets": [
                {
                    "name": "Vesper_0.4.3_x64_en-US.msi",
                    "browser_download_url": "https://github.com/huynguyen020705/vesper/releases/download/v0.4.3/Vesper_0.4.3_x64_en-US.msi"
                },
                {
                    "name": "Vesper_0.4.3_x64-setup.exe",
                    "browser_download_url": "https://github.com/huynguyen020705/vesper/releases/download/v0.4.3/Vesper_0.4.3_x64-setup.exe"
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://github.com/huynguyen020705/vesper/releases/download/v0.4.3/SHA256SUMS.txt"
                }
            ]
        }"#;

        let newer = parse_release_json(sample, "0.4.1").expect("valid release json");
        assert!(newer.update_available);
        assert_eq!(newer.latest_version, "0.4.3");
        assert_eq!(newer.installer_name.as_deref(), Some("Vesper_0.4.3_x64-setup.exe"));
        assert!(newer.installer_url.is_some());
        assert!(newer.checksums_url.is_some());

        let same = parse_release_json(sample, "0.4.3").expect("same version");
        assert!(!same.update_available);

        let older = parse_release_json(sample, "0.5.0").expect("older candidate");
        assert!(!older.update_available);
    }

    #[test]
    fn parse_expected_sha256_and_validation_rejects_untrusted_urls_and_traversal() {
        let valid_installer =
            "https://github.com/huynguyen020705/vesper/releases/download/v0.4.3/Vesper_0.4.3_x64-setup.exe";
        let valid_sums =
            "https://github.com/huynguyen020705/vesper/releases/download/v0.4.3/SHA256SUMS.txt";
        assert!(validate_download_request(valid_installer, "Vesper_0.4.3_x64-setup.exe", valid_sums).is_ok());

        // Reject HTTP, foreign host, and path traversal filenames.
        assert!(validate_download_request(
            "http://github.com/huynguyen020705/vesper/releases/download/v0.4.3/Vesper_0.4.3_x64-setup.exe",
            "Vesper_0.4.3_x64-setup.exe",
            valid_sums
        )
        .is_err());
        assert!(validate_download_request(
            "https://evil.example/Vesper_0.4.3_x64-setup.exe",
            "Vesper_0.4.3_x64-setup.exe",
            valid_sums
        )
        .is_err());
        assert!(validate_download_request(
            valid_installer,
            "Vesper_..\\evil_x64-setup.exe",
            valid_sums
        )
        .is_err());
        assert!(validate_download_request(
            valid_installer,
            "Vesper_0.4.3/x64-setup.exe",
            valid_sums
        )
        .is_err());
        assert!(validate_download_request(valid_installer, "other.exe", valid_sums).is_err());

        let expected = "ab3508e54725517a6b41a89d1787cd5a92bff80f15de06d427f70f61a986a271";
        let sums = format!(
            "\u{feff}{}  Vesper_0.4.2_x64-setup.exe\n62a72c45382a4ab3e5bf0cfdb680af22b6e50138dcb9874323aff78f0a7141af  Vesper_0.4.2_x64_en-US.msi\n",
            expected.to_ascii_uppercase()
        );
        assert_eq!(
            parse_expected_sha256(&sums, "Vesper_0.4.2_x64-setup.exe").as_deref(),
            Some(expected)
        );
        assert!(parse_expected_sha256(&sums, "Vesper_9.9.9_x64-setup.exe").is_none());
    }

    #[test]
    fn sha256_hex_matches_known_vector() {
        let mut hasher = Sha256::new();
        hasher.update(b"abc");
        let hex = format_sha256_hex(&hasher.finalize());
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn semver_handles_prerelease_precedence_and_build_metadata() {
        assert!(is_newer_semver("0.5.0", "0.5.0-rc.1"));
        assert!(!is_newer_semver("0.5.0-rc.1", "0.5.0"));
        assert!(is_newer_semver("0.5.0-rc.2", "0.5.0-rc.1"));
        assert!(is_newer_semver("0.5.0-rc.10", "0.5.0-rc.2"));
        assert!(is_newer_semver("0.5.0-beta", "0.5.0-alpha.1"));
        assert!(!is_newer_semver("0.5.0+build.1", "0.5.0+build.2"));
        assert!(!is_newer_semver("v0.4.20", "0.4.20"));
    }

    #[test]
    #[ignore = "live network check against GitHub API"]
    fn live_github_update_check_succeeds_without_panic() {
        let res = check_github_update().expect("live GitHub update check must succeed over native-tls");
        assert!(!res.latest_version.is_empty());
        assert!(res.installer_url.is_some(), "expected installer asset on latest release");
        assert!(res.checksums_url.is_some(), "expected SHA256SUMS.txt on latest release");
    }
}
