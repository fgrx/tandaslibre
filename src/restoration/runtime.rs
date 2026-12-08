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

const MUSIC_RUNTIME: &str = "music-analysis-v1";

pub(super) fn music_python() -> Result<PathBuf> {
    let python = interpreter(&model_directory(MUSIC_RUNTIME)?.join("venv"));
    anyhow::ensure!(python.is_file(), "Local music analysis runtime unavailable");
    Ok(python)
}

pub fn install() -> Result<()> {
    install_runtime(false)
}

pub(super) fn install_music() -> Result<()> {
    install_runtime(true)
}

fn install_runtime(music: bool) -> Result<()> {
    let current = if music { music_python() } else { python() };
    if current.is_ok_and(|path| runtime_works(&path, music)) {
        return Ok(());
    }
    let destination = model_directory(if music {
        MUSIC_RUNTIME
    } else {
        "analysis-runtime-v1"
    })?;
    let parent = destination.parent().unwrap();
    fs::create_dir_all(parent)?;
    let staging = tempfile::Builder::new()
        .prefix("analysis-install-")
        .tempdir_in(parent)?;
    let venv = staging.path().join("venv");
    let mut candidates: Vec<PathBuf> = [
        "/opt/homebrew/bin/python3.12",
        "/opt/homebrew/bin/python3.11",
        "/opt/homebrew/bin/python3.10",
        "/opt/homebrew/bin/python3.13",
        "/usr/local/bin/python3",
        "/usr/bin/python3",
        "python3.12",
        "python3.11",
        "python3.10",
        "python3.13",
        "python3",
        "python",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect();
    if let Some(home) = directories::BaseDirs::new() {
        candidates.push(home.home_dir().join(".local/bin/python3.11"));
    }
    let version_check = if music {
        "import sys; sys.exit(not ((3, 10) <= sys.version_info[:2] <= (3, 13)))"
    } else {
        "import sys; sys.exit(not ((3, 9) <= sys.version_info[:2] <= (3, 13)))"
    };
    let system_python = candidates
        .into_iter()
        .find(|program| {
            Command::new(program)
                .args(["-c", version_check])
                .output()
                .is_ok_and(|output| output.status.success())
        })
        .context("A compatible Python installation is required (3.10–3.13 for music analysis)")?;
    run(
        Command::new(system_python).args(["-m", "venv"]).arg(&venv),
        "Could not create the local Python environment",
    )?;
    let python = interpreter(&venv);
    if music && !cfg!(target_os = "macos") {
        run(
            Command::new(&python).args([
                "-m",
                "pip",
                "--isolated",
                "--disable-pip-version-check",
                "install",
                "--no-input",
                "--index-url",
                "https://download.pytorch.org/whl/cpu",
                "torch==2.8.0",
                "torchaudio==2.8.0",
            ]),
            "Could not install the CPU version of PyTorch",
        )?;
    }
    let mut pip = Command::new(&python);
    pip.args([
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
    ]);
    if music {
        pip.args([
            "beat-this==1.1.0",
            "rotary-embedding-torch==0.9.2",
            "imageio-ffmpeg==0.6.0",
        ]);
    }
    run(&mut pip, "Could not install local analysis dependencies")?;
    anyhow::ensure!(
        runtime_works(&python, music),
        "The installed local analysis runtime could not start"
    );
    if destination.exists() {
        // Keep the previous runtime usable if moving the replacement fails.
        let previous = tempfile::tempdir_in(parent)?;
        let old = previous.path().join("runtime");
        fs::rename(&destination, &old)?;
        if let Err(error) = fs::rename(staging.path(), &destination) {
            if let Err(restore) = fs::rename(&old, &destination) {
                let preserved = previous.keep();
                return Err(restore)
                    .with_context(|| format!("Previous runtime saved at {}", preserved.display()));
            }
            return Err(error.into());
        }
    } else {
        fs::rename(staging.path(), &destination)?;
    }
    Ok(())
}

fn runtime_works(python: &Path, music: bool) -> bool {
    let imports = if music {
        "import imageio_ffmpeg; from beat_this.inference import Audio2Beats"
    } else {
        "import numpy, torch, torchaudio"
    };
    run(
        Command::new(python).args(["-I", "-c", imports]),
        "Local runtime test",
    )
    .is_ok()
}
