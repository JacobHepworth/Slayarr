//! Runs Cardigann tracker definitions, the YML files Prowlarr describes most of its indexers with.
//! A definition says how to sign in, what to request, and where a result's details are on the page.
use super::*;
use dom::{Dom, Selector};
use serde_yaml_ng::Value as Yml;
use site::{Ask, Found, Payload, Reply, Source};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;
use template::{Var, Vars, render, render_with, replace};

pub struct Definition(Yml);
static MISSING: Yml = Yml::Null;

fn at<'a>(v: &'a Yml, key: &str) -> &'a Yml {
    v.get(key).unwrap_or(&MISSING)
}
fn scalar(v: &Yml) -> Option<String> {
    match v {
        Yml::String(s) => Some(s.clone()),
        Yml::Bool(b) => Some(b.to_string()),
        Yml::Number(n) => Some(n.to_string()),
        _ => None,
    }
}
fn text(v: &Yml, key: &str) -> Option<String> {
    scalar(at(v, key))
}
fn yes(v: &Yml, key: &str) -> Option<bool> {
    match at(v, key) {
        Yml::Bool(b) => Some(*b),
        Yml::String(s) => Some(s.eq_ignore_ascii_case("true")),
        _ => None,
    }
}
fn list(v: &Yml) -> &[Yml] {
    v.as_sequence().map_or(&[], Vec::as_slice)
}
/// One value, or several.
fn strings(v: &Yml) -> Vec<String> {
    match v {
        Yml::Sequence(all) => all.iter().filter_map(scalar).collect(),
        v => scalar(v).into_iter().collect(),
    }
}
fn pairs(v: &Yml) -> Vec<(String, &Yml)> {
    v.as_mapping().into_iter().flatten().filter_map(|(k, v)| Some((scalar(k)?, v))).collect()
}

