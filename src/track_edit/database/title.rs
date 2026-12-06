use crate::{audio::Name, catalog};
use std::{collections::HashSet, ops::Range};

const CREDIT_PREFIXES: &[&str] = &[
    "con",
    "canta",
    "avec",
    "feat",
    "ft",
    "orquesta",
    "orchestre",
    "orchestra",
];

pub(super) struct Search {
    plain: String,
    without_credits: String,
}

impl Search {
    pub(super) fn new<'a>(
        title: &str,
        orchestra: &'a str,
        known_singers: impl Iterator<Item = &'a str>,
        credited_singers: impl Iterator<Item = &'a str>,
    ) -> Self {
        let title = search_title(title);
        let plain = catalog::key(&title);
        let credited: HashSet<_> = std::iter::once(orchestra).chain(credited_singers).collect();
        let surnames: HashSet<_> = credited
            .iter()
            .filter_map(|name| name.split_once(char::is_whitespace))
            .map(|(_, surname)| catalog::key(surname))
            .filter(|key| key.len() >= 3)
            .collect();
        // A surname alone is only treated as a credit in a separate title segment.
        let title = title
            .split(['-', '_', '–', '—'])
            .filter(|segment| {
                let key = catalog::key(segment);
                !surnames.contains(&key)
                    && !CREDIT_PREFIXES.iter().any(|prefix| {
                        key.strip_prefix(prefix)
                            .is_some_and(|rest| surnames.contains(rest))
                    })
            })
            .collect::<Vec<_>>()
            .join(" ");
        let title = Name::new(&title);
        let full_credits: HashSet<_> = credited
            .into_iter()
            .chain(known_singers)
            .flat_map(|name| {
                let full = catalog::key(name);
                let reversed = name
                    .split_once(char::is_whitespace)
                    .map(|(first, rest)| format!("{}{}", catalog::key(rest), catalog::key(first)));
                std::iter::once(full).chain(reversed)
            })
            .filter(|key| !key.is_empty())
            .collect();
        let mut ranges: Vec<_> = full_credits
            .iter()
            .flat_map(|credit| title.occurrences(credit))
            .map(|range| include_prefix(&title, range))
            .collect();
        ranges.extend(surnames.iter().flat_map(|surname| {
            title.occurrences(surname).filter_map(|range| {
                let surname_start = range.start;
                let range = include_prefix(&title, range);
                (range.start == 0 || range.end == title.key.len() || range.start < surname_start)
                    .then_some(range)
            })
        }));
        ranges.sort_unstable_by_key(|range| range.start);
        let mut without_credits = String::new();
        let mut end = 0;
        for range in ranges {
            if range.start > end {
                without_credits.push_str(&title.key[end..range.start]);
            }
            end = end.max(range.end);
        }
        without_credits.push_str(&title.key[end..]);
        Self {
            plain,
            without_credits,
        }
    }

    pub(super) fn matches(&self, title: &str) -> bool {
        let key = catalog::key(&search_title(title));
        !key.is_empty() && (key == self.plain || key == self.without_credits)
    }
}

fn search_title(title: &str) -> String {
    let mut title = without_parentheses(title);
    title.retain(|ch| !ch.is_numeric());
    let word_boundary =
        |ch: char| !ch.is_alphanumeric() && !unicode_normalization::char::is_combining_mark(ch);
    let mut result = String::new();
    for part in title.split_inclusive(word_boundary) {
        let word = part.strip_suffix(word_boundary).unwrap_or(part);
        if word.eq_ignore_ascii_case("instrumental") {
            result.push_str(&part[word.len()..]);
        } else {
            result.push_str(part);
        }
    }
    result
}

fn include_prefix(title: &Name, credit: Range<usize>) -> Range<usize> {
    let start = CREDIT_PREFIXES
        .iter()
        .flat_map(|prefix| title.occurrences(prefix))
        .find(|prefix| prefix.end == credit.start)
        .map_or(credit.start, |prefix| prefix.start);
    start..credit.end
}

fn without_parentheses(text: &str) -> String {
    let mut result = String::new();
    let mut depth = 0;
    for ch in text.chars() {
        match ch {
            '(' | '（' => {
                if depth == 0 {
                    result.push(' ');
                }
                depth += 1;
            }
            ')' | '）' if depth > 0 => depth -= 1,
            _ if depth == 0 => result.push(ch),
            _ => {}
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_title_credits_and_numbers() {
        let search = |title| {
            Search::new(
                title,
                "Juan D'Arienzo",
                ["Alberto Echagüe", "Enrique Carbel"].into_iter(),
                ["Alberto Echagüe"].into_iter(),
            )
        };
        for title in [
            "D'Arienzo - 9_de_julio - Echagüe - 29/10/1937 (très (bon) son)",
            "1937_10_29 - Juan D'Arienzo canta Enrique Carbel - 9 de julio",
            "9-de-julio_19371029 — Juan D'Arienzo",
            "D'Arienzo 9 de julio Echagüe 1937",
            "9_de_julio_Echagüe_1937.10.29_D'Arienzo",
            "D'Arienzo - INSTRUMENTAL_9-de-julio_1937",
        ] {
            let query = search(title);
            assert!(query.matches("9 de julio"), "{title}");
            assert!(query.matches("9 de julio (instrumental)"), "{title}");
            assert!(query.matches("De julio"), "{title}");
            assert!(!query.matches("Julio"), "{title}");
        }
        assert!(search("Juan D'Arienzo").matches("Juan D'Arienzo"));
        assert!(search("9 de julio").matches("9 de julio - Instrumental"));
        assert!(!search("Instrumentalista").matches("ista"));
        assert!(!search("instrumental").matches("INSTRUMENTAL"));
        assert!(search("El modelo A1937B").matches("El modelo AB"));
        assert!(search("04 - Paciencia_２").matches("Paciencia"));
        assert!(!search("1942 (remaster)").matches("1942"));
    }
}
