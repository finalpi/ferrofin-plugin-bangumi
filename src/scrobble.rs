//! Account-scoped, opt-in export of completed watches.
use crate::bindings::*;
use crate::ferrofin::plugin::{
    host,
    types::{ItemQuery, LogLevel},
};
use crate::{
    cached, config, fetch,
    matching::{number, text, uuid_key},
    reply,
};
use serde_json::{json, Value};

pub fn import_index(body: &Value) -> PluginResponse {
    let Some(items) = body["rows"].as_array() else {
        return reply(400, json!({"error":"缺少条目"}));
    };
    let mut map = serde_json::Map::new();
    for item in items {
        let Some(key) = item[0].as_str().and_then(uuid_key) else {
            continue;
        };
        let Some(id) = number(&item[2]) else { continue };
        if matches!(item[1].as_str(), Some("Episode" | "Movie")) {
            map.insert(key, json!([item[1], id]));
        }
    }
    if map.is_empty() {
        return reply(400, json!({"error":"没有找到可导入的 Bangumi ID"}));
    }
    let count = map.len();
    let encoded = Value::Object(map).to_string();
    match host::set_state("legacy", Some(encoded.as_bytes())) {
        Ok(()) => reply(200, json!({"count":count})),
        Err(_) => reply(409, json!({"error":"条目超出插件存储限额"})),
    }
}

fn bound_user(c: &Value) -> Option<String> {
    if c["Sync"] != true || text(&c["AccessToken"]).is_none() {
        return None;
    }
    uuid_key(c["UserId"].as_str()?)
}

fn destination(kind: &str, id: u64) -> Option<(&'static str, String)> {
    let base = "https://api.bgm.tv/v0/users/-/collections";
    match kind {
        "Episode" => Some(("PUT", format!("{base}/-/episodes/{id}"))),
        "Movie" => Some(("POST", format!("{base}/{id}"))),
        _ => None,
    }
}

fn playback_target(c: &Value, event: &Value) -> Option<String> {
    let user = bound_user(c)?;
    if user != uuid_key(event["UserId"].as_str()?)? || !event["Item"]["ExtraType"].is_null() {
        return None;
    }
    uuid_key(event["ItemId"].as_str()?)
}

fn completed(pos: i64, total: i64, c: &Value) -> bool {
    let threshold = c["Threshold"].as_u64().unwrap_or(90).clamp(70, 100);
    total > 0 && pos > 0 && i128::from(pos) * 100 >= i128::from(total) * i128::from(threshold)
}

fn query(user: &str, ids: Vec<String>, manual: bool) -> Result<Vec<ItemSummary>, String> {
    host::query_items(&ItemQuery {
        kinds: vec!["Episode".into(), "Movie".into()],
        parent_id: None,
        search_term: None,
        limit: Some(if manual { 50 } else { 1 }),
        user_id: Some(user.to_owned()),
        is_played: manual.then_some(true),
        is_favorite: None,
        is_resumable: None,
        genres: vec![],
        sort_by: Some("DatePlayed".into()),
        sort_descending: true,
        ids,
    })
}

fn mapped(item: &ItemSummary) -> Option<u64> {
    if let Some(v) = cached(item) {
        return number(&v["id"]);
    }
    let id = uuid_key(&item.id)?;
    let index: Value = serde_json::from_slice(&host::get_state("legacy")?).ok()?;
    let entry = index.get(&id)?;
    if entry[0] != item.kind {
        return None;
    }
    number(&entry[1])
}

fn send(c: &Value, item: &ItemSummary) -> Result<bool, String> {
    let Some(id) = mapped(item) else {
        return Ok(false);
    };
    let Some((method, url)) = destination(&item.kind, id) else {
        return Ok(false);
    };
    let user = bound_user(c).ok_or("同步未配置")?;
    let token = text(&c["AccessToken"]).ok_or("未绑定令牌")?;
    let key = format!("watched:{user}:{}:{id}", item.kind);
    if host::get_state(&key).is_some() {
        return Ok(false);
    }
    // Only change the status. Preserve the user's rating, comments and tags.
    let response = fetch(method, &url, Some(json!({"type":2})), Some(&token))?;
    if response.is_none() {
        return Err("Bangumi 未接受同步".into());
    }
    host::set_state(&key, Some(b"1"))?;
    Ok(true)
}

pub fn on_stop(event: &str) {
    let c = config();
    let Ok(v) = serde_json::from_str::<Value>(event) else {
        return;
    };
    let Some(key) = playback_target(&c, &v) else {
        return;
    };
    let Some(uid) = v["UserId"].as_str() else {
        return;
    };
    let Some(item_id) = v["ItemId"].as_str() else {
        return;
    };
    let Ok(items) = query(uid, vec![item_id.to_owned()], false) else {
        return;
    };
    let Some(item) = items.first() else { return };
    if uuid_key(&item.id).as_ref() != Some(&key)
        || !completed(
            v["PositionTicks"].as_i64().unwrap_or(0),
            item.run_time_ticks.unwrap_or(0),
            &c,
        )
    {
        return;
    }
    if let Err(err) = send(&c, item) {
        host::log(LogLevel::Warn, &format!("看过同步失败：{err}"))
    }
}

pub fn sync_recent() -> Result<(), String> {
    let c = config();
    if c["SyncRecent"] != true {
        return Ok(());
    }
    let Some(user) = bound_user(&c) else {
        return Err("请先绑定用户并启用同步".into());
    };
    let items = query(&user, vec![], true)?;
    let mut saved = 0;
    for item in items {
        if item.played == Some(true) && send(&c, &item)? {
            saved += 1;
        }
        if saved == 5 {
            break;
        }
    }
    host::log(LogLevel::Info, &format!("本次补报 {saved} 条看过记录"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const USER: &str = "01234567-89ab-cdef-0123-456789abcdef";
    #[test]
    fn opted_in_user_only() {
        let mut c = json!({"Sync":false,"UserId":USER,"AccessToken":"mock"});
        let event = json!({"UserId":USER,"ItemId":USER,"PositionTicks":98});
        assert_eq!(playback_target(&c, &event), None);
        c["Sync"] = json!(true);
        assert!(playback_target(&c, &event).is_some());
        assert!(playback_target(
            &c,
            &json!({"UserId":"11111111111111111111111111111111","ItemId":USER})
        )
        .is_none());
        assert!(!completed(89, 100, &c));
        assert!(completed(90, 100, &c));
        assert!(!completed(0, 0, &c));
    }
    #[test]
    fn exact_collection_routes() {
        let (method, url) = destination("Episode", 519).unwrap();
        assert_eq!(method, "PUT");
        assert!(url.ends_with("/collections/-/episodes/519"));
        assert_eq!(destination("Movie", 123).unwrap().0, "POST");
        assert!(destination("Series", 123).is_none());
    }
}
