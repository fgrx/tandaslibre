#!/usr/bin/env python3
"""Evaluate local audio classification on artists absent from training."""

import argparse
from collections import Counter, defaultdict
import csv
import hashlib
import os
from pathlib import Path
import random
import sqlite3
import subprocess
import sys
import tempfile
from typing import NamedTuple

import numpy as np
import torch
import torchaudio

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src/restoration/beats"))
from BEATs import BEATs, BEATsConfig


TYPES = ("Tango", "Vals", "Milonga", "Neo")
OUTSIDE = "Outside"
WEIGHTS_SHA256 = "e5815275a04b6885e7b8af63d120b29bffae2cd2225cf4915e1ec6d819d3022c"
SAMPLE_RATE = 16000
CLIP_SECONDS = 8
CLIP_OFFSETS = (12, 45)
FOLDS = 3


class Track(NamedTuple):
    path: Path
    artist: str
    kind: str


def tracks_from_catalog(database, excluded):
    with sqlite3.connect(database.resolve().as_uri() + "?mode=ro", uri=True) as db:
        rows = db.execute(
            """SELECT t.file_path, o.name, m.name
               FROM tracks t
               JOIN orchestras o ON o.id = t.primary_orchestra_id
               JOIN musical_types m ON m.id = t.musical_type_id
               WHERE t.is_cortina = 0 AND t.file_path IS NOT NULL AND t.file_path != ''
               ORDER BY t.id"""
        ).fetchall()
    tracks = {}
    conflicts = set()
    for path, artist, kind in rows:
        if artist.casefold() in excluded or artist.casefold() == "unknown":
            continue
        path = Path(path)
        if not path.is_file():
            continue
        path = path.resolve()
        track = Track(path, artist.casefold(), kind if kind in TYPES else OUTSIDE)
        if path in tracks and tracks[path] != track:
            conflicts.add(path)
        tracks[path] = track
    return {path: track for path, track in tracks.items() if path not in conflicts}


def tracks_from_manifest(manifest):
    tracks = {}
    with manifest.open(encoding="utf-8-sig", newline="") as stream:
        reader = csv.DictReader(stream, delimiter="\t")
        if reader.fieldnames != ["path", "artist", "type"]:
            raise ValueError(f"{manifest}: expected header path, artist, type (tab-separated)")
        for row in reader:
            path = (manifest.parent / (row["path"] or "").strip()).resolve()
            artist = (row["artist"] or "").strip().casefold()
            kind = (row["type"] or "").strip()
            if not path.is_file() or not artist or kind not in (*TYPES, OUTSIDE):
                raise ValueError(f"{manifest}:{reader.line_num}: invalid file, artist, or type")
            track = Track(path, artist, kind)
            if path in tracks and tracks[path] != track:
                raise ValueError(f"{manifest}:{reader.line_num}: conflicting labels for {path}")
            tracks[path] = track
    return tracks


def sample_tracks(tracks, limit):
    by_artist_type = defaultdict(list)
    for track in sorted(tracks):
        by_artist_type[track.artist, track.kind].append(track)
    randomizer = random.Random(42)
    return [
        track
        for group in by_artist_type.values()
        for track in randomizer.sample(group, min(limit, len(group)))
    ]


def split_artists(tracks):
    artists = defaultdict(Counter)
    for track in tracks:
        if track.kind in TYPES:
            artists[track.artist][track.kind] += 1
    for kind in TYPES:
        count = sum(kind in counts for counts in artists.values())
        if count < FOLDS:
            raise ValueError(f"{kind}: need at least {FOLDS} labeled artists, found {count}")
    totals = np.array([sum(counts[kind] for counts in artists.values()) for kind in TYPES])
    sizes = np.zeros((FOLDS, len(TYPES)))
    assignments = {}
    shares = {
        artist: np.array([counts[kind] for kind in TYPES]) / totals
        for artist, counts in artists.items()
    }
    for artist in sorted(shares, key=lambda name: (-shares[name].sum(), name)):
        share = shares[artist]
        # Pick the fold with the smallest increase in squared imbalance.
        fold = int(np.argmin(sizes @ share))
        sizes[fold] += share
        assignments[artist] = fold
    if np.any(sizes == 0):
        raise ValueError("Some folds lack a type; add more labeled artists for that type")
    return assignments


