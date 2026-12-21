use super::{
    download,
    models::{Stage, OPERATIONS},
    runtime,
};
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
};

// Keep the child reachable while the worker is blocked reading its output.
#[derive(Default)]
struct Process {
    stopped: bool,
    child: Option<Child>,
}

#[derive(Clone, Default)]
pub(crate) struct Cancellation(Arc<Mutex<Process>>);

impl Cancellation {
    pub(crate) fn cancel(&self) {
        if let Ok(mut process) = self.0.lock() {
            process.stopped = true;
            if let Some(child) = &mut process.child {
                let _ = child.kill();
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Speech {
    Whisper,
    French,
    English,
}

#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub(crate) struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(untagged)]
pub(crate) enum Output {
    Lines(Vec<String>),
    Timed(Vec<Cue>),
}

impl Output {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Lines(lines) => lines.is_empty(),
            Self::Timed(cues) => cues.is_empty(),
        }
    }

    pub fn lines(&self) -> Vec<String> {
        match self {
            Self::Lines(lines) => lines.clone(),
            Self::Timed(cues) => cues.iter().map(|cue| cue.text.clone()).collect(),
        }
    }
}

type File = (&'static str, u64, &'static str);
const MARIAN_CONFIG: File = (
    "config.json",
    215,
    "ce02c0c0d02f285d2ff34c80b0867ccb5c4a3b250a275e6d1d2884f5499a6e46",
);
const WHISPER: &[File] = &[
    (
        "config.json",
        2370,
        "b55496ac7940a7ae47d2c01eab40edfd8701feec1229d9cce3b40014383fb828",
    ),
    (
        "tokenizer.json",
        2203239,
        "fb7b63191e9bb045082c79fd742a3106a12c99513ab30df4a0d47fa6cb6fd0ab",
    ),
    (
        "vocabulary.txt",
        459861,
        "34ce3fe1c5041027b3f8d42912270993f986dbc4bb34cf27f951e34a1e453913",
    ),
    (
        "model.bin",
        483546902,
        "3e305921506d8872816023e4c273e75d2419fb89b24da97b4fe7bce14170d671",
    ),
];
const FRENCH: &[File] = &[
    MARIAN_CONFIG,
    (
        "shared_vocabulary.json",
        1974696,
        "a00793eeb660d0b49ef97b3781cf70140ddbdf41fe79014237e5a4800d97c4da",
    ),
    (
        "source.spm",
        818689,
        "0807c7b3dabe387a083700920a4b406c7656db09922bf934c25c2fab24706c4d",
    ),
    (
        "target.spm",
        811963,
        "74ffc930c4af87e3bdec6dde479eb36f05152e1a657ec65dfb923baf4b5d27a9",
    ),
    (
        "model.bin",
        165578961,
        "6d2bd7e86f98ec04758375fd34e92ae96935068f0d813b1940fefcfaf6084659",
    ),
];
const ENGLISH: &[File] = &[
    MARIAN_CONFIG,
    (
        "shared_vocabulary.json",
        1276136,
        "040e48c9d00734f48506e052695837720bd1f6aa01c70636cde83038362baf19",
    ),
    (
        "source.spm",
        825924,
        "e236ee6d866b635c0142114f8647f39831f9d92534aa2aad75c942f6a78ad0e3",
    ),
    (
        "target.spm",
        801636,
        "4dd547c24816a335e7b0b2e63376a8f1b3cbfc671eda5ab808dd44fdadaa8791",
    ),
    (
        "model.bin",
        155502615,
        "7e3a7b3c8c8b6c6e3a14b154cd5733b3dc543d7acf12371d2f9f6498069701c3",
    ),
];

impl Speech {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Whisper => "Whisper small",
            Self::French => "Marian ES → FR",
            Self::English => "Marian ES → EN",
        }
    }
    fn files(self) -> &'static [File] {
        match self {
            Self::Whisper => WHISPER,
            Self::French => FRENCH,
            Self::English => ENGLISH,
        }
    }
    fn folder(self) -> &'static str {
        match self {
            Self::Whisper => "whisper-small",
            Self::French => "marian-es-fr",
            Self::English => "marian-es-en",
        }
    }
    fn root() -> Result<PathBuf> {
        runtime::model_directory("tandas-libre-speech-models-v1")
    }
    pub(super) fn bytes(self) -> u64 {
        self.files().iter().map(|f| f.1).sum()
    }
    pub(super) fn installed_bytes(self) -> Option<u64> {
        let dir = Self::root().ok()?.join(self.folder());
        let bytes = fs::read_dir(dir)
            .ok()?
            .flatten()
            .filter_map(|f| f.metadata().ok())
            .map(|m| m.len())
            .sum();
        Some(bytes)
    }
    pub(crate) fn ready(self) -> bool {
        runtime::speech_python().is_ok() && self.downloaded()
    }
    pub(crate) fn downloaded(self) -> bool {
        let Ok(root) = Self::root() else { return false };
        let dir = root.join(self.folder());
        dir.join("verified").is_file()
            && self
                .files()
                .iter()
                .all(|(name, size, _)| fs::metadata(dir.join(name)).is_ok_and(|m| m.len() == *size))
    }
    pub(super) fn remove(self) -> Result<()> {
        let dir = Self::root()?.join(self.folder());
        if dir.exists() {
            fs::remove_dir_all(dir)?;
        }
        Ok(())
    }
    pub(crate) fn install(self, progress: impl Fn(Stage)) -> Result<()> {
        let _lock = OPERATIONS
            .lock()
            .map_err(|_| anyhow::anyhow!("Models unavailable"))?;
        let root = Self::root()?;
        runtime::install_speech(root.parent().unwrap(), &progress)?;
        self.fetch(&root, &progress)?;
        progress(Stage::Ready);
        Ok(())
    }
    fn fetch(self, root: &Path, progress: &impl Fn(Stage)) -> Result<PathBuf> {
        let repo = match self {
            Self::Whisper => {
                "Systran/faster-whisper-small/resolve/536b0662742c02347bc0e980a01041f333bce120"
            }
            Self::French => {
                "gaudi/opus-mt-es-fr-ctranslate2/resolve/bf604f53fc615ccd3414322a527463338be549cc"
            }
            Self::English => {
                "gaudi/opus-mt-es-en-ctranslate2/resolve/ef459fb7b0511ea2d1ec9279f8d6cf80661bf9f7"
            }
        };
        let dir = root.join(self.folder());
        fs::create_dir_all(&dir)?;
        let mut done = 0;
        for &(name, size, sha) in self.files() {
            download::fetch(
                &format!("https://huggingface.co/{repo}/{name}"),
                &dir.join(name),
                size,
                sha,
                |p| {
                    progress(Stage::Model(
                        self.name(),
                        ((100 * done + u64::from(p) * size) / self.bytes()) as u8,
                    ))
                },
            )?;
            done += size;
        }
        fs::write(dir.join("verified"), [])?;
        Ok(dir)
    }
    pub(crate) fn run(
        self,
        audio: &Path,
        lines: &[String],
        cancel: &Cancellation,
    ) -> Result<Output> {
        let _lock = OPERATIONS
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Model busy"))?;
        self.run_locked(audio,lines,cancel,false)
    }

    pub(crate) fn karaoke(audio:&Path)->Result<Output>{
        let _lock=OPERATIONS.lock().map_err(|_|anyhow::anyhow!("Models unavailable"))?;
        Self::Whisper.run_locked(audio,&[],&Cancellation::default(),true)
    }

    fn run_locked(self,audio:&Path,lines:&[String],cancel:&Cancellation,karaoke:bool)->Result<Output>{
        let dir = Self::root()?.join(self.folder());
        for &(file, _, digest) in self.files() {
            ensure!(
                download::verified(&dir.join(file), digest)?,
                "Invalid speech model"
            );
        }
        infer(
            &runtime::speech_python()?,
            &dir,
            (self == Self::Whisper).then_some(audio),
            lines,
            cancel,
            karaoke,
        )
    }
}