/// Newznab's category names, as definitions spell them.
const CATEGORIES: &[(u32, &str)] = &[
    (1000, "Console"), (1010, "Console/NDS"), (1020, "Console/PSP"), (1030, "Console/Wii"), (1040, "Console/XBox"),
    (1050, "Console/XBox 360"), (1060, "Console/Wiiware"), (1070, "Console/XBox 360 DLC"), (1080, "Console/PS3"),
    (1090, "Console/Other"), (1110, "Console/3DS"), (1120, "Console/PS Vita"), (1130, "Console/WiiU"),
    (1140, "Console/XBox One"), (1180, "Console/PS4"), (2000, "Movies"), (2010, "Movies/Foreign"), (2020, "Movies/Other"),
    (2030, "Movies/SD"), (2040, "Movies/HD"), (2045, "Movies/UHD"), (2050, "Movies/BluRay"), (2060, "Movies/3D"),
    (2070, "Movies/DVD"), (2080, "Movies/WEB-DL"), (2090, "Movies/x265"), (3000, "Audio"), (3010, "Audio/MP3"),
    (3020, "Audio/Video"), (3030, "Audio/Audiobook"), (3040, "Audio/Lossless"), (3050, "Audio/Other"), (3060, "Audio/Foreign"),
    (4000, "PC"), (4010, "PC/0day"), (4020, "PC/ISO"), (4030, "PC/Mac"), (4040, "PC/Mobile-Other"), (4050, "PC/Games"),
    (4060, "PC/Mobile-iOS"), (4070, "PC/Mobile-Android"), (5000, "TV"), (5010, "TV/WEB-DL"), (5020, "TV/Foreign"),
    (5030, "TV/SD"), (5040, "TV/HD"), (5045, "TV/UHD"), (5050, "TV/Other"), (5060, "TV/Sport"), (5070, "TV/Anime"),
    (5080, "TV/Documentary"), (5090, "TV/x265"), (6000, "XXX"), (6010, "XXX/DVD"), (6020, "XXX/WMV"), (6030, "XXX/XviD"),
    (6040, "XXX/x264"), (6045, "XXX/UHD"), (6050, "XXX/Pack"), (6060, "XXX/ImageSet"), (6070, "XXX/Other"), (6080, "XXX/SD"),
    (6090, "XXX/WEB-DL"), (7000, "Books"), (7010, "Books/Mags"), (7020, "Books/EBook"), (7030, "Books/Comics"),
    (7040, "Books/Technical"), (7050, "Books/Other"), (7060, "Books/Foreign"), (8000, "Other"), (8010, "Other/Misc"),
    (8020, "Other/Hashed"),
];
fn category(name: &str) -> Option<u32> {
    CATEGORIES.iter().find(|(_, n)| n.eq_ignore_ascii_case(name)).map(|(id, _)| *id)
}
/// A main category stands for everything in it, and the other way round.
fn overlap(a: u32, b: u32) -> bool {
    a == b || a / 1000 == b / 1000 && (a % 1000 == 0 || b % 1000 == 0)
}
struct Mapping {
    id: String,
    name: String,
    newznab: Option<u32>,
    default: bool,
}
impl Definition {
    pub fn parse(body: &str) -> Result<Self> {
        let mut v: Yml = serde_yaml_ng::from_str(body.trim_start_matches('\u{feff}')).context("Not a readable YML file")?;
        v.apply_merge()?;
        let d = Self(v);
        d.id()?;
        ensure!(at(&d.0, "search").is_mapping() && at(&d.0, "caps").is_mapping(), "Not a tracker definition");
        ensure!(!d.links().is_empty(), "The definition has no address");
        Ok(d)
    }
    pub fn id(&self) -> Result<String> {
        text(&self.0, "id")
            .or_else(|| text(&self.0, "site"))
            .filter(|s| !s.is_empty() && s.len() <= 100 && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)))
            .context("Not a tracker definition: it has no usable id")
    }
    pub fn name(&self) -> String {
        text(&self.0, "name").unwrap_or_else(|| self.id().unwrap_or_default())
    }
    pub fn privacy(&self) -> String {
        text(&self.0, "type").unwrap_or_default()
    }
    pub fn language(&self) -> String {
        text(&self.0, "language").unwrap_or_default()
    }
    pub fn description(&self) -> String {
        text(&self.0, "description").unwrap_or_default()
    }
    pub fn links(&self) -> Vec<String> {
        strings(at(&self.0, "links"))
    }
    /// The settings a person fills in, as form fields.
    pub fn settings(&self) -> Vec<Value> {
        let login = at(&self.0, "login");
        let Some(given) = at(&self.0, "settings").as_sequence() else {
            // Definitions that say nothing need an account when they sign in.
            return if login.is_mapping() {
                vec![
                    json!({"name":"username","label":"Username","type":"text","value":""}),
                    json!({"name":"password","label":"Password","type":"password","value":""}),
                ]
            } else {
                vec![]
            };
        };
        given
            .iter()
            .filter_map(|s| {
                let name = text(s, "name")?;
                let kind = text(s, "type").unwrap_or_else(|| "text".into());
                let label = text(s, "label").unwrap_or_else(|| name.clone());
                let value = text(s, "default").unwrap_or_default();
                if kind.starts_with("info") || kind.starts_with("cardigannCaptcha") {
                    let note = if value.is_empty() { label.clone() } else { value };
                    return Some(json!({"name":name,"label":label,"type":"info","value":plain(&note)}));
                }
                let low = name.to_lowercase();
                let secret = kind == "password" || ["cookie", "passkey", "apikey", "api_key", "rsskey", "token", "2fa", "pin"].iter().any(|w| low.contains(w));
                let mut out = json!({"name":name,"label":label,"type":match kind.as_str() {
                    "checkbox" | "select" => kind.as_str(),
                    "multi-select" => "text",
                    _ if secret => "password",
                    _ => "text",
                },"value":value});
                if kind == "select" {
                    let options = pairs(at(s, "options"));
                    if value.is_empty()
                        && let Some((first, _)) = options.first()
                    {
                        out["value"] = json!(first);
                    }
                    out["options"] = options.iter().map(|(k, v)| json!([k, scalar(v).unwrap_or_default()])).collect();
                } else if kind == "multi-select" {
                    out["value"] = json!(strings(at(s, "defaults")).join(","));
                }
                Some(out)
            })
            .collect()
    }
    fn mappings(&self) -> Vec<Mapping> {
        let caps = at(&self.0, "caps");
        let old = pairs(at(caps, "categories")).into_iter().map(|(id, v)| {
            let name = scalar(v).unwrap_or_default();
            Mapping { id, newznab: category(&name), name, default: false }
        });
        let new = list(at(caps, "categorymappings")).iter().filter_map(|m| {
            let name = text(m, "cat").unwrap_or_default();
            Some(Mapping {
                id: text(m, "id")?,
                newznab: category(&name),
                name: text(m, "desc").filter(|s| !s.is_empty()).unwrap_or(name),
                default: yes(m, "default") == Some(true),
            })
        });
        old.chain(new).collect()
    }
    pub fn caps(&self) -> Value {
        let modes = pairs(at(at(&self.0, "caps"), "modes"))
            .into_iter()
            .map(|(k, v)| (k, json!(strings(v))))
            .collect::<serde_json::Map<_, _>>();
        let mut ids = self.mappings().iter().filter_map(|m| m.newznab).collect::<Vec<_>>();
        ids.sort_unstable();
        ids.dedup();
        let categories = ids
            .into_iter()
            .map(|id| json!({"id":id,"name":CATEGORIES.iter().find(|(n, _)| *n == id).map_or("", |c| c.1)}))
            .collect::<Vec<_>>();
        json!({"modes":modes,"categories":categories})
    }
    /// Results per page, for definitions that can ask for more than one.
    pub fn page_size(&self) -> usize {
        self.paging("pageSize")
    }
    fn paging(&self, key: &str) -> usize {
        let search = at(&self.0, "search");
        text(search, key).or_else(|| text(search, &key.to_lowercase())).and_then(|n| n.parse().ok()).unwrap_or(0)
    }
    fn charset(&self) -> &'static encoding_rs::Encoding {
        text(&self.0, "encoding")
            .and_then(|e| encoding_rs::Encoding::for_label(e.as_bytes()))
            .unwrap_or(encoding_rs::UTF_8)
    }
}
fn plain(html: &str) -> String {
    let doc = dom::html(html);
    doc.text(0).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A page, or the part of an API's answer that a definition points into.
#[derive(Clone, Copy)]
enum Place<'a> {
    Page(&'a Dom, usize),
    /// A result, and the entry it belongs to.
    Json(&'a Value, &'a Value),
}
struct Run<'a> {
    source: &'a Source,
    def: &'a Definition,
    vars: Vars,
    /// Why the first unreadable row was skipped.
    trouble: Option<String>,
    /// The most rows a page had, before any were left out.
    rows: usize,
}
static LAST: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);
impl<'a> Run<'a> {
    fn new(source: &'a Source, def: &'a Definition) -> Self {
        let mut vars = Vars::from([
            (".Config.sitelink".into(), Var::text(&*source.base)),
            (".True".into(), Var::text("True")),
            (".False".into(), Var::Nil),
            (".Today.Year".into(), Var::text(dates::civil(dates::now()).0.to_string())),
        ]);
        for s in def.settings() {
            let name = s["name"].as_str().unwrap_or_default();
            let value = source.text(name);
            let var = match s["type"].as_str() {
                Some("checkbox") if value.eq_ignore_ascii_case("true") => Var::text("True"),
                Some("checkbox" | "info") => Var::Nil,
                _ => Var::text(value),
            };
            vars.insert(format!(".Config.{name}"), var);
        }
        Self { source, def, vars, trouble: None, rows: 0 }
    }
    fn fill(&self, source: &str) -> Result<String> {
        render(source, &self.vars)
    }
    /// Values inside an address are escaped in the tracker's own character set.
    fn address(&self, source: &str) -> Result<String> {
        render_with(source, &self.vars, &|s| self.escape(s))
    }
    fn escape(&self, s: &str) -> String {
        form_urlencoded::byte_serialize(&self.def.charset().encode(s).0).collect()
    }
    fn query(&self, pairs: &[(String, String)]) -> String {
        pairs.iter().map(|(k, v)| format!("{}={}", self.escape(k), self.escape(v))).collect::<Vec<_>>().join("&")
    }
    fn body(&self, reply: &Reply) -> String {
        let named = reply.header("content-type").and_then(|t| {
            let (_, name) = t.split_once("charset=")?;
            encoding_rs::Encoding::for_label(name.trim_matches(['"', ' ', ';']).as_bytes())
        });
        let own = self.def.charset();
        let use_ = if own == encoding_rs::UTF_8 { named.unwrap_or(own) } else { own };
        use_.decode(&reply.body).0.into_owned()
    }
    fn headers(&self, v: &Yml) -> Result<Vec<(String, String)>> {
        let mut out = vec![];
        for (name, values) in pairs(v) {
            for value in strings(values) {
                out.push((name.clone(), self.fill(&value)?));
            }
        }
        Ok(out)
    }
    fn send(&self, ask: &Ask) -> Result<Reply> {
        if let Some(wait) = text(&self.def.0, "requestDelay").and_then(|s| s.parse::<f64>().ok()).filter(|s| *s > 0.) {
            let wait = Duration::from_secs_f64(wait.min(30.));
            let last = LAST.lock().ok().and_then(|l| l.get(&self.source.name).copied());
            if let Some(last) = last {
                std::thread::sleep(wait.saturating_sub(last.elapsed()));
            }
            if let Ok(mut all) = LAST.lock() {
                all.insert(self.source.name.clone(), Instant::now());
            }
        }
        self.source.send(ask)
    }

