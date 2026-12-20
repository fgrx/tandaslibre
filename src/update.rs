//! Signed application releases. GitHub is used for discovery, never as the trust root.
use anyhow::{ensure, Context, Result};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

mod install;
pub use install::launch;

pub(crate) const REPO: &str = "fgrx/tandaslibre";
const PUBLIC_KEY: &str = include_str!("../releases/tandaslibre.pub");
const MAX_FILE: u64 = 512 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Platform {
    target: &'static str,
    format: &'static str,
    location: PathBuf,
}

impl Platform {
    pub fn installed() -> Option<Self> {
        let exe = std::env::current_exe().ok()?;
        #[cfg(target_os = "macos")]
        if exe.ends_with("Contents/MacOS/TangoDB") {
            let bundle = exe.ancestors().nth(3)?;
            if bundle.extension()? == "app" {
                let target = match std::env::consts::ARCH {
                    "aarch64" => "macos-arm64",
                    "x86_64" => "macos-x86_64",
                    _ => return None,
                };
                return Some(Self {
                    target,
                    format: "zip",
                    location: bundle.into(),
                });
            }
        }
        #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
        if exe.ends_with("Tandas Libre.exe") {
            return Some(Self {
                target: "windows-x64",
                format: "exe",
                location: exe,
            });
        }
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        if exe.ends_with("usr/bin/tandaslibre") {
            if exe == Path::new("/usr/bin/tandaslibre") {
                return Some(Self {
                    target: "linux-amd64",
                    format: "deb",
                    location: exe,
                });
            }
            let image = PathBuf::from(std::env::var_os("APPIMAGE")?);
            if image.is_absolute() && image.is_file() {
                return Some(Self {
                    target: "linux-x86_64",
                    format: "AppImage",
                    location: image,
                });
            }
        }
        None
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<RemoteAsset>,
}

#[derive(Deserialize)]
struct RemoteAsset {
    name: String,
    state: String,
}

#[derive(Deserialize)]
struct Manifest {
    schema: u32,
    #[serde(rename = "type")]
    kind: String,
    version: String,
    channel: String,
    notes: HashMap<String, Vec<String>>,
    assets: Vec<Asset>,
}

#[derive(Clone, Deserialize)]
struct Asset {
    target: String,
    format: String,
    name: String,
    size: u64,
    sha256: String,
}

#[derive(Clone)]
pub struct Update {
    pub version: Version,
    pub notes: HashMap<String, Vec<String>>,
    asset: Asset,
}

pub(crate) fn agent(seconds: u64) -> ureq::Agent {
    // Keep the ring provider for cross-compilation with the Windows SDK on macOS.
    #[allow(deprecated)]
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(rustls::crypto::ring::default_provider().into())
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .https_only(true)
        .user_agent("Tandas-Libre")
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(seconds)))
        .build()
        .into()
}

fn url(version: &Version, name: &str) -> String {
    format!("https://github.com/{REPO}/releases/download/v{version}/{name}")
}

fn candidate(release: &Release, current: &Version, beta: bool) -> Option<Version> {
    let version = Version::parse(release.tag_name.strip_prefix('v')?).ok()?;
    let stable = version.pre.is_empty();
    let is_beta = version
        .pre
        .as_str()
        .strip_prefix("beta.")
        .and_then(|n| n.parse::<u64>().ok())
        .is_some_and(|n| n > 0);
    (!release.draft
        && release.prerelease != stable
        && (stable || beta && is_beta)
        && version.build.is_empty()
        && version.cmp_precedence(current).is_gt()
        && ["manifest.json", "manifest.json.minisig"]
            .iter()
            .all(|name| {
                release
                    .assets
                    .iter()
                    .any(|a| a.name == *name && a.state == "uploaded")
            }))
    .then_some(version)
}

fn select(manifest: Manifest, version: Version, platform: &Platform) -> Result<Option<Update>> {
    let channel = if version.pre.is_empty() {
        "stable"
    } else {
        "beta"
    };
    ensure!(
        manifest.schema == 1
            && manifest.kind == "application"
            && manifest.version == version.to_string()
            && manifest.channel == channel,
        "Mismatched release manifest"
    );
    let name = format!(
        "Tandas-Libre-{version}-{}.{}",
        platform.target, platform.format
    );
    let Some(asset) = manifest
        .assets
        .into_iter()
        .find(|a| a.target == platform.target && a.format == platform.format && a.name == name)
    else {
        return Ok(None);
    };
    ensure!(
        (1..=MAX_FILE).contains(&asset.size) && asset.sha256.len() == 64,
        "Invalid package metadata"
    );
    Ok(Some(Update {
        version,
        notes: manifest.notes,
        asset,
    }))
}

