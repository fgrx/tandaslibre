use super::{download, media, runtime};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, process::Command, sync::Mutex};

pub(super) static OPERATIONS: Mutex<()> = Mutex::new(());

struct Weights {
    name: &'static str,
    file: &'static str,
    url: &'static str,
    sha256: &'static str,
    bytes: u64,
}

const DEMUCS: Weights = Weights {
    name: "HTDemucs",
    file: "955717e8-8726e21a.th",
    url: "https://dl.fbaipublicfiles.com/demucs/hybrid_transformer/955717e8-8726e21a.th",
    sha256: "8726e21a993978c7ba086d3872e7608d7d5bfca646ca4aca459ffda844faa8b4",
    bytes: 84_141_911,
};
const BEATS: Weights = Weights {
    name: "BEATs",
    file: "beats.pt",
    url: "https://huggingface.co/camenduru/beats/resolve/6e898b7/BEATs_iter3_plus_AS2M_finetuned_on_AS2M_cpt2.pt",
    sha256: "e5815275a04b6885e7b8af63d120b29bffae2cd2225cf4915e1ec6d819d3022c",
    bytes: 363_145_291,
};
const SQUIM: Weights = Weights {
    name: "SQUIM",
    file: "squim.pth",
    url: "https://download.pytorch.org/torchaudio/models/squim_objective_dns2020.pth",
    sha256: "2c54586fea83fb5eb5394d710038ee89f55cab7011a5bf730bebed4c8777e828",
    bytes: 29_584_237,
};
const BEAT_THIS: Weights = Weights {
    name: "Beat This!",
    file: "beat-this-final0.ckpt",
    url: "https://cloud.cp.jku.at/public.php/dav/files/7ik4RrBKTS273gp/final0.ckpt",
    sha256: "8c328b45f59d8dd3dff219253ff6a8d6482be57d0133a29140e2febbf8eb8331",
    bytes: 81_058_141,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Model {
    Demucs,
    Beats,
    BeatThis,
    Squim,
    Speech(super::speech::Speech),
}

impl Model {
    pub(crate) const ALL: [Self; 7] = [
        Self::Demucs,
        Self::Beats,
        Self::BeatThis,
        Self::Squim,
        Self::Speech(super::speech::Speech::Whisper),
        Self::Speech(super::speech::Speech::French),
        Self::Speech(super::speech::Speech::English),
    ];

    fn weights(self) -> &'static Weights {
        match self {
            Self::Beats => &BEATS,
            Self::Demucs => &DEMUCS,
            Self::BeatThis => &BEAT_THIS,
            Self::Squim => &SQUIM,
            Self::Speech(_) => unreachable!("Speech models have multiple files"),
        }
    }

    pub(crate) fn name(self) -> &'static str {
        if let Self::Speech(model) = self {
            return model.name();
        }
        self.weights().name
    }

    pub(crate) fn download_bytes(self) -> u64 {
        if let Self::Speech(model) = self {
            return model.bytes();
        }
        self.weights().bytes
    }

    pub(crate) fn installed_bytes(self) -> Option<u64> {
        if let Self::Speech(model) = self {
            return model.installed_bytes();
        }
        let metadata = fs::metadata(directory().ok()?.join(self.weights().file)).ok()?;
        metadata.is_file().then(|| metadata.len())
    }

    pub(crate) fn ready(self) -> bool {
        if let Self::Speech(model) = self {
            return model.ready();
        }
        self.installed_bytes() == Some(self.download_bytes())
            && (self != Self::Demucs || demucs_python().is_ok_and(|p| p.is_file()))
    }

    pub(crate) fn remove(self) -> Result<()> {
        let _operation = OPERATIONS
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Models are in use"))?;
        if let Self::Speech(model) = self {
            return model.remove();
        }
        match fs::remove_file(directory()?.join(self.weights().file)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => Ok(result?),
        }
    }
}

fn demucs_python() -> Result<PathBuf> {
    let local =
        runtime::interpreter(&runtime::model_directory("tandas-libre-demucs-v1")?.join("venv"));
    let shared = runtime::interpreter(&runtime::model_directory("demucs-v1")?.join("venv"));
    Ok(if !local.is_file() && shared.is_file() {
        shared
    } else {
        local
    })
}