def load_encoder(weights):
    digest = hashlib.sha256()
    with weights.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    if digest.hexdigest() != WEIGHTS_SHA256:
        raise ValueError("BEATs checkpoint does not match the restoration model")
    checkpoint = torch.load(weights, map_location="cpu", weights_only=True)
    model = BEATs(BEATsConfig(checkpoint["cfg"]))
    model.load_state_dict(checkpoint["model"])
    model.predictor = None
    return model.eval()


def read_clip(path, start):
    result = subprocess.run(
        ["ffmpeg", "-nostdin", "-v", "error", "-protocol_whitelist", "file,pipe",
         "-ss", str(start), "-i", str(path),
         "-t", str(CLIP_SECONDS), "-vn", "-ac", "1", "-ar", str(SAMPLE_RATE), "-f", "f32le", "-"],
        capture_output=True, check=True, timeout=30,
    )
    samples = np.frombuffer(result.stdout, dtype="<f4").copy()
    if samples.size < SAMPLE_RATE * CLIP_SECONDS:
        return None
    samples = np.nan_to_num(samples, nan=0.0, posinf=0.0, neginf=0.0)
    if np.mean(samples ** 2) < 1e-8:
        return None
    return torch.from_numpy(samples)


def rhythm_features(waveform):
    # Onset periodicity at 100 frames/s, across low, middle and high bands.
    bands = torchaudio.compliance.kaldi.fbank(
        waveform.unsqueeze(0) * 32768, num_mel_bins=24, sample_frequency=SAMPLE_RATE
    ).numpy()
    flux = np.maximum(0, np.diff(bands, axis=0)).reshape(-1, 3, 8).mean(axis=-1)
    flux -= flux.mean(axis=0)
    correlation = np.fft.irfft(np.abs(np.fft.rfft(flux, n=2048, axis=0)) ** 2, axis=0)
    return (correlation[10:201:3] / np.maximum(correlation[:1], 1e-8)).ravel()


@torch.inference_mode()
def extract_features(path, model):
    clips = [clip for offset in CLIP_OFFSETS if (clip := read_clip(path, offset)) is not None]
    if not clips:
        clip = read_clip(path, 0)
        if clip is None:
            raise ValueError("no usable audio excerpt")
        clips = [clip]
    frames, _ = model.extract_features(torch.stack(clips))
    timbre = frames.mean(dim=(0, 1)).numpy()
    rhythm = np.mean([rhythm_features(clip) for clip in clips], axis=0)
    # The value 0.1 keeps a weak/silent band from dominating the rhythm block.
    rhythm /= max(0.1, np.linalg.norm(rhythm))
    timbre /= max(1e-8, np.linalg.norm(timbre))
    return np.concatenate([timbre, rhythm])


def features_for_tracks(tracks, weights, cache):
    if cache:
        cache.mkdir(parents=True, exist_ok=True)
    model = None
    script_digest = hashlib.sha256(Path(__file__).read_bytes()).digest()
    for index, track in enumerate(tracks, 1):
        stat = track.path.stat()
        identity = f"{track.path}\0{stat.st_size}\0{stat.st_mtime_ns}".encode()
        key = hashlib.sha256(script_digest + identity).hexdigest()
        entry = cache / f"{key}.npy" if cache else None
        if entry and entry.is_file():
            vector = np.load(entry, allow_pickle=False)
        else:
            if model is None:
                model = load_encoder(weights)
            try:
                vector = extract_features(track.path, model)
                if not np.isfinite(vector).all():
                    raise ValueError("non-finite audio features")
            except (ValueError, subprocess.SubprocessError) as error:
                print(f"Skipped {track.path}: {error}", file=sys.stderr)
                continue
            if entry:
                with tempfile.NamedTemporaryFile(dir=cache, suffix=".npy", delete=False) as stream:
                    temporary = Path(stream.name)
                    np.save(stream, vector, allow_pickle=False)
                try:
                    temporary.replace(entry)
                finally:
                    temporary.unlink(missing_ok=True)
        if index % 20 == 0:
            print(f"Audio: {index}/{len(tracks)}", file=sys.stderr, flush=True)
        yield track, vector