pub fn check(platform: &Platform, beta: bool) -> Result<Option<Update>> {
    let client = agent(20);
    let read = |url: String, limit| -> Result<Vec<u8>> {
        Ok(client
            .get(url)
            .call()?
            .body_mut()
            .with_config()
            .limit(limit)
            .read_to_vec()?)
    };
    let current = Version::parse(env!("CARGO_PKG_VERSION"))?;
    // The latest stable can predate an entire page of betas or catalogue releases.
    let api = format!("https://api.github.com/repos/{REPO}/releases");
    let mut releases: Vec<Release> = if beta {
        serde_json::from_slice(&read(format!("{api}?per_page=30"), 8 << 20)?)?
    } else {
        vec![]
    };
    if !releases
        .iter()
        .any(|r| candidate(r, &current, false).is_some())
    {
        match client.get(format!("{api}/latest")).call() {
            Ok(mut response) => releases.push(serde_json::from_slice(
                &response
                    .body_mut()
                    .with_config()
                    .limit(2 << 20)
                    .read_to_vec()?,
            )?),
            Err(ureq::Error::StatusCode(404)) => {}
            Err(error) => return Err(error.into()),
        }
    }
    let mut versions: Vec<_> = releases
        .iter()
        .filter_map(|r| candidate(r, &current, beta))
        .collect();
    versions.sort_unstable();
    for version in versions.into_iter().rev().take(3) {
        let data = read(url(&version, "manifest.json"), 1 << 20)?;
        let sig = read(url(&version, "manifest.json.minisig"), 4096)?;
        authenticate(PUBLIC_KEY, &data, &sig)?;
        if let Some(update) = select(serde_json::from_slice(&data)?, version, platform)? {
            return Ok(Some(update));
        }
    }
    Ok(None)
}

fn authenticate(key: &str, data: &[u8], sig: &[u8]) -> Result<()> {
    let signature = Signature::decode(std::str::from_utf8(sig)?)?;
    PublicKey::decode(key)?.verify(data, &signature, false)?;
    Ok(())
}

pub(crate) fn verify_catalogue(data: &[u8], sig: &[u8]) -> Result<()> {
    authenticate(PUBLIC_KEY, data, sig)
}

pub struct Package {
    directory: tempfile::TempDir,
    path: PathBuf,
    asset: Asset,
}

fn copy_checked(
    mut input: impl Read,
    mut output: impl Write,
    asset: &Asset,
    progress: impl Fn(u8) -> bool,
) -> Result<()> {
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    let mut total = 0;
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        ensure!(total <= asset.size, "Oversized download");
        ensure!(progress((total * 100 / asset.size) as u8), "Cancelled");
        hash.update(&buffer[..count]);
        output.write_all(&buffer[..count])?;
    }
    ensure!(
        total == asset.size && format!("{:x}", hash.finalize()) == asset.sha256,
        "Package verification failed"
    );
    Ok(())
}

pub fn download(update: Update, progress: impl Fn(u8) -> bool) -> Result<Package> {
    let directory = tempfile::Builder::new()
        .prefix("tandas-update-")
        .tempdir()?;
    let path = directory.path().join(&update.asset.name);
    let mut file = File::create_new(&path)?;
    let mut response = agent(900)
        .get(url(&update.version, &update.asset.name))
        .call()?;
    copy_checked(
        response.body_mut().as_reader(),
        &mut file,
        &update.asset,
        progress,
    )?;
    file.sync_all()?;
    Ok(Package {
        directory,
        path,
        asset: update.asset,
    })
}

