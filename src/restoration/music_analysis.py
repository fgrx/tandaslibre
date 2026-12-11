import json
import os
import shutil
import subprocess
import sys

import numpy as np
import torch
import torchaudio
from beat_this.inference import Audio2Beats

code, beats_weights, beat_this_weights, classifier, ffmpeg, requests = sys.argv[1:]
if shutil.which(ffmpeg) is None:
    import imageio_ffmpeg

    ffmpeg = imageio_ffmpeg.get_ffmpeg_exe()
sys.path.insert(0, code)
from BEATs import BEATs, BEATsConfig
from audio_events import event_columns

torch.set_num_threads(min(4, os.cpu_count() or 1))
RATE = 16000
SECONDS = 8
GENRES = {
    "Pop": "/m/064t9", "Hip-hop": "/m/0glt670", "Rock": "/m/06by7",
    "R&B": "/m/06j6l", "Soul": "/m/0gywn", "Reggae": "/m/06cqb",
    "Country": "/m/01lyv", "Swing": "/m/015y_n", "Funk": "/m/02x8m",
    "Folk": "/m/02w4v", "Jazz": "/m/03_d0", "Disco": "/m/026z9",
    "Classical": "/m/0ggq0m", "Electronic": "/m/02lkt", "Salsa": "/m/0ln16",
    "Blues": "/m/0155w",
}


