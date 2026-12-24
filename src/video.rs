use crate::audio::{is_video, Playing};
use rune::{el, Color, El, Pixels, SurfaceFit, Tx};
use std::{
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
    process::Stdio,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Duration,
};

const FPS: u32 = 30;

struct Frame {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

// FFmpeg emits PAM so that rotation and non-square pixels are handled before
// we learn the dimensions. Only the local decoder produces this header.
fn read_frame(reader: &mut impl BufRead) -> io::Result<Frame> {
    let mut line = String::new();
    let mut dimension = |prefix: &str, max| -> io::Result<u32> {
        line.clear();
        reader.read_line(&mut line)?;
        line.trim()
            .strip_prefix(prefix)
            .and_then(|n| n.parse::<u32>().ok())
            .filter(|n| (1..=max).contains(n))
            .ok_or(io::ErrorKind::InvalidData.into())
    };
    dimension("P", 7)?;
    let width = dimension("WIDTH ", 1920)?;
    let height = dimension("HEIGHT ", 1080)?;
    for expected in ["DEPTH 4", "MAXVAL 255", "TUPLTYPE RGB_ALPHA", "ENDHDR"] {
        line.clear();
        reader.read_line(&mut line)?;
        if line.trim() != expected {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    let mut rgba = vec![0; (width * height * 4) as usize];
    reader.read_exact(&mut rgba)?;
    Ok(Frame {
        width,
        height,
        rgba,
    })
}

fn decode(
    path: &Path,
    start: Duration,
    large: bool,
    frames: mpsc::SyncSender<Frame>,
) -> anyhow::Result<()> {
    let mut cmd = crate::restoration::media::ffmpeg()?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let (width, height) = if large { (1920, 1080) } else { (320, 320) };
    let filter = format!(
        "fps={FPS}:start_time=0,scale='min({width},min(iw*sar,{height}*dar))':'min({height},ow/dar)',setsar=1"
    );
    let format = crate::audio::video_demuxer(path);
    let mut child = cmd
        .args(["-protocol_whitelist", "file,pipe", "-f", format, "-ss"])
        .arg(start.as_secs_f64().to_string())
        .arg("-i")
        .arg(path)
        .args([
            "-map",
            "0:V:0",
            "-an",
            "-sn",
            "-vf",
            &filter,
            "-pix_fmt",
            "rgba",
            "-c:v",
            "pam",
            "-f",
            "image2pipe",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    while let Ok(frame) = read_frame(&mut reader) {
        if frames.send(frame).is_err() {
            break;
        }
    }
    let _ = child.kill();
    child.wait()?;
    Ok(())
}

pub(crate) struct Video {
    large: bool,
    path: PathBuf,
    frames: Receiver<Frame>,
    start: Duration,
    last: Duration,
    next: u64,
    ended: bool,
    pixels: Option<Pixels>,
}

impl Video {
    pub(crate) fn failed(&self) -> bool {
        self.ended && self.pixels.is_none()
    }

    fn new(path: &Path, start: Duration, large: bool) -> Self {
        // Backpressure also suspends decoding while the broadcast is paused.
        let (tx, frames) = mpsc::sync_channel(2);
        let file = path.to_owned();
        std::thread::spawn(move || {
            if let Err(error) = decode(&file, start, large, tx) {
                eprintln!("Video: {error}");
            }
        });
        Self {
            large,
            path: path.into(),
            frames,
            start,
            last: start,
            next: 0,
            ended: false,
            pixels: None,
        }
    }

    pub(crate) fn poll(
        slot: &mut Option<Self>,
        source: Option<&Playing>,
        large: bool,
        tx: &mut Tx,
    ) -> bool {
        let Some(player) = source.filter(|p| is_video(&p.path)) else {
            return slot.take().is_some();
        };
        let time = player.position() + player.range.as_ref().map_or(Duration::ZERO, |r| r.start);
        let pending = Self::sync(slot, &player.path, time, large);
        let video = slot.as_ref().unwrap();
        if pending || (!video.ended && !player.player.is_paused()) {
            tx.wake_after(Duration::from_millis(16));
        }
        !video.failed()
    }

    fn sync(slot: &mut Option<Self>, path: &Path, time: Duration, large: bool) -> bool {
        if slot.as_ref().is_none_or(|v| {
            v.path != path
                || v.large != large
                || time < v.last
                || time.saturating_sub(v.last) > Duration::from_millis(400)
        }) {
            *slot = Some(Self::new(path, time, large));
        }
        let video = slot.as_mut().unwrap();
        video.last = time;
        let target = ((time - video.start).as_secs_f64() * f64::from(FPS)) as u64;
        let mut latest = None;
        while video.next <= target {
            match video.frames.try_recv() {
                Ok(frame) => {
                    latest = Some(frame);
                    video.next += 1;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    video.ended = true;
                    break;
                }
            }
        }
        if let Some(frame) = latest {
            video.pixels.get_or_insert_with(Pixels::new).replace(
                frame.width,
                frame.height,
                frame.rgba,
            );
        }
        !video.ended && video.next <= target
    }

    pub(crate) fn pixels(&self, path: &Path) -> Option<&Pixels> {
        self.pixels.as_ref().filter(|_| self.path == path)
    }

    pub(crate) fn thumbnail(&self, player: &Playing) -> Option<El> {
        let pixels = self.pixels(&player.path)?;
        Some(
            el().fill(Color::BLACK)
                .pixels_fit(pixels, SurfaceFit::Fit)
                .a11y_hidden(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mp4_overlay_keeps_title_and_credit_on_cortinas() {
        use crate::{broadcast::Transport, catalog, secondary_display, ui};
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("video.sqlite");
        catalog::seed_user_tracks(&db, &[-2005925]).unwrap();
        let path = dir.path().join("Cortina.mp4");
        let spec = rune::AppSpec::new(
            "Test",
            (960., 540.),
            || unreachable!(),
            secondary_display::window_view,
        );
        let mut rt = rune::App::new(spec)
            .init(move || ui::App::new(catalog::open(&db)))
            .headless_runtime((960., 540.), rune::Env::default());
        let settings = &rt.state.catalog.as_ref().unwrap().1;
        let queue = &mut rt.state.audio.broadcast;
        queue
            .add_tanda(settings, &[(-2005925, &path)], None)
            .unwrap();
        let entry = &mut queue.entries[0];
        entry.cortina = true;
        entry.artist = Some("Orquesta de prueba".into());
        let title = entry.title(settings.language()).to_owned();
        queue.transport = Transport::Playing {
            id: entry.id,
            fade: None,
            paused_at: None,
        };
        let (mixer, _output) = rodio::mixer::mixer(rodio::nz!(1), rodio::nz!(44100));
        queue
            .playback
            .start_test_source(mixer, path.clone(), Duration::from_secs(1));
        let (tx, frames) = mpsc::sync_channel(2);
        let mut slot = Some(Video {
            large: true,
            path: path.clone(),
            frames,
            start: Duration::ZERO,
            last: Duration::ZERO,
            next: 0,
            ended: false,
            pixels: None,
        });
        tx.send(Frame {
            width: 4,
            height: 3,
            rgba: vec![255; 48],
        })
        .unwrap();
        assert!(!Video::sync(&mut slot, &path, Duration::ZERO, true));
        rt.state.audio.broadcast_video = slot;
        rt.frame(0.);
        let elements = rt.elements();
        for label in [title.as_str(), "Orquesta de prueba"] {
            let el = elements
                .iter()
                .find(|e| e.text.as_deref() == Some(label))
                .unwrap();
            assert!(
                el.rect[1] > 420. && el.visible[3] > 0. && !el.text_cut,
                "{label}"
            );
        }
    }

    #[test]
    fn mp4_video_seek_and_aspect_ratio() {
        check_video_seek("Cortina.mp4");
    }

    #[test]
    fn avi_video_seek_and_aspect_ratio() {
        check_video_seek("Cortina.AVI");
    }

    #[test]
    fn mov_video_seek_and_aspect_ratio() {
        check_video_seek("Cortina.MOV");
    }

    fn check_video_seek(name: &str) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(name);
        let status = crate::restoration::media::ffmpeg()
            .unwrap()
            .args([
                "-f",
                "lavfi",
                "-i",
                "color=red:s=64x48:d=1",
                "-f",
                "lavfi",
                "-i",
                "color=blue:s=64x48:d=1",
                "-filter_complex",
                "concat=n=2:v=1:a=0",
                "-c:v",
                "mpeg4",
            ])
            .arg(&path)
            .status();
        if matches!(&status, Err(e) if e.kind() == io::ErrorKind::NotFound) {
            return;
        }
        assert!(status.unwrap().success());
        for (ms, channel) in [(0, 0), (1500, 2)] {
            let video = Video::new(&path, Duration::from_millis(ms), ms == 0);
            let frame = video.frames.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!((frame.width, frame.height), (64, 48));
            assert!(frame.rgba[channel] > 240);
        }
    }
}
