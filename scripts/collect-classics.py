"""Collect MusicBrainz core data into a review directory, outside the shipped catalog."""
import argparse
import csv
import hashlib
import json
import re
import sqlite3
import time
import unicodedata
import urllib.error
import urllib.parse
import urllib.request
from collections import Counter, defaultdict
from datetime import datetime
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
with (ROOT / "discography/classics/artists.tsv").open(encoding="utf-8", newline="") as stream:
    ARTISTS = {r["orchestra"]: r["mbid"] for r in csv.DictReader(stream, delimiter="\t")}


def classics():
    source = (ROOT / "src/reference_data.rs").read_text(encoding="utf-8")
    block = source.split("const MODERN_ORCHESTRAS:")[1].split("\n];")[0]
    modern = set(re.findall(r'\(\s*"([^"]+)"', block))
    with sqlite3.connect((ROOT / "tandalibredb.sqlite").as_uri() + "?mode=ro", uri=True) as db:
        names = {name for name, in db.execute("SELECT name FROM orchestras")}
    if not modern or not modern <= names or not ARTISTS.keys() <= names - modern:
        raise ValueError("Check orchestra names against src/reference_data.rs")
    return sorted(names - modern)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def fetch(path, artist, offset):
    if path.exists():
        return json.loads(path.read_text(encoding="utf-8"))
    query = urllib.parse.urlencode(dict(artist=artist, limit=100, offset=offset,
                                       inc="artist-credits artist-rels work-rels isrcs", fmt="json"))
    request = urllib.request.Request("https://musicbrainz.org/ws/2/recording?" + query,
                                     headers={"User-Agent": "TandaLibre/1.0 (discography research)"})
    for attempt in range(5):
        time.sleep(1.1 * 2**attempt)
        try:
            with urllib.request.build_opener(NoRedirect).open(request, timeout=30) as response:
                page = json.load(response)
            break
        except urllib.error.URLError as error:
            if attempt == 4 or getattr(error, "code", 503) not in (429, 500, 502, 503, 504):
                raise
    if page["recording-offset"] != offset or (page["recording-count"] and not page["recordings"]):
        raise ValueError(f"Unexpected page for {artist} at {offset}")
    tmp = path.with_suffix(".tmp")
    tmp.write_text(json.dumps(page, ensure_ascii=False), encoding="utf-8")
    tmp.replace(path)
    return page


def recording(name, row):
    performances = [link for link in row["relations"] if link["type"] == "performance"]
    dates = {link["begin"] for link in performances if link["begin"]}
    ranges = any(link["end"] and link["end"] != link["begin"] for link in performances)
    date = next(iter(dates)) if len(dates) == 1 and not ranges else ""
    links = [link for link in row["relations"] if link["type"] == "vocal"]
    singers = sorted({link["artist"]["name"] for link in links})
    instrumental = any("instrumental" in link["attributes"] for link in performances)
    status = "unknown"
    if singers and instrumental:
        status = "conflict"
    elif singers:
        status = "vocal"
    elif instrumental:
        status = "instrumental"

    # Work comments are core data. MusicBrainz user genre tags are not.
    works = {link["work"]["id"]: link["work"]["disambiguation"] for link in performances}
    style = ""
    if len(works) == 1:
        match = re.fullmatch(r"(?:instrumental )?(tango|vals|milonga|foxtrot)",
                             next(iter(works.values())).strip().lower())
        if match:
            style = match[1].capitalize()
    return {
        "orchestra": name, "title": row["title"], "date": date, "work_type": style,
        "vocal_status": status, "singers": ";".join(singers),
        "credits": ";".join(a["name"] for a in row["artist-credit"]),
        "duration_ms": row["length"], "isrc": ";".join(row["isrcs"]),
        "works": ";".join(sorted(works)),
        "source": "https://musicbrainz.org/recording/" + row["id"],
    }


