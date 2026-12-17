"""Sign a successful installer run locally, stage it, then publish after testing."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from release import ROOT, notes, version_key

REPO = "fgrx/tandaslibre"
PUBLIC = ROOT / "releases/tandaslibre.pub"
SECRET = Path.home() / ".minisign/tandaslibre.key"
TARGETS = {
    "macos-arm64": ("dmg", "zip"),
    "macos-x86_64": ("dmg", "zip"),
    "windows-x64": ("exe",),
    "linux-x86_64": ("AppImage",),
    "linux-amd64": ("deb",),
}


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def require(condition, message):
    if not condition:
        raise ValueError(message)


def manifest(directory, version, commit):
    assets = []
    for target, formats in TARGETS.items():
        for fmt in formats:
            path = directory / f"Tandas-Libre-{version}-{target}.{fmt}"
            require(path.is_file() and not path.is_symlink() and path.stat().st_size,
                    f"Fichier absent ou vide : {path.name}")
            digest = hashlib.sha256()
            with path.open("rb") as stream:
                for block in iter(lambda: stream.read(1024 * 1024), b""):
                    digest.update(block)
            assets.append(dict(name=path.name, target=target, format=fmt,
                               size=path.stat().st_size, sha256=digest.hexdigest()))
    return dict(schema=1, type="application", version=version, commit=commit,
                channel="stable" if version_key(version)[3] else "beta",
                notes=json.loads((ROOT / "releases" / f"{version}.json").read_text(encoding="utf-8")),
                assets=assets)


def verify(directory, version, commit):
    path = directory / "manifest.json"
    subprocess.run(["minisign", "-V", "-p", PUBLIC, "-m", path], check=True)
    data = manifest(directory, version, commit)
    require(json.loads(path.read_text(encoding="utf-8")) == data,
            "Le manifeste signé ne correspond pas aux fichiers, au commit ou aux notes.")
    names = {a["name"] for a in data["assets"]} | {path.name, path.name + ".minisig"}
    require({p.name for p in directory.iterdir()} == names, "Contenu du dossier inattendu.")
    return names


def draft(run_id, version, commit, body):
    run = json.loads(output("gh", "api", f"repos/{REPO}/actions/runs/{run_id}"))
    require(run["path"] == ".github/workflows/installers.yml"
            and run["event"] == "workflow_dispatch" and run["head_branch"] == "main"
            and run["head_repository"]["full_name"] == REPO
            and run["head_sha"] == commit and run["conclusion"] == "success",
            "Ce build doit avoir réussi sur le commit courant de main.")
    directory = ROOT / "dist" / f"run-{run_id}"
    directory.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=directory.parent) as tmp:
        subprocess.run(["gh", "run", "download", str(run_id), "-R", REPO,
                        "--pattern", "package-*", "--dir", tmp], check=True)
        downloaded = list(Path(tmp).glob("package-*/Tandas-Libre-*"))
        expected = {f"Tandas-Libre-{version}-{t}.{f}" for t, formats in TARGETS.items() for f in formats}
        require(len(downloaded) == len(expected) and {p.name for p in downloaded} == expected,
                "Les quatre compilations doivent fournir les sept fichiers attendus.")
        for file in downloaded:
            file.replace(directory / file.name)
    (directory / f"Tandas-Libre-{version}-linux-x86_64.AppImage").chmod(0o755)
    path = directory / "manifest.json"
    data = manifest(directory, version, commit)
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    subprocess.run(["minisign", "-S", "-s", SECRET, "-p", PUBLIC, "-m", path], check=True)
    files = verify(directory, version, commit)
    flags = ["--prerelease"] if data["channel"] == "beta" else []
    subprocess.run(["gh", "release", "create", f"v{version}", "-R", REPO,
                    "--draft", "--target", commit, "--title", f"Tandas Libre {version}",
                    "--notes-file", "-", *flags, *(directory / f for f in sorted(files))],
                   input=body, text=True, check=True)
    print(f"Fichiers à tester : {directory}")


def publish(version, commit, body):
    tag = f"v{version}"
    fields = "tagName,isDraft,isPrerelease,targetCommitish,assets,body"
    info = json.loads(output("gh", "release", "view", tag, "-R", REPO, "--json", fields))
    stable = version_key(version)[3]
    require(info["tagName"] == tag and info["isDraft"] and info["isPrerelease"] != stable
            and info["targetCommitish"] == commit and info["body"].splitlines() == body.splitlines(),
            "Le brouillon ne correspond pas au commit, au canal ou aux notes.")
    with tempfile.TemporaryDirectory() as tmp:
        subprocess.run(["gh", "release", "download", tag, "-R", REPO, "--dir", tmp], check=True)
        names = verify(Path(tmp), version, commit)
        require(names == {a["name"] for a in info["assets"]}, "Fichiers distants inattendus.")
    require(not output("git", "ls-remote", f"https://github.com/{REPO}.git", f"refs/tags/{tag}"),
            "Ce tag existe déjà sur GitHub.")
    require(input(f"Après vos tests, tapez {tag} pour publier : ") == tag, "Publication annulée.")
    subprocess.run(["gh", "release", "edit", tag, "-R", REPO, "--draft=false",
                    f"--latest={str(stable).lower()}"], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    commands.add_parser("draft").add_argument("run_id", type=int)
    commands.add_parser("publish")
    args = parser.parse_args()
    os.chdir(ROOT)
    commit = output("git", "rev-parse", "HEAD")
    version = json.loads(output(sys.executable, "scripts/release.py", "status"))["version"]
    require((ROOT / "releases" / f"{version}.json").is_file(),
            f"Publication bloquée : préparez les notes releases/{version}.json.")
    body = notes(version)
    for filename in ["Cargo.toml", "Cargo.lock", "releases/tandaslibre.pub", f"releases/{version}.json"]:
        require(output("git", "rev-parse", f"HEAD:{filename}") == output("git", "hash-object", filename),
                f"Fichier différent du commit : {filename}")
    if args.action == "draft":
        draft(args.run_id, version, commit, body)
    else:
        publish(version, commit, body)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
