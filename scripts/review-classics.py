"""Reconcile the two classic discography exports without merging recording IDs."""
import csv
import re
import unicodedata
from collections import Counter, defaultdict
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1] / "discography/classics"


def load(name):
    with (ROOT / name).open(encoding="utf-8", newline="") as stream:
        return list(csv.DictReader(stream, delimiter="\t"))


def key(text):
    return "".join(c for c in unicodedata.normalize("NFD", text.casefold()) if c.isalnum())


def save(name, rows):
    with (ROOT / name).open("w", encoding="utf-8", newline="") as stream:
        writer = csv.DictWriter(stream, fieldnames=rows[0], delimiter="\t", lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)
    print(name, len(rows), Counter(row["review"] for row in rows))


def review_group(group, matches):
    if len(group) == 1:
        # Multiple MBIDs may be reissues; do not make a new take from each one.
        if len({(m["vocal_status"], m["singers"], m["work_type"]) for m in matches}) == 1:
            return "multiple_mbids_same_metadata"
        return "multiple_mbids_check_credits"
    matrices = {r["matrix"] for r in group}
    if "" not in matrices and len(matrices) == len(group):
        return "distinct_matrices"
    if len({(r["vocal_status"], r["singers"]) for r in group}) > 1:
        return "different_credits"
    return "check_takes"


def review_candidate(candidate, titles, dates):
    name, title, date = candidate["orchestra"], candidate["title"], candidate["date"]
    same = titles[name, key(title)]
    compatible = [r for r in same if r["date"] and
                  (r["date"].startswith(date) or date.startswith(r["date"]))]
    if compatible:
        if len(compatible) != 1:
            return "multiple_possible_dates", compatible
        other = compatible[0]
        if candidate["vocal_status"] != other["vocal_status"]:
            return "check_voice", compatible
        if candidate["work_type"] != other["type"]:
            return "check_type", compatible
        if key(candidate["singers"]) != key(other["singers"]):
            return "check_singers", compatible
        return "compatible_partial_date", compatible
    if same:
        return "different_date", same
    # Treat spelling differences as leads, never as automatic equivalences.
    variants = {key(re.sub(r"\s*\([^)]*\)$", "", title)), key(title.replace("9 ", "nueve "))}
    variants.add(key(title.replace("No va más", "No vas más")))
    similar = [r for r in dates[name, date] if key(r["title"]) in variants]
    return ("check_title", similar) if similar else ("unmatched", [])


def main():
    catalog = load("catalog.tsv")
    recordings = {r["source"]: r for r in load("recordings.tsv")}
    titles, dates, groups, matrices = (defaultdict(list) for _ in range(4))
    linked = set()
    for row in catalog:
        name, title, date = row["orchestra"], key(row["title"]), row["date"]
        titles[name, title].append(row)
        dates[name, date].append(row)
        groups[name, title, date].append(row)
        if row["matrix"]:
            matrices[name, title, row["label"], row["matrix"]].append(row)
        linked.update(row["musicbrainz"].split(";"))

    review, agreed = [], []
    for row in catalog:
        name, title, date = row["orchestra"], key(row["title"]), row["date"]
        matches = [recordings[url] for url in row["musicbrainz"].split(";") if url]
        decision = row["comparison"]
        evidence = ""
        if decision == "agreement":
            agreed.append({**row, "review": decision})
            continue
        if decision == "ambiguous":
            decision = review_group(groups[name, title, date], matches)
        elif decision == "voice_conflict":
            if (name == "Francisco CANARO" and row["credit"] == "Guillermo Coral"
                    and matches[0]["singers"] == "Guillermo Rico"):
                decision = "confirmed_alias"
                evidence = "https://es.wikipedia.org/wiki/Guillermo_Rico"
        elif decision == "partial":
            if row["vocal_status"] != "unknown" or matches[0]["vocal_status"] != "vocal":
                continue
            decision = "suggest_singer"
        elif decision != "possible_abbreviation":
            continue
        related = matrices[name, title, row["label"], row["matrix"]]
        review.append({
            **row, "review": decision, "evidence": evidence,
            "mb_credits": " | ".join(m["singers"] or m["vocal_status"] for m in matches),
            "other_matrix_rows": ";".join(r["csv_row"] for r in related if r != row),
        })

    extra = []
    for candidate in load("candidates.tsv"):
        if candidate["source"] in linked:
            continue
        decision, similar = review_candidate(candidate, titles, dates)
        extra.append({
            **candidate, "review": decision,
            "csv_rows": ";".join(r["csv_row"] for r in similar),
            "catalog_versions": " | ".join(
                f'{r["title"]} / {r["date"]} / {r["credit"]}' for r in similar),
        })
    save("agreements.tsv", agreed)
    save("review.tsv", review)
    save("extra-review.tsv", extra)


if __name__ == "__main__":
    main()
