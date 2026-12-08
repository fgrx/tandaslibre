use chrono::NaiveDate;

const SEPARATORS: [char; 4] = ['-', '/', '.', '_'];

pub(super) fn from_tag(text: &str) -> Option<String> {
    let text = text.trim();
    parse(text.split_once('T').map_or(text, |(date, _)| date))
}

pub(super) fn in_text(text: &str) -> Option<String> {
    let mut best = String::new();
    let mut start = 0;
    for (end, boundary) in text
        .match_indices(|c: char| !c.is_ascii_digit() && !SEPARATORS.contains(&c))
        .chain(std::iter::once((text.len(), "")))
    {
        let part = &text[start..end];
        let touches_word = (part.starts_with(|c: char| c.is_ascii_digit())
            && text[..start]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric))
            || (part.ends_with(|c: char| c.is_ascii_digit())
                && boundary.starts_with(char::is_alphanumeric));
        start = end + boundary.len();
        if touches_word {
            continue;
        }
        let Some(date) = parse(part.trim_matches(SEPARATORS)) else {
            continue;
        };
        if date.starts_with(&best) {
            best = date;
        } else if !best.starts_with(&date) {
            // A title that mentions two different dates doesn't establish which is the recording.
            return None;
        }
    }
    (!best.is_empty()).then_some(best)
}

fn parse(text: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    if text.len() == 8 && text.bytes().all(|byte| byte.is_ascii_digit()) {
        return full_date(&text[..4], &text[4..6], &text[6..]);
    }
    let parts: Vec<_> = text.split(SEPARATORS).collect();
    match parts.as_slice() {
        [year] => year_number(year).map(|year| year.to_string()),
        [year, month] => Some(format!(
            "{:04}-{:02}",
            year_number(year)?,
            month_number(month)?
        )),
        [year, month, day] if year.len() == 4 => full_date(year, month, day),
        [day, month, year] => full_date(year, month, day),
        _ => None,
    }
}

fn full_date(year: &str, month: &str, day: &str) -> Option<String> {
    let date = NaiveDate::from_ymd_opt(year_number(year)?, month_number(month)?, number(day, 2)?)?;
    Some(date.to_string())
}

fn year_number(text: &str) -> Option<i32> {
    let year = number(text, 4)?;
    (text.len() == 4 && (1900..=2099).contains(&year)).then_some(year as i32)
}

fn month_number(text: &str) -> Option<u32> {
    number(text, 2).filter(|month| (1..=12).contains(month))
}

fn number(text: &str, max_digits: usize) -> Option<u32> {
    if text.len() > max_digits || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_dates_without_inventing_precision() {
        for (text, expected) in [
            ("Troilo - Tema (1943-11-23)", Some("1943-11-23")),
            ("Tema [23/11/1943]", Some("1943-11-23")),
            ("Tema (8.3.1943)", Some("1943-03-08")),
            ("Tema 19431123", Some("1943-11-23")),
            ("Tema 1943_11", Some("1943-11")),
            ("Troilo_Tema_1943-11-23_Fiorentino", Some("1943-11-23")),
            ("Tema 1943", Some("1943")),
            ("Tema (1943) (1943-11-23)", Some("1943-11-23")),
            ("Tema (1943) (1945)", None),
            ("Tema (1943-02-29)", None),
            ("Tema 1231943", None),
            ("Temaabc1943", None),
        ] {
            assert_eq!(in_text(text).as_deref(), expected, "{text}");
        }
        assert_eq!(
            from_tag("1943-11-23T12:00:00").as_deref(),
            Some("1943-11-23")
        );
    }
}
