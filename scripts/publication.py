"""Entrée de l'assistant OpenCode. Les lectures ne modifient ni Git ni GitHub."""

import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys

from distribute import REPO, output, require
from release import ROOT, notes, version_key

APP = re.compile(r"v(\d+\.\d+\.\d+(?:-beta\.[1-9]\d*)?)")
CATALOGUE = re.compile(r"catalogue-v(\d+\.\d+\.\d+)")


def releases():
    pages = json.loads(output("gh", "api", "--paginate", "--slurp",
                              f"repos/{REPO}/releases?per_page=100"))
    keys = ("tag_name", "draft", "prerelease", "id", "html_url", "target_commitish")
    return [{key: release[key] for key in keys} for page in pages for release in page]


def local():
    return json.loads(output(sys.executable, "scripts/release.py", "status"))


def runs(commit):
    return json.loads(output("gh", "run", "list", "-R", REPO, "--workflow", "installers.yml",
                             "--commit", commit, "--limit", "5", "--json",
                             "databaseId,headSha,status,conclusion,url"))


def status():
    current = local()
    commit = output("git", "rev-parse", "HEAD")
    history = releases()
    latest = {}
    for channel, matcher in (("stable", APP), ("beta", APP), ("catalogue", CATALOGUE)):
        candidates = []
        for item in history:
            match = matcher.fullmatch(item["tag_name"])
            if not match or item["draft"]:
                continue
            version = match.group(1)
            if channel != "catalogue" and (item["prerelease"] != (channel == "beta")
                                           or ("-beta." in version) != item["prerelease"]):
                continue
            candidates.append((version_key(version), item["tag_name"]))
        latest[channel] = max(candidates)[1] if candidates else None
    print(json.dumps({
        "application": current, "commit": commit, "dernieres_publications": latest,
        "brouillons": [r for r in history if r["draft"]],
        "compilations_du_commit": runs(commit),
        "notes_locales": sorted(str(p) for p in Path("releases").glob("*.json")),
        "git": output("git", "status", "--short", "--branch").splitlines(),
    }, ensure_ascii=False, indent=2))


def matching_draft(tag):
    require(APP.fullmatch(tag) or CATALOGUE.fullmatch(tag), "Tag incorrect.")
    found = [r for r in releases() if r["tag_name"] == tag]
    require(len(found) == 1 and found[0]["draft"], "Brouillon unique introuvable. Aucune action.")
    return found[0]


def start(tag, retry):
    app = APP.fullmatch(tag)
    catalogue = CATALOGUE.fullmatch(tag)
    require(app or catalogue, "Tag incorrect.")
    version = (app or catalogue).group(1)
    key = version_key(version)
    if app:
        require(local()["tag"] == tag, "Le tag demandé ne correspond pas à Cargo.toml.")
    else:
        require(2000 <= key[0] <= 9999 and 1 <= key[1] <= 12 and key[2] > 0,
                "Numéro de catalogue attendu : AAAA.M.N.")
    notes(version if app else f"catalogue-{version}")
    require(output("git", "branch", "--show-current") == "main", "Utilisez main.")
    require(not output("git", "status", "--porcelain"), "Validez les fichiers avant le lancement.")
    require(output("git", "remote", "get-url", "--push", "origin") in
            (f"https://github.com/{REPO}.git", f"git@github.com:{REPO}.git"), "Dépôt inattendu.")
    commit = output("git", "rev-parse", "HEAD")
    for release in releases():
        match = (APP if app else CATALOGUE).fullmatch(release["tag_name"])
        if match:
            require(not release["draft"], f"Brouillon en attente : {release['tag_name']}")
            require(version_key(match.group(1)) < key, "Cette version existe ou est trop ancienne.")
    require(not output("git", "ls-remote", "origin", f"refs/tags/{tag}"), "Tag déjà utilisé.")
    if app:
        previous = runs(commit)
        if previous and not retry:
            print("Compilation existante :", previous[0]["url"])
            return
        require(not previous or previous[0]["status"] == "completed", "Compilation déjà en cours.")
    subprocess.run(["cargo", "test", "--locked", *(["catalogue_update"] if catalogue else [])],
                   check=True)
    require(output("git", "rev-parse", "HEAD") == commit and not output("git", "status", "--porcelain"),
            "Les fichiers ont changé pendant les tests.")
    subprocess.run(["git", "push", "origin", f"{commit}:refs/heads/main"], check=True)
    require(output("gh", "api", f"repos/{REPO}/commits/main", "--jq", ".sha") == commit,
            "Le commit distant ne correspond pas au commit testé.")
    if app:
        subprocess.run(["gh", "workflow", "run", "installers.yml", "-R", REPO, "--ref", "main"], check=True)
    else:
        print(f"Signature locale : python3 scripts/catalogue.py draft {version}")


def main():
    os.chdir(ROOT)
    if not shutil.which("cargo"):
        os.environ["PATH"] = str(Path.home() / ".cargo/bin") + os.pathsep + os.environ["PATH"]
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="action", required=True)
    commands.add_parser("status")
    launch = commands.add_parser("start")
    launch.add_argument("tag")
    launch.add_argument("--retry", action="store_true")
    for action in ("cancel", "publish"):
        command = commands.add_parser(action)
        command.add_argument("tag")
        command.add_argument("--confirm", required=True, help="Identifiant numérique du brouillon", type=int)
    args = parser.parse_args()
    if args.action == "status":
        return status()
    if args.action == "start":
        return start(args.tag, args.retry)
    draft = matching_draft(args.tag)
    require(draft["id"] == args.confirm, "Le brouillon a changé.")
    if args.action == "cancel":
        subprocess.run(["gh", "api", "--method", "DELETE",
                        f"repos/{REPO}/releases/{draft['id']}"], check=True)
        return
    require(draft["target_commitish"] == output("git", "rev-parse", "HEAD"),
            "Revenez au commit testé dans un répertoire propre.")
    require(not output("git", "status", "--porcelain"), "Des modifications locales sont en cours.")
    if APP.fullmatch(args.tag):
        require(local()["tag"] == args.tag, "La version locale a changé.")
        command = ["scripts/distribute.py", "publish"]
    else:
        command = ["scripts/catalogue.py", "publish", args.tag.removeprefix("catalogue-v")]
    subprocess.run([sys.executable, *command], input=args.tag + "\n", text=True, check=True)
    result = json.loads(output("gh", "api", f"repos/{REPO}/releases/{draft['id']}"))
    require(not result["draft"] and result["tag_name"] == args.tag, "Publication à vérifier sur GitHub.")
    print(result["html_url"])


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
