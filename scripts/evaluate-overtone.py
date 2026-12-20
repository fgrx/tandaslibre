"""Compare existing Tandas Libre restorations with Overtone Base locally."""

import argparse
import hashlib
import json
import random
from pathlib import Path
import shlex
import sqlite3
import subprocess
import sys
import tempfile
import time

import numpy as np
import pyloudnorm
from scipy import signal
import soundfile as sf


RATE = 48000
SECONDS = 20
VERSIONS = ("Original", "Restauré", "Restauré + Overtone")
ORDER_VERSIONS = ("Original", "Fidèle", "Fidèle puis Overtone", "Overtone seul",
                  "Overtone puis Fidèle")
TEST_VERSIONS = ("Original", "Overtone 2 étapes", "Overtone 8 étapes",
                 "2 étapes · effet ×3", "8 étapes · effet ×3",
                 "2 étapes · différence isolée", "8 étapes · différence isolée")
METER = pyloudnorm.Meter(RATE)


def version_labels(track):
    if track.get("milonga"):
        from milonga import LABELS
        return LABELS
    if track.get("test_steps"):
        return TEST_VERSIONS
    return ORDER_VERSIONS if track.get("compare_order") else VERSIONS


def decode(path):
    data = subprocess.check_output([
        "ffmpeg", "-nostdin", "-v", "error", "-ss", "29", "-i", path,
        "-map", "0:a:0", "-t", str(SECONDS + 2), "-ar", str(RATE),
        "-ac", "2", "-f", "f32le", "-",
    ])
    return np.frombuffer(data, dtype="<f4").reshape(-1, 2)


def aligned(original, restored):
    # Allow for encoder delays and trimmed leading silence in saved copies.
    n = RATE * SECONDS
    a = original[RATE:RATE + n]
    if len(a) < n or len(restored) < n:
        raise ValueError("Extrait trop court")
    x = a.mean(axis=1).astype(float)
    y = restored.mean(axis=1).astype(float)
    corr = signal.correlate(y, x, mode="valid", method="fft")
    offset = int(corr.argmax())
    score = corr[offset] / (np.linalg.norm(x) * np.linalg.norm(y[offset:offset+n]))
    if not score > 0.7:
        raise ValueError(f"Alignement incertain : {score:.2f}")
    return a, restored[offset:offset+n], offset - RATE


def match_levels(clips):
    levels = np.array([METER.integrated_loudness(c) for c in clips])
    peaks = np.array([np.max(np.abs(c)) for c in clips])
    if not np.isfinite(levels).all() or not np.isfinite(peaks).all():
        raise ValueError("Signal vide ou invalide")
    # Use a common lower target if any version would peak above -2 dBFS.
    target = min(-19, np.min(levels - 20 * np.log10(peaks) - 2))
    return [c * 10 ** ((target - level) / 20) for c, level in zip(clips, levels)]


def restore(binary, clip, both=False):
    with tempfile.TemporaryDirectory() as work:
        source = Path(work) / "in.wav"
        result = Path(work) / "out.wav"
        sf.write(source, clip, RATE, subtype="FLOAT")
        outputs = [result, Path(work) / "modern.wav"] if both else [result]
        subprocess.run([binary, source, *outputs], check=True)
        clips = []
        for path in outputs:
            audio, rate = sf.read(path, dtype="float32")
            if rate != RATE or audio.shape != clip.shape:
                raise ValueError(f"Durée ou format modifié : {audio.shape}, {rate}")
            clips.append(audio)
        return clips if both else clips[0]


def enhance(model, clip, steps=2):
    result = model.enhance(clip.T.copy(), steps=steps, seed=42).T
    if np.array_equal(clip[:, 0], clip[:, 1]):
        result[:] = result.mean(axis=1, keepdims=True)
    return result


