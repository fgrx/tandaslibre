use anyhow::{bail, Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

pub(super) fn model_directory(name: &str) -> Result<PathBuf> {
    let dirs = directories::BaseDirs::new().context("User data directory unavailable")?;
    Ok(dirs.data_local_dir().join("PerfectSound").join(name))
}
fn interpreter(venv: &Path) -> PathBuf {
    venv.join(if cfg!(windows) {
        "Scripts/python.exe"
    } else {
        "bin/python"
    })
}

pub fn python() -> Result<PathBuf> {
    // Reuse an existing PerfectSound environment when available.
    for directory in ["analysis-runtime-v1", "demucs-v1"] {
        let python = interpreter(&model_directory(directory)?.join("venv"));
        if python.is_file() {
            return Ok(python);
        }
    }
    anyhow::bail!("Local analysis runtime unavailable")
}

pub(super) fn verified(python: &Path, file: &Path, expected: &str) -> bool {
    const DIGEST:&str="import hashlib,sys\nwith open(sys.argv[1],'rb') as f:\n h=hashlib.sha256()\n for block in iter(lambda:f.read(1024*1024),b''): h.update(block)\nprint(h.hexdigest())";
    file.is_file()
        && run(
            Command::new(python).args(["-I", "-c", DIGEST]).arg(file),
            "SHA256",
        )
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == expected)
}

pub fn run(cmd: &mut Command, context: &str) -> Result<std::process::Output> {
    let result = cmd.output().with_context(|| context.to_owned())?;
    if !result.status.success() {
        let detail = String::from_utf8_lossy(&result.stderr);
        let last = detail.lines().rev().take(3).collect::<Vec<_>>();
        bail!(
            "{context} : {}",
            last.into_iter().rev().collect::<Vec<_>>().join(" ")
        );
    }
    Ok(result)
}

pub fn install() -> Result<()> {
    if python().is_ok_and(|p| runtime_works(&p)) {
        return Ok(());
    }
    let destination = model_directory("analysis-runtime-v1")?;
    let parent = destination.parent().unwrap();
    fs::create_dir_all(parent)?;
    let staging = tempfile::Builder::new()
        .prefix("analysis-install-")
        .tempdir_in(parent)?;
    let venv = staging.path().join("venv");
    let system_python = [
        "/opt/homebrew/bin/python3.12",
        "/opt/homebrew/bin/python3.11",
        "/opt/homebrew/bin/python3.10",
        "/opt/homebrew/bin/python3.13",
        "/usr/bin/python3",
        "python3",
        "python",
    ].into_iter().map(Path::new).find(|program| {
        Command::new(program).args(["-c", "import sys; sys.exit(not ((3, 9) <= sys.version_info[:2] <= (3, 13)))"])
            .status().is_ok_and(|status| status.success())
    }).context("Python 3.9 à 3.13 est nécessaire. Sur macOS, installe Python 3.12 avec « brew install python@3.12 ».")?;
    run(
        Command::new(system_python).args(["-m", "venv"]).arg(&venv),
        "Could not create the local Python environment",
    )?;
    let python = interpreter(&venv);
    run(
        Command::new(&python).args([
            "-m",
            "pip",
            "--isolated",
            "--disable-pip-version-check",
            "install",
            "--no-input",
            "--index-url",
            "https://pypi.org/simple",
            "torch==2.8.0",
            "torchaudio==2.8.0",
            "numpy",
        ]),
        "Could not install local analysis dependencies",
    )?;
    anyhow::ensure!(
        runtime_works(&python),
        "The installed local analysis runtime could not start"
    );
    if let Err(err) = fs::rename(staging.path(), &destination) {
        if !interpreter(&destination.join("venv")).is_file() {
            return Err(err.into());
        }
    }
    Ok(())
}

fn runtime_works(python: &Path) -> bool {
    run(
        Command::new(python).args(["-I", "-c", "import numpy, torch, torchaudio"]),
        "Local runtime test",
    )
    .is_ok()
}
