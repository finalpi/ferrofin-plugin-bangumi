//! Ferrofin component. All network and persistent storage access goes through the host.
#[allow(clippy::too_many_arguments)]
mod bindings {
    wit_bindgen::generate!({path:"wit",world:"titled-plugin"});
}
mod matching;
mod provider;
mod scrobble;
use bindings::*;
use ferrofin::plugin::{
    host,
    types::{HttpRequest, LogLevel},
};
use matching::{clean_title, number, text, uuid_key, year};
use serde_json::{json, Value};

const NAME: &str = env!("FERROFIN_PLUGIN_NAME");
const ID: &str = env!("FERROFIN_PLUGIN_GUID");
const CONFIG: &str = include_str!("defaults.json");
const KINDS: &[&str] = &["Movie", "Series", "Season", "Episode"];

fn config() -> Value {
    serde_json::from_str(&host::get_config()).unwrap_or(Value::Null)
}

fn fetch(
    method: &str,
    url: &str,
    body: Option<Value>,
    token: Option<&str>,
) -> Result<Option<Value>, String> {
    let mut headers = vec![
        ("Accept".into(), "application/json".into()),
        (
            "User-Agent".into(),
            concat!(
                "finalpi/",
                env!("CARGO_PKG_NAME"),
                "/",
                env!("CARGO_PKG_VERSION"),
                " (https://github.com/finalpi/",
                env!("CARGO_PKG_NAME"),
                ")"
            )
            .to_owned(),
        ),
    ];

    if let Some(value) = token {
        headers.push(("Authorization".into(), format!("Bearer {value}")));
    }
    if body.is_some() {
        headers.push(("Content-Type".into(), "application/json".into()));
    }
    let response = host::http_fetch(&HttpRequest {
        method: method.into(),
        url: url.into(),
        headers,
        body: body.map(|x| x.to_string().into_bytes()),
    })
    .map_err(|_| format!("{NAME} 网络请求失败"))?;
    match response.status {
        404 if method == "GET" => Ok(None),
        204 => Ok(Some(Value::Null)),
        200..=299 => serde_json::from_slice(&response.body)
            .map(Some)
            .map_err(|_| format!("{NAME} 返回了非 JSON 数据")),
        code => Err(format!("{NAME} HTTP {code}")),
    }
}

fn get(url: &str) -> Result<Option<Value>, String> {
    fetch("GET", url, None, None)
}

struct Query<'a> {
    kind: &'a str,
    name: &'a str,
    path: &'a str,
    year: Option<i32>,
    id: Option<u64>,
}
impl<'a> Query<'a> {
    fn new(kind: &'a str, raw: &'a str, path: &'a str, date: Option<i32>, id: Option<u64>) -> Self {
        let (name, in_name) = clean_title(raw);
        let in_path = path.rsplit(['/', '\\']).next().and_then(|part| {
            part.split(['(', '（'])
                .skip(1)
                .find_map(|p| year(p.get(..4)?))
        });
        Self {
            kind,
            name,
            path,
            year: date.or(in_name).or(in_path),
            id,
        }
    }
}

#[derive(Default)]
struct Record {
    id: u64,
    title: String,
    localized_title: Option<String>,
    overview: Option<String>,
    year: Option<i32>,
    rating: Option<f64>,
    tags: Vec<String>,
    genres: Vec<String>,
    studios: Vec<String>,
    poster: Option<String>,
}
impl Record {
    fn metadata(self) -> MetadataResult {
        MetadataResult {
            overview: self.overview,
            production_year: self.year,
            community_rating: self.rating,
            genres: self.genres,
            provider_ids: provider::ids(self.id),
            tagline: None,
            studios: self.studios,
            tags: self.tags,
            official_rating: None,
            end_date: None,
        }
    }
}

fn cached(item: &ItemSummary) -> Option<Value> {
    let key = uuid_key(&item.id)?;
    let v: Value = serde_json::from_slice(&host::get_state(&key)?).ok()?;
    (v["kind"] == item.kind).then_some(v)
}

fn remember(item: &ItemSummary, record: &Record) {
    let Some(key) = uuid_key(&item.id) else {
        return;
    };
    let compact = json!({"kind":item.kind,"id":record.id,"poster":record.poster});
    let data = compact.to_string();
    if host::get_state(&key).as_deref() != Some(data.as_bytes())
        && host::set_state(&key, Some(data.as_bytes())).is_err()
    {
        host::log(LogLevel::Warn, "插件缓存已满，请检查插件存储限额");
    }
}

fn query_item(
    item: &ItemSummary,
    ids: &[(String, String)],
    cfg: &Value,
) -> Result<Option<Record>, String> {
    if !KINDS.contains(&item.kind.as_str()) {
        return Ok(None);
    }
    let known = provider::known_id(ids);
    let query = Query::new(
        &item.kind,
        &item.name,
        item.path.as_deref().unwrap_or_default(),
        item.production_year,
        known,
    );
    let result = provider::lookup(&query, cfg)?;
    if let Some(data) = &result {
        remember(item, data);
    }
    Ok(result)
}

