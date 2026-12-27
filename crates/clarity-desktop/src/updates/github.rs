//! Only release metadata and the exact x64 Setup EXE go over the wire. Never follow
//! a URL from a release body or use the user's Clarity server or credentials.
use std::{fmt, io, path::Path, time::Duration};

use reqwest::{Client, StatusCode, redirect};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tempfile::TempPath;

use super::Problem;

const RELEASES: &str = "https://api.github.com/repos/itsjamie/clarity/releases?per_page=100";
const DOWNLOAD: &str = "https://github.com/itsjamie/clarity/releases/download";
const MAX_METADATA: usize = 4 * 1024 * 1024;
const MAX_PACKAGE: u64 = 128 * 1024 * 1024;

/// The Windows file revision is significant even when the Cargo version hasn't changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub [u16; 4]);

impl Version {
    /// Both DisplayVersion and the tag include all four components.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.');
        let mut numbers = [0; 4];
        for number in &mut numbers {
            *number = parts.next()?.parse().ok()?;
        }
        let version = Self(numbers);
        (version.to_string() == text).then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch, revision] = self.0;
        write!(f, "{major}.{minor}.{patch}.{revision}")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    Stable,
    Preview,
}

impl Channel {
    pub fn id(self) -> &'static str {
        match self {
            Self::Stable => "ClarityShare.Desktop",
            Self::Preview => "ClarityShare.Desktop.Development",
        }
    }

    pub fn product(self) -> &'static str {
        match self {
            Self::Stable => "Clarity Share",
            Self::Preview => "Clarity Share (Development)",
        }
    }

    fn suffix(self) -> &'static str {
        match self {
            Self::Stable => "",
            Self::Preview => "-dev",
        }
    }

    fn version(self, release: &Release) -> Option<Version> {
        if release.draft || release.prerelease != (self == Self::Preview) {
            return None;
        }
        let text = release
            .tag_name
            .strip_prefix('v')?
            .strip_suffix(self.suffix())?;
        Version::parse(text)
    }

    pub(super) fn asset(self, version: Version) -> String {
        let [major, minor, patch, revision] = version.0;
        let label = if revision == 0 {
            format!("{major}.{minor}.{patch}")
        } else {
            version.to_string()
        };
        let suffix = match self {
            Self::Stable => "",
            Self::Preview => "-development",
        };
        format!("ClarityShare-{label}-x64{suffix}-Setup.exe")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Build {
    pub channel: Channel,
    pub version: Version,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub build: Build,
    pub size: u64,
    pub(super) digest: String,
}

impl Package {
    fn url(&self) -> String {
        let Build { channel, version } = self.build;
        format!(
            "{DOWNLOAD}/v{version}{}/{}",
            channel.suffix(),
            channel.asset(version)
        )
    }

    /// Read back the actual file that Windows will open, under a read lock.
    pub fn verify(&self, input: impl io::Read) -> Result<(), Problem> {
        let mut hash = Sha256::new();
        let size =
            io::copy(&mut input.take(self.size + 1), &mut hash).map_err(|_| Problem::Disk)?;
        if size != self.size || format!("{:x}", hash.finalize()) != self.digest {
            return Err(Problem::Damaged);
        }
        Ok(())
    }
}

pub(super) fn newest(installed: Build, metadata: &[u8]) -> Result<Option<Package>, Problem> {
    let releases: Vec<Release> = serde_json::from_slice(metadata).map_err(|_| Problem::Metadata)?;
    let channel = installed.channel;
    // A separate release may only contain assets for another platform. Check
    // the metadata of the highest matching version, regardless of publish order.
    let candidate = releases
        .into_iter()
        .filter_map(|release| {
            let version = channel.version(&release)?;
            if version <= installed.version {
                return None;
            }
            let name = channel.asset(version);
            let mut assets = release
                .assets
                .into_iter()
                .filter(|asset| asset.name == name);
            Some((version, assets.next()?, assets.next()))
        })
        .max_by_key(|(version, ..)| *version);
    let Some((version, asset, duplicate)) = candidate else {
        return Ok(None);
    };
    if duplicate.is_some() || asset.state != "uploaded" || !(1..=MAX_PACKAGE).contains(&asset.size)
    {
        return Err(Problem::Metadata);
    }
    let digest = asset
        .digest
        .as_deref()
        .and_then(|value| value.strip_prefix("sha256:"))
        .filter(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(Problem::Metadata)?;
    Ok(Some(Package {
        build: Build { channel, version },
        size: asset.size,
        digest: digest.to_ascii_lowercase(),
    }))
}

fn client() -> Result<Client, Problem> {
    Client::builder()
        .user_agent("Clarity-Share-Updater")
        .https_only(true)
        .referer(false)
        .redirect(redirect::Policy::custom(|attempt| {
            let host = attempt.url().host_str();
            if attempt.previous().len() <= 4
                && matches!(
                    host,
                    Some(
                        "github.com"
                            | "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                    )
                )
            {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| Problem::Network)
}

async fn get(request: reqwest::RequestBuilder) -> Result<reqwest::Response, Problem> {
    let response = request.send().await.map_err(|_| Problem::Network)?;
    match response.status() {
        StatusCode::OK => Ok(response),
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => Err(Problem::Limited),
        _ => Err(Problem::Network),
    }
}

pub async fn check(installed: Build) -> Result<Option<Package>, Problem> {
    let mut response = get(client()?
        .get(RELEASES)
        .header("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(20)))
    .await?;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| Problem::Network)? {
        if chunk.len() > MAX_METADATA - data.len() {
            return Err(Problem::Metadata);
        }
        data.extend_from_slice(&chunk);
    }
    newest(installed, &data)
}

pub async fn download(
    package: &Package,
    folder: &Path,
    progress: impl FnMut(u8),
) -> Result<TempPath, Problem> {
    let response = get(client()?
        .get(package.url())
        .timeout(Duration::from_secs(600)))
    .await?;
    save(response, package.size, folder, progress).await
}

async fn save(
    mut response: reqwest::Response,
    expected: u64,
    folder: &Path,
    mut progress: impl FnMut(u8),
) -> Result<TempPath, Problem> {
    use io::Write;
    if response.content_length().is_some_and(|n| n != expected) {
        return Err(Problem::Damaged);
    }
    let mut file = tempfile::Builder::new()
        .prefix("ClarityShare-")
        .suffix("-Setup.exe")
        .tempfile_in(folder)
        .map_err(|_| Problem::Disk)?;
    let mut size = 0;
    while let Some(chunk) = response.chunk().await.map_err(|_| Problem::Network)? {
        let before = 100 * size / expected;
        size += chunk.len() as u64;
        if size > expected {
            return Err(Problem::Damaged);
        }
        file.write_all(&chunk).map_err(|_| Problem::Disk)?;
        let percent = 100 * size / expected;
        if percent != before {
            progress(percent as u8);
        }
    }
    if size != expected {
        return Err(Problem::Damaged);
    }
    Ok(file.into_temp_path())
}

#[cfg(test)]
pub(super) fn example() -> Package {
    Package {
        build: Build {
            channel: Channel::Preview,
            version: Version([0, 1, 0, 39]),
        },
        size: 24_000_000,
        digest: "ab".repeat(32),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const PREVIEW: Build = Build {
        channel: Channel::Preview,
        version: Version([0, 1, 0, 8]),
    };
    const STABLE: Build = Build {
        channel: Channel::Stable,
        ..PREVIEW
    };

    fn release(tag: &str, name: &str, prerelease: bool) -> Value {
        json!({
            "tag_name": tag, "draft": false, "prerelease": prerelease,
            "assets": [{
                "name": name, "size": example().size, "state": "uploaded",
                "digest": format!("sha256:{}", example().digest),
                "browser_download_url": "https://elsewhere.invalid/anything.exe"
            }]
        })
    }

    fn preview() -> Value {
        release(
            "v0.1.0.39-dev",
            "ClarityShare-0.1.0.39-x64-development-Setup.exe",
            true,
        )
    }

    fn select(installed: Build, releases: &[Value]) -> Result<Option<Package>, Problem> {
        newest(installed, &serde_json::to_vec(releases).unwrap())
    }

    #[test]
    fn the_installed_identity_selects_the_channel_and_only_its_exact_asset() {
        assert_eq!(Channel::Preview.id(), "ClarityShare.Desktop.Development");
        assert_eq!(Channel::Stable.id(), "ClarityShare.Desktop");
        let stable = release("v1.2.3.0", "ClarityShare-1.2.3-x64-Setup.exe", false);
        let releases = [stable, preview()];
        let package = select(PREVIEW, &releases).unwrap().unwrap();
        assert_eq!(package, example());
        assert_eq!(
            package.url(),
            "https://github.com/itsjamie/clarity/releases/download/v0.1.0.39-dev/ClarityShare-0.1.0.39-x64-development-Setup.exe"
        );
        let stable = select(STABLE, &releases).unwrap().unwrap();
        assert_eq!(
            stable.url(),
            "https://github.com/itsjamie/clarity/releases/download/v1.2.3.0/ClarityShare-1.2.3-x64-Setup.exe"
        );
        assert_eq!(select(STABLE, &[preview()]), Ok(None));
        assert_eq!(select(PREVIEW, &releases[..1]), Ok(None));
    }

    #[test]
    fn version_order_is_numeric_and_an_equal_or_older_tag_never_updates() {
        let mut older = release(
            "v0.1.0.9-dev",
            "ClarityShare-0.1.0.9-x64-development-Setup.exe",
            true,
        );
        older["assets"][0]["digest"] = Value::Null;
        let releases = [preview(), older];
        assert_eq!(select(PREVIEW, &releases), Ok(Some(example())));
        assert_eq!(select(example().build, &releases), Ok(None));
        assert_eq!(
            select(
                Build {
                    version: Version([0, 2, 0, 0]),
                    ..PREVIEW
                },
                &releases
            ),
            Ok(None)
        );
    }

    #[test]
    fn drafts_wrong_channels_ambiguous_versions_and_lookalike_assets_are_ignored() {
        let mut draft = preview();
        draft["draft"] = json!(true);
        let mut wrong = preview();
        wrong["prerelease"] = json!(false);
        assert_eq!(select(PREVIEW, &[draft, wrong]), Ok(None));
        for tag in [
            "0.1.0.39-dev",
            "v0.1.0.39",
            "v0.1.0.39-rc",
            "v0.1.0.39.1-dev",
            "v0.1.0.039-dev",
            "v0.1.0.+39-dev",
            "v0.1.0.65536-dev",
            "v0.1.0-dev",
            "v0.1.0.39/../-dev",
        ] {
            let mut invalid = preview();
            invalid["tag_name"] = json!(tag);
            assert_eq!(select(PREVIEW, &[invalid]), Ok(None), "{tag}");
        }
        for name in [
            "ClarityShare-0.1.0.39-x64-development.msix",
            "ClarityShare-0.1.0.39-x64-unsigned-Setup.exe",
            "ClarityShare-0.1.0.39-x64-Setup.exe",
            "ClarityShare-0.1.0.39-x64-development.cer",
            "ClarityShare-0.1.0.39-x64-development-Setup.exe.sha256",
            "ClarityShare-0.1.0.40-x64-development-Setup.exe",
            "ClarityShare-0.1.0.39-arm64-development-Setup.exe",
        ] {
            assert_eq!(
                select(PREVIEW, &[release("v0.1.0.39-dev", name, true)]),
                Ok(None),
                "{name}"
            );
        }
    }

    #[test]
    fn a_missing_or_invalid_digest_or_size_never_authorizes_a_download() {
        for (key, value) in [
            ("digest", Value::Null),
            ("digest", json!("sha256:bad")),
            ("digest", json!(format!("sha256:{}", "x".repeat(64)))),
            ("size", json!(0)),
            ("size", json!(MAX_PACKAGE + 1)),
            ("state", json!("starter")),
        ] {
            let mut invalid = preview();
            invalid["assets"][0][key] = value;
            assert_eq!(select(PREVIEW, &[invalid]), Err(Problem::Metadata));
        }
        let mut twice = preview();
        let duplicate = twice["assets"][0].clone();
        twice["assets"].as_array_mut().unwrap().push(duplicate);
        assert_eq!(select(PREVIEW, &[twice]), Err(Problem::Metadata));
        assert_eq!(newest(PREVIEW, b"{}"), Err(Problem::Metadata));
    }

    #[tokio::test]
    async fn only_complete_matching_downloads_pass_and_temporary_files_are_removed() {
        let folder = tempfile::tempdir().unwrap();
        let data = b"installer";
        let package = Package {
            digest: format!("{:x}", Sha256::digest(data)),
            size: data.len() as u64,
            ..example()
        };
        let mut progress = Vec::new();
        for bytes in [
            b"short".as_slice(),
            b"too many bytes".as_slice(),
            data.as_slice(),
        ] {
            let response = reqwest::Response::from(http::Response::new(bytes));
            let download = save(response, package.size, folder.path(), |n| progress.push(n)).await;
            if bytes == data {
                let path = download.unwrap();
                assert_eq!(progress.last(), Some(&100));
                assert_eq!(package.verify(std::fs::File::open(&path).unwrap()), Ok(()));
            } else {
                assert!(matches!(download, Err(Problem::Damaged)));
                assert_eq!(package.verify(bytes), Err(Problem::Damaged));
            }
            assert_eq!(folder.path().read_dir().unwrap().count(), 0);
        }
        assert_eq!(
            package.verify(b"installeX".as_slice()),
            Err(Problem::Damaged)
        );
    }

    #[tokio::test]
    #[ignore = "downloads a real GitHub preview, without installing it"]
    async fn published_preview_matches_the_release_digest() {
        let Some(package) = check(PREVIEW).await.unwrap() else {
            println!("No preview Setup EXE published yet.");
            return;
        };
        let folder = tempfile::tempdir().unwrap();
        let path = download(&package, folder.path(), |_| {}).await.unwrap();
        package.verify(std::fs::File::open(&path).unwrap()).unwrap();
        println!("Verified {} bytes from {}", package.size, package.url());
    }
}