def read_clip(path, offset, minimum=SECONDS):
    try:
        output = subprocess.run(
            [ffmpeg, "-nostdin", "-v", "error", "-protocol_whitelist", "file,pipe",
             "-ss", str(offset), "-i", path, "-t", str(SECONDS), "-vn", "-ac", "1",
             "-ar", str(RATE), "-f", "f32le", "-"],
            capture_output=True, check=True, timeout=30,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    samples = np.frombuffer(output.stdout, dtype="<f4").copy()
    if samples.size < minimum * RATE:
        return None
    samples = np.nan_to_num(samples, nan=0.0, posinf=0.0, neginf=0.0)
    if np.mean(samples ** 2) < 1e-8:
        return None
    if samples.size < SECONDS * RATE:
        samples = np.pad(samples, (0, SECONDS * RATE - samples.size))
    return torch.from_numpy(samples)


def normalize(vector):
    return vector / max(1e-8, np.linalg.norm(vector))


def rhythm_features(clip):
    bands = torchaudio.compliance.kaldi.fbank(
        clip.unsqueeze(0) * 32768, num_mel_bins=24, sample_frequency=RATE
    ).numpy()
    flux = np.maximum(0, np.diff(bands, axis=0)).reshape(-1, 3, 8).mean(axis=-1)
    flux -= flux.mean(axis=0)
    correlation = np.fft.irfft(np.abs(np.fft.rfft(flux, n=2048, axis=0)) ** 2, axis=0)
    return (correlation[10:201:3] / np.maximum(correlation[:1], 1e-8)).ravel()


def meter_features(beats, downbeats):
    if len(beats) < 3:
        return np.zeros(27)
    periods = np.diff(beats)
    period = np.median(periods)
    if not np.isfinite(period) or period <= 0:
        return np.zeros(27)
    slots = np.unique(np.abs(beats[:, None] - downbeats[None, :]).argmin(axis=0))
    bars = np.diff(slots)
    meter = np.bincount(np.minimum(bars, 8), minlength=9).astype(float)
    meter /= max(1, meter.sum())
    centers = np.linspace(np.log(55), np.log(210), 16)
    tempo = np.exp(-0.5 * ((np.log(60 / period) - centers) / 0.09) ** 2)
    irregularity = np.abs(periods / period - 1)
    return np.r_[meter, normalize(tempo), np.median(irregularity), np.mean(irregularity > 0.2)]


def estimate_bpm(grids):
    estimates = []
    for beats, _ in grids:
        periods = np.diff(beats)
        if len(periods) < 8:
            return None
        typical = np.median(periods)
        if typical <= 0 or np.mean(np.abs(periods / typical - 1) <= 0.12) < 0.8:
            return None
        estimates.append(60 / typical)
    middle = np.median(estimates)
    if 45 <= middle <= 240 and max(estimates) - min(estimates) <= 0.08 * middle:
        return round(float(middle), 1)
    return None


def estimate_type(clips, grids, encoder, head):
    frames, _ = encoder.extract_features(torch.stack(clips))
    timbre = normalize(frames.mean(dim=(0, 1)).numpy())
    rhythm = np.mean([rhythm_features(clip) for clip in clips], axis=0)
    rhythm /= max(0.1, np.linalg.norm(rhythm))
    meter = normalize(np.mean([meter_features(*grid) for grid in grids], axis=0))
    vector = np.concatenate([timbre, rhythm, 0.5 * meter])
    scores = np.einsum("cf,f->c", head["coefficients"], vector - head["center"])
    best, second = np.argsort(scores)[-2:][::-1]
    # The fifth score represents audio outside the tango repertoire.
    # The margin is an abstention rule, not a calibrated probability.
    if np.isfinite(scores).all() and scores[best] - scores[second] >= head["margin"]:
        return head["classes"][best] or "Other"
    return None


def event_offsets(duration):
    if duration is None:
        return (0, 12, 45, 80, 115)
    if duration < 2 * SECONDS:
        return (0,)
    end = duration - SECONDS
    count = min(8, int(duration / SECONDS))
    return np.linspace(min(4, end / 8), end, count)


def audio_events(track, encoder, predictor, columns, genre_columns, voice_columns):
    offsets = event_offsets(track["duration"])
    clips = [clip for offset in offsets if (clip := read_clip(track["path"], offset, 4)) is not None]
    if not clips:
        return {}
    probabilities = []
    for batch in torch.stack(clips).split(4):
        frames, _ = encoder.extract_features(batch)
        probabilities.append(predictor(frames).mean(dim=1).sigmoid().numpy())
    probabilities = np.concatenate(probabilities)
    scores = {name: probabilities[:, indices].max(axis=1) for name, indices in columns.items()}
    singing = scores["singing"]
    speech = scores["speech"]
    result = {}
    singing_evidence = (singing >= 0.03) & (singing >= 0.3 * speech)
    if singing_evidence.any() and voice_columns is not None:
        male, female = probabilities[singing_evidence][:, voice_columns].mean(axis=0)
        if max(male, female) >= 0.1 and abs(male - female) >= 0.07:
            result["female_voice"] = bool(female > male)
    if track["detect_genre"] and len(genre_columns) >= 2:
        ranked = sorted(
            ((float(np.median(probabilities[:, index])), genre)
             for genre, index in genre_columns.items()),
            reverse=True,
        )
        if ranked[0][0] >= 0.2 and ranked[0][0] - ranked[1][0] >= 0.08:
            result["genre"] = ranked[0][1]
    instrumental = None
    if track["detect_voice"]:
        # AudioSet singing scores on old orchestral transfers are often low,
        # even in voiced clips. Leave a gap between the two decisions.
        if np.any((singing >= 0.08) & singing_evidence) or np.count_nonzero(singing_evidence) >= 2:
            instrumental = False
        elif (
            track["duration"] is not None
            and len(clips) == len(offsets) >= 4
            and np.all(singing < 0.006)
            and np.all(speech < 0.3)
            and np.count_nonzero(scores["music"] >= 0.5) >= 0.75 * len(clips)
        ):
            instrumental = True
    result["instrumental"] = instrumental
    return result


def analyze(track, tracker, encoder, predictor, columns, head, genre_columns, voice_columns):
    result = audio_events(track, encoder, predictor, columns, genre_columns, voice_columns)
    if track["detect_bpm"] or track["detect_type"]:
        clips = [clip for offset in (12, 45) if (clip := read_clip(track["path"], offset)) is not None]
        if not clips and (clip := read_clip(track["path"], 0)) is not None:
            clips = [clip]
        if clips:
            grids = [tracker(clip.numpy(), RATE) for clip in clips]
            if track["detect_bpm"]:
                result["bpm"] = estimate_bpm(grids)
            if track["detect_type"]:
                result["kind"] = estimate_type(clips, grids, encoder, head)
    return result


with open(requests, encoding="utf-8") as file:
    tracks = json.load(file)
with open(classifier, encoding="utf-8") as file:
    head = json.load(file)
head["center"] = np.asarray(head["center"])
head["coefficients"] = np.asarray(head["coefficients"])

with torch.inference_mode():
    tracker = None
    if any(track["detect_bpm"] or track["detect_type"] for track in tracks):
        tracker = Audio2Beats(checkpoint_path=beat_this_weights, device="cpu")
    checkpoint = torch.load(beats_weights, map_location="cpu", weights_only=True)
    columns = event_columns(checkpoint["label_dict"])
    by_id = {label: index for index, label in checkpoint["label_dict"].items()}
    genre_columns = {genre: by_id[label] for genre, label in GENRES.items() if label in by_id}
    voice_ids = ("/t/dd00003", "/t/dd00004")
    voice_columns = [by_id[label] for label in voice_ids] if all(
        label in by_id for label in voice_ids
    ) else None
    encoder = BEATs(BEATsConfig(checkpoint["cfg"]))
    encoder.load_state_dict(checkpoint["model"])
    encoder.eval()
    predictor = encoder.predictor
    encoder.predictor = None
    del checkpoint
    print(json.dumps(
        [analyze(track, tracker, encoder, predictor, columns, head, genre_columns, voice_columns)
         for track in tracks],
        allow_nan=False,
    ))
