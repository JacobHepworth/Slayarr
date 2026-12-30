//! The types of import list. Each one lists its settings and reads titles from its service.
use super::*;
use fields::{Field, Settings};
use http::Request;
use tmdb::Source;

/// A title as a list names it. Lists give whatever identity they know.
#[derive(Default, Clone, Debug)]
pub struct Item {
    pub title: String,
    pub year: i64,
    pub tmdb: i64,
    pub tvdb: i64,
    pub imdb: String,
    /// Season numbers and whether each is monitored, from a list that knows.
    pub seasons: Vec<(i64, bool)>,
    /// Whether only its name says which anime this is.
    pub anime: bool,
    /// First release, plot and poster, only when TMDB itself sent them.
    pub details: Option<[String; 3]>,
    /// The rest of what TMDB said about a film, as `titles::brief` gives it.
    pub about: Value,
}
/// What a list may use while it is read.
pub struct Reach<'a> {
    pub source: Result<&'a dyn Source>,
    /// A test reads only the first page.
    pub first: bool,
    /// When the list was last read, for a service that says whether anything changed since.
    pub since: Option<i64>,
}
/// Nothing happened since the last sync, so the list keeps its titles.
#[derive(Debug)]
pub struct Unchanged;
impl std::fmt::Display for Unchanged {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("The list has not changed")
    }
}
impl std::error::Error for Unchanged {}
const MOST: usize = 1000;
impl Reach<'_> {
    pub fn tmdb(&self, path: &str) -> Result<Value> {
        self.real()?.get(path, None)
    }
    fn real(&self) -> Result<&dyn Source> {
        self.source.as_ref().copied().map_err(|e| anyhow::anyhow!("{e}"))
    }
    /// Reads something of the account that the token belongs to.
    pub fn signed(&self, path: &str, token: &str) -> Result<Value> {
        self.real()?.account(path, Some(token), None)
    }
    pub fn sign_in(&self, step: &str, body: &Value) -> Result<Value> {
        self.real()?.account(&format!("4/auth/{step}"), None, Some(body))
    }
    /// Reads pages from number one until `read` finds no more. `seconds` separates the requests.
    pub fn pages(&self, seconds: u64, mut read: impl FnMut(usize) -> Result<(Vec<Item>, bool)>) -> Result<Vec<Item>> {
        let mut all = vec![];
        for page in 1.. {
            if page > 1 && seconds > 0 {
                std::thread::sleep(Duration::from_secs(seconds));
            }
            let (items, more) = read(page)?;
            all.extend(items);
            if !more || self.first || all.len() >= MOST {
                break;
            }
        }
        Ok(all)
    }
    /// The answer whatever its status, except that a busy service puts the list off.
    pub fn send(&self, request: Request) -> Result<http::Reply> {
        let reply = request.send()?;
        if reply.status == 429 {
            return Err(outbound::Cooling(wait(&reply)).into());
        }
        Ok(reply)
    }
    /// Reads an address without credentials in its headers, wherever the server moved it.
    pub fn open(&self, url: &str, accept: &str) -> Result<http::Reply> {
        let mut url = url.trim().to_owned();
        for _ in 0..5 {
            let host = url.split("://").nth(1).unwrap_or_default().split(['/', '?', '#']).next().unwrap_or_default().rsplit('@').next().unwrap_or_default();
            let host = host.split(':').next().unwrap_or_default().trim_end_matches('.').to_ascii_lowercase();
            ensure!(host != "imdb.com" && !host.ends_with(".imdb.com"), "IMDb does not allow programs to read its lists");
            let reply = self.send(Request::get(&url).header("Accept", accept))?;
            let Some(next) = reply.moved(&url) else {
                ensure!(reply.good(), "The list answered with HTTP {}", reply.status);
                ensure!(!reply.header("Content-Type").is_some_and(|t| t.starts_with("text/html")), "The address answered with a web page, not a list. The site may be blocked or down.");
                return Ok(reply);
            };
            url = next;
        }
        bail!("The list keeps moving to another address")
    }
}
/// How long a busy service asks to be left alone, or an hour.
pub fn wait(reply: &http::Reply) -> i64 {
    reply.header("Retry-After").and_then(|s| s.parse().ok()).filter(|s| *s > 0).unwrap_or(3600)
}
pub struct Kind {
    pub name: &'static str,
    pub title: &'static str,
    pub app: &'static str,
    /// The group in which clients show it, and the place of that group.
    pub group: (&'static str, i64),
    /// How long after a sync the list is read again.
    pub minutes: i64,
    pub fields: &'static [Field],
    /// Where the person signs in for this list, through an app of their own.
    pub account: Option<&'static oauth::Service>,
    pub check: fn(&Settings) -> Result<()>,
    pub fetch: fn(&Settings, &Reach) -> Result<Vec<Item>>,
    pub action: fn(&Settings, &str, &Fields, &Reach) -> Result<Value>,
    /// Names and settings of lists that are ready to use.
    pub presets: &'static [(&'static str, &'static str)],
    pub address: fn(&Settings) -> Option<String>,
    /// Whether a list without titles passes its test.
    pub empty: bool,
}
pub const PLAIN: Kind = Kind {
    name: "",
    title: "",
    app: "",
    group: ("other", 0),
    minutes: 0,
    fields: &[],
    account: None,
    check: |_| Ok(()),
    fetch: |_, _| Ok(vec![]),
    action: |_, _, _, _| Ok(Value::Null),
    presets: &[],
    address: |_| None,
    empty: false,
};
pub fn kinds() -> impl Iterator<Item = &'static Kind> {
    [list_tmdb::KINDS, list_feeds::KINDS, list_apps::KINDS, plex::LISTS, trakt::LISTS, list_services::KINDS].into_iter().flatten()
}
pub fn kind(app: &str, name: &str) -> Result<&'static Kind> {
    kinds().find(|k| k.name == name && (app.is_empty() || k.app == app)).with_context(|| format!("Unsupported import list type {name}"))
}
pub fn whole(label: &str, text: &str) -> Result<()> {
    ensure!(!text.starts_with('0') && !text.is_empty() && text.len() < 19 && text.bytes().all(|b| b.is_ascii_digit()), "{label} must be a whole number above zero");
    Ok(())
}
/// A film or series as TMDB describes it in lists and searches.
pub fn described(row: &Value, tv: bool) -> Option<Item> {
    let text = |key: &str| row[key].as_str().unwrap_or_default().trim().to_owned();
    let (title, air) = if tv { (text("name"), text("first_air_date")) } else { (text("title"), text("release_date")) };
    let tmdb = row["id"].as_i64().filter(|n| *n > 0)?;
    let year = air.get(..4).and_then(|y| y.parse().ok()).unwrap_or(0);
    Some(Item { title, year, tmdb, details: Some([air, text("overview"), text("poster_path")]), about: if tv { Value::Null } else { titles::brief(row) }, ..Item::default() })
}
/// Films without a release date are left out, as upstream does.
pub fn wanted(rows: &Value, tv: bool) -> Vec<Item> {
    rows.as_array().into_iter().flatten().filter_map(|row| described(row, tv)).filter(|i| tv || i.year > 0).collect()
}