def write_rows(path, rows):
    with path.open("w", encoding="utf-8", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=rows[0], delimiter="\t", lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)


def normalized(text):
    return "".join(c for c in unicodedata.normalize("NFD", text.casefold()) if c.isalnum())


def title_key(row):
    return row["orchestra"], normalized(row["title"]), row["date"]


def discographies(path, names):
    # Pin the edition whose README explicitly includes the data in the MIT license.
    checksum = "8734c95bb153c13be0997498d3e65b6f32eef6b6889deca48302d53e328ebcc7"
    if hashlib.sha256(path.read_bytes()).hexdigest() != checksum:
        raise ValueError("Unexpected Tango Discographies edition; see discography/classics/README.md")
    mapping = {normalized(name): name for name in names}
    with path.open(encoding="utf-8-sig", newline="") as stream:
        for line, item in enumerate(csv.DictReader(stream), start=2):
            name = mapping.get(normalized(item["Bandleader"]))
            if item["Orchestra"] == "Orquesta Francini-Pontier":
                name = mapping.get("francinipontier")
            if not name:
                continue
            date = item["Date"].strip()
            if "/" in date:
                date = datetime.strptime(date, "%m/%d/%Y").date().isoformat()
            elif date:
                datetime.strptime(date, {4: "%Y", 7: "%Y-%m", 10: "%Y-%m-%d"}[len(date)])
            credit = item["Singer"].strip()
            status, singers = "unknown", ""
            if credit == "Instrumental":
                status = "instrumental"
            elif credit in {"Canto", "Con Canto", "Con Estribillo", "Con Recitado", "Coreado", "Coro"}:
                status = "unnamed"
            elif credit:
                status = "vocal"
                clean = re.sub(r" \((Con Coro|Playback)\)$", "", credit)
                singers = ";".join(re.split(r" [yY] |, *", clean))
            yield {
                "orchestra": name, "title": item["Title"], "date": date, "type": item["Genre"],
                "vocal_status": status, "singers": singers, "credit": credit,
                "ensemble": item["Orchestra"], "label": item["Label"], "matrix": item["Matrix"],
                "disc": item["Disc"], "recording_id": item["Recording_ID"], "csv_row": line,
            }


def compare(row, matches, count):
    if count > 1 or len(matches) > 1:
        return "ambiguous"
    if not matches:
        return "unmatched"
    other = matches[0]
    if other["work_type"] and row["type"] and normalized(other["work_type"]) != normalized(row["type"]):
        return "type_conflict"
    if other["vocal_status"] == "conflict":
        return "voice_conflict"
    if other["vocal_status"] == "unknown" or row["vocal_status"] in ("unknown", "unnamed"):
        return "partial"
    if row["vocal_status"] != other["vocal_status"]:
        return "voice_conflict"
    singers = row["singers"].split(";")
    credits = other["singers"].split(";")
    if sorted(map(normalized, singers)) != sorted(map(normalized, credits)):
        if (len(singers) == len(credits)
                and all(any(normalized(name) in (normalized(full), normalized(full.split()[-1]))
                            for full in credits) for name in singers)):
            return "possible_abbreviation"
        return "voice_conflict"
    if not row["type"] or not other["work_type"]:
        return "partial"
    return "agreement"