impl Package {
    pub fn prepare(&self, database: &Path) -> Result<()> {
        copy_checked(
            File::open(&self.path)?,
            std::io::sink(),
            &self.asset,
            |_| true,
        )?;
        let directory = database
            .parent()
            .context("Missing database directory")?
            .join("backups");
        std::fs::create_dir_all(&directory)?;
        let snapshot = tempfile::Builder::new()
            .prefix("before-update-")
            .suffix(".sqlite")
            .tempfile_in(&directory)?;
        let db = rusqlite::Connection::open_with_flags(
            database,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        db.backup(rusqlite::MAIN_DB, snapshot.path(), None::<fn(_)>)?;
        snapshot.persist(directory.join("before-update.sqlite"))?;
        Ok(())
    }
}

#[cfg(test)]
pub fn fixture() -> (Platform, Update) {
    let platform = Platform {
        target: "macos-arm64",
        format: "zip",
        location: "test".into(),
    };
    let asset = Asset {
        target: platform.target.into(),
        format: platform.format.into(),
        name: "Tandas-Libre-1.0.0-macos-arm64.zip".into(),
        size: 3,
        sha256: format!("{:x}", Sha256::digest(b"abc")),
    };
    (
        platform,
        Update {
            version: Version::new(1, 0, 0),
            asset,
            notes: HashMap::from([("en".into(), vec!["Improved audio playback".into()])]),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Uses the live GitHub release API"]
    fn github_discovery() {
        let platform = fixture().0;
        check(&platform, false).unwrap();
        check(&platform, true).unwrap();
    }

    #[test]
    fn signed_manifest_rejects_changes_and_other_keys() {
        let public = "untrusted comment: minisign public key F6D99C9A57B7727A\nRWR6crdXmpzZ9rw1kk23TnGvU6NbnPiB1uQe9JpPDFM1Gw6v0WPKKGHJ";
        let sig = b"untrusted comment: signature from minisign secret key
RUR6crdXmpzZ9sTpWSSR85xD2lZ4oY3V5XWTOYRQDjN+7xpdHZ1DMvwgLKEalHtc4hI+8X7kr3HYTT03K+V8PlvEBikiKufgsww=
trusted comment: timestamp:1797532788\tfile:manifest\thashed
fkwFaXdKBsXJw7tpO+1BRSvDmr1Az4HZzU9ZtXJKQ5TysqN96Zi+S3xHoy1e4ATJFPU2lucwziqykFkffDCSDg==";
        let original = br#"{"schema":1}"#;
        authenticate(public, original, sig).unwrap();
        PublicKey::decode(PUBLIC_KEY).unwrap();
        assert!(authenticate(PUBLIC_KEY, original, sig).is_err());
        assert!(authenticate(public, br#"{"schema":2}"#, sig).is_err());
    }

    #[test]
    fn beta_is_opt_in_and_promotes_to_stable_without_downgrade() {
        let mut release = Release {
            tag_name: "v1.0.0-beta.2".into(),
            draft: false,
            prerelease: true,
            assets: ["manifest.json", "manifest.json.minisig"]
                .map(|name| RemoteAsset {
                    name: name.into(),
                    state: "uploaded".into(),
                })
                .into(),
        };
        let current = Version::parse("1.0.0-beta.1").unwrap();
        assert!(candidate(&release, &current, false).is_none());
        assert!(candidate(&release, &current, true).is_some());
        release.tag_name = "v1.0.0".into();
        release.prerelease = false;
        assert!(candidate(&release, &current, false).is_some());
        assert!(candidate(&release, &Version::new(1, 0, 1), true).is_none());
        release.draft = true;
        assert!(candidate(&release, &current, true).is_none());
    }

    #[test]
    fn wrong_target_or_channel_is_not_installable() {
        let (mut platform, update) = fixture();
        let manifest = || Manifest {
            schema: 1,
            kind: "application".into(),
            channel: "stable".into(),
            version: update.version.to_string(),
            notes: HashMap::new(),
            assets: vec![update.asset.clone()],
        };
        assert!(select(manifest(), update.version.clone(), &platform)
            .unwrap()
            .is_some());
        platform.target = "macos-x86_64";
        assert!(select(manifest(), update.version.clone(), &platform)
            .unwrap()
            .is_none());
        assert!(select(
            Manifest {
                channel: "beta".into(),
                ..manifest()
            },
            update.version.clone(),
            &platform
        )
        .is_err());
    }

    #[test]
    fn download_checks_length_digest_and_cancellation() {
        let asset = fixture().1.asset;
        for bytes in [b"ab".as_slice(), b"abd", b"abcd"] {
            assert!(copy_checked(bytes, std::io::sink(), &asset, |_| true).is_err());
        }
        assert!(copy_checked(&b"abc"[..], std::io::sink(), &asset, |_| false).is_err());
        copy_checked(&b"abc"[..], std::io::sink(), &asset, |_| true).unwrap();
    }

    #[test]
    fn backup_includes_uncheckpointed_library_changes() {
        let work = tempfile::tempdir().unwrap();
        let db_path = work.path().join("library.sqlite");
        let db = rusqlite::Connection::open(&db_path).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode=WAL; CREATE TABLE tandas(id); INSERT INTO tandas VALUES(42);",
        )
        .unwrap();
        let path = work.path().join("package");
        std::fs::write(&path, b"abc").unwrap();
        let package = Package {
            directory: work,
            path,
            asset: fixture().1.asset,
        };
        package.prepare(&db_path).unwrap();
        let saved = rusqlite::Connection::open(
            package
                .directory
                .path()
                .join("backups/before-update.sqlite"),
        )
        .unwrap();
        assert_eq!(
            saved
                .query_row("SELECT id FROM tandas", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            42
        );
    }
}