def test_clips(original, two, eight):
    # Subtract at matched loudness so a simple gain change cancels out.
    ref, a, b = match_levels([original, two, eight])
    differences = [a - ref, b - ref]
    mixes = match_levels([ref, a, b, *(ref + 3 * d for d in differences)])
    for d in differences:
        level = METER.integrated_loudness(d)
        if not np.isfinite(level):
            raise ValueError("Différence trop faible pour une écoute isolée")
        gain = min(10 ** ((-26 - level) / 20), 0.45 / np.max(np.abs(d)))
        mixes.append(d * gain)
    return mixes


def load_model(args):
    from overtone import Overtone

    weights = args.models / "overtone-base.safetensors"
    config = weights.with_suffix(".json")
    for path, digest in [
        (weights, "bddbe8fb925fbce7f14025acc6b1fee1a866a19a753e3f6aa68e6af3ffba0ad2"),
        (config, "2d2d18fd1075040653c6bb2a017662f01e4a72bc1266f21fedb952806d600b42"),
    ]:
        if hashlib.sha256(path.read_bytes()).hexdigest() != digest:
            raise ValueError(f"Modèle inattendu : {path}")
    model = Overtone.from_local(weights, config, fp16=True)
    print(model.device, flush=True)
    return model


def render(args):
    if not args.milonga:
        model = load_model(args)
    args.output.mkdir(parents=True, exist_ok=False)
    tracks = []
    mode = dict(compare_order=bool(args.restore), test_steps=args.test_steps, milonga=bool(args.milonga))
    labels = version_labels(mode)
    with sqlite3.connect(args.db.resolve().as_uri() + "?mode=ro", uri=True) as db:
        for i, track_id in enumerate(args.ids, 1):
            row = db.execute("""
                SELECT t.date, o.name, t.title, t.file_path, t.restored_file_path
                FROM tracks t JOIN orchestras o ON o.id = t.primary_orchestra_id
                WHERE t.id = ? AND t.original_restored = 0 AND t.file_path != ''
            """, (track_id,)).fetchone()
            if not row or (labels == VERSIONS and not row[-1]):
                raise ValueError(f"Paire indisponible : {track_id}")
            date, artist, title, source, copy = row
            name = f"{i:02} · {date[:4] if date else '?'} · {artist} — {title}"
            print(name, flush=True)
            original = decode(source)
            if args.restore or args.test_steps or args.milonga:
                a = original[RATE:RATE * (SECONDS + 1)]
                if len(a) != RATE * SECONDS:
                    raise ValueError("Extrait trop court")
                delay = 0
                if args.restore:
                    b = restore(args.restore, a)
            else:
                a, b, delay = aligned(original, decode(copy))
            start = time.monotonic()
            details = {}
            if args.milonga:
                import milonga
                references = restore(args.milonga, a, both=True)
                clean, dance, details = milonga.process(a, int(date[:4]) if date else None)
                clips = match_levels([a, *references, clean, dance])
                elapsed = time.monotonic() - start
            elif args.test_steps:
                two = enhance(model, a)
                eight = enhance(model, a, steps=8)
                elapsed = time.monotonic() - start
                clips = test_clips(a, two, eight)
            else:
                versions = [a, b, enhance(model, b)]
                if args.restore:
                    versions.append(enhance(model, a))
                elapsed = time.monotonic() - start
                if args.restore:
                    versions.append(restore(args.restore, versions[3]))
                clips = match_levels(versions)
            folder = args.output / name.replace("/", "-").replace(":", "-")[:100]
            folder.mkdir()
            for j, (label, clip) in enumerate(zip(labels, clips, strict=True), 1):
                sf.write(folder / f"{j} {label}.wav", clip, RATE, subtype="PCM_24")
            tracks.append(dict(name=name, folder=folder.name, delay_samples=delay,
                               **mode, **details,
                               inference_seconds=round(elapsed, 2)))
            print(f"{elapsed:.2f} s, décalage corrigé : {delay} échantillons", flush=True)
    (args.output / "tracks.json").write_text(json.dumps(tracks, ensure_ascii=False, indent=2))
    for blind in ([False, True] if args.milonga else [False]):
        launcher = args.output / ("À l’aveugle.command" if blind else "Écouter.command")
        command = shlex.join([sys.executable, str(Path(__file__).resolve()), "--play"])
        option = " --blind" if blind else ""
        launcher.write_text(f'#!/bin/sh\nexec {command} "$(dirname "$0")"{option}\n')
        launcher.chmod(0o700)