    // Reading values.

    /// The value a block describes. Nothing when it isn't there.
    fn value(&self, block: &Yml, place: Place) -> Result<Option<String>> {
        if let Some(t) = scalar(block).or_else(|| text(block, "text")) {
            return Ok(Some(self.filter(self.fill(&t)?, at(block, "filters"))?));
        }
        let found = match place {
            Place::Page(dom, id) => self.from_page(block, dom, id)?,
            Place::Json(row, parent) => self.from_json(block, row, parent)?,
        };
        found.map(|v| self.filter(v.trim().to_owned(), at(block, "filters"))).transpose()
    }
    fn from_page(&self, block: &Yml, dom: &Dom, id: usize) -> Result<Option<String>> {
        let mut spot = id;
        if let Some(s) = text(block, "selector").filter(|s| !s.trim().is_empty()) {
            let s = self.fill(&s)?;
            let hit = match s.trim().strip_prefix(":root") {
                Some(rest) => dom.first(0, &Selector::new(rest.trim())?),
                None => {
                    let want = Selector::new(&s)?;
                    if dom.matches(id, &want) { Some(id) } else { dom.first(id, &want) }
                }
            };
            let Some(hit) = hit else { return Ok(None) };
            spot = hit;
        }
        let cases = pairs(at(block, "case"));
        if !cases.is_empty() {
            for (test, result) in cases {
                let want = Selector::new(&self.fill(&test)?)?;
                if test == "*" || dom.matches(spot, &want) || dom.first(spot, &want).is_some() {
                    return Ok(Some(self.fill(&scalar(result).unwrap_or_default())?));
                }
            }
            return Ok(None);
        }
        if let Some(name) = text(block, "attribute") {
            return Ok(dom.attr(spot, &self.fill(&name)?).map(str::to_owned));
        }
        if let Some(remove) = text(block, "remove") {
            let skip = dom.select(spot, &Selector::new(&self.fill(&remove)?)?);
            return Ok(Some(dom.text_without(spot, &skip)));
        }
        Ok(Some(dom.text(spot)))
    }
    fn from_json(&self, block: &Yml, row: &Value, parent: &Value) -> Result<Option<String>> {
        let mut v = row;
        if let Some(s) = text(block, "selector") {
            let s = self.fill(&s)?;
            let hit = match s.trim().strip_prefix("..") {
                Some(up) => pick(parent, up),
                None => pick(row, s.trim()),
            };
            let Some(hit) = hit else { return Ok(None) };
            v = hit;
        }
        if let Some(name) = text(block, "attribute") {
            let Some(hit) = pick(v, &self.fill(&name)?) else { return Ok(None) };
            v = hit;
        }
        let Some(value) = shown(v) else { return Ok(None) };
        let cases = pairs(at(block, "case"));
        if cases.is_empty() {
            return Ok(Some(value));
        }
        for (test, result) in cases {
            if test == "*" || self.fill(&test)?.eq_ignore_ascii_case(value.trim()) {
                return Ok(Some(self.fill(&scalar(result).unwrap_or_default())?));
            }
        }
        Ok(None)
    }
    fn filter(&self, mut v: String, filters: &Yml) -> Result<String> {
        for f in list(filters) {
            let name = text(f, "name").unwrap_or_default();
            let raw = strings(at(f, "args"));
            let args = raw.iter().map(|a| self.fill(a)).collect::<Result<Vec<_>>>()?;
            let arg = |n: usize| args.get(n).map(String::as_str).with_context(|| format!("Filter {name} needs a value"));
            v = match name.as_str() {
                "querystring" => {
                    let query = v.split_once('?').map_or("", |p| p.1).replace("&amp;", "&");
                    let want = arg(0)?;
                    form_urlencoded::parse(query.as_bytes()).find(|(k, _)| k == want).map_or(String::new(), |p| p.1.into_owned())
                }
                "timeparse" | "dateparse" => match dates::by_layout(&v, arg(0)?) {
                    Some(at) => dates::write(at),
                    None => v,
                },
                "timeago" | "reltime" => dates::time_ago(&v).map(dates::write).unwrap_or(v),
                "fuzzytime" => dates::any(&v).map(dates::write).unwrap_or(v),
                "regexp" => {
                    let hit = template::pattern(arg(0)?)?.captures(&v)?;
                    hit.and_then(|c| c.get(1).or(c.get(0)).map(|m| m.as_str().to_owned())).unwrap_or_default()
                }
                "re_replace" => replace(&v, arg(0)?, arg(1).unwrap_or(""))?,
                "split" => {
                    let parts = v.split(arg(0)?.chars().next().unwrap_or(' ')).collect::<Vec<_>>();
                    let n = arg(1)?.trim().parse::<i64>()?;
                    let n = if n < 0 { parts.len() as i64 + n } else { n };
                    parts.get(usize::try_from(n).unwrap_or(usize::MAX)).unwrap_or(&"").to_string()
                }
                "replace" => {
                    let from = arg(0)?;
                    if from.is_empty() { v } else { v.replace(from, arg(1).unwrap_or("")) }
                }
                "trim" => match args.first().and_then(|a| a.chars().next()) {
                    Some(c) => v.trim_matches(c).to_owned(),
                    None => v.trim().to_owned(),
                },
                "prepend" => arg(0)?.to_owned() + &v,
                "append" => v + arg(0)?,
                "tolower" => v.to_lowercase(),
                "toupper" => v.to_uppercase(),
                "urldecode" => form_urlencoded::parse(format!("v={}", v.replace('&', "%26")).as_bytes()).next().map_or(String::new(), |p| p.1.into_owned()),
                "urlencode" => self.escape(&v),
                "htmldecode" => dom::html(&v.replace('<', "&lt;")).text(0),
                "htmlencode" => v.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;"),
                "validfilename" => v.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect(),
                "diacritics" => v.chars().map(|c| tokens::plain_letter(c).map_or(c.to_string(), str::to_owned)).collect(),
                "jsonjoinarray" => {
                    let doc: Value = serde_json::from_str(&v)?;
                    let items = pick(&doc, arg(0)?).and_then(Value::as_array).cloned().unwrap_or_default();
                    items.iter().filter_map(shown).collect::<Vec<_>>().join(arg(1).unwrap_or(","))
                }
                "validate" => {
                    let allowed = arg(0)?.to_lowercase();
                    let allowed = allowed.split([',', ' ', '/', ')', '(', '.', ';', '[', ']', '"', '|', ':']).filter(|s| !s.is_empty()).collect::<Vec<_>>();
                    let own = v.to_lowercase();
                    own.split([',', ' ', '/', ')', '(', '.', ';', '[', ']', '"', '|', ':']).filter(|w| allowed.contains(w)).collect::<Vec<_>>().join(",")
                }
                "hexdump" | "strdump" => v,
                _ => bail!("Unknown filter {name}"),
            };
        }
        Ok(v)
    }

