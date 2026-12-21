use super::{download, models::Stage};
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
pub(super) fn interpreter(venv: &Path) -> PathBuf {
    venv.join(if cfg!(windows) {
        "Scripts/python.exe"
    } else {
        "bin/python"
    })
}

pub fn python() -> Result<PathBuf> {
    installed_python(ANALYSIS_RUNTIME)
}

pub fn run(cmd: &mut Command, context: &str) -> Result<std::process::Output> {
    let result = cmd.output().with_context(|| context.to_owned())?;
    if !result.status.success() {
        let detail = String::from_utf8_lossy(&result.stderr);
        let last = detail.lines().rev().take(8).collect::<Vec<_>>();
        bail!(
            "{context} : {}",
            last.into_iter().rev().collect::<Vec<_>>().join(" ")
        );
    }
    Ok(result)
}

// Keep sharing model weights with PerfectSound, but use our own updated environments.
const ANALYSIS_RUNTIME: &str = "tandas-libre-analysis-v2";
const MUSIC_RUNTIME: &str = "tandas-libre-music-analysis-v2";
const PYTORCH: [&str; 2] = ["torch==2.16.0", "torchaudio==2.11.1"];

pub(super) fn music_python() -> Result<PathBuf> {
    installed_python(MUSIC_RUNTIME)
}

fn installed_python(directory: &str) -> Result<PathBuf> {
    let python = interpreter(&model_directory(directory)?.join("venv"));
    anyhow::ensure!(python.is_file(), "Local analysis runtime unavailable");
    Ok(python)
}

const SPEECH_RUNTIME: &str = "tandas-libre-speech-v1";

pub(super) fn speech_python() -> Result<PathBuf> {
    installed_python(SPEECH_RUNTIME)
}

pub(super) fn install_speech(parent: &Path, progress: &impl Fn(Stage)) -> Result<PathBuf> {
    let dest = parent.join(SPEECH_RUNTIME);
    let python = interpreter(&dest.join("venv"));
    let check = |path: &Path| {
        run(
            Command::new(path).args([
                "-I",
                "-B",
                "-c",
                "from faster_whisper import WhisperModel; import ctranslate2, sentencepiece, av; assert av.__version__ == '15.1.0'",
            ]),
            "Speech engine check",
        )
    };
    if python.is_file() && check(&python).is_ok() {
        return Ok(python);
    }
    fs::create_dir_all(parent)?;
    let base = standalone(parent, progress)?;
    progress(Stage::Components);
    let staging = tempfile::tempdir_in(parent)?;
    let venv = staging.path().join("venv");
    run(
        Command::new(base).args(["-I", "-m", "venv"]).arg(&venv),
        "Speech environment",
    )?;
    let staged = interpreter(&venv);
    run(
        Command::new(&staged).args([
            "-I",
            "-m",
            "pip",
            "--isolated",
            "--disable-pip-version-check",
            "install",
            "--no-input",
            "--only-binary=:all:",
            "--index-url",
            "https://pypi.org/simple",
            "faster-whisper==1.2.1",
            "av==15.1.0",
            "ctranslate2==4.6.0",
            "sentencepiece==0.2.1",
        ]),
        "Speech dependencies",
    )?;
    check(&staged)?;
    replace(staging.path(), &dest)?;
    Ok(python)
}

pub(super) fn standalone(parent: &Path, progress: &impl Fn(Stage)) -> Result<PathBuf> {
    // python-build-standalone, release 20261215. Keep the interpreter at a
    // stable location: venv records its absolute path in pyvenv.cfg.
    let (target, bytes, digest) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") if cfg!(target_env = "gnu") => (
            "x86_64-unknown-linux-gnu",
            31010528,
            "482ab7e324d42b0701f9ae88a8a86e9591b84a9a89d69e91d760796474609aad",
        ),
        ("linux", "aarch64") if cfg!(target_env = "gnu") => (
            "aarch64-unknown-linux-gnu",
            27197460,
            "377068f63325422b75679c9c1b3f9a73d5630ea545b289cfe4bc6b969dfd1c20",
        ),
        ("windows", "x86_64") => (
            "x86_64-pc-windows-msvc",
            22404750,
            "51ce1061f62891598a63d3adefd55d4e6381ac82f2d2dbc7fe352511789831da",
        ),
        ("macos", "aarch64") => (
            "aarch64-apple-darwin",
            22754654,
            "608715a9847420a9928bdf8d2fb8138b85fdd688880a5f957c25513160597255",
        ),
        _ => bail!("Unsupported platform"),
    };
    let name = format!("tandas-libre-python-3.12.16-20261215-{target}");
    let root = parent.join(&name);
    let executable = if cfg!(windows) {
        "python.exe"
    } else {
        "bin/python3.12"
    };
    let python = root.join(executable);
    let check = |path: &Path| {
        run(
            Command::new(path).args([
                "-I",
                "-c",
                "import venv, ensurepip, ssl, sys; assert sys.version_info[:3] == (3,12,16)",
            ]),
            "Python self-test",
        )
    };
    if python.is_file() && check(&python).is_ok() {
        return Ok(python);
    }
    let url = format!("https://github.com/astral-sh/python-build-standalone/releases/download/20261215/cpython-3.12.16%2B20261215-{target}-install_only_stripped.tar.gz");
    let archive = parent.join(format!("{name}.tar.gz"));
    download::fetch(&url, &archive, bytes, digest, |p| {
        progress(Stage::Engine(p))
    })?;
    progress(Stage::Components);
    let staging = tempfile::tempdir_in(parent)?;
    let source = staging.path().join("python");
    tar::Archive::new(flate2::read::GzDecoder::new(fs::File::open(&archive)?))
        .unpack(staging.path())?;
    check(&source.join(executable))?;
    replace(&source, &root)?;
    let _ = fs::remove_file(archive);
    Ok(python)
}

