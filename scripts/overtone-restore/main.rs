//! Run the app's restoration engine without linking its UI or audio player.
use anyhow::{Context, Result};
use std::{fs, path::Path};

#[allow(dead_code)]
#[path = "../../src/restoration"]
mod restoration {
    mod blocks;
    use blocks::blocks;
    pub mod media;
    mod spectral;

    pub fn stamp(path: &std::path::Path) -> std::io::Result<(u64, std::time::SystemTime)> {
        let metadata = path.metadata()?;
        Ok((metadata.len(), metadata.modified()?))
    }
}

// The renderer requests a waveform for its preview. Only the master is used here.
mod audio {
    use std::{path::Path, sync::atomic::AtomicBool, sync::Arc};
    pub type WaveformWindow = ();
    pub struct Preview {
        pub envelope: Arc<[WaveformWindow]>,
    }
    pub fn analyze_track(_: &Path, _: bool, _: Option<()>, _: &AtomicBool) -> Option<Preview> {
        Some(Preview {
            envelope: Arc::default(),
        })
    }
}

fn main() -> Result<()> {
    use restoration::media::{inspect, music, VersionKind};
    let mut args = std::env::args_os().skip(1);
    let input = args.next().context("missing input WAV")?;
    let output = args.next().context("missing output WAV")?;
    let track = inspect(Path::new(&input))?;
    let render = music::render(track, music::Settings::default(), |_| {})?;
    let export = |kind, path| -> Result<()> {
        let master = render
            .versions
            .iter()
            .find(|v| v.kind == kind)
            .and_then(|v| v.master.as_ref())
            .context("missing restoration master")?;
        let mut dest = fs::File::create_new(path)?;
        std::io::copy(&mut fs::File::open(master)?, &mut dest)?;
        Ok(())
    };
    export(VersionKind::Faithful, output)?;
    if let Some(modern) = args.next() {
        export(VersionKind::Modern, modern)?;
    }
    Ok(())
}
