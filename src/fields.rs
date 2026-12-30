//! Settings of things that come in many types: connections and import lists.
//! Each type lists its fields once. The APIs, the web page and the code that uses a setting read that list.
use super::*;

pub type Choices = &'static [(i64, &'static str)];
#[derive(Clone, Copy)]
pub enum Input {
    Text,
    Url,
    Path,
    /// Shown as stars once it is set.
    Password,
    /// Also secret, but shown as an ordinary box.
    Key,
    User,
    Number,
    Flag,
    Pick(Choices),
    /// Several of a fixed set of numbers.
    Several(Choices),
    /// A list of words the person types.
    Words,
    Pairs,
    /// Choices that an action of the provider looks up.
    Lookup(&'static str),
    /// Numbers of things that an action looks up.
    Numbers(&'static str),
    /// Folders that an action looks up.
    Paths(&'static str),
    /// One choice that an action looks up, and that may fill in other settings.
    Choose(&'static str),
    /// A button that starts signing in somewhere else.
    SignIn,
    /// No longer supported. Shown only where it still has a value.
    Retired,
    /// Kept from a sign-in. Never shown.
    Hidden,
}
pub struct Field {
    pub name: &'static str,
    pub label: &'static str,
    pub input: Input,
    /// "radarr" or "sonarr" when only that application has the setting.
    pub app: &'static str,
    /// As JSON. Empty means the usual one for the input.
    pub default: &'static str,
    pub help: &'static str,
    pub needed: bool,
}
pub const fn field(name: &'static str, label: &'static str, input: Input) -> Field {
    Field { name, label, input, app: "", default: "", help: "", needed: false }
}
impl Field {
    pub const fn films(mut self) -> Self {
        self.app = "radarr";
        self
    }
    pub const fn tv(mut self) -> Self {
        self.app = "sonarr";
        self
    }
    pub const fn or(mut self, default: &'static str) -> Self {
        self.default = default;
        self
    }
    pub const fn help(mut self, help: &'static str) -> Self {
        self.help = help;
        self
    }
    pub const fn needed(mut self) -> Self {
        self.needed = true;
        self
    }
    /// The name under which the value is stored. The two applications may use a name differently.
    fn key(&self) -> String {
        if self.app.is_empty() { self.name.into() } else { format!("{}.{}", self.app, self.name) }
    }
    fn secret(&self) -> bool {
        matches!(self.input, Input::Password | Input::Key | Input::Hidden)
    }
    fn fallback(&self) -> Value {
        if !self.default.is_empty() {
            return serde_json::from_str(self.default).unwrap_or(Value::Null);
        }
        match self.input {
            Input::Number => json!(0),
            Input::Flag => json!(false),
            Input::Pick(all) => json!(all[0].0),
            Input::Several(_) | Input::Words | Input::Pairs | Input::Lookup(_) | Input::Numbers(_) | Input::Paths(_) => json!([]),
            _ => json!(""),
        }
    }
    /// The value as it is stored, or an error that names the field.
    fn read(&self, v: &Value) -> Result<Value> {
        let bad = || anyhow::anyhow!("{} is not valid", self.label);
        let integer = |v: &Value| v.as_i64().or_else(|| v.as_str()?.trim().parse().ok());
        let items = |v: &Value| match v {
            Value::Array(all) => all.clone(),
            Value::String(s) => s.split([',', '\n']).map(str::trim).filter(|s| !s.is_empty()).map(|s| json!(s)).collect(),
            _ => vec![],
        };
        if v.is_null() {
            return Ok(self.fallback());
        }
        Ok(match self.input {
            Input::Number => match v {
                Value::String(s) if s.trim().is_empty() => self.fallback(),
                v => json!(integer(v).ok_or_else(bad)?),
            },
            Input::Pick(_) if self.default == "null" && v == "" => Value::Null,
            Input::Choose(_) if self.fallback().is_number() => json!(integer(v).unwrap_or(0)),
            Input::Flag => match v {
                Value::Bool(on) => json!(on),
                v => json!(match v.as_str() {
                    Some("1" | "true") => true,
                    Some("0" | "false" | "") => false,
                    _ => bail!(bad()),
                }),
            },
            Input::Pick(all) => json!(integer(v).filter(|n| all.iter().any(|c| c.0 == *n)).ok_or_else(bad)?),
            Input::Several(all) => items(v)
                .iter()
                .map(|v| integer(v).filter(|n| all.iter().any(|c| c.0 == *n)).ok_or_else(bad))
                .collect::<Result<Vec<_>>>()?
                .into(),
            Input::Words | Input::Lookup(_) | Input::Paths(_) => items(v)
                .into_iter()
                .filter_map(|v| match v {
                    Value::String(s) => Some(s.trim().to_owned()).filter(|s| !s.is_empty()),
                    Value::Number(n) => Some(n.to_string()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .into(),
            Input::Numbers(_) => items(v).iter().map(|v| integer(v).ok_or_else(bad)).collect::<Result<Vec<_>>>()?.into(),
            Input::Pairs => match v {
                Value::Array(all) => all
                    .iter()
                    .filter(|p| p["key"].as_str().is_some_and(|k| !k.trim().is_empty()))
                    .map(|p| json!({"key":p["key"].as_str().unwrap_or_default().trim(),"value":p["value"].as_str().unwrap_or_default()}))
                    .collect(),
                // One "Name: value" on each line.
                v => v
                    .as_str()
                    .ok_or_else(bad)?
                    .lines()
                    .filter_map(|line| line.split_once(':'))
                    .map(|(k, v)| json!({"key":k.trim(),"value":v.trim()}))
                    .collect(),
            },
            _ => {
                let text = v.as_str().map(str::to_owned).or_else(|| Some(v.as_i64()?.to_string())).ok_or_else(bad)?;
                let text = if self.secret() { text } else { text.trim().to_owned() };
                ensure!(text.len() <= 8192 && !text.contains('\0'), bad());
                json!(text)
            }
        })
    }
    fn kind(&self) -> &'static str {
        match self.input {
            Input::Url => "url",
            Input::Path => "filePath",
            Input::Password => "password",
            Input::Number => "number",
            Input::Flag => "checkbox",
            Input::Pick(_) | Input::Several(_) | Input::Choose(_) | Input::Numbers(_) | Input::Paths(_) => "select",
            Input::Words => "tag",
            Input::Pairs => "keyValueList",
            Input::Lookup(_) => "device",
            Input::SignIn => "oAuth",
            Input::Text | Input::Key | Input::User | Input::Hidden | Input::Retired => "textbox",
        }
    }
}
const STARS: &str = "********";
/// Fields as the API shows them. An empty `app` lists those of both applications, for the web page.
pub fn schema(all: &[Field], stored: &Value, app: &str) -> Value {
    let mut out = vec![];
    for f in all.iter().filter(|f| app.is_empty() || f.app.is_empty() || f.app == app) {
        let mut value = stored.get(f.key()).cloned().unwrap_or_else(|| f.fallback());
        if f.secret() && value.as_str().is_some_and(|s| !s.is_empty()) {
            value = json!(STARS);
        }
        let mut row = json!({"order":out.len(),"name":if app.is_empty(){f.key()}else{f.name.into()},"label":f.label,"value":value,"type":f.kind(),"advanced":false,"isFloat":false,
            "privacy":match f.input{Input::Password=>"password",Input::Key|Input::Hidden=>"apiKey",Input::User=>"userName",_=>"normal"}});
        if app.is_empty() && !f.app.is_empty() {
            row["label"] = json!(format!("{} ({})", f.label, if f.app == "radarr" { "films" } else { "series" }));
        }
        if !f.help.is_empty() {
            row["helpText"] = json!(f.help);
        }
        if matches!(f.input, Input::Hidden) {
            row["hidden"] = json!("hidden");
        }
        if matches!(f.input, Input::Retired) {
            row["hidden"] = json!("hiddenIfNotSet");
        }
        if matches!(f.input, Input::Pick(_)) && f.default == "null" {
            row["placeholder"] = json!("Any");
        }
        let choice = |i: usize, value: Value, name: &str| json!({"value":value,"name":name,"order":i});
        match f.input {
            Input::Pick(all) | Input::Several(all) => {
                row["selectOptions"] = all.iter().enumerate().map(|(i, c)| choice(i, json!(c.0), c.1)).collect();
            }
            Input::Lookup(action) | Input::Choose(action) | Input::Numbers(action) | Input::Paths(action) => row["selectOptionsProviderAction"] = json!(action),
            _ => (),
        }
        out.push(row);
    }
    Value::Array(out)
}
/// Stored settings after applying the fields of a request. Fields it leaves out, and secrets it sends
/// back as stars, keep their value.
pub fn merge(all: &[Field], stored: &Value, body: &Value, app: &str) -> Result<Value> {
    let mut out = stored.as_object().cloned().unwrap_or_default();
    let sent = match body.get("fields") {
        None | Some(Value::Null) => &[][..],
        Some(v) => v.as_array().context("Expected provider fields")?,
    };
    for f in all {
        let mine = app.is_empty() || f.app.is_empty() || f.app == app;
        let key = f.key();
        let value = sent.iter().rev().find(|v| v["name"] == key || mine && v["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(f.name))).map(|v| &v["value"]);
        match value {
            Some(v) if f.secret() && v == STARS => (),
            Some(v) => {
                out.insert(key, f.read(v)?);
            }
            None => (),
        }
    }
    Ok(Value::Object(out))
}
/// Names the first required field without a value.
pub fn complete(all: &[Field], stored: &Value) -> Result<()> {
    for f in all.iter().filter(|f| f.needed) {
        let value = stored.get(f.key()).cloned().unwrap_or_else(|| f.fallback());
        let empty = match &value {
            Value::String(s) => s.trim().is_empty(),
            Value::Array(a) => a.is_empty(),
            Value::Number(n) => n.as_i64() == Some(0),
            _ => false,
        };
        ensure!(!empty, "{} should not be empty", f.label);
        if matches!(f.input, Input::Url) {
            url(f.label, value.as_str().unwrap_or_default())?;
        }
    }
    Ok(())
}
pub fn url(label: &str, value: &str) -> Result<()> {
    let host = value.split_once("://").map(|(scheme, rest)| (scheme, rest.split(['/', '?', '#']).next().unwrap_or_default()));
    ensure!(
        value.len() <= 4096
            && !value.chars().any(|c| c.is_control() || c.is_whitespace())
            && host.is_some_and(|(scheme, host)| matches!(scheme, "http" | "https") && !host.is_empty()),
        "{label} must be a valid URL that starts with http:// or https://"
    );
    Ok(())
}
/// Reads settings with their defaults. Names of one application's fields start with it: "radarr.priority".
#[derive(Clone, Copy)]
pub struct Settings<'a> {
    pub fields: &'a [Field],
    pub stored: &'a Value,
}
impl Settings<'_> {
    pub fn get(&self, key: &str) -> Value {
        match self.stored.get(key) {
            Some(v) => v.clone(),
            None => self.fields.iter().find(|f| f.key() == key).map_or(Value::Null, Field::fallback),
        }
    }
    pub fn text(&self, key: &str) -> String {
        self.get(key).as_str().unwrap_or_default().to_owned()
    }
    pub fn number(&self, key: &str) -> i64 {
        self.get(key).as_i64().unwrap_or(0)
    }
    pub fn flag(&self, key: &str) -> bool {
        self.get(key) == true
    }
    pub fn numbers(&self, key: &str) -> Vec<i64> {
        self.get(key).as_array().into_iter().flatten().filter_map(Value::as_i64).collect()
    }
    pub fn words(&self, key: &str) -> Vec<String> {
        self.get(key).as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect()
    }
}

/// How long something that keeps failing is left alone, as Radarr and Sonarr count it.
pub struct Trouble {
    pub level: i64,
    /// When the present series of failures began.
    pub first: Option<i64>,
    pub until: Option<i64>,
}
const PERIODS: [i64; 10] = [0, 60, 300, 900, 1800, 3600, 10800, 21600, 43200, 86400];
impl Trouble {
    pub fn success(&mut self) -> bool {
        if self.level == 0 {
            return false;
        }
        self.level -= 1;
        self.until = None;
        true
    }
    /// `grace` is how long failures may last before a pause begins, `started` when Slayarr did, and
    /// `wait` the delay a service asked for.
    pub fn failure(&mut self, now: i64, started: i64, grace: i64, most: i64, wait: i64) {
        let fresh = self.level == 0;
        if fresh {
            self.level = 1;
            self.first = Some(now);
        }
        let starting = started + 900 > now;
        let patient = self.first.unwrap_or(now) + grace > now;
        if !fresh && !patient && !starting {
            self.level = (self.level + 1).min(most);
        }
        let period = |level: i64| PERIODS[level.clamp(0, 9) as usize];
        while self.level < most && period(self.level) < wait {
            self.level += 1;
        }
        if !patient || wait > 0 {
            let mut until = now + period(self.level);
            if starting && wait == 0 {
                until = until.min(now + PERIODS[2]);
            }
            self.until = Some(until);
        }
    }
}

#[test]
fn pauses_grow_with_repeated_failures() {
    let mut t = Trouble { level: 0, first: None, until: None };
    t.failure(1000, 0, 300, 5, 0);
    assert_eq!((t.level, t.until), (1, None));
    t.failure(1200, 0, 300, 5, 0);
    assert_eq!((t.level, t.until), (1, None));
    t.failure(1400, 0, 300, 5, 0);
    assert_eq!((t.level, t.until), (2, Some(1400 + 300)));
    for _ in 0..5 {
        t.failure(3000, 0, 300, 5, 0);
    }
    assert_eq!((t.level, t.until), (5, Some(3000 + 3600)));
    assert!(t.success());
    assert_eq!((t.level, t.until), (4, None));
    let mut t = Trouble { level: 3, first: Some(0), until: None };
    t.failure(1000, 900, 300, 5, 0);
    assert_eq!((t.level, t.until), (3, Some(1300)));
}
#[test]
fn fields_keep_secrets_and_tell_applications_apart() -> Result<()> {
    const ALL: &[Field] = &[
        field("url", "URL", Input::Url).needed(),
        field("password", "Password", Input::Password),
        field("links", "Links", Input::Several(&[(0, "A"), (1, "B")])).films().or("[1]"),
        field("links", "Links", Input::Several(&[(0, "C"), (5, "D")])).tv(),
    ];
    let first = merge(ALL, &Value::Null, &json!({"fields":[{"name":"url","value":"http://x"},{"name":"password","value":"p"},{"name":"links","value":[5]}]}), "sonarr")?;
    assert_eq!(first, json!({"url":"http://x","password":"p","sonarr.links":[5]}));
    let seen = schema(ALL, &first, "radarr");
    assert_eq!((&seen[1]["value"], &seen[2]["value"], seen.as_array().unwrap().len()), (&json!(STARS), &json!([1]), 3));
    assert_eq!(merge(ALL, &first, &json!({"fields":seen}), "radarr")?["password"], "p");
    assert!(merge(ALL, &first, &json!({"fields":[{"name":"links","value":[5]}]}), "radarr").is_err());
    assert!(complete(ALL, &json!({"url":"nonsense"})).is_err());
    Ok(())
}
