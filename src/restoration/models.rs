use super::runtime;
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

struct Weights {
    file: &'static str,
    url: &'static str,
    sha256: &'static str,
}

const BEATS: Weights = Weights {
    file: "beats.pt",
    url: "https://huggingface.co/camenduru/beats/resolve/6e898b7/BEATs_iter3_plus_AS2M_finetuned_on_AS2M_cpt2.pt",
    sha256: "e5815275a04b6885e7b8af63d120b29bffae2cd2225cf4915e1ec6d819d3022c",
};
const SQUIM: Weights = Weights {
    file: "squim.pth",
    url: "https://download.pytorch.org/torchaudio/models/squim_objective_dns2020.pth",
    sha256: "2c54586fea83fb5eb5394d710038ee89f55cab7011a5bf730bebed4c8777e828",
};

fn directory() -> Result<PathBuf> {
    runtime::model_directory("models-v2")
}

pub fn installed() -> bool {
    runtime::python().is_ok()
        && directory().is_ok_and(|dir| [BEATS, SQUIM].iter().all(|w| dir.join(w.file).is_file()))
}

fn verified(path: &Path, weights: &Weights) -> bool {
    runtime::python().is_ok_and(|python| runtime::verified(&python, path, weights.sha256))
}

pub fn install(progress: impl Fn(String)) -> Result<()> {
    runtime::install()?;
    let directory = directory()?;
    fs::create_dir_all(&directory)?;
    for (weights, name) in [(BEATS, "BEATs (363 Mo)"), (SQUIM, "SQUIM (30 Mo)")] {
        let destination = directory.join(weights.file);
        if verified(&destination, &weights) {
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
            verified(temporary.path(), &weights),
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
    let directory = directory()?;
    let beats = directory.join(BEATS.file);
    let squim = directory.join(SQUIM.file);
    ensure!(
        verified(&beats, &BEATS) && verified(&squim, &SQUIM),
        "Poids d’analyse manquants ou endommagés. Réinstalle les modèles locaux."
    );
    let code = tempfile::tempdir()?;
    // Embed the pinned Microsoft sources so the packaged app needs no source tree.
    for (name, source) in [
        ("BEATs.py", include_str!("beats/BEATs.py")),
        ("backbone.py", include_str!("beats/backbone.py")),
        ("modules.py", include_str!("beats/modules.py")),
    ] {
        fs::write(code.path().join(name), source)?;
    }
    let output = runtime::run(
        Command::new(runtime::python()?)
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
