"""Build a standalone classic catalogue preview and a row-by-row import plan."""
import argparse
import csv
import runpy
import sqlite3
from collections import Counter, defaultdict
from contextlib import closing
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
DATA = ROOT / "discography/classics"
review = runpy.run_path(str(ROOT / "scripts/review-classics.py"))
load, key = review["load"], review["key"]
classics = runpy.run_path(str(ROOT / "scripts/collect-classics.py"))["classics"]
OFFSET = 2_000_000  # Reserved for the pinned Tango Discographies CSV edition.
TYPES = {"Tango", "Vals", "Milonga", "Foxtrot"}


def matrix_key(row):
    return row["orchestra"], key(row["title"]), row["label"], row["matrix"]


def reason(row, decisions, disputed, repeated):
    if not (row["title"] and row["date"] and row["type"]
            and row["vocal_status"] in ("vocal", "instrumental")):
        return "incomplete"
    if row["recording_id"] in repeated:
        return "repeated_id"
    if row["matrix"] and matrix_key(row) in disputed:
        return "disputed_matrix"
    decision = decisions.get(row["csv_row"], row["comparison"])
    if decision not in {"unmatched", "partial", "agreement", "confirmed_alias", "distinct_matrices"}:
        return decision
    if decision == "distinct_matrices" and not any(c.isdigit() for c in row["matrix"]):
        return "check_matrix"
    singers = row["singers"].split(";")
    if len(singers) > 1 and any(" " not in s and s != "Charlo" for s in singers):
        return "short_credit"
    return "ready"


def selection():
    rows = load("catalog.tsv")
    names = set(classics())
    if not rows or any(r["orchestra"] not in names for r in rows):
        raise ValueError("Unexpected orchestra in catalogue")
    decisions = {r["csv_row"]: r["review"] for r in load("review.tsv")}
    counts = Counter(r["recording_id"] for r in rows)
    repeated = {ident for ident, n in counts.items() if n > 1}
    disputed = {matrix_key(r) for r in rows if decisions.get(r["csv_row"]) == "voice_conflict"}
    for row in rows:
        status = reason(row, decisions, disputed, repeated)
        row["status"] = status
        row["track_id"] = -OFFSET - int(row["csv_row"]) if status == "ready" else None
    return rows


def populate(db, rows):
    db.execute("PRAGMA foreign_keys=ON")
    db.execute("BEGIN IMMEDIATE")
    # Rebuild only this edition in the preview copy, never in the input database.
    published = {int(r["track_id"]) for r in load("import-plan.tsv") if r["track_id"]}
    existing = {ident for ident, in db.execute("SELECT id FROM builtin_tracks WHERE id < ?", (-OFFSET,))}
    if existing - published:
        raise ValueError("Unexpected classic recording IDs in the source database")
    db.execute("DELETE FROM builtin_tracks WHERE id < ?", (-OFFSET,))
    orchestras = {name: ident for ident, name in db.execute("SELECT id,name FROM orchestras")}
    types = {name: ident for ident, name in db.execute("SELECT id,name FROM musical_types")}
    singers = defaultdict(list)
    for ident, name in db.execute("SELECT id,name FROM singers"):
        singers[key(name)].append((name.strip(), ident))
    for row in rows:
        ident = row["track_id"]
        if ident is None:
            continue
        orchestra = orchestras[row["orchestra"]]
        genre = row["type"]
        style = "Foxtrot" if genre == "Fox-trot" else genre if genre in TYPES else "Other"
        db.execute(
            """INSERT INTO builtin_tracks
               (id,title,date,musical_type_id,primary_orchestra_id,genre,instrumental_override)
               VALUES (?,?,?,?,?,?,?)""",
            (ident, row["title"], row["date"], types[style], orchestra, genre,
             int(row["vocal_status"] == "instrumental")),
        )
        db.execute("INSERT INTO track_orchestras(track_id,orchestra_id) VALUES (?,?)", (ident, orchestra))
        for singer in filter(None, row["singers"].split(";")):
            options = singers[key(singer)]
            singer_id = next((i for n, i in options if n.casefold() == singer.casefold()), None)
            if singer_id is None and len(options) == 1:
                singer_id = options[0][1]
            if singer_id is None:
                singer_id = db.execute("INSERT INTO singers(name) VALUES (?)", (singer,)).lastrowid
                options.append((singer, singer_id))
            db.execute("INSERT INTO track_singers(track_id,singer_id) VALUES (?,?)", (ident, singer_id))
    if db.execute("PRAGMA foreign_key_check").fetchone() or db.execute("PRAGMA integrity_check").fetchall() != [("ok",)]:
        raise ValueError("Invalid preview database")


def prepare(path):
    rows = selection()
    path.parent.mkdir(parents=True, exist_ok=True)
    source = (ROOT / "tandalibredb.sqlite").as_uri() + "?mode=ro"
    with closing(sqlite3.connect(source, uri=True)) as original:
        existing = {n for n, in original.execute(
            """SELECT DISTINCT name FROM orchestras JOIN builtin_tracks ON primary_orchestra_id=orchestras.id
               WHERE builtin_tracks.id >= ?""", (-OFFSET,)
        )}
        if existing.intersection(classics()):
            raise ValueError("Source database contains legacy classic recordings")
        # Never overwrite the shipped database or a previous preview.
        path.touch(exist_ok=False)
        try:
            with closing(sqlite3.connect(path)) as db, db:
                original.backup(db)
                populate(db, rows)
        except BaseException:
            path.unlink(missing_ok=True)
            raise
    with (DATA / "import-plan.tsv").open("w", encoding="utf-8", newline="") as stream:
        fields = ["csv_row", "recording_id", "track_id", "status"]
        writer = csv.DictWriter(stream, fieldnames=fields, extrasaction="ignore", delimiter="\t", lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)
    print(path, Counter(r["status"] for r in rows))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("preview", type=Path)
    prepare(parser.parse_args().preview)
