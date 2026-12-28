"""Split a local recording with the verified HTDemucs checkpoint."""
import os
import subprocess
import sys

import numpy as np
import torch
from demucs.apply import apply_model
from demucs.states import load_model

weights, source, backing, vocals, ffmpeg = sys.argv[1:]
torch.set_num_threads(min(4, max(1, (os.cpu_count() or 2) // 2)))
model = load_model(torch.load(weights, map_location="cpu", weights_only=False))
model.eval()
pcm = ["-ar", str(model.samplerate), "-ac", "2", "-f", "f32le"]
cmd = [ffmpeg, "-nostdin", "-v", "error", "-xerror"]
raw = subprocess.check_output(cmd + ["-i", source, "-vn", *pcm, "pipe:1"])
mix = torch.from_numpy(np.frombuffer(raw, dtype="<f4").copy()).view(-1, 2).T
ref = mix.mean(0)
mean, std = ref.mean(), ref.std()
if not torch.isfinite(std) or std < 1e-8:
    raise ValueError("Empty or silent recording")
with torch.inference_mode():
    stems = apply_model(model, ((mix - mean) / std)[None], shifts=0,
                        split=True, overlap=0.25)[0] * std + mean
voice = model.sources.index("vocals")
instrumental = stems[[i for i in range(len(stems)) if i != voice]].sum(0)
# Keep the two stereo stems at the same relative gain, including at full voice.
peak = max(1., instrumental.abs().max().item(), stems[voice].abs().max().item(),
           (instrumental + stems[voice]).abs().max().item())
for signal, destination in [(instrumental, backing), (stems[voice], vocals)]:
    signal = signal / peak
    subprocess.run(cmd + [*pcm, "-i", "pipe:0", "-c:a", "libmp3lame",
                          "-b:a", "320k", destination],
                   input=signal.T.contiguous().numpy().tobytes(), check=True)
