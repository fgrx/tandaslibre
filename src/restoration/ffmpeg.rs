use super::{download, media, models::Stage, runtime};
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const VERSION: &str = "8.1.3-2";

struct Package {
    target: &'static str,
    bytes: u64,
    sha256: &'static str,
}

fn package() -> Option<Package> {
    let (target, bytes, sha256) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => (
            "macarm64",
            32904768,
            "d898cc819e7c4e9219d6410ddbdaada0838f14bec6ff89e283639915394cb43f",
        ),
        ("macos", "x86_64") => (
            "mac64",
            38099916,
            "d394180f1155f84857544a48a99869f5741ccc50c5a1f73d2797429a2b326448",
        ),
        ("linux", "x86_64") if cfg!(target_env = "gnu") => (
            "linux64",
            60657368,
            "1df84d04c4322902dba81c290508cdf3d89524d210b9fe03154bea6c4e3bfbb6",
        ),
        ("linux", "aarch64") if cfg!(target_env = "gnu") => (
            "linuxarm64",
            54093080,
            "6522585818059cc886363fb1dee86ac9b8579fec3b914337fb92974ef9eb9884",
        ),
        ("windows", "x86_64") => (
            "win64-clang",
            68466554,
            "b65dd5011a80b5abec08bd559489cf188217238c8e38b5bf553504c974f5694d",
        ),
        ("windows", "aarch64") => (
            "winarm64-clang",
            55843231,
            "e1e0373cb989440590ce2d124f40988e3165ed338971ae14a97476cd61284785",
        ),
        _ => return None,
    };
    Some(Package {
        target,
        bytes,
        sha256,
    })
}

pub(crate) fn download_bytes() -> Option<u64> {
    Some(package()?.bytes)
}

pub(super) fn directory() -> Result<PathBuf> {
    Ok(directories::BaseDirs::new()
        .context("User data directory unavailable")?
        .data_local_dir()
        .join("TangoDB")
        .join("ffmpeg"))
}

fn check(mut cmd: Command, video: bool) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd
        .arg("-hide_banner")
        .arg(if video { "-encoders" } else { "-version" })
        .output()?;
    ensure!(output.status.success(), "FFmpeg component failed to start");
    if video {
        ensure!(
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .any(|line| line.split_whitespace().nth(1) == Some("pam")),
            "Missing PAM encoder"
        );
    }
    Ok(())
}

pub(crate) fn available() -> (bool, bool) {
    let test = |name| {
        media::tool(name)
            .and_then(|cmd| check(cmd, name == "ffmpeg"))
            .is_ok()
    };
    (test("ffmpeg"), test("ffprobe"))
}

#[cfg(not(windows))]
fn unpack(archive: fs::File, destination: &Path) -> Result<()> {
    use std::{io::BufReader, os::unix::fs::PermissionsExt};
    let reader = lzma_rust2::XzReader::new(BufReader::new(archive), false);
    for entry in tar::Archive::new(reader).entries()? {
        let mut entry = entry?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        for name in ["ffmpeg", "ffprobe"] {
            if entry.path()?.as_ref() == Path::new(name) {
                let path = destination.join(name);
                std::io::copy(&mut entry, &mut fs::File::create_new(&path)?)?;
                fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn unpack(archive: fs::File, destination: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(archive)?;
    for name in ["ffmpeg.exe", "ffprobe.exe"] {
        std::io::copy(
            &mut zip.by_name(name)?,
            &mut fs::File::create_new(destination.join(name))?,
        )?;
    }
    Ok(())
}

pub(crate) fn install(progress: impl Fn(Stage)) -> Result<()> {
    install_into(&directory()?, progress)
}

fn install_into(dest: &Path, progress: impl Fn(Stage)) -> Result<()> {
    let package = package().context("Unsupported platform")?;
    let parent = dest.parent().context("Invalid component path")?;
    fs::create_dir_all(parent)?;
    let ext = if cfg!(windows) { "zip" } else { "tar.xz" };
    let file = format!(
        "jellyfin-ffmpeg_{VERSION}_portable_{}-gpl.{ext}",
        package.target
    );
    let url =
        format!("https://github.com/jellyfin/jellyfin-ffmpeg/releases/download/v{VERSION}/{file}");
    let archive = parent.join(file);
    download::fetch(&url, &archive, package.bytes, package.sha256, |p| {
        progress(Stage::Model("FFmpeg", p))
    })?;
    progress(Stage::Components);
    let staging = tempfile::tempdir_in(parent)?;
    unpack(fs::File::open(&archive)?, staging.path())?;
    progress(Stage::Check);
    for name in ["ffmpeg", "ffprobe"] {
        let path = staging
            .path()
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        check(Command::new(path), name == "ffmpeg")?;
    }
    runtime::replace(staging.path(), dest)?;
    let _ = fs::remove_file(archive);
    Ok(())
}

#[test]
#[ignore = "downloads the portable package and runs both programs"]
fn ffmpeg_install_smoke() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let dest = dir.path().join("ffmpeg");
    install_into(&dest, |_| {})?;
    for name in ["ffmpeg", "ffprobe"] {
        check(
            Command::new(dest.join(format!("{name}{}", std::env::consts::EXE_SUFFIX))),
            name == "ffmpeg",
        )?;
    }
    Ok(())
}
