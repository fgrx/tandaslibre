use super::{media, runtime};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};

static OPERATIONS: Mutex<()> = Mutex::new(());

struct Weights {
    name: &'static str,
    file: &'static str,
    url: &'static str,
    sha256: &'static str,
    bytes: u64,
}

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
    Beats,
    BeatThis,
    Squim,
}

impl Model {
    pub(crate) const ALL: [Self; 3] = [Self::Beats, Self::BeatThis, Self::Squim];

    fn weights(self) -> &'static Weights {
        match self {
            Self::Beats => &BEATS,
            Self::BeatThis => &BEAT_THIS,
            Self::Squim => &SQUIM,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        self.weights().name
    }

    pub(crate) fn download_bytes(self) -> u64 {
        self.weights().bytes
    }

    pub(crate) fn installed_bytes(self) -> Option<u64> {
        let metadata = fs::metadata(directory().ok()?.join(self.weights().file)).ok()?;
        metadata.is_file().then(|| metadata.len())
    }

    fn ready(self) -> bool {
        self.installed_bytes() == Some(self.download_bytes())
    }

    pub(crate) fn remove(self) -> Result<()> {
        let _operation = OPERATIONS
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Models are in use"))?;
        match fs::remove_file(directory()?.join(self.weights().file)) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            result => Ok(result?),
        }
    }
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

pub fn install(progress: impl Fn(String)) -> Result<()> {
    let _operation = OPERATIONS
        .lock()
        .map_err(|_| anyhow::anyhow!("Models are unavailable"))?;
    runtime::install()?;
    download(&runtime::python()?, &[&BEATS, &SQUIM], progress)
}

pub(crate) fn install_music() -> Result<()> {
    let _operation = OPERATIONS
        .lock()
        .map_err(|_| anyhow::anyhow!("Models are unavailable"))?;
    runtime::install_music()?;
    download(&runtime::music_python()?, &[&BEATS, &BEAT_THIS], |_| {})
}

pub(crate) fn missing_music_bytes() -> u64 {
    [Model::Beats, Model::BeatThis]
        .into_iter()
        .filter(|model| !model.ready())
        .map(Model::download_bytes)
        .sum()
}

fn download(python: &Path, models: &[&Weights], progress: impl Fn(String)) -> Result<()> {
    let directory = directory()?;
    fs::create_dir_all(&directory)?;
    for &weights in models {
        let name = weights.name;
        let destination = directory.join(weights.file);
        if runtime::verified(python, &destination, weights.sha256) {
            continue;
        }
        progress(format!("Téléchargement de {name}…"));
        let temporary = tempfile::NamedTempFile::new_in(&directory)?;
        runtime::run(
            Command::new("curl")
                .args([
                    "--fail",
                    "--location",
                    "--silent",
                    "--show-error",
                    "--retry",
                    "2",
                    "--connect-timeout",
                    "15",
                    "--max-time",
                    "1200",
                    "--output",
                ])
                .arg(temporary.path())
                .arg(weights.url),
            &format!("Téléchargement de {name} impossible"),
        )?;
        ensure!(
            runtime::verified(python, temporary.path(), weights.sha256),
            "Les poids de {name} ne correspondent pas au fichier attendu."
        );
        temporary.persist(destination)?;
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
        runtime::verified(&python, &beats, BEATS.sha256)
            && runtime::verified(&python, &squim, SQUIM.sha256),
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
    pub detect_bpm: bool,
    pub detect_voice: bool,
    pub detect_genre: bool,
    pub duration: Option<f64>,
}

#[derive(Default, Deserialize)]
pub(crate) struct MusicAnalysis {
    pub kind: Option<String>,
    pub bpm: Option<f64>,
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
        runtime::verified(&python, &beats, BEATS.sha256)
            && runtime::verified(&python, &beat_this, BEAT_THIS.sha256),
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
