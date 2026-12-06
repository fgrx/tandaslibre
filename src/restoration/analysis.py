import gc
import json
import math
import os
import sys

import numpy as np
import torch
import torchaudio

code, beats_weights, squim_weights, rate, channels, *clips = sys.argv[1:]
sys.path.insert(0, code)
from BEATs import BEATs, BEATsConfig

# The checkpoint uses its own label order. Select AudioSet classes by ID.
LABELS = {
    "speech": ("/m/09x0r", "/m/05zppz", "/m/02zsn", "/m/0ytgt"),
    "singing": ("/m/015lz1", "/t/dd00003", "/t/dd00004"),
    "music": ("/m/04rlf",),
    "small_room": ("/t/dd00125",),
    "echo": ("/m/01jnbd",),
    "reverb": ("/m/01b9nn",),
    "noise": ("/m/096m7z", "/m/07rgkc5", "/m/07rjwbb", "/m/0chx_", "/m/0cj0r"),
    "hum": ("/m/07rcgpl", "/m/06xkwv"),
    "crackle": ("/m/07pzfmf",),
    "distortion": ("/m/0g12c5",),
}

torch.set_num_threads(min(4, os.cpu_count() or 1))
rate, channels = int(rate), int(channels)


def waveform(path):
    samples = np.fromfile(path, dtype="<f4").reshape(-1, channels).T.copy()
    samples = torch.from_numpy(samples).nan_to_num(0.0, 0.0, 0.0)
    if samples.shape[-1] < rate // 4:
        return None
    # Keep one channel if mono downmixing would cancel an out-of-phase signal.
    mono = samples.mean(dim=0, keepdim=True)
    power = samples.square().mean(dim=1)
    if mono.square().mean() < 0.2 * power.max():
        mono = samples[power.argmax()].unsqueeze(0)
    if mono.square().mean() < 1e-10:
        return None
    return torchaudio.functional.resample(mono, rate, 16000)


with torch.inference_mode():
    checkpoint = torch.load(beats_weights, map_location="cpu", weights_only=True)
    by_id = {label: index for index, label in checkpoint["label_dict"].items()}
    columns = {name: [by_id[label] for label in ids] for name, ids in LABELS.items()}
    beats = BEATs(BEATsConfig(checkpoint["cfg"]))
    beats.load_state_dict(checkpoint["model"])
    beats.eval()
    del checkpoint

    results = []
    spoken = []
    for index, path in enumerate(clips):
        samples = waveform(path)
        scores = dict.fromkeys(LABELS, 0.0)
        if samples is not None:
            probabilities, _ = beats.extract_features(samples)
            scores = {name: float(probabilities[0, ids].max()) for name, ids in columns.items()}
            if samples.shape[-1] >= 16000 and scores["speech"] >= max(0.4, scores["singing"]):
                spoken.append(index)
        results.append(dict(scores, speech_si_sdr=None))
    del beats
    gc.collect()

    if spoken:
        squim = torchaudio.models.squim_objective_base().eval()
        squim.load_state_dict(torch.load(squim_weights, map_location="cpu", weights_only=True))
        for index in spoken:
            _, _, si_sdr = squim(waveform(clips[index]))
            estimate = float(si_sdr.item())
            if math.isfinite(estimate):
                results[index]["speech_si_sdr"] = estimate

print(json.dumps(results, allow_nan=False))
