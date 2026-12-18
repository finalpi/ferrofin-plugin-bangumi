use crate::matching::{clean_title, marker, number, rating, strings, text, unique_match, year};
use crate::{fetch, get, ImageCandidate, Query, Record};
use serde_json::{json, Value};

pub fn ids(id: u64) -> Vec<(String, String)> {
    vec![("Bangumi".into(), id.to_string())]
}

pub fn known_id(ids: &[(String, String)]) -> Option<u64> {
    ids.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("Bangumi"))
        .and_then(|(_, v)| number(&Value::from(v.as_str())))
}

fn episode_number(path: &str) -> Option<(u32, u64)> {
    let file = path.rsplit(['/', '\\']).next()?.to_ascii_uppercase();
    let bytes = file.as_bytes();
    for (pos, _) in file.match_indices('E') {
        let before = &file[..pos];
        let prefix = before.trim_end_matches(|c: char| c.is_ascii_digit());
        if prefix.len() == before.len() || !prefix.ends_with('S') {
            continue;
        }
        let digits = bytes[pos + 1..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count();
        if !(1..=4).contains(&digits) {
            continue;
        }
        let rest = &file[pos + 1 + digits..];
        if rest.starts_with('E') || rest.starts_with("-E") {
            return None;
        }
        let season = before[prefix.len()..].parse().ok()?;
        let episode = number(&Value::from(&file[pos + 1..pos + 1 + digits]))?;
        return Some((season, episode));
    }
    None
}

fn subject_match(q: &Query<'_>, data: &Value) -> Option<u64> {
    let candidates = data["data"].as_array()?.iter().filter_map(|v| {
        let platform = v["platform"].as_str()?;
        if v["type"] != 2 || platform.is_empty() || (platform == "剧场版") != (q.kind == "Movie")
        {
            return None;
        }
        Some((
            number(&v["id"])?,
            v["date"].as_str().and_then(year),
            vec![
                v["name"].as_str().unwrap_or(""),
                v["name_cn"].as_str().unwrap_or(""),
            ],
        ))
    });
    unique_match(q.name, q.year, candidates)
}

fn search(q: &Query<'_>) -> Result<Option<u64>, String> {
    if q.name.is_empty() || q.name.len() > 240 {
        return Ok(None);
    }
    // Adjacent episodes share a subject. Bound reuse to one recent match.
    use std::cell::RefCell;
    thread_local! {
        static MATCH: RefCell<Option<(String,u64,u8)>> = const { RefCell::new(None) };
    }
    let key = format!("{}:{:?}:{}", q.kind, q.year, q.name);
    MATCH.with(|cache| {
        if let Some((stored, id, uses)) = cache.borrow_mut().as_mut() {
            if *stored == key && *uses < 100 {
                *uses += 1;
                return Ok(Some(*id));
            }
        }
        let body = json!({"keyword":q.name,"sort":"match","filter":{"type":[2],"nsfw":false}});
        let data = fetch(
            "POST",
            "https://api.bgm.tv/v0/search/subjects?limit=15",
            Some(body),
            None,
        )?;
        let result = data.and_then(|v| subject_match(q, &v));
        if let Some(id) = result {
            *cache.borrow_mut() = Some((key, id, 0));
        }
        Ok(result)
    })
}

fn show_name(path: &str) -> Option<(&str, Option<i32>)> {
    let mut parts = path.rsplit(['/', '\\']);
    parts.next()?;
    let name = parts.next()?;
    let lower = name.to_ascii_lowercase();
    let folder = if let Some(n) = lower
        .strip_prefix("season ")
        .or_else(|| lower.strip_prefix('s').filter(|v| v.parse::<u32>().is_ok()))
    {
        if n.trim().parse::<u32>().ok()? != 1 {
            return None;
        }
        parts.next()?
    } else if lower.contains("special") {
        return None;
    } else {
        name
    };
    Some(clean_title(folder))
}

fn subject_for_episode(q: &Query<'_>, cfg: &Value, season: u32) -> Result<Option<u64>, String> {
    let mut parts = q.path.rsplit(['/', '\\']);
    let leaf = parts.next().unwrap_or_default();
    let folder = parts.next().unwrap_or_default();
    let labels = &["bgm", "bangumi", "bgmid"];
    // A marker on a series root normally identifies its first season.
    // Later seasons need their own ID, never a positional guess.
    let local = marker(leaf, labels).or_else(|| {
        let dir = clean_title(folder).0.to_ascii_lowercase();
        let n = dir
            .strip_prefix("season ")
            .or_else(|| dir.strip_prefix('s'))?
            .parse::<u32>()
            .ok()?;
        if n == season {
            marker(folder, labels)
        } else {
            None
        }
    });
    if local.is_some() || season != 1 {
        return Ok(local);
    }
    if let Some(id) = marker(q.path, labels) {
        return Ok(Some(id));
    }
    if cfg["Search"] == false {
        return Ok(None);
    }
    let Some((name, date)) = show_name(q.path) else {
        return Ok(None);
    };
    search(&Query {
        kind: "Series",
        name,
        path: "",
        year: date,
        id: None,
    })
}

// During a season scan the same public episode page is requested repeatedly.
// Keep one page and refresh after at most 100 hits. Never cache account calls.
fn page(url: &str) -> Result<Option<Value>, String> {
    use std::cell::RefCell;
    thread_local! {static LAST:RefCell<Option<(String,Value,usize)>>=const {RefCell::new(None)};}
    LAST.with(|cache| {
        if let Some((key, data, count)) = cache.borrow_mut().as_mut() {
            if key == url && *count < 100 {
                *count += 1;
                return Ok(Some(data.clone()));
            }
        }
        let response = get(url)?;
        if let Some(d) = &response {
            *cache.borrow_mut() = Some((url.to_owned(), d.clone(), 0));
        }
        Ok(response)
    })
}

fn episode_from_list(subject: u64, no: u64) -> Result<Option<Value>, String> {
    let offset = (no.saturating_sub(1) / 100) * 100;
    let url = format!(
        "https://api.bgm.tv/v0/episodes?subject_id={subject}&type=0&limit=100&offset={offset}"
    );
    let Some(r) = page(&url)? else {
        return Ok(None);
    };
    let mut choices = r["data"].as_array().into_iter().flatten().filter(|ep| {
        number(&ep["subject_id"]) == Some(subject)
            && ep["type"] == 0
            && ep["sort"].as_f64() == Some(no as f64)
    });
    let first = choices.next().cloned();
    Ok(if choices.next().is_none() {
        first
    } else {
        None
    })
}

fn parse(v: &Value, ep: bool, cfg: &Value) -> Option<Record> {
    let id = number(&v["id"])?;
    let localized_title = text(&v["name_cn"]);
    let title = localized_title.clone().or_else(|| text(&v["name"]))?;
    if ep {
        number(&v["subject_id"])?;
        return Some(Record {
            id,
            title,
            localized_title,
            overview: text(&v["desc"]),
            year: v["airdate"].as_str().and_then(year),
            ..Default::default()
        });
    }
    if v["type"] != 2 {
        return None;
    }
    let studios = v["infobox"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a["key"] == "动画制作")
        .flat_map(|a| match &a["value"] {
            Value::Array(_) => strings(&a["value"], Some("v"), 8),
            other => text(other).into_iter().collect(),
        })
        .collect();
    let mut tags = strings(&v["meta_tags"], None, 8);
    if cfg["Tags"] == false {
        tags.clear()
    }
    let poster = text(&v["images"]["large"])
        .or_else(|| text(&v["images"]["common"]))
        .filter(|s| s.starts_with("https://lain.bgm.tv/"));
    Some(Record {
        id,
        title,
        localized_title,
        overview: text(&v["summary"]),
        year: v["date"].as_str().and_then(year),
        rating: if cfg["Rating"] == false {
            None
        } else {
            rating(&v["rating"]["score"])
        },
        tags,
        studios,
        poster,
        ..Default::default()
    })
}

pub fn lookup(q: &Query<'_>, cfg: &Value) -> Result<Option<Record>, String> {
    let episode = q.kind == "Episode";
    let leaf = q
        .path
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default();
    let forced = if episode {
        marker(leaf, &["bgmep", "bangumiep"])
    } else {
        marker(leaf, &["bgm", "bgmid", "bangumi"])
    };
    let id = q.id.or(forced);
    let result = if episode {
        if let Some(ep) = id {
            get(&format!("https://api.bgm.tv/v0/episodes/{ep}"))?
        } else {
            let Some((season, no)) = episode_number(q.path) else {
                return Ok(None);
            };
            let Some(subject) = subject_for_episode(q, cfg, season)? else {
                return Ok(None);
            };
            episode_from_list(subject, no)?
        }
    } else {
        let subject = if let Some(id) = id {
            Some(id)
        } else if cfg["Search"] == false {
            return Ok(None);
        } else if q.kind == "Season" {
            let dir = q.path.trim_end_matches(['/', '\\']);
            let leaf = dir
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(leaf.as_str(), "season 1" | "season 01" | "s01" | "s1") {
                return Ok(None);
            }
            let Some((title, date)) = show_name(dir) else {
                return Ok(None);
            };
            search(&Query {
                kind: "Series",
                name: title,
                path: "",
                year: date,
                id: None,
            })?
        } else {
            search(q)?
        };
        let Some(subject) = subject else {
            return Ok(None);
        };
        get(&format!("https://api.bgm.tv/v0/subjects/{subject}"))?
    };
    Ok(result
        .as_ref()
        .and_then(|v| parse(v, episode, cfg))
        .filter(|r| id.is_none_or(|n| r.id == n)))
}

pub fn images(
    _: &str,
    _: u64,
    poster: Option<String>,
    _: &Value,
) -> Result<Vec<ImageCandidate>, String> {
    Ok(poster
        .into_iter()
        .map(|url| ImageCandidate {
            kind: "Primary".into(),
            url,
            width: None,
            height: None,
            language: None,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_names_stay_in_preview_when_translation_is_missing() {
        let v = json!({"id":19,"subject_id":25,"name":"Original","name_cn":"  "});
        let record = parse(&v, true, &json!({})).unwrap();
        assert_eq!(record.title, "Original");
        assert!(record.localized_title.is_none());
        let v = json!({"id":19,"subject_id":25,"name":"Original","name_cn":" 中文集名 "});
        assert_eq!(
            parse(&v, true, &json!({}))
                .unwrap()
                .localized_title
                .as_deref(),
            Some("中文集名")
        );
    }

    #[test]
    fn episode_mapping() {
        assert_eq!(episode_number("Show.S01E05.1080p.mkv"), Some((1, 5)));
        assert_eq!(episode_number("Unmarked.mkv"), None);
        assert_eq!(episode_number("Show.S01E01E02.mkv"), None);
        assert_eq!(
            show_name("/anime/Show (1999)/Season 1/S01E01.mkv"),
            Some(("Show", Some(1999)))
        );
        assert!(show_name("/anime/Show (1999)/Season 2/S02E01.mkv").is_none());
    }
    #[test]
    fn later_seasons_never_inherit_a_series_id() {
        let mut q = Query::new(
            "Episode",
            "Title",
            "/Show [bgm-253]/Season 2/Show S02E01.mkv",
            None,
            None,
        );
        assert_eq!(subject_for_episode(&q, &json!({}), 2).unwrap(), None);
        q.path = "/Show [bgm-253]/Season 2 [bgm-456]/Show S02E01.mkv";
        assert_eq!(subject_for_episode(&q, &json!({}), 2).unwrap(), Some(456));
    }
    #[test]
    fn choose_by_type_and_year() {
        let v = json!({"data":[{"id":1,"type":2,"platform":"TV","name_cn":"样本","date":"2001-01-01"},{"id":2,"type":2,"platform":"剧场版","name_cn":"样本","date":"2001"}]});
        assert_eq!(
            subject_match(&Query::new("Movie", "样本 (2001)", "", None, None), &v),
            Some(2)
        );
        assert_eq!(
            subject_match(&Query::new("Series", "样本", "", None, None), &v),
            Some(1)
        );
    }
    #[test]
    fn keep_legacy_and_omit_spoofed_images() {
        assert_eq!(known_id(&[("Bangumi".into(), "253".into())]), Some(253));
        let v = json!({"id":9,"type":2,"name":"Title","images":{"large":"https://lain.bgm.tv.example.com/x"},"rating":{"score":8.7}});
        let r = parse(&v, false, &json!({"Rating":false})).unwrap();
        assert!(r.rating.is_none() && r.poster.is_none());
    }
}