    // Signing in.

    fn check_errors(&self, checks: &Yml, page: &str, url: &str) -> Result<()> {
        if checks.is_null() {
            return Ok(());
        }
        let dom = dom::html(page);
        for e in list(checks) {
            if let Some(path) = text(e, "path")
                && !url.contains(path.trim_start_matches('/'))
            {
                continue;
            }
            let Some(s) = text(e, "selector") else { continue };
            let Some(hit) = dom.first(0, &Selector::new(&self.fill(&s)?)?) else { continue };
            let message = match at(e, "message") {
                Yml::Null => dom.text(hit),
                m => self.value(m, Place::Page(&dom, 0))?.unwrap_or_default(),
            };
            let message = message.split_whitespace().collect::<Vec<_>>().join(" ");
            bail!("{} refused the request: {}", self.source.name, message.chars().take(300).collect::<String>());
        }
        Ok(())
    }
    fn sign_in(&self) -> Result<()> {
        let login = at(&self.def.0, "login");
        if !login.is_mapping() {
            return Ok(());
        }
        site::sign_out(&self.source.name);
        for cookie in strings(at(login, "cookies")) {
            self.source.set_cookies(&self.fill(&cookie)?)?;
        }
        let page = site::join(&self.source.base, &self.address(&text(login, "path").unwrap_or_default())?);
        let headers = self.headers(match at(login, "headers") {
            Yml::Null => at(at(&self.def.0, "search"), "headers"),
            own => own,
        })?;
        let mut inputs = vec![];
        for (name, v) in pairs(at(login, "inputs")) {
            inputs.push((name, self.fill(&scalar(v).unwrap_or_default())?));
        }
        let ask = Ask { headers: headers.clone(), ..Ask::get(&page) };
        let method = text(login, "method").unwrap_or_else(|| "form".into());
        let reply = match method.as_str() {
            "cookie" => {
                let line = inputs.iter().find(|(k, _)| k == "cookie").map(|(_, v)| v.clone()).unwrap_or_else(|| self.source.text("cookie").to_owned());
                ensure!(!line.is_empty(), "Enter the cookie of a signed-in browser for {}", self.source.name);
                return self.source.set_cookies(&line);
            }
            "get" => {
                let sep = if page.contains('?') { '&' } else { '?' };
                self.send(&Ask { url: format!("{page}{sep}{}", self.query(&inputs)), ..ask })?
            }
            "oneurl" => {
                let tail = inputs.iter().find(|(k, _)| k == "oneurl").map_or("", |(_, v)| v);
                self.send(&Ask { url: format!("{page}{tail}"), ..ask })?
            }
            "post" => self.send(&Ask { body: Some(self.query(&inputs)), ..ask })?,
            "form" => self.sign_in_by_form(login, ask, inputs)?,
            other => bail!("Unsupported sign-in method {other}"),
        };
        self.check_errors(at(login, "error"), &self.body(&reply), &reply.url)?;
        let test = at(login, "test");
        if let Some(path) = text(test, "path") {
            let url = site::join(&self.source.base, &self.address(&path)?);
            let reply = self.send(&Ask { headers, follow: false, ..Ask::get(&url) })?;
            ensure!(reply.redirect().is_none(), "Sign-in failed for {}. Check the account.", self.source.name);
            if let Some(s) = text(test, "selector") {
                let dom = dom::html(&self.body(&reply));
                ensure!(dom.first(0, &Selector::new(&self.fill(&s)?)?).is_some(), "Sign-in failed for {}. Check the account.", self.source.name);
            }
        }
        logs::later(format!("Signed in to {}", self.source.name));
        Ok(())
    }
    fn sign_in_by_form(&self, login: &Yml, ask: Ask, inputs: Vec<(String, String)>) -> Result<Reply> {
        let first = self.send(&ask)?;
        let page = self.body(&first);
        let dom = dom::html(&page);
        let wanted = text(login, "form").unwrap_or_else(|| "form".into());
        let form = dom.first(0, &Selector::new(&wanted)?).with_context(|| format!("{} shows no sign-in form", self.source.name))?;
        if let Some(s) = text(at(login, "captcha"), "selector") {
            ensure!(
                dom.first(0, &Selector::new(&s)?).is_none(),
                "{} asks for a captcha. Sign in with a browser and use its cookie, if the definition accepts one.",
                self.source.name
            );
        }
        let mut fields: Vec<(String, String)> = vec![];
        let mut put = |name: String, value: String| match fields.iter_mut().find(|(k, _)| *k == name) {
            Some(f) => f.1 = value,
            None => fields.push((name, value)),
        };
        for id in dom.select(form, &Selector::new("input[name], textarea[name], select[name], button[name]")?) {
            let kind = dom.attr(id, "type").unwrap_or_default().to_lowercase();
            if dom.attr(id, "disabled").is_some() || matches!(kind.as_str(), "checkbox" | "radio") && dom.attr(id, "checked").is_none() {
                continue;
            }
            put(dom.attr(id, "name").unwrap_or_default().into(), dom.attr(id, "value").unwrap_or_default().into());
        }
        for (name, value) in inputs {
            let name = if yes(login, "selectors") == Some(true) {
                let hit = dom.first(form, &Selector::new(&name)?).context("Sign-in field not found")?;
                dom.attr(hit, "name").context("Sign-in field has no name")?.to_owned()
            } else {
                name
            };
            put(name, value);
        }
        for (name, block) in pairs(at(login, "selectorinputs")) {
            if let Some(value) = self.value(block, Place::Page(&dom, 0))? {
                put(name, value);
            }
        }
        let action = dom.attr(form, "action").unwrap_or_default().to_owned();
        let to = match text(login, "submitpath") {
            Some(path) => site::join(&self.source.base, &self.address(&path)?),
            None if action.is_empty() => first.url.clone(),
            None => site::join(&first.url, &action),
        };
        let mut extra = vec![];
        for (name, block) in pairs(at(login, "getselectorinputs")) {
            extra.push((name, self.value(block, Place::Page(&dom, 0))?.unwrap_or_default()));
        }
        let url = if extra.is_empty() { to } else { format!("{to}{}{}", if to.contains('?') { '&' } else { '?' }, self.query(&extra)) };
        let mut headers = ask.headers;
        headers.push(("Referer".into(), first.url.clone()));
        self.send(&Ask { url, headers, body: Some(self.query(&fields)), follow: true })
    }
    fn ready(&self) -> Result<()> {
        if at(&self.def.0, "login").is_mapping() && self.source.cookies().is_empty() {
            self.sign_in()?;
        }
        Ok(())
    }
    /// A redirect, or a page without the mark of a signed-in account.
    fn signed_out(&self, reply: &Reply, page: &str) -> Result<bool> {
        let login = at(&self.def.0, "login");
        if !login.is_mapping() {
            return Ok(false);
        }
        if reply.redirect().is_some() {
            return Ok(true);
        }
        let html = reply.header("content-type").is_none_or(|t| t.contains("html"));
        let Some(s) = text(at(login, "test"), "selector").filter(|_| html) else { return Ok(false) };
        Ok(dom::html(page).first(0, &Selector::new(&self.fill(&s)?)?).is_none())
    }
    /// Asks, and signs in again once when the session has ended.
    fn fetch(&self, ask: &Ask) -> Result<(Reply, String)> {
        let reply = self.send(ask)?;
        let page = self.body(&reply);
        if !self.signed_out(&reply, &page)? {
            return Ok((reply, page));
        }
        self.sign_in()?;
        let reply = self.send(ask)?;
        ensure!(reply.redirect().is_none(), "{} sent the request elsewhere. Check its settings and your account.", self.source.name);
        let page = self.body(&reply);
        Ok((reply, page))
    }
}