def load_clips(folder, labels):
    clips = []
    for j, label in enumerate(labels, 1):
        path = folder / f"{j} {label}.wav"
        audio, rate = sf.read(path, dtype="float32")
        if rate != RATE or audio.shape != (RATE * SECONDS, 2):
            raise ValueError(f"Format ou durée incorrecte : {path}")
        clips.append(audio)
    return np.stack(clips)


def check_sync(clips):
    # Check the center of the excerpt, allowing a search range of +/- 100 ms.
    mid = clips.shape[1] // 2
    margin = RATE // 10
    start, stop = mid - RATE, mid + RATE
    ref = clips[0, start:stop].mean(axis=1)
    delays = []
    for clip in clips[1:]:
        window = clip[start-margin:stop+margin].mean(axis=1)
        corr = signal.correlate(window, ref, mode="valid", method="fft")
        delays.append(int(corr.argmax()) - margin)
    if max(map(abs, delays)) > RATE // 1000:
        raise ValueError(f"Décalage supérieur à 1 ms : {delays} échantillons")
    return max(map(abs, delays))


def check_effects(clips, levels):
    ref = clips[0].astype(float)
    rms = np.sqrt(np.mean(ref**2))
    for i, steps in enumerate((2, 8), 1):
        diff = clips[i] - ref
        isolated = clips[i + 4]
        boosted = clips[i + 2]
        if (levels[i + 4] > -25.9 or np.max(np.abs(isolated)) > 0.451
                or np.corrcoef(diff.ravel(), isolated.ravel())[0, 1] < 0.999
                or np.corrcoef((ref + 3 * diff).ravel(), boosted.ravel())[0, 1] < 0.99999):
            raise ValueError(f"Vérifier la différence à {steps} étapes")
        db = 20 * np.log10(np.sqrt(np.mean(diff**2)) / rms)
        print(f"  {steps} étapes : différence {db:.1f} dB par rapport à l’original, "
              f"écoute isolée {levels[i + 4]:.1f} LUFS")
    between = 20 * np.log10(np.sqrt(np.mean((clips[1] - clips[2])**2)) / rms)
    print(f"  Différence entre 2 et 8 étapes : {between:.1f} dB par rapport à l’original")


def verify(folder):
    tracks = json.loads((folder / "tracks.json").read_text())
    for track in tracks:
        labels = version_labels(track)
        clips = load_clips(folder / track["folder"], labels)
        levels = [METER.integrated_loudness(c) for c in clips]
        count = 5 if track.get("test_steps") else len(clips)
        spread = np.ptp(levels[:count])
        peak = np.max(np.abs(clips))
        distinct = len({hashlib.sha256(c).digest() for c in clips}) == len(clips)
        if not (spread < 0.1 and peak < 0.8 and distinct):
            raise ValueError(f"Vérifier {track['name']} : {levels}, crête {peak}")
        delay = check_sync(clips[:count])
        print(f"{track['name']} : écart {spread:.4f} LU, crête {20*np.log10(peak):.2f} dBFS, "
              f"décalage max. {delay} échantillons")
        if track.get("test_steps"):
            check_effects(clips, levels)
    if tracks[0].get("milonga"):
        return
    duration = sum(1 if version_labels(t) == VERSIONS else 2 for t in tracks) * SECONDS
    print(f"Overtone : {sum(t['inference_seconds'] for t in tracks):.2f} s "
          f"pour {duration} s traitées")


