use super::{Package, Platform};
use anyhow::Result;
use std::process::Command;

// Hand off to a separate process before requesting a normal Rune shutdown.
// Paths are arguments (or Windows environment variables), never shell source.
pub fn launch(package: Package, platform: &Platform) -> Result<()> {
    let pid = std::process::id().to_string();
    #[cfg(unix)]
    {
        let mut command = Command::new("/bin/sh");
        command
            .args([
                "-c",
                include_str!("install.sh"),
                "tandas-update",
                &pid,
                platform.format,
            ])
            .arg(&platform.location)
            .arg(&package.path)
            .arg(package.directory.path())
            .arg(&package.asset.sha256);
        for key in ["APPIMAGE", "APPDIR", "ARGV0", "OWD", "LD_LIBRARY_PATH"] {
            command.env_remove(key);
        }
        command.current_dir("/").spawn()?;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let root =
            std::env::var_os("SystemRoot").ok_or_else(|| anyhow::anyhow!("No SystemRoot"))?;
        let shell =
            std::path::PathBuf::from(root).join("System32/WindowsPowerShell/v1.0/powershell.exe");
        Command::new(shell)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                include_str!("install.ps1"),
            ])
            .env("TL_PID", pid)
            .env("TL_EXE", &platform.location)
            .env("TL_INSTALLER", &package.path)
            .env("TL_DIR", package.directory.path())
            .env("TL_HASH", &package.asset.sha256)
            .creation_flags(0x08000000)
            .spawn()?;
    }
    let _ = package.directory.keep();
    Ok(())
}