pub(crate) fn install_demucs(progress: impl Fn(Stage)) -> Result<()> {
    let _lock = OPERATIONS
        .lock()
        .map_err(|_| anyhow::anyhow!("Models unavailable"))?;
    let dest = runtime::model_directory("tandas-libre-demucs-v1")?;
    let parent = dest.parent().unwrap();
    fs::create_dir_all(parent)?;
    let check = |python: &std::path::Path| {
        runtime::run(Command::new(python).args(["-IBc","from demucs.apply import apply_model; import torch, demucs; assert demucs.__version__=='4.0.1'"]),"Demucs check")
    };
    if check(&demucs_python()?).is_err() {
        let base = runtime::standalone(parent, &progress)?;
        progress(Stage::Components);
        let tmp = tempfile::tempdir_in(parent)?;
        let venv = tmp.path().join("venv");
        runtime::run(
            Command::new(base).args(["-I", "-m", "venv"]).arg(&venv),
            "Demucs environment",
        )?;
        let python = runtime::interpreter(&venv);
        let mut pip = Command::new(&python);
        pip.args([
            "-Im",
            "pip",
            "--isolated",
            "install",
            "--no-input",
            "--index-url",
            "https://pypi.org/simple",
        ]);
        if !cfg!(target_os = "macos") {
            pip.args([
                "--extra-index-url",
                "https://download.pytorch.org/whl/cpu",
                "torch==2.8.0+cpu",
                "torchaudio==2.8.0+cpu",
            ]);
        } else {
            pip.args(["torch==2.8.0", "torchaudio==2.8.0"]);
        }
        runtime::run(pip.arg("demucs==4.0.1"), "Demucs dependencies")?;
        check(&python)?;
        runtime::replace(tmp.path(), &dest)?;
    }
    let dir = directory()?;
    fs::create_dir_all(&dir)?;
    let path = dir.join(DEMUCS.file);
    let cached = runtime::model_directory("demucs-v1")?.join(DEMUCS.file);
    if !path.exists() && cached.is_file() && download::verified(&cached, DEMUCS.sha256)? {
        fs::copy(cached, &path)?;
    }
    download::fetch(DEMUCS.url, &path, DEMUCS.bytes, DEMUCS.sha256, |p| {
        progress(Stage::Model(DEMUCS.name, p))
    })?;
    progress(Stage::Ready);
    Ok(())
}

pub(crate) fn separate(
    source: &std::path::Path,
    backing: &std::path::Path,
    voice: &std::path::Path,
) -> Result<()> {
    let _lock = OPERATIONS
        .lock()
        .map_err(|_| anyhow::anyhow!("Models unavailable"))?;
    let weights = directory()?.join(DEMUCS.file);
    ensure!(
        download::verified(&weights, DEMUCS.sha256)?,
        "Invalid HTDemucs model"
    );
    runtime::run(
        Command::new(demucs_python()?)
            .args(["-IBc", include_str!("karaoke.py")])
            .arg(weights)
            .arg(source)
            .arg(backing)
            .arg(voice)
            .arg(media::ffmpeg()?.get_program()),
        "HTDemucs",
    )?;
    Ok(())
}

fn directory() -> Result<PathBuf> {
    runtime::model_directory("models-v2")
}

pub fn installed() -> bool {
    runtime::python().is_ok() && [Model::Beats, Model::Squim].into_iter().all(Model::ready)
}