/// Follows a path such as `data.items[0].name`, with `:has()` and similar tests at the end.
fn pick<'v>(v: &'v Value, path: &str) -> Option<&'v Value> {
    let mut v = v;
    let path = path.trim().trim_start_matches('$').trim_start_matches('.');
    let mut rest = path;
    while !rest.is_empty() {
        if let Some(inner) = rest.strip_prefix('[') {
            let (key, after) = inner.split_once(']')?;
            let key = key.trim_matches(['\'', '"']);
            v = match key.parse::<usize>() {
                Ok(n) if v.is_array() => v.get(n)?,
                _ => v.get(key)?,
            };
            rest = after.strip_prefix('.').unwrap_or(after);
        } else {
            let end = rest.find(['.', '[']).unwrap_or(rest.len());
            v = v.get(&rest[..end])?;
            rest = rest[end..].strip_prefix('.').unwrap_or(&rest[end..]);
        }
    }
    Some(v)
}
fn shown(v: &Value) -> Option<String> {
    match v {
        Value::Null => None,
        Value::String(s) => Some(s.clone()),
        Value::Array(all) => Some(all.iter().filter_map(shown).collect::<Vec<_>>().join(",")),
        v => Some(v.to_string()),
    }
}
/// Row selectors for JSON may end in tests on each entry.
fn json_rows<'v>(doc: &'v Value, selector: &str) -> Result<Vec<&'v Value>> {
    let split = selector.find([':']).unwrap_or(selector.len());
    let (path, mut tests) = selector.split_at(split);
    let mut rows = match pick(doc, path) {
        Some(Value::Array(all)) => all.iter().collect(),
        Some(Value::Object(all)) if !path.trim_start_matches('$').is_empty() => all.values().collect(),
        Some(v @ Value::Object(_)) => vec![v],
        _ => vec![],
    };
    while let Some(rest) = tests.strip_prefix(':') {
        let (name, rest) = rest.split_once('(').context("Unsupported row selector")?;
        let mut depth = 1;
        let end = rest
            .char_indices()
            .find(|(_, c)| {
                depth += match c {
                    '(' => 1,
                    ')' => -1,
                    _ => 0,
                };
                depth == 0
            })
            .context("Unsupported row selector")?
            .0;
        let inner = rest[..end].trim();
        // The inner path may ask for a text of its own.
        let (key, want) = match inner.split_once(":contains(") {
            Some((k, w)) => (k, Some(w.trim_end_matches(')').trim_matches(['"', '\'']))),
            None => (inner, None),
        };
        let quoted = inner.trim_matches(['"', '\'']);
        rows.retain(|row| {
            let has = || pick(row, key).and_then(shown).is_some_and(|v| want.is_none_or(|w| v.contains(w)));
            match name {
                "has" => has(),
                "not" => !has(),
                "contains" => row.to_string().contains(quoted),
                _ => true,
            }
        });
        tests = rest[end + 1..].trim_start();
    }
    Ok(rows)
}

