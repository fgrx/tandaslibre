"""Export, sign and stage an independent Discover catalogue release."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from distribute import PUBLIC, REPO, SECRET, output, require
from release import ROOT, notes, version_key


def export(directory, version, minimum):
    version_key(minimum)
    path = directory / f"catalogue-{minimum}.json"
    subprocess.run(["cargo", "run", "--locked", "--quiet", "--", "--export-catalogue",
                    version, minimum, path], check=True)
    return path


def verify(path, version):
    subprocess.run(["minisign", "-V", "-p", PUBLIC, "-m", path], check=True)
    data = json.loads(path.read_bytes())
    require(data["kind"] == "catalogue" and data["schema"] == 1
            and data["version"] == version and path.name == f'catalogue-{data["minimum"]}.json',
            "Paquet incompatible avec la version demandée.")
    return data["minimum"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["export", "draft", "publish"])
    parser.add_argument("version", help="AAAA.M.N, par exemple 2026.12.1")
    parser.add_argument("--minimum", default="0.2.0-beta.1")
    args = parser.parse_args()
    os.chdir(ROOT)
    version = args.version
    year, month, number, stable, _ = version_key(version)
    require(stable and 2000 <= year <= 9999 and 1 <= month <= 12 and number > 0,
            "Version attendue : AAAA.M.N")
    tag = f"catalogue-v{version}"
    if args.action == "export":
        folder = ROOT / "dist" / tag
        folder.mkdir(parents=True, exist_ok=True)
        print(export(folder, version, args.minimum))
        return
    require(not output("git", "status", "--porcelain"), "Validez les modifications avant publication.")
    commit = output("git", "rev-parse", "HEAD")
    body = notes(f"catalogue-{version}")
    with tempfile.TemporaryDirectory() as tmp:
        directory = Path(tmp)
        if args.action == "draft":
            path = export(directory, version, args.minimum)
            subprocess.run(["minisign", "-S", "-s", SECRET, "-p", PUBLIC, "-m", path], check=True)
            verify(path, version)
            subprocess.run(["gh", "release", "create", tag, "-R", REPO, "--draft", "--prerelease",
                            "--target", commit, "--title", f"Catalogue · {version}",
                            "--notes-file", "-", path, str(path) + ".minisig"],
                           input=body, text=True, check=True)
            return
        info = json.loads(output("gh", "release", "view", tag, "-R", REPO, "--json",
                                 "isDraft,isPrerelease,targetCommitish,body"))
        require(info["isDraft"] and info["isPrerelease"] and info["targetCommitish"] == commit
                and info["body"].splitlines() == body.splitlines(), "Brouillon différent du commit local.")
        subprocess.run(["gh", "release", "download", tag, "-R", REPO, "--dir", directory], check=True)
        files = list(directory.glob("catalogue-*.json"))
        require(len(files) == 1 and len(list(directory.iterdir())) == 2, "Fichiers inattendus.")
        minimum = verify(files[0], version)
        check = directory / "check"
        check.mkdir()
        require(export(check, version, minimum).read_bytes() == files[0].read_bytes(),
                "Les données signées diffèrent du catalogue local.")
        require(input(f"Tapez {tag} pour publier : ") == tag, "Publication annulée.")
        subprocess.run(["gh", "release", "edit", tag, "-R", REPO,
                        "--prerelease", "--latest=false", "--draft=false"], check=True)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