def cross_check(path, output):
    names = classics()
    index = defaultdict(list)
    with (output / "recordings.tsv").open(encoding="utf-8", newline="") as stream:
        for row in csv.DictReader(stream, delimiter="\t"):
            if len(row["date"]) == 10:
                index[title_key(row)].append(row)
    catalog = list(discographies(path, names))
    counts = Counter(map(title_key, catalog))
    for row in catalog:
        key = title_key(row)
        matches = index.get(key, [])
        row["comparison"] = compare(row, matches, counts[key])
        row["musicbrainz"] = ";".join(sorted(m["source"] for m in matches))
    catalog.sort(key=lambda r: (r["orchestra"], normalized(r["title"]), r["date"], r["matrix"]))
    write_rows(output / "catalog.tsv", catalog)
    report = []
    for name in names:
        group = [r for r in catalog if r["orchestra"] == name]
        complete = [r for r in group if r["title"] and r["date"] and r["type"]
                    and r["vocal_status"] in ("vocal", "instrumental")]
        report.append({
            "orchestra": name, "rows": len(group), "complete": len(complete),
            "full_date": sum(len(r["date"]) == 10 for r in complete),
            "agreement": sum(r["comparison"] == "agreement" for r in group),
            "conflicts": sum(r["comparison"].endswith("_conflict") for r in group),
            "abbreviated": sum(r["comparison"] == "possible_abbreviation" for r in group),
            "ambiguous": sum(r["comparison"] == "ambiguous" for r in group),
        })
    write_rows(output / "catalog-coverage.tsv", report)
    print(len(catalog), "rows,", sum(r["complete"] for r in report), "complete")
    print(Counter(r["comparison"] for r in catalog))


def export(directory, names, records, progress):
    directory.mkdir(exist_ok=True, parents=True)
    rows = sorted(records.values(), key=lambda r: (r["orchestra"], r["title"].casefold(),
                                                   r["date"], r["source"]))
    if not rows:
        raise ValueError("No audio recordings found")
    keys = Counter(map(title_key, rows))
    candidates = []
    report = []
    for name in names:
        group = [r for r in rows if r["orchestra"] == name]
        complete = [r for r in group if r["date"] and r["work_type"]
                    and r["vocal_status"] in ("vocal", "instrumental")]
        for r in complete:
            candidates.append({**r, "same_title_date": keys[title_key(r)]})
        report.append({
            "orchestra": name, "artist_mbid": ARTISTS.get(name, ""),
            "pages_status": progress.get(name, "pending"),
            "recordings": len(group), "dated": sum(bool(r["date"]) for r in group),
            "typed": sum(bool(r["work_type"]) for r in group),
            "vocal": sum(r["vocal_status"] == "vocal" for r in group),
            "instrumental": sum(r["vocal_status"] == "instrumental" for r in group),
            "candidates": len(complete),
        })
    write_rows(directory / "recordings.tsv", rows)
    write_rows(directory / "coverage.tsv", report)
    if candidates:
        write_rows(directory / "candidates.tsv", candidates)
    else:
        (directory / "candidates.tsv").unlink(missing_ok=True)
    print(len(rows), "recordings,", len(candidates), "candidates")


def collect(directory, output, offline):
    names = classics()
    directory.mkdir(exist_ok=True, parents=True)
    records = {}
    progress = {}
    for name, artist in ARTISTS.items():
        offset = 0
        while True:
            path = directory / f"{artist}-{offset}.json"
            if offline and not path.exists():
                break
            try:
                page = fetch(path, artist, offset)
            except (urllib.error.URLError, TimeoutError) as error:
                print(name, error, flush=True)
                progress[name] = "incomplete"
                break
            for row in page["recordings"]:
                if not row["video"] and row["artist-credit"] and row["artist-credit"][0]["artist"]["id"] == artist:
                    records[name, row["id"]] = recording(name, row)
            offset += len(page["recordings"])
            progress[name] = f'{offset}/{page["recording-count"]}'
            if offset >= page["recording-count"]:
                print(name, offset, flush=True)
                break
    export(output, names, records, progress)
    if (directory / "discographies.csv").exists():
        cross_check(directory / "discographies.csv", output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--offline", action="store_true", help="Export cached pages only")
    mode.add_argument("--compare", action="store_true", help="Compare discographies.csv to existing TSV")
    parser.add_argument("--output", type=Path, help="TSV destination (defaults to cache directory)")
    args = parser.parse_args()
    if args.compare:
        cross_check(args.directory / "discographies.csv", args.output or args.directory)
    else:
        collect(args.directory, args.output or args.directory, args.offline)