def predict(training, labels, test):
    # Class-balanced ridge regression on frozen audio embeddings and rhythm.
    targets = np.eye(len(TYPES))[labels]
    weights = np.sqrt(len(labels) / (len(TYPES) * targets.sum(axis=0)[labels]))
    mean = np.average(training, axis=0, weights=weights ** 2)
    train = (training - mean) * weights[:, None]
    targets = (targets - 1 / len(TYPES)) * weights[:, None]
    gram = np.einsum("if,jf->ij", train, train)
    gram.flat[::len(train) + 1] += 0.1
    dual = np.linalg.solve(gram, targets)
    coefficients = np.einsum("if,ic->fc", train, dual)
    scores = np.einsum("if,fc->ic", test - mean, coefficients)
    if not np.isfinite(scores).all():
        raise ValueError("classifier produced non-finite scores")
    order = np.argsort(scores, axis=1)
    best, second = order[:, -1], order[:, -2]
    rows = np.arange(len(test))
    return best, scores[rows, best] - scores[rows, second]


def evaluate(features, assignments):
    tracks, vectors = zip(*features)
    vectors = np.stack(vectors)
    actual = np.array([TYPES.index(t.kind) if t.kind in TYPES else -1 for t in tracks])
    folds = np.array([assignments.get(t.artist, -1) for t in tracks])
    predictions, margins = np.empty(len(tracks), dtype=int), np.empty(len(tracks))
    for fold in range(FOLDS):
        train = (folds != fold) & (actual >= 0)
        test = folds == fold
        if fold == 0:
            # Artists with only out-of-scope examples were never used in training.
            test |= folds == -1
        predictions[test], margins[test] = predict(vectors[train], actual[train], vectors[test])

    def rate(value, base):
        return f"{value}/{base} ({value / base:.0%})" if base else "—"

    print("\nActual → predicted     Tango    Vals Milonga     Neo")
    for index, label in enumerate((*TYPES, OUTSIDE)):
        subset = actual == (index if label != OUTSIDE else -1)
        print(f"{label:21}" + "".join(f"{sum(predictions[subset] == i):8d}" for i in range(len(TYPES))))
    print("\nMargin  Coverage (in scope)  Correct among suggestions  Outside suggestions")
    in_scope = actual >= 0
    for threshold in (0, 0.10, 0.20, 0.30, 0.40, 0.50):
        accepted = margins >= threshold
        suggested = accepted & in_scope
        correct = suggested & (actual == predictions)
        print(f"{threshold:6.2f}  {rate(sum(suggested), sum(in_scope)):19}  "
              f"{rate(sum(correct), sum(suggested)):25}  {rate(sum(accepted & ~in_scope), sum(~in_scope))}")
    print("\nLabeled artists: " + ", ".join(
        f"{kind} {len({track.artist for track in tracks if track.kind == kind})}"
        for kind in (*TYPES, OUTSIDE)
    ))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--db", type=Path, required=True, help="Tandas Libre SQLite catalog (read-only)")
    parser.add_argument("--weights", type=Path, required=True, help="local beats.pt from restoration")
    parser.add_argument("--labels", type=Path, help="TSV with reviewed file, artist and type overrides")
    parser.add_argument("--exclude-orchestra", action="append", default=[], help="ignore unreviewed catalog labels for this orchestra")
    parser.add_argument("--per-artist-type", type=int, default=6, help="max sampled tracks per artist and type")
    parser.add_argument("--cache", type=Path, help="store local derived features to speed up repeat runs")
    args = parser.parse_args()
    if args.per_artist_type < 1:
        parser.error("--per-artist-type must be positive")
    torch.set_num_threads(min(4, os.cpu_count() or 1))
    try:
        excluded = {artist.casefold() for artist in args.exclude_orchestra}
        tracks = tracks_from_catalog(args.db, excluded)
        if args.labels:
            tracks.update(tracks_from_manifest(args.labels))
        sample = sample_tracks(tracks.values(), args.per_artist_type)
        split_artists(sample)  # Fail before running BEATs if a class lacks artists.
        print(f"Analyzing {len(sample)} tracks locally", file=sys.stderr, flush=True)
        features = list(features_for_tracks(sample, args.weights, args.cache))
        assignments = split_artists(track for track, _ in features)
        evaluate(features, assignments)
    except (OSError, sqlite3.Error, ValueError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
