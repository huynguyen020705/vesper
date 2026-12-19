//! Opt-in GitHub Releases update checker for `huynguyen020705/vesper`.

use std::time::Duration;

use serde::Deserialize;

use crate::library::{LibraryError, UpdateCheckResult};

const RELEASES_LATEST_URL: &str =
    "https://api.github.com/repos/huynguyen020705/vesper/releases/latest";

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: String,
}

/// Checks GitHub Releases once on user demand and compares semver against the running build.
pub fn check_github_update() -> Result<UpdateCheckResult, LibraryError> {
    let current_version = env!("CARGO_PKG_VERSION").to_owned();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(10)))
        .build()
        .into();

    let body = agent
        .get(RELEASES_LATEST_URL)
        .header("User-Agent", concat!("Vesper/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| LibraryError::Network(format!("update check failed: {e}")))?
        .body_mut()
        .read_to_string()
        .map_err(|e| LibraryError::Network(format!("failed to read release metadata: {e}")))?;

    let rel: GithubRelease = serde_json::from_str(&body)
        .map_err(|e| LibraryError::Network(format!("invalid release JSON: {e}")))?;

    let latest_version = rel.tag_name.trim_start_matches(['v', 'V']).to_owned();
    let update_available = is_newer_semver(&latest_version, &current_version);

    Ok(UpdateCheckResult {
        current_version,
        latest_version,
        update_available,
        release_url: rel.html_url,
        notes: rel.body,
    })
}

/// Compares `candidate` vs `current` (`MAJOR.MINOR.PATCH`).
pub fn is_newer_semver(candidate: &str, current: &str) -> bool {
    let parse = |s: &str| -> (u32, u32, u32) {
        let mut parts = s
            .split(['-', '+'])
            .next()
            .unwrap_or("")
            .split('.')
            .map(|p| p.parse::<u32>().unwrap_or(0));
        (
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
        )
    };
    parse(candidate) > parse(current)
}
