import argparse
import csv
import re
import sqlite3
import unicodedata
from collections import defaultdict
from contextlib import closing
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
DANCE_TYPES = {"Tango", "Vals", "Milonga"}
TRACK_ID_OFFSET = 1_000_000


def title_key(title):
    letters = "".join(
        char for char in unicodedata.normalize("NFD", title.casefold())
        if not unicodedata.combining(char)
    )
    return " ".join(re.findall(r"[^\W_]+", letters))


def resolve_type(track, classic_types):
    style = track["type"]
    if style in DANCE_TYPES or style == "Neo":
        return style, "source"
    if style == "review":
        return None, track["note"]
    if style != "auto":
        raise ValueError(f"{track['title']}: unexpected type {style!r}")

    title = track["title"].removesuffix(" (Live)")
    key = title_key(title)
    matches = classic_types.get(key, set())
    if len(matches) == 1 and matches <= DANCE_TYPES:
        return next(iter(matches)), "classic title"

    keywords = set(key.split())
    vals = bool(keywords & {"vals", "waltz", "valse"})
    tango = "tango" in keywords
    if vals != tango:
        return ("Vals" if vals else "Tango"), "title keyword"
    return None, "no unambiguous supported type"


def reference_id(db, table, name):
    row = db.execute(
        f"SELECT id FROM {table} WHERE trim(name) = ? COLLATE NOCASE", (name,)
    ).fetchone()
    if row:
        return row[0]
    return db.execute(f"INSERT INTO {table}(name) VALUES (?)", (name,)).lastrowid


def seed_track(db, track_id, track, style):
    orchestra_id = reference_id(db, "orchestras", track["orchestra"])
    type_id = db.execute("SELECT id FROM musical_types WHERE name = ?", (style,)).fetchone()[0]
    values = (track["title"], track["date"] or None, type_id, orchestra_id)
    existing = db.execute(
        "SELECT title, date, musical_type_id, primary_orchestra_id FROM builtin_tracks WHERE id = ?",
        (track_id,),
    ).fetchone()
    if existing is None:
        db.execute(
            """INSERT INTO builtin_tracks (id, title, date, musical_type_id, primary_orchestra_id)
               VALUES (?, ?, ?, ?, ?)""",
            (track_id, *values),
        )
        db.execute("INSERT INTO track_orchestras VALUES (?, ?)", (track_id, orchestra_id))
    elif existing != values:
        raise ValueError(f"Track ID {track_id} is already assigned to {existing[0]!r}")

    for singer in filter(None, map(str.strip, track["singers"].split(";"))):
        singer_id = reference_id(db, "singers", singer)
        db.execute("INSERT INTO track_singers VALUES (?, ?) ON CONFLICT DO NOTHING", (track_id, singer_id))


def main():
    parser = argparse.ArgumentParser(description="Review and seed sourced tango discographies.")
    parser.add_argument("--database", type=Path, default=ROOT / "tandalibredb.sqlite")
    parser.add_argument("--apply", action="store_true", help="Update the shipped SQLite database")
    parser.add_argument("manifests", type=Path, nargs="*")
    args = parser.parse_args()
    manifests = args.manifests or sorted((ROOT / "assets/builtin-tracks").glob("*.tsv"))
    with (ROOT / "discography/classics/artists.tsv").open(encoding="utf-8", newline="") as file:
        classics = {row["orchestra"] for row in csv.DictReader(file, delimiter="\t")}
    mode = "rw" if args.apply else "ro"

    with closing(sqlite3.connect(f"{args.database.resolve().as_uri()}?mode={mode}", uri=True)) as db, db:
        db.execute("PRAGMA foreign_keys = ON")
        if args.apply:
            db.execute("BEGIN IMMEDIATE")
        classic_types = defaultdict(set)
        for title, style in db.execute(
            """SELECT t.title, m.name FROM builtin_tracks t JOIN musical_types m ON m.id = t.musical_type_id
               WHERE t.id < -2000000 AND NOT t.is_cortina
                 AND t.date < '2000' AND t.title IS NOT NULL"""
        ):
            classic_types[title_key(title)].add(style)

        seen = set()
        approved = 0
        pending = 0
        for manifest in manifests:
            with manifest.open(encoding="utf-8", newline="") as file:
                for track in csv.DictReader(file, delimiter="\t"):
                    if track["orchestra"] in classics:
                        continue
                    manifest_id = int(track["id"])
                    if manifest_id >= 0 or manifest_id in seen:
                        raise ValueError(f"{manifest}: expected a unique negative track ID, got {manifest_id}")
                    seen.add(manifest_id)
                    track_id = manifest_id - TRACK_ID_OFFSET
                    style, reason = resolve_type(track, classic_types)
                    if style is None:
                        pending += 1
                        print(f"REVIEW\t{track['orchestra']}\t{track['release']}\t{track['title']}\t{reason}")
                        if args.apply and db.execute("SELECT 1 FROM builtin_tracks WHERE id = ?", (track_id,)).fetchone():
                            raise ValueError(f"Published track {track_id} cannot be moved to review by an additive import")
                        continue
                    approved += 1
                    print(f"{style}\t{track['orchestra']}\t{track['release']}\t{track['title']}\t{reason}")
                    if args.apply:
                        seed_track(db, track_id, track, style)
        print(f"{approved} approved, {pending} pending review")


if __name__ == "__main__":
    main()