pub(super) fn install(music: bool, progress: &impl Fn(Stage)) -> Result<()> {
    let directory = if music {
        MUSIC_RUNTIME
    } else {
        ANALYSIS_RUNTIME
    };
    if installed_python(directory).is_ok_and(|path| check_runtime(&path, music).is_ok()) {
        return Ok(());
    }
    let destination = model_directory(directory)?;
    setup(&destination, music, progress)
}

fn setup(destination: &Path, music: bool, progress: &impl Fn(Stage)) -> Result<()> {
    let parent = destination.parent().unwrap();
    fs::create_dir_all(parent)?;
    let base = standalone(parent, progress)?;
    if cfg!(target_os = "linux") || cfg!(target_os = "macos") {
        let supported = "import platform, sys
version = platform.mac_ver()[0] if sys.platform == 'darwin' else platform.libc_ver()[1]
minimum = (14, 0) if sys.platform == 'darwin' else (2, 28)
if version and tuple(map(int, version.split('.')[:2])) < minimum:
    sys.exit('Unsupported platform: ' + version)";
        run(
            Command::new(&base).args(["-I", "-c", supported]),
            "Platform check",
        )?;
    }
    progress(Stage::Components);
    let staging = tempfile::Builder::new()
        .prefix("analysis-install-")
        .tempdir_in(parent)?;
    let venv = staging.path().join("venv");
    run(
        Command::new(base).args(["-I", "-m", "venv"]).arg(&venv),
        "Could not create the local Python environment",
    )?;
    let python = interpreter(&venv);
    if !cfg!(target_os = "macos") {
        run(
            Command::new(&python)
                .args([
                    "-I",
                    "-m",
                    "pip",
                    "--isolated",
                    "--disable-pip-version-check",
                    "install",
                    "--no-input",
                    "--only-binary=:all:",
                    "--no-deps",
                    "--index-url",
                    "https://download.pytorch.org/whl/cpu",
                ])
                .args(PYTORCH),
            "Could not install the CPU version of PyTorch",
        )?;
    }
    let mut pip = Command::new(&python);
    pip.args([
        "-I",
        "-m",
        "pip",
        "--isolated",
        "--disable-pip-version-check",
        "install",
        "--no-input",
        "--only-binary=:all:",
        "--index-url",
        "https://pypi.org/simple",
        "numpy",
    ])
    .args(PYTORCH);
    if music {
        pip.args([
            "beat-this==1.1.0",
            "rotary-embedding-torch==0.9.2",
            "imageio-ffmpeg==0.8.2",
        ]);
    }
    run(&mut pip, "Could not install local analysis dependencies")?;
    progress(Stage::Check);
    check_runtime(&python, music)?;
    replace(staging.path(), destination)
}

pub(super) fn replace(source: &Path, destination: &Path) -> Result<()> {
    let parent = destination.parent().unwrap();
    if destination.exists() {
        // Keep the previous runtime usable if moving the replacement fails.
        let previous = tempfile::tempdir_in(parent)?;
        let old = previous.path().join("runtime");
        fs::rename(destination, &old)?;
        if let Err(error) = fs::rename(source, destination) {
            if let Err(restore) = fs::rename(&old, destination) {
                let preserved = previous.keep();
                return Err(restore)
                    .with_context(|| format!("Previous runtime saved at {}", preserved.display()));
            }
            return Err(error.into());
        }
    } else {
        fs::rename(source, destination)?;
    }
    Ok(())
}

#[test]
#[ignore = "Downloads the standalone runtime and CPU packages"]
fn standalone_smoke() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let destination = temp.path().join("music");
    setup(&destination, true, &|_| {})?;
    let python = interpreter(&destination.join("venv"));
    check_runtime(&python, true)?;
    check_runtime(&python, false)?;
    Ok(())
}

fn check_runtime(python: &Path, music: bool) -> Result<()> {
    let imports = if music {
        "import imageio_ffmpeg; from beat_this.inference import Audio2Beats"
    } else {
        "import numpy, torch; from torchaudio.models import squim_objective_base"
    };
    run(
        Command::new(python).args(["-I", "-c", imports]),
        "Local runtime test",
    )?;
    Ok(())
}