fn infer(
    python: &Path,
    dir: &Path,
    audio: Option<&Path>,
    lines: &[String],
    cancel: &Cancellation,
    karaoke: bool,
) -> Result<Output> {
    let mut cmd = Command::new(python);
    cmd.args(["-I", "-B", "-c", include_str!("speech.py")])
        .arg(if audio.is_some() { "whisper" } else { "marian" })
        .arg(dir)
        .env("HF_HUB_OFFLINE", "1")
        .env("HF_HUB_DISABLE_TELEMETRY", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(path) = audio {
        cmd.arg(path);
        if karaoke {cmd.arg("karaoke");}
    }
    let mut process = cancel
        .0
        .lock()
        .map_err(|_| anyhow::anyhow!("Process unavailable"))?;
    ensure!(!process.stopped, "Cancelled");
    let mut child = cmd.spawn()?;
    let mut stdin = child.stdin.take().context("Missing pipe")?;
    let mut stdout = child.stdout.take().context("Missing output pipe")?;
    process.child = Some(child);
    drop(process);
    let input = if audio.is_none() {
        stdin.write_all(&serde_json::to_vec(lines)?)
    } else {
        Ok(())
    };
    drop(stdin);
    let mut result = Vec::new();
    let read = stdout.read_to_end(&mut result);
    let mut child = cancel
        .0
        .lock()
        .map_err(|_| anyhow::anyhow!("Process unavailable"))?
        .child
        .take()
        .context("No worker")?;
    if read.is_err() {
        let _ = child.kill();
    }
    ensure!(child.wait()?.success(), "Inference failed");
    input?;
    read?;
    let output = if audio.is_some() {
        Output::Timed(serde_json::from_slice(&result)?)
    } else {
        let translated: Vec<String> = serde_json::from_slice(&result)?;
        ensure!(translated.len() == lines.len(), "Incomplete translation");
        Output::Lines(translated)
    };
    Ok(output)
}

#[test]
#[ignore = "Downloads the speech engine and models into a temporary directory"]
fn speech_smoke() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = std::env::var_os("TANDAS_TEST_SPEECH_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| temp.path().to_owned());
    let python = runtime::install_speech(&root, &|_| {})?;
    for model in [Speech::French, Speech::English] {
        let dir = model.fetch(&root, &|_| {})?;
        let result = infer(
            &python,
            &dir,
            None,
            &["Buenos días, ¿cómo estás?".into()],
            &Cancellation::default(),
            false,
        )?;
        assert!(!result.lines()[0].is_empty());
    }
    let dir = Speech::Whisper.fetch(&root, &|_| {})?;
    let path = temp.path().join("silence.wav");
    let mut wav = b"RIFF\x24\x7d\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data\0\x7d\0\0".to_vec();
    wav.resize(32044, 0);
    fs::write(&path, wav)?;
    infer(&python, &dir, Some(&path), &[], &Cancellation::default(),false)?;
    let cancel = Cancellation::default();
    let child = Command::new(&python)
        .args(["-I", "-B", "-c", "import sys; sys.stdin.read()"])
        .stdin(Stdio::piped())
        .spawn()?;
    cancel.0.lock().unwrap().child = Some(child);
    cancel.cancel();
    let mut child = cancel.0.lock().unwrap().child.take().unwrap();
    assert!(!child.wait()?.success());
    Ok(())
}