pub fn search(source: &Source, def: &Definition, f: &Fields) -> Result<(Vec<Value>, bool)> {
    let mut run = Run::new(source, def);
    let get = |k: &str| f.get(k).map(|s| s.trim()).filter(|s| !s.is_empty());
    let kind = get("t").unwrap_or("search");
    let part = site::episode(f);
    let year = template::pattern(r"\((\d{4})\)$")?.captures(get("q").unwrap_or_default())?.map(|c| c[1].to_owned());
    let q = site::words(get("q").unwrap_or_default());
    let both = format!("{q} {part}").trim().to_owned();
    let mut set = |k: &str, v: Option<&str>| {
        run.vars.insert(format!(".Query.{k}"), v.map_or(Var::Nil, Var::text));
    };
    set("Type", Some(match kind { "tvsearch" => "tv-search", "movie" => "movie-search", "music" => "music-search", "book" => "book-search", _ => "search" }));
    set("Q", Some(&*q).filter(|s| !s.is_empty()));
    set("Keywords", Some(&*both).filter(|s| !s.is_empty()));
    set("Year", get("year").or(year.as_deref()));
    set("Season", get("season"));
    set("Ep", get("ep"));
    set("Episode", Some(&*part).filter(|s| !s.is_empty()));
    let imdb = get("imdbid").map(|s| s.trim_start_matches("tt"));
    set("IMDBID", imdb.map(|s| format!("tt{s}")).as_deref());
    set("IMDBIDShort", imdb);
    for (name, key) in [("TMDBID", "tmdbid"), ("TVDBID", "tvdbid"), ("Limit", "limit"), ("Offset", "offset"), ("Genre", "genre"), ("Album", "album"), ("Artist", "artist"), ("Author", "author"), ("Title", "title"), ("Publisher", "publisher")] {
        set(name, get(key));
    }
    let size = def.page_size();
    if size > 0 {
        let offset = get("offset").and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
        set("Page", Some(&(offset / size + def.paging("firstPageNumber")).to_string()));
    }
    let settings = at(&def.0, "search");
    let keywords = run.filter(both.clone(), at(settings, "keywordsfilters"))?;
    run.vars.insert(".Keywords".into(), Var::text(keywords));

    let mappings = def.mappings();
    let wanted = get("cat").unwrap_or_default().split(',').filter_map(|c| c.trim().parse::<u32>().ok()).collect::<Vec<_>>();
    let mut categories: Vec<String> = vec![];
    for m in &mappings {
        if m.newznab.is_some_and(|c| wanted.iter().any(|w| overlap(*w, c))) && !categories.contains(&m.id) {
            categories.push(m.id.clone());
        }
    }
    ensure!(wanted.is_empty() || mappings.is_empty() || !categories.is_empty(), "{} has none of the selected categories", source.name);
    if categories.is_empty() {
        categories = mappings.iter().filter(|m| m.default).map(|m| m.id.clone()).collect();
    }
    run.ready()?;
    let single = [settings.clone()];
    let paths = match at(settings, "paths") {
        Yml::Sequence(all) => all.as_slice(),
        _ => &single,
    };
    let mut out: Vec<Value> = vec![];
    for path in paths {
        let own = strings(at(path, "categories"));
        let mut used = categories.clone();
        if !own.is_empty() && !categories.is_empty() {
            let inverted = own[0] == "!";
            used.retain(|c| own.contains(c) != inverted);
            if used.is_empty() {
                continue;
            }
        }
        run.vars.insert(".Categories".into(), Var::List(used));
        let rows = match one_path(&mut run, settings, path, &mappings, &wanted, &q) {
            // What came before the limit counts.
            Err(e) if e.is::<limits::Reached>() && !out.is_empty() => break,
            rows => rows?,
        };
        for row in rows {
            if !out.iter().any(|r| r["url"] == row["url"]) {
                out.push(row);
            }
        }
    }
    if let (true, Some(why)) = (out.is_empty(), &run.trouble) {
        bail!("Could not read the results of {}. {why}", source.name);
    }
    if let Some(why) = &run.trouble {
        logs::later(format!("Reading some results of {} failed, so they were left out. {why}", source.name));
    }
    Ok((out, size > 0 && run.rows >= size))
}
fn inputs(run: &Run, settings: &Yml, path: &Yml) -> Result<Vec<(String, String)>> {
    let empty = yes(settings, "allowEmptyInputs") == Some(true);
    let mut out: Vec<(String, String)> = vec![];
    let shared = if yes(path, "inheritinputs") == Some(false) { &MISSING } else { at(settings, "inputs") };
    // Without a list of paths, the search itself is the only path.
    let own = if at(settings, "paths").is_sequence() { at(path, "inputs") } else { &MISSING };
    for (name, v) in pairs(shared).into_iter().chain(pairs(own)) {
        let raw = scalar(v).unwrap_or_default();
        if name == "$raw" {
            let line = run.address(&raw)?;
            out.extend(form_urlencoded::parse(line.trim_start_matches(['?', '&']).as_bytes()).into_owned());
            continue;
        }
        let value = run.fill(&raw)?;
        if empty || !value.is_empty() {
            out.push((name, value));
        }
    }
    Ok(out)
}
fn one_path(run: &mut Run, settings: &Yml, path: &Yml, mappings: &[Mapping], wanted: &[u32], q: &str) -> Result<Vec<Value>> {
    let mut url = site::join(&run.source.base, &run.address(&text(path, "path").unwrap_or_default())?);
    let query = run.query(&inputs(run, settings, path)?);
    let post = text(path, "method").is_some_and(|m| m.eq_ignore_ascii_case("post"));
    if !post && !query.is_empty() {
        // Some trackers separate their parameters with a semicolon.
        let sep = text(path, "queryseparator").unwrap_or_else(|| "&".into());
        url = format!("{url}{}{}", if url.contains('?') { "&" } else { "?" }, query.replace('&', &sep));
    }
    let follow = yes(path, "followredirect").or(yes(&run.def.0, "followredirect")) == Some(true);
    let ask = Ask { url, headers: run.headers(at(settings, "headers"))?, body: post.then_some(query), follow };
    run.source.budget.take()?;
    let (reply, mut page) = run.fetch(&ask)?;
    if reply.redirect().is_some() {
        bail!("{} sent the search elsewhere. Its address may have changed.", run.source.name);
    }
    let response = at(path, "response");
    if let Some(none) = text(response, "noResultsMessage") {
        if none.is_empty() && page.trim().is_empty() || !none.is_empty() && page.contains(&none) {
            return Ok(vec![]);
        }
    }
    let rows = at(settings, "rows");
    let selector = run.fill(&text(rows, "selector").unwrap_or_default())?;
    let mut out = vec![];
    match text(response, "type").as_deref() {
        Some("json") => {
            let doc: Value = serde_json::from_str(page.trim_start_matches('\u{feff}')).with_context(|| format!("{} did not answer with JSON. Check its settings.", run.source.name))?;
            if let Some(count) = text(at(rows, "count"), "selector") {
                let n = pick(&doc, &run.fill(&count)?).and_then(shown).and_then(|n| n.parse::<f64>().ok());
                if n.is_none_or(|n| n < 1.) {
                    return Ok(out);
                }
            }
            let inner = text(rows, "attribute");
            let found = json_rows(&doc, &selector)?;
            run.rows = run.rows.max(found.len());
            for row in found {
                let (part, parent) = match &inner {
                    Some(name) => match pick(row, name) {
                        Some(v) => (v, row),
                        None if yes(rows, "missingAttributeEqualsNoResults") == Some(true) => continue,
                        None => bail!("{} left out part of a result", run.source.name),
                    },
                    None => (row, row),
                };
                let several = yes(rows, "multiple") == Some(true);
                let parts = match part {
                    Value::Array(all) if several => all.iter().collect(),
                    Value::Object(all) if several && inner.is_some() => all.values().collect(),
                    v => vec![v],
                };
                for part in parts {
                    out.extend(result(run, settings, Place::Json(part, parent), mappings, wanted, q)?);
                }
            }
        }
        kind => {
            page = run.filter(page, at(settings, "preprocessingfilters"))?;
            let mut dom = if kind == Some("xml") { dom::xml(&page)? } else { dom::html(&page) };
            if kind != Some("xml") {
                run.check_errors(at(settings, "error"), &page, &reply.url)?;
            }
            if let Some(count) = at(rows, "count").as_mapping().map(|_| at(rows, "count")) {
                let n = run.value(count, Place::Page(&dom, 0))?.and_then(|s| digits(&s));
                if n.is_none_or(|n| n < 1) {
                    return Ok(out);
                }
            }
            let mut found = dom.select(0, &Selector::new(&selector)?);
            let after = text(rows, "after").and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
            if after > 0 {
                let groups = found.chunks(after + 1).map(<[usize]>::to_vec).collect::<Vec<_>>();
                found.clear();
                for group in groups {
                    for extra in &group[1..] {
                        dom.absorb(group[0], *extra);
                    }
                    found.push(group[0]);
                }
            }
            if let Some(remove) = text(rows, "remove") {
                let remove = Selector::new(&run.fill(&remove)?)?;
                for row in &found {
                    for id in dom.select(*row, &remove) {
                        dom.detach(id);
                    }
                }
            }
            run.rows = run.rows.max(found.len());
            for row in found {
                out.extend(result(run, settings, Place::Page(&dom, row), mappings, wanted, q)?);
            }
        }
    }
    Ok(out)
}
fn digits(s: &str) -> Option<u64> {
    let s: String = s.chars().filter(char::is_ascii_digit).collect();
    s.parse().ok()
}
/// The date in a heading above the row, for trackers that group results by day.
fn heading(run: &Run, rows: &Yml, dom: &Dom, row: usize) -> Result<Option<i64>> {
    let block = at(rows, "dateheaders");
    if !block.is_mapping() {
        return Ok(None);
    }
    let mut spot = Some(row);
    while let Some(id) = spot {
        let mut before = dom.before(id);
        while let Some(n) = before {
            if let Some(v) = run.value(block, Place::Page(dom, n))?
                && let Some(at) = dates::any(&v)
            {
                return Ok(Some(at));
            }
            before = dom.before(n);
        }
        spot = dom.parent(id);
    }
    Ok(None)
}
/// One row as a release, or nothing when it can't be read or isn't wanted.
fn result(run: &mut Run, settings: &Yml, place: Place, mappings: &[Mapping], wanted: &[u32], q: &str) -> Result<Option<Value>> {
    let mut r = Found::default();
    let (mut link, mut magnet, mut hash) = (String::new(), String::new(), String::new());
    let (mut down, mut up) = (None, None);
    let mut newznab: Vec<u32> = vec![];
    run.vars.retain(|k, _| !k.starts_with(".Result."));
    for (key, block) in pairs(at(settings, "fields")) {
        let mut parts = key.split('|');
        let name = parts.next().unwrap_or_default().to_owned();
        let notes = parts.collect::<Vec<_>>();
        let optional = yes(block, "optional") == Some(true)
            || notes.contains(&"optional")
            || matches!(name.as_str(), "imdb" | "imdbid" | "tmdbid" | "rageid" | "tvdbid" | "tvmazeid" | "traktid" | "doubanid" | "minimumratio" | "minimumseedtime" | "poster" | "banner" | "description" | "genre");
        let value = match run.value(block, place) {
            Ok(Some(v)) if !(v.is_empty() && optional) => v,
            Ok(_) | Err(_) if optional => match text(block, "default") {
                Some(d) => run.fill(&d)?,
                None => {
                    run.vars.insert(format!(".Result.{name}"), Var::Nil);
                    continue;
                }
            },
            // A row without a required detail is skipped, as Prowlarr does.
            Ok(None) => {
                run.trouble.get_or_insert_with(|| format!("Results have no {name}"));
                return Ok(None);
            }
            Err(e) => {
                run.trouble.get_or_insert_with(|| format!("{name}: {e}"));
                return Ok(None);
            }
            Ok(Some(v)) => v,
        };
        let value = match name.as_str() {
            "download" => {
                if value.starts_with("magnet:") {
                    magnet.clone_from(&value);
                } else if !value.is_empty() {
                    link = site::join(&run.source.base, &value);
                }
                value
            }
            "magnet" => {
                magnet.clone_from(&value);
                value
            }
            "infohash" => {
                hash.clone_from(&value);
                value
            }
            "details" | "comments" => site::join(&run.source.base, &value),
            "title" => {
                if notes.contains(&"append") {
                    r.title += &value;
                } else {
                    r.title.clone_from(&value);
                }
                r.title.clone()
            }
            "size" => {
                r.size = site::bytes(&value);
                r.size.to_string()
            }
            "seeders" => {
                r.seeders = digits(&value);
                value
            }
            "leechers" => {
                r.leechers = digits(&value);
                value
            }
            "date" => {
                r.date = dates::any(&value);
                r.date.map(dates::write).unwrap_or(value)
            }
            "downloadvolumefactor" => {
                down = value.trim().replace(',', ".").parse().ok();
                value
            }
            "uploadvolumefactor" => {
                up = value.trim().replace(',', ".").parse().ok();
                value
            }
            "minimumratio" => {
                r.ratio = site::ratio(&value);
                value
            }
            "minimumseedtime" => {
                r.minutes = site::minutes(&value);
                value
            }
            "tmdbid" => {
                r.tmdb = digits(&value).map(|n| n as i64);
                value
            }
            "category" | "categorydesc" => {
                let own = |m: &&Mapping| if name == "category" { m.id.eq_ignore_ascii_case(value.trim()) } else { m.name.eq_ignore_ascii_case(value.trim()) };
                let found = mappings.iter().filter(own).filter_map(|m| m.newznab).collect::<Vec<_>>();
                if notes.contains(&"noappend") || !found.is_empty() && name == "category" && newznab.is_empty() {
                    newznab = found;
                } else {
                    newznab.extend(found);
                }
                value
            }
            _ => value,
        };
        run.vars.insert(format!(".Result.{name}"), Var::text(value));
    }
    for f in list(at(at(settings, "rows"), "filters")) {
        // Drops rows that lack one of the words, for trackers that search loosely.
        if text(f, "name").as_deref() == Some("andmatch") {
            let title = r.title.to_lowercase();
            let all = q.to_lowercase();
            let mut words = all.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
            if !words.all(|w| title.contains(w)) {
                return Ok(None);
            }
        }
    }
    if !wanted.is_empty() && !newznab.is_empty() && !newznab.iter().any(|c| wanted.iter().any(|w| overlap(*w, *c))) {
        return Ok(None);
    }
    if let (None, Place::Page(dom, row)) = (r.date, place) {
        r.date = heading(run, at(settings, "rows"), dom, row)?;
    }
    if link.is_empty() && magnet.is_empty() && !hash.is_empty() {
        magnet = magnet_for(&hash, &r.title);
    }
    r.url = if link.is_empty() { magnet } else { link };
    r.flags = site::factors(down, up);
    r.category = newznab.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
    Ok(r.row(run.source))
}
fn magnet_for(hash: &str, title: &str) -> String {
    let name: String = form_urlencoded::byte_serialize(title.trim().as_bytes()).collect();
    let trackers = ["udp://tracker.opentrackr.org:1337/announce", "udp://open.stealth.si:80/announce", "udp://tracker.torrent.eu.org:451/announce", "udp://exodus.desync.com:6969/announce"]
        .map(|t| format!("&tr={}", form_urlencoded::byte_serialize(t.as_bytes()).collect::<String>()))
        .concat();
    format!("magnet:?xt=urn:btih:{}&dn={name}{trackers}", hash.trim())
}