def play(folder, blind=False):
    import termios
    import tty
    import sounddevice as sd

    tracks = json.loads((folder / "tracks.json").read_text())
    labels = version_labels(tracks[0])
    if blind and not tracks[0].get("milonga"):
        raise ValueError("Écoute à l’aveugle réservée au comparateur Milonga")
    orders = [list(range(len(labels))) for _ in tracks]
    votes = {}
    if blind:
        rng = random.SystemRandom()
        for order in orders:
            order[1:] = rng.sample(order[1:], len(order) - 1)
    index, version, paused = 0, 1, False
    settings = termios.tcgetattr(sys.stdin)
    try:
        tty.setcbreak(sys.stdin.fileno())
        if tracks[0].get("milonga"):
            version = 0
        if blind:
            print("1 Original    2 à 5 Versions mélangées pour chaque piste")
            print("V : choisir la version en cours    R : révéler les noms    Q : bilan et sortie")
        else:
            for i, label in enumerate(labels, 1):
                print(f"{i}  {label}")
        if tracks[0].get("test_steps"):
            version = 0
            print("6 et 7 : différences amplifiées séparément. Garder le volume d’écoute habituel.")
        print("Espace : pause    N / P : suivant / précédent    Q : quitter")
        while True:
            track = tracks[index]
            print(f"\n{track['name']}")
            order = orders[index]
            clips = load_clips(folder / track["folder"], labels)[order]
            names = [labels[i] for i in order]
            revealed = not blind
            position, active = 0, version

            def callback(out, frames, timing, status):
                nonlocal position, active
                if paused:
                    out.fill(0)
                    return
                selected = version
                end = position + frames
                out[:] = clips[selected, position:end]
                if selected != active:
                    ramp = np.linspace(0, 1, frames)[:, None]
                    out[:] = out * ramp + clips[active, position:end] * (1 - ramp)
                    active = selected
                position = end % clips.shape[1]

            # 480 frames divides the 20-second loop exactly.
            with sd.OutputStream(samplerate=RATE, channels=2, blocksize=480, callback=callback):
                while True:
                    label = names[version] if revealed or version == 0 else "Version masquée"
                    choice = "  ✓" if votes.get(index) == version else ""
                    print("\r" + ("Pause · " if paused else "") + f"{version+1} {label}{choice}" + " " * 32,
                          end="", flush=True)
                    key = sys.stdin.read(1).lower()
                    if not key or key == "q":
                        return
                    if blind and key == "r":
                        revealed = True
                        print("\n" + "\n".join(f"{i}  {name}" for i, name in enumerate(names, 1)))
                    if blind and key == "v":
                        votes[index] = version
                    if key in "123456789" and int(key) <= len(labels):
                        version = int(key) - 1
                    if key == " ":
                        paused = not paused
                    if key in "np":
                        index = (index + (1 if key == "n" else -1)) % len(tracks)
                        break
    finally:
        termios.tcsetattr(sys.stdin, termios.TCSADRAIN, settings)
        print()
        if votes:
            from collections import Counter
            results = Counter()
            print("Préférences de cette écoute :")
            for i, v in sorted(votes.items()):
                name = labels[orders[i][v]]
                results[name] += 1
                print(f"{tracks[i]['name']} : {name}")
            for name, count in results.most_common():
                print(f"{name} : {count}/{len(votes)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--play", type=Path)
    parser.add_argument("--blind", action="store_true")
    parser.add_argument("--verify", type=Path)
    parser.add_argument("--db", type=Path)
    parser.add_argument("--models", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--restore", type=Path, help="Compare both orders with overtone-restore")
    mode.add_argument("--milonga", type=Path, help="Compare musical cleanup with current masters")
    mode.add_argument("--test-steps", action="store_true", help="Compare 2 and 8 steps and residuals")
    parser.add_argument("--output", type=Path)
    parser.add_argument("ids", nargs="*", type=int)
    args = parser.parse_args()
    if args.play:
        play(args.play, args.blind)
    elif args.verify:
        verify(args.verify)
    elif args.db and (args.models or args.milonga) and args.output and args.ids:
        render(args)
    else:
        parser.error("Provide --play DIRECTORY or --db FILE --models DIR --output NEW_DIR ID ...")
