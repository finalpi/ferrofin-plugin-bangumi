use serde_json::Value;

pub fn number(v: &Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|id| *id > 0 && *id <= u32::MAX as u64)
}

pub fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub fn year(s: &str) -> Option<i32> {
    let n = s.get(..4)?.parse().ok()?;
    (1880..=2100).contains(&n).then_some(n)
}

pub fn normalized(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn marker(path: &str, labels: &[&str]) -> Option<u64> {
    let path = path.to_ascii_lowercase();
    path.split(['[', '{']).skip(1).find_map(|s| {
        let tag = s.split_once([']', '}'])?.0.trim();
        let (key, value) = tag.split_once(['-', '=', ':'])?;
        if labels.contains(&key.trim()) {
            number(&Value::from(value.trim()))
        } else {
            None
        }
    })
}

pub fn clean_title(s: &str) -> (&str, Option<i32>) {
    let s = s.split(['[', '{']).next().unwrap_or("").trim();
    if let Some((title, suffix)) = s.rsplit_once(['(', '（']) {
        if let Some(date) = suffix
            .strip_suffix([')', '）'])
            .filter(|s| s.len() == 4)
            .and_then(year)
        {
            return (title.trim(), Some(date));
        }
    }
    (s, None)
}

// Prefer explicit identity. Reject homonyms, mismatched release years and partial titles.
pub fn unique_match<'a>(
    name: &str,
    wanted: Option<i32>,
    candidates: impl Iterator<Item = (u64, Option<i32>, Vec<&'a str>)>,
) -> Option<u64> {
    let key = normalized(name);
    if key.is_empty() {
        return None;
    }
    let mut best = None;
    for (id, date, aliases) in candidates {
        if wanted.is_some() && wanted != date {
            continue;
        }
        if aliases.iter().any(|a| normalized(a) == key) {
            if best.is_some_and(|other| other != id) {
                return None;
            }
            best = Some(id);
        }
    }
    best
}

pub fn strings(v: &Value, field: Option<&str>, limit: usize) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| text(field.map_or(x, |k| &x[k])))
        .take(limit)
        .collect()
}

pub fn rating(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| *n > 0.0 && *n <= 10.0)
}

pub fn uuid_key(s: &str) -> Option<String> {
    let s = s.replace('-', "").to_ascii_lowercase();
    (s.len() == 32
        && s.bytes().all(|c| c.is_ascii_hexdigit())
        && s != "00000000000000000000000000000000")
        .then_some(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_year_or_abstain() {
        let options = || {
            vec![
                (4, Some(1984), vec!["Dune"]),
                (7, Some(2021), vec!["沙丘", "Dune"]),
            ]
            .into_iter()
        };
        assert_eq!(unique_match("Dune", None, options()), None);
        assert_eq!(unique_match("DUNE", Some(2021), options()), Some(7));
        assert_eq!(unique_match("沙丘", Some(2000), options()), None);
        assert_eq!(unique_match("Dun", None, options()), None);
    }
    #[test]
    fn parse_names_and_ids() {
        assert_eq!(
            clean_title("影片 (2021) [tmdbid-123]"),
            ("影片", Some(2021))
        );
        assert_eq!(marker("A [BGM-253]", &["bgm"]), Some(253));
        assert_eq!(marker("A [BGM-253xx]", &["bgm"]), None);
        assert!(uuid_key("1234").is_none());
    }
}