/// The page a download detail is on: the one asked for beforehand, or the link's own.
fn landing<'p>(run: &Run, block: &Yml, earlier: Option<&'p Dom>, page: &'p mut Option<(Dom, String)>, ask: &Ask) -> Result<&'p Dom> {
    if let Some(dom) = earlier.filter(|_| yes(block, "usebeforeresponse") == Some(true)) {
        return Ok(dom);
    }
    if page.is_none() {
        let reply = run.send(ask)?;
        *page = Some((dom::html(&run.body(&reply)), reply.url));
    }
    page.as_ref().map(|p| &p.0).context("Download page not found")
}
/// Gets the torrent behind a result. Often the link leads to a page that holds the real one.
pub fn download(source: &Source, def: &Definition, link: &str) -> Result<Payload> {
    let mut run = Run::new(source, def);
    let (path, query) = link.split_once('?').unwrap_or((link, ""));
    let rest = link.split_once("://").and_then(|(_, r)| r.find('/').map(|n| &r[n..])).unwrap_or("/");
    for (name, value) in [("AbsoluteUri", link), ("PathAndQuery", rest), ("AbsolutePath", rest.split('?').next().unwrap_or(rest)), ("Query", query)] {
        run.vars.insert(format!(".DownloadUri.{name}"), Var::text(value));
    }
    for (k, v) in form_urlencoded::parse(query.as_bytes()) {
        run.vars.insert(format!(".DownloadUri.Query.{k}"), Var::text(v.into_owned()));
    }
    ensure!(!path.is_empty(), "Missing download link");
    run.ready()?;
    let how = at(&def.0, "download");
    let headers = run.headers(match at(how, "headers") {
        Yml::Null => at(at(&def.0, "search"), "headers"),
        own => own,
    })?;
    let get = |url: &str| Ask { headers: headers.clone(), ..Ask::get(url) };
    let mut earlier = None;
    let before = at(how, "before");
    if before.is_mapping() {
        let mut path = run.address(&text(before, "path").unwrap_or_default())?;
        if at(before, "pathselector").is_mapping() {
            let page = dom::html(&run.body(&run.send(&get(link))?));
            path = run.value(at(before, "pathselector"), Place::Page(&page, 0))?.context("Download page not found")?;
        }
        let mut fields = vec![];
        for (name, v) in pairs(at(before, "inputs")) {
            fields.push((name, run.fill(&scalar(v).unwrap_or_default())?));
        }
        let mut ask = get(&site::join(&source.base, &path));
        let line = run.query(&fields);
        if text(before, "method").is_some_and(|m| m.eq_ignore_ascii_case("post")) {
            ask.body = Some(line);
        } else if !line.is_empty() {
            let sep = text(before, "queryseparator").unwrap_or_else(|| "&".into());
            ask.url = format!("{}{}{}", ask.url, if ask.url.contains('?') { "&" } else { "?" }, line.replace('&', &sep));
        }
        earlier = Some(dom::html(&run.body(&run.send(&ask)?)));
    }
    let post = text(how, "method").is_some_and(|m| m.eq_ignore_ascii_case("post"));
    let mut page = None;
    let hash = at(how, "infohash");
    if hash.is_mapping() {
        let dom = landing(&run, hash, earlier.as_ref(), &mut page, &get(link))?;
        let id = run.value(at(hash, "hash"), Place::Page(dom, 0))?.context("The page shows no torrent hash")?;
        let title = run.value(at(hash, "title"), Place::Page(dom, 0))?.unwrap_or_default();
        return Ok(Payload::Link(magnet_for(&id, &title)));
    }
    let blocks = list(at(how, "selectors"));
    let mut last = None;
    for block in blocks {
        let dom = landing(&run, block, earlier.as_ref(), &mut page, &get(link))?;
        let href = match run.value(block, Place::Page(dom, 0)) {
            Ok(Some(href)) => href,
            Ok(None) => continue,
            Err(e) => {
                last = Some(e);
                continue;
            }
        };
        if href.is_empty() {
            continue;
        }
        if href.starts_with("magnet:") {
            return Ok(Payload::Link(href.replace(' ', "%20")));
        }
        let from = page.as_ref().map_or(link, |p| &p.1);
        let mut ask = get(&site::join(from, &href));
        ask.body = post.then(String::new);
        match source.torrent(&ask) {
            Ok(found) => return Ok(found),
            Err(e) => last = Some(e),
        }
    }
    if !blocks.is_empty() {
        return Err(last.unwrap_or_else(|| anyhow::anyhow!("{} shows no download link", source.name)));
    }
    let mut ask = get(link);
    ask.body = post.then(String::new);
    source.torrent(&ask).or_else(|e| {
        // The session may have ended since the search.
        if !at(&def.0, "login").is_mapping() || e.is::<outbound::Refused>() {
            return Err(e);
        }
        run.sign_in()?;
        source.torrent(&ask)
    })
}
