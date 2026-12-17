"""Prepare or inspect a local Tandas Libre release. Never commit or publish."""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
LANGUAGES = {"fr": "Français", "en": "English", "es": "Español"}
NUMBER = r"(0|[1-9][0-9]*)"


def version_key(version):
    match = re.fullmatch(rf"{NUMBER}\.{NUMBER}\.{NUMBER}(?:-beta\.([1-9][0-9]*))?", version)
    if not match:
        raise ValueError(f"Version invalide : {version} (attendu : X.Y.Z ou X.Y.Z-beta.N)")
    major, minor, patch, beta = match.groups()
    return int(major), int(minor), int(patch), beta is None, int(beta or 0)


def notes(version):
    path = ROOT / "releases" / f"{version}.json"
    data = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(data, dict) or data.keys() != LANGUAGES.keys():
        raise ValueError(f"{path} doit contenir exactement fr, en et es")
    sections = []
    for lang, name in LANGUAGES.items():
        items = data[lang]
        if not isinstance(items, list) or not items or not all(
            isinstance(item, str) and item.strip() for item in items
        ):
            raise ValueError(f"Liste de nouveautés invalide : {lang}")
        sections.append(f"## {name}\n\n" + "\n".join(f"- {item.strip()}" for item in items))
    return "\n\n".join(sections) + "\n\n[Ko-fi](https://ko-fi.com/fabiengrignoux)"


def prepare(current, version):
    if version_key(version) <= version_key(current):
        raise ValueError(f"La version doit être supérieure à {current}")
    body = notes(version)
    manifest, lock = ROOT / "Cargo.toml", ROOT / "Cargo.lock"
    original, locked = manifest.read_bytes(), lock.read_bytes()
    line = f'version = "{current}"'.encode()
    if line not in original.splitlines():
        raise ValueError("Version du paquet introuvable dans Cargo.toml")
    try:
        manifest.write_bytes(original.replace(line, f'version = "{version}"'.encode(), 1))
        subprocess.run(["cargo", "check", "--offline"], check=True)
        subprocess.run(["cargo", "check", "--locked"], check=True)
    except BaseException:
        manifest.write_bytes(original)
        lock.write_bytes(locked)
        raise
    print(body)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["status", "notes", "prepare"])
    parser.add_argument("version", nargs="?")
    args = parser.parse_args()
    os.chdir(ROOT)
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"]
    )
    current = json.loads(metadata)["packages"][0]["version"]
    if args.action == "prepare":
        if not args.version:
            parser.error("prepare nécessite un numéro de version")
        prepare(current, args.version)
    elif args.action == "notes":
        version = args.version or current
        version_key(version)
        print(notes(version))
    else:
        if args.version:
            parser.error("status utilise la version de Cargo.toml")
        channel = "stable" if version_key(current)[3] else "beta"
        print(json.dumps({"version": current, "tag": f"v{current}", "channel": channel}))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