pub(crate) fn music_installed() -> bool {
    runtime::music_python().is_ok()
        && [Model::Beats, Model::BeatThis]
            .into_iter()
            .all(Model::ready)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stage {
    #[default]
    Prepare,
    Engine(u8),
    Components,
    Model(&'static str, u8),
    Check,
    Ready,
}

pub(crate) fn prepare_engines(
    music: bool,
    restoration: bool,
    progress: impl Fn(Stage),
) -> Result<()> {
    let _operation = OPERATIONS
        .lock()
        .map_err(|_| anyhow::anyhow!("Models are unavailable"))?;
    if music {
        runtime::install(true, &progress)?;
    }
    if restoration {
        runtime::install(false, &progress)?;
    }
    progress(Stage::Ready);
    Ok(())
}

pub(crate) fn install(music: bool, progress: impl Fn(Stage)) -> Result<()> {
    let _operation = OPERATIONS
        .lock()
        .map_err(|_| anyhow::anyhow!("Models are unavailable"))?;
    runtime::install(music, &progress)?;
    let directory = directory()?;
    fs::create_dir_all(&directory)?;
    for weights in [&BEATS, if music { &BEAT_THIS } else { &SQUIM }] {
        progress(Stage::Check);
        download::fetch(
            weights.url,
            &directory.join(weights.file),
            weights.bytes,
            weights.sha256,
            |p| {
                progress(if p == 100 {
                    Stage::Check
                } else {
                    Stage::Model(weights.name, p)
                });
            },
        )
        .with_context(|| format!("Installing {}", weights.name))?;
    }
    progress(Stage::Ready);
    Ok(())
}

pub(crate) fn missing_music_bytes() -> u64 {
    [Model::Beats, Model::BeatThis]
        .into_iter()
        .filter(|model| !model.ready())
        .map(Model::download_bytes)
        .sum()
}

#[test]
#[ignore = "Downloads all three model files into temporary storage"]
fn model_download_smoke() -> Result<()> {
    use std::io::Read;
    let temp = tempfile::tempdir()?;
    for model in [&BEATS, &BEAT_THIS, &SQUIM] {
        let destination = temp.path().join(model.file);
        let mut response = crate::update::agent(60).get(model.url).call()?;
        let mut prefix = [0; 4096];
        response.body_mut().as_reader().read_exact(&mut prefix)?;
        drop(response);
        fs::write(destination.with_extension("part"), prefix)?;
        download::fetch(model.url, &destination, model.bytes, model.sha256, |_| {})
            .with_context(|| format!("Downloading {}", model.name))?;
        assert_eq!(fs::metadata(destination)?.len(), model.bytes);
    }
    Ok(())
}

#[derive(Clone, Copy, Default, Deserialize)]
pub struct Indices {
    pub noise: f32,
    pub crackle: f32,
    pub hum: f32,
    pub distortion: f32,
    pub speech_si_sdr: Option<f32>,
}

pub fn analyze(rate: usize, channels: usize, clips: &[PathBuf]) -> Result<Vec<Indices>> {
    let _operation = OPERATIONS
        .lock()
        .map_err(|_| anyhow::anyhow!("Models are unavailable"))?;
    let python = runtime::python()?;
    let directory = directory()?;
    let beats = directory.join(BEATS.file);
    let squim = directory.join(SQUIM.file);
    ensure!(
        download::verified(&beats, BEATS.sha256)? && download::verified(&squim, SQUIM.sha256)?,
        "Poids d’analyse manquants ou endommagés. Réinstalle les modèles locaux."
    );
    let code = beats_code()?;
    let output = runtime::run(
        Command::new(python)
            .args(["-I", "-B", "-c", include_str!("analysis.py")])
            .arg(code.path())
            .arg(beats)
            .arg(squim)
            .arg(rate.to_string())
            .arg(channels.to_string())
            .args(clips),
        "L’analyse par les modèles locaux a échoué",
    )?;
    let indices: Vec<Indices> =
        serde_json::from_slice(&output.stdout).context("Résultat des modèles locaux illisible")?;
    ensure!(
        indices.len() == clips.len(),
        "Résultat des modèles locaux incomplet."
    );
    Ok(indices)
}

fn beats_code() -> Result<tempfile::TempDir> {
    let code = tempfile::tempdir()?;
    for (name, source) in [
        ("BEATs.py", include_str!("beats/BEATs.py")),
        ("audio_events.py", include_str!("audio_events.py")),
        ("backbone.py", include_str!("beats/backbone.py")),
        ("modules.py", include_str!("beats/modules.py")),
    ] {
        fs::write(code.path().join(name), source)?;
    }
    Ok(code)
}

#[derive(Serialize)]
pub(crate) struct MusicTrack {
    pub path: PathBuf,
    pub detect_type: bool,
    pub detect_voice: bool,
    pub duration: Option<f64>,
}

#[derive(Default, Deserialize)]
pub(crate) struct MusicAnalysis {
    pub kind: Option<String>,
    pub instrumental: Option<bool>,
    pub female_voice: Option<bool>,
    pub genre: Option<String>,
}

pub(crate) fn analyze_music(tracks: &[MusicTrack]) -> Result<Vec<MusicAnalysis>> {
    let _operation = OPERATIONS
        .lock()
        .map_err(|_| anyhow::anyhow!("Models are unavailable"))?;
    let python = runtime::music_python()?;
    let directory = directory()?;
    let beats = directory.join(BEATS.file);
    let beat_this = directory.join(BEAT_THIS.file);
    ensure!(
        download::verified(&beats, BEATS.sha256)?
            && download::verified(&beat_this, BEAT_THIS.sha256)?,
        "Local analysis models are missing or damaged"
    );
    let code = beats_code()?;
    let requests = code.path().join("tracks.json");
    let classifier = code.path().join("types.json");
    fs::write(&requests, serde_json::to_vec(tracks)?)?;
    fs::write(&classifier, include_bytes!("music-types-v1.json"))?;
    let ffmpeg = media::ffmpeg()?;
    let output = runtime::run(
        Command::new(python)
            .args(["-I", "-B", "-c", include_str!("music_analysis.py")])
            .arg(code.path())
            .arg(beats)
            .arg(beat_this)
            .arg(classifier)
            .arg(ffmpeg.get_program())
            .arg(requests),
        "Local BPM and type analysis failed",
    )?;
    let results: Vec<MusicAnalysis> =
        serde_json::from_slice(&output.stdout).context("Unreadable local music analysis")?;
    ensure!(
        tracks.len() == results.len(),
        "Incomplete local music analysis"
    );
    Ok(results)
}