fn reply(status: u16, body: Value) -> PluginResponse {
    PluginResponse {
        status,
        headers: vec![
            (
                "content-type".into(),
                "application/json; charset=utf-8".into(),
            ),
            ("cache-control".into(), "no-store".into()),
        ],
        body: body.to_string().into_bytes(),
    }
}
struct Plugin;
impl Guest for Plugin {
    fn descriptor() -> PluginDescriptor {
        PluginDescriptor {
            id: ID.to_owned(),
            name: NAME.to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            description: env!("FERROFIN_PLUGIN_DESCRIPTION").to_owned(),
        }
    }
    fn default_config() -> String {
        CONFIG.into()
    }
    fn config_pages() -> Vec<ConfigPage> {
        let page = include_str!("settings.html").replace("__ID__", ID);
        vec![ConfigPage {
            name: env!("CARGO_PKG_NAME").to_owned(),
            content: page.into_bytes(),
            enable_in_main_menu: false,
        }]
    }
    fn declared_egress() -> Vec<String> {
        env!("FERROFIN_PLUGIN_EGRESS")
            .split(',')
            .map(str::to_owned)
            .collect()
    }
    fn provider_info() -> Option<ProviderDescriptor> {
        Some(ProviderDescriptor {
            name: NAME.into(),
            supported_kinds: KINDS.iter().map(|s| s.to_string()).collect(),
        })
    }
    fn metadata_lookup(
        item: ItemSummary,
        ids: Vec<(String, String)>,
    ) -> Result<Option<MetadataResult>, String> {
        Self::metadata_lookup_with_title(item, ids)
            .map(|answer| answer.map(|(metadata, _)| metadata))
    }

    fn metadata_lookup_with_title(
        item: ItemSummary,
        ids: Vec<(String, String)>,
    ) -> Result<Option<(MetadataResult, Option<String>)>, String> {
        let cfg = config();
        if cfg["Metadata"] == false {
            return Ok(None);
        }
        Ok(query_item(&item, &ids, &cfg)?.map(|mut record| {
            let title = if cfg["Title"] == false {
                None
            } else {
                record.localized_title.take()
            };
            (record.metadata(), title)
        }))
    }

    fn remote_images(item: ItemSummary) -> Result<Vec<ImageCandidate>, String> {
        let cfg = config();
        if cfg["Artwork"] == false || !KINDS.contains(&item.kind.as_str()) || item.kind == "Episode"
        {
            return Ok(vec![]);
        }
        // The image callback receives no provider IDs. Prefer the result already chosen by the metadata pass.
        let (id, poster) = if let Some(hit) =
            cached(&item).filter(|h| number(&h["id"]).is_some() && h["poster"].is_string())
        {
            (number(&hit["id"]).unwrap_or_default(), text(&hit["poster"]))
        } else if let Some(record) = query_item(&item, &[], &cfg)? {
            (record.id, record.poster)
        } else {
            return Ok(vec![]);
        };
        provider::images(item.kind.as_str(), id, poster, &cfg)
    }
    fn scan_targets() -> Vec<String> {
        vec![]
    }
    fn scan_media(_: ItemSummary) -> Result<(), String> {
        Ok(())
    }
    fn web_transforms() -> Vec<WebTransform> {
        vec![]
    }
    fn tasks() -> Vec<TaskDescriptor> {
        vec![TaskDescriptor {
            id: "sync-recent".into(),
            name: "Bangumi 补报已看".into(),
            description: "按配置检查最近 50 个已看条目，每次最多补报 5 条。".into(),
            category: "Bangumi".into(),
        }]
    }
    fn run_task(id: String) -> Result<(), String> {
        if id == "sync-recent" {
            scrobble::sync_recent()
        } else {
            Err("未知任务".into())
        }
    }
    fn on_event(event: String, payload: String) {
        if event == "PlaybackStopped" {
            scrobble::on_stop(&payload)
        }
    }
    fn handle_request(request: PluginRequest) -> PluginResponse {
        if !request.is_authenticated || !request.is_admin {
            return reply(403, json!({"error":"需要管理员权限"}));
        }
        if request.method != "POST" {
            return reply(405, json!({"error":"需要 POST 请求"}));
        }
        let Ok(data) = serde_json::from_slice::<Value>(request.body.as_deref().unwrap_or_default())
        else {
            return reply(400, json!({"error":"无效的请求"}));
        };
        if request.path == "/index" {
            return scrobble::import_index(&data);
        }
        if request.path != "/lookup" {
            return reply(404, json!({}));
        }
        let kind = data["kind"].as_str().unwrap_or("Movie");
        let name = data["name"].as_str().unwrap_or_default().trim();
        let id = number(&data["id"]);
        if !KINDS.contains(&kind) || name.len() > 240 || (id.is_none() && name.is_empty()) {
            return reply(400, json!({"error":"需要有效类型和名称或 ID"}));
        }
        let q = Query::new(
            kind,
            name,
            "",
            number(&data["year"]).and_then(|n| i32::try_from(n).ok()),
            id,
        );
        match provider::lookup(&q, &config()) {
            Ok(Some(r)) => reply(
                200,
                json!({"id":r.id,"title":r.title,"year":r.year,"rating":r.rating,"overview":r.overview,"poster":r.poster}),
            ),
            Ok(None) => reply(200, json!({"id":null})),
            Err(e) => reply(502, json!({"error":e})),
        }
    }
}
bindings::export!(Plugin with_types_in bindings);
