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

torch.set_num_threads(min(4, os.cpu_count() or 1))
RATE = 16000
SECONDS = 8


def read_clip(path, offset):
    output = subprocess.run(
        [ffmpeg, "-nostdin", "-v", "error", "-protocol_whitelist", "file,pipe",
         "-ss", str(offset), "-i", path, "-t", str(SECONDS), "-vn", "-ac", "1",
         "-ar", str(RATE), "-f", "f32le", "-"],
        capture_output=True, check=True, timeout=30,
    )
    samples = np.frombuffer(output.stdout, dtype="<f4").copy()
    if samples.size < SECONDS * RATE:
        return None
    samples = np.nan_to_num(samples, nan=0.0, posinf=0.0, neginf=0.0)
    if np.mean(samples ** 2) < 1e-8:
        return None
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
        return head["classes"][best]
    return None


def analyze(track, tracker, encoder, head):
    result = {"kind": None, "bpm": None}
    try:
        clips = [clip for offset in (12, 45) if (clip := read_clip(track["path"], offset)) is not None]
        if not clips and (clip := read_clip(track["path"], 0)) is not None:
            clips = [clip]
    except (OSError, subprocess.SubprocessError):
        return result
    if not clips:
        return result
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
    tracker = Audio2Beats(checkpoint_path=beat_this_weights, device="cpu")
    encoder = None
    if any(track["detect_type"] for track in tracks):
        checkpoint = torch.load(beats_weights, map_location="cpu", weights_only=True)
        encoder = BEATs(BEATsConfig(checkpoint["cfg"]))
        encoder.load_state_dict(checkpoint["model"])
        encoder.predictor = None
        encoder.eval()
        del checkpoint
    print(json.dumps([analyze(track, tracker, encoder, head) for track in tracks], allow_nan=False))
