"""Experimental, offline tango processing. Arrays are stereo, 48 kHz."""

import subprocess

import numpy as np
from scipy import ndimage as nd
from scipy import signal


RATE = 48000
SIZE = 4096
HOP = 512
EPS = 1e-16
LABELS = ("Original", "Fidèle actuel", "Moderne actuel", "Débruitage musical", "Milonga")


def prefilter(clip):
    # Same click and rumble settings as the medium preset at 48 kHz.
    raw = subprocess.check_output([
        "ffmpeg", "-v", "error", "-f", "f32le", "-ar", str(RATE), "-ac", "2",
        "-i", "pipe:0", "-af", "adeclick=w=25:o=75:t=5:b=0,highpass=f=18:p=2:b=4096",
        "-f", "f32le", "pipe:1",
    ], input=clip.astype("<f4", copy=False).tobytes())
    return np.frombuffer(raw, dtype="<f4").reshape(clip.shape)


def noise_floor(power):
    # Keep persistent tonal peaks out of the noise estimate. Track slow changes
    # in overlapping windows, bounded by the whole-excerpt estimate.
    def estimate(block):
        low = np.percentile(block, 20, axis=1)
        return 4 * np.minimum(low, 1.5 * nd.median_filter(low, size=17))

    global_floor = estimate(power)[:, None]
    centers = np.arange(0, power.shape[1] + 100, 100)
    local = np.stack([estimate(power[:, max(0, k-200):k+200]) for k in centers], axis=1)
    local = np.clip(local, global_floor * 0.55, global_floor * 1.8)
    left, weight = np.divmod(np.arange(power.shape[1]), 100)
    return local[:, left] + (local[:, left+1] - local[:, left]) * (weight / 100)


def protection(power, snr):
    # Follow narrow peaks over time. Reinforce peaks near integer multiples
    # of a plausible fundamental, allowing a few bins of tuning error.
    background = nd.uniform_filter1d(power, 15, axis=0)
    contrast = power / (background + EPS)
    tonal = np.clip((contrast - 1.6) / 3, 0, 1) * np.clip(snr / 4, 0, 1)
    stable = nd.uniform_filter1d(tonal, 5, axis=1)
    support = np.zeros_like(stable)
    bins = np.arange(len(power))
    for multiple in range(2, 9):
        base = np.rint(bins / multiple).astype(int)
        valid = (base >= 5) & (base <= 90)
        support[valid] = np.maximum(support[valid], stable[base[valid]])
    protected = np.minimum(1, stable * (1 + support))
    protected = nd.maximum_filter1d(protected, 3, axis=0)
    # Let the mask decay over about 150 ms after a sustained note.
    for t in range(1, protected.shape[1]):
        protected[:, t] = np.maximum(protected[:, t], 0.93 * protected[:, t-1])
    return protected


def dance_gain(freq, power, floor, year):
    # Require both usable energy and separation from the estimated floor.
    energy = power.sum(axis=0)
    active = energy > np.percentile(energy, 30)
    if not active.any():
        active = energy > EPS
    spectrum = power[:, active].mean(axis=1)
    noise = floor[:, active].mean(axis=1)

    def band(lo, hi):
        mask = (freq >= lo) & (freq < hi)
        level = spectrum[mask].sum()
        return level, np.clip((level / (noise[mask].sum() + EPS) - 2) / 6, 0, 1)

    mid, _ = band(400, 1600)
    eq = np.zeros_like(freq)
    settings = {}
    # Initial listening hypotheses: relative band levels, not instrument detection.
    for lo, hi, center, target, limits in [
        (60, 130, 95, -7, (0, 2.5)),
        (130, 250, 180, -4, (0, 1.5)),
        (250, 460, 340, -3, (-1.6, 0)),
        (1400, 3000, 2100, -7, (-1, 1.4)),
        (3000, 6000, 4200, -13, (-2, 0)),
    ]:
        level, confidence = band(lo, hi)
        relative = 10 * np.log10((level + EPS) / (mid + EPS))
        db = np.clip((target - relative) * 0.45, *limits)
        if db > 0:
            db *= confidence * np.clip((relative + 32) / 12, 0, 1)
        settings[str(center)] = round(float(db), 2)
        eq += db * np.exp(-0.5 * (np.log2(np.maximum(freq, 1) / center) / 0.55)**2)

    # Reduce sustained loud passages gently. Release that reduction on attacks.
    rms_db = 10 * np.log10(energy + EPS)
    envelope = nd.gaussian_filter1d(rms_db, 12)
    threshold = np.percentile(envelope[active], 65)
    reduction = np.clip((envelope - threshold) * 0.35, 0, 2.5)
    attack = np.clip((rms_db - nd.gaussian_filter1d(rms_db, 6)) / 4, 0, 1)
    dynamics = -reduction * (1 - attack) + 0.8 * attack
    # Date only limits processing; an old recording may have a pristine transfer.
    amount = 0.65 if year and (year < 1930 or year >= 1960) else 1.0
    db = amount * (np.clip(eq, -3, 3)[:, None] + dynamics)
    return 10 ** (db / 20), dict(eq_db=settings, amount=amount)


def process(clip, year):
    filtered = prefilter(clip)
    freq, _, spec = signal.stft(filtered.T, RATE, nperseg=SIZE, noverlap=SIZE-HOP)
    power = (np.abs(spec)**2).mean(axis=0).astype(float)
    if not np.isfinite(power).all() or power.max() < EPS:
        raise ValueError("Signal vide ou invalide")
    floor = noise_floor(power)
    snr = power / (floor + EPS)
    protect = protection(power, snr)
    # One shared mask avoids steering stereo instruments between channels.
    gain = np.clip(1 - 1.7 / (snr + EPS), 0.30, 1)
    gain += (1 - gain) * 0.85 * protect
    gain = nd.gaussian_filter(gain, sigma=(1.1, 0.7))
    for t in range(1, gain.shape[1]):
        gain[:, t] = np.maximum(gain[:, t], gain[:, t-1] * 0.88)
    dance, settings = dance_gain(freq, power, floor, year)

    def synthesize(mask):
        _, audio = signal.istft(spec * mask.astype(np.float32), RATE,
                                nperseg=SIZE, noverlap=SIZE-HOP)
        return audio.T[:len(clip)].copy()

    return synthesize(gain), synthesize(gain * dance), settings
