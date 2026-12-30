//! Rules that give titles tags by themselves, with the conditions of Radarr and Sonarr.
use crate::{catalog::json_rows, *};

/// Implementation, name shown to people, and whether Radarr and Sonarr offer it.
const KINDS: [(&str, &str, bool, bool); 14] = [
    ("MonitoredSpecification", "Monitored", true, true),
    ("OriginalLanguageSpecification", "Original Language", true, true),
    ("QualityProfileSpecification", "Quality Profile", true, true),
    ("RootFolderSpecification", "Root Folder", true, true),
    ("RuntimeSpecification", "Runtime", true, false),
    ("SeriesTypeSpecification", "Series Type", false, true),
    ("StatusSpecification", "Status", true, true),
    ("StudioSpecification", "Studio", true, false),
    ("NetworkSpecification", "Network", false, true),
    ("OriginalCountrySpecification", "Original Country", false, true),
    ("TagSpecification", "Tag", true, true),
    ("YearSpecification", "Year", true, true),
    ("GenreSpecification", "Genre", true, true),
    ("KeywordSpecification", "Keyword", true, false),
];
/// Slayarr's own condition from before the others existed. Only rules that have it show it.
const TITLE: &str = "TitleSpecification";
const FILM_STATUS: [(i64, &str); 5] = [(0, "tba"), (1, "announced"), (2, "inCinemas"), (3, "released"), (-1, "deleted")];
const SERIES_STATUS: [(i64, &str); 4] = [(0, "continuing"), (1, "ended"), (2, "upcoming"), (-1, "deleted")];
const SERIES_TYPES: [(i64, &str); 3] = [(0, "standard"), (1, "daily"), (2, "anime")];

/// Every country with its two and its three letters.
const CODES: &str = "ADAND AEARE AFAFG AGATG AIAIA ALALB AMARM AOAGO AQATA ARARG ASASM ATAUT AUAUS AWABW AXALA AZAZE BABIH BBBRB BDBGD BEBEL BFBFA BGBGR BHBHR BIBDI BJBEN BLBLM BMBMU BNBRN BOBOL BQBES BRBRA BSBHS BTBTN BVBVT BWBWA BYBLR BZBLZ CACAN CCCCK CDCOD CFCAF CGCOG CHCHE CICIV CKCOK CLCHL CMCMR CNCHN COCOL CRCRI CUCUB CVCPV CWCUW CXCXR CYCYP CZCZE DEDEU DJDJI DKDNK DMDMA DODOM DZDZA ECECU EEEST EGEGY EHESH ERERI ESESP ETETH FIFIN FJFJI FKFLK FMFSM FOFRO FRFRA GAGAB GBGBR GDGRD GEGEO GFGUF GGGGY GHGHA GIGIB GLGRL GMGMB GNGIN GPGLP GQGNQ GRGRC GSSGS GTGTM GUGUM GWGNB GYGUY HKHKG HMHMD HNHND HRHRV HTHTI HUHUN IDIDN IEIRL ILISR IMIMN ININD IOIOT IQIRQ IRIRN ISISL ITITA JEJEY JMJAM JOJOR JPJPN KEKEN KGKGZ KHKHM KIKIR KMCOM KNKNA KPPRK KRKOR KWKWT KYCYM KZKAZ LALAO LBLBN LCLCA LILIE LKLKA LRLBR LSLSO LTLTU LULUX LVLVA LYLBY MAMAR MCMCO MDMDA MEMNE MFMAF MGMDG MHMHL MKMKD MLMLI MMMMR MNMNG MOMAC MPMNP MQMTQ MRMRT MSMSR MTMLT MUMUS MVMDV MWMWI MXMEX MYMYS MZMOZ NANAM NCNCL NENER NFNFK NGNGA NINIC NLNLD NONOR NPNPL NRNRU NUNIU NZNZL OMOMN PAPAN PEPER PFPYF PGPNG PHPHL PKPAK PLPOL PMSPM PNPCN PRPRI PSPSE PTPRT PWPLW PYPRY QAQAT REREU ROROU RSSRB RURUS RWRWA SASAU SBSLB SCSYC SDSDN SESWE SGSGP SHSHN SISVN SJSJM SKSVK SLSLE SMSMR SNSEN SOSOM SRSUR SSSSD STSTP SVSLV SXSXM SYSYR SZSWZ TCTCA TDTCD TFATF TGTGO THTHA TJTJK TKTKL TLTLS TMTKM TNTUN TOTON TRTUR TTTTO TVTUV TWTWN TZTZA UAUKR UGUGA UMUMI USUSA UYURY UZUZB VAVAT VCVCT VEVEN VGVGB VIVIR VNVNM VUVUT WFWLF WSWSM YEYEM YTMYT ZAZAF ZMZMB ZWZWE";
fn choices(kind: &str, tv: bool) -> Vec<(i64, String)> {
    let named = |all: &[(i64, &str)]| {
        all.iter()
            .map(|(n, s)| (*n, if *s == "tba" { "TBA".to_owned() } else { s[..1].to_uppercase() + &s[1..] }))
            .collect()
    };
    match kind {
        "StatusSpecification" if tv => named(&SERIES_STATUS),
        "StatusSpecification" => named(&FILM_STATUS),
        "SeriesTypeSpecification" => named(&SERIES_TYPES),
        "OriginalLanguageSpecification" => std::iter::once((languages::UNKNOWN, "Unknown".to_owned())).chain(languages::names()).collect(),
        _ => vec![],
    }
}
/// The form fields of a condition, filled with `values`.
fn fields(kind: &str, tv: bool, values: &Value) -> Vec<Value> {
    let field = |order: i64, name: &str, label: &str, form: &str, default: Value| {
        let value = values.get(name).filter(|v| !v.is_null()).cloned().unwrap_or(default);
        let mut out = json!({"order":order,"name":name,"label":label,"value":value,"type":form,"advanced":false,"privacy":"normal","isFloat":false});
        if form == "select" {
            out["selectOptions"] = choices(kind, tv)
                .into_iter()
                .enumerate()
                .map(|(n, (value, name))| json!({"value":value,"name":name,"order":n,"hint":""}))
                .collect();
        }
        titles::prune(&mut out);
        out
    };
    let range = |what: &str| {
        let mut out = vec![
            field(0, "min", &format!("Minimum {what}"), "number", json!(0)),
            field(1, "max", &format!("Maximum {what}"), "number", json!(0)),
        ];
        if what == "Runtime" {
            out.iter_mut().for_each(|f| f["unit"] = json!("minutes"));
        }
        out
    };
    let one = |label, form, default| vec![field(0, "value", label, form, default)];
    match kind {
        "MonitoredSpecification" => vec![],
        "OriginalLanguageSpecification" => one("Language", "select", json!(0)),
        "QualityProfileSpecification" => one("Quality Profile", "qualityProfile", json!(0)),
        "RootFolderSpecification" => one("Root Folder", "rootFolder", Value::Null),
        "RuntimeSpecification" => range("Runtime"),
        "YearSpecification" => range("Year"),
        "SeriesTypeSpecification" => one("Series Type", "select", json!(0)),
        "StatusSpecification" => vec![field(0, "status", "Status", "select", json!(0))],
        "StudioSpecification" => one("Studio(s)", "tag", Value::Null),
        "NetworkSpecification" => one("Network(s)", "tag", Value::Null),
        "OriginalCountrySpecification" => one("Country", "tag", Value::Null),
        "GenreSpecification" => one("Genre(s)", "tag", Value::Null),
        "KeywordSpecification" => one("Keyword(s)", "tag", Value::Null),
        "TagSpecification" => one("Tag", if tv { "seriesTag" } else { "movieTag" }, json!(0)),
        _ => one("Text", "textbox", Value::Null),
    }
}
fn show(body: &Value, tv: bool) -> Value {
    let kind = body["implementation"].as_str().unwrap_or_default();
    let label = KINDS.iter().find(|k| k.0 == kind).map_or("Title contains", |k| k.1);
    json!({"name":body["name"],"implementation":kind,"implementationName":label,"negate":body["negate"]==true,"required":body["required"]==true,"fields":fields(kind,tv,&body["values"])})
}
pub fn schema(tv: bool) -> Value {
    KINDS
        .iter()
        .filter(|k| if tv { k.3 } else { k.2 })
        .map(|k| {
            let mut row = show(&json!({"implementation":k.0,"values":{}}), tv);
            titles::prune(&mut row);
            row
        })
        .collect()
}
fn texts(v: &Value) -> Vec<String> {
    match v {
        Value::Array(all) => all.iter().filter_map(Value::as_str).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect(),
        Value::String(s) => s.split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect(),
        _ => vec![],
    }
}
fn number(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).unwrap_or(0)
}
/// Check a submitted condition and reduce it to what is stored.
fn read(v: &Value, tv: bool) -> Result<Value> {
    let kind = v["implementation"].as_str().unwrap_or_default();
    ensure!(
        kind == TITLE || KINDS.iter().any(|k| k.0 == kind && if tv { k.3 } else { k.2 }),
        "{kind} is not a valid specification implementation"
    );
    let name = v["name"].as_str().unwrap_or_default().trim();
    ensure!(!name.is_empty(), "Condition name(s) cannot be empty or consist of only spaces");
    let given = |name: &str| {
        let list = v["fields"].as_array().into_iter().flatten();
        list.filter(|f| f["name"] == name).map(|f| &f["value"]).next().unwrap_or(&Value::Null)
    };
    let value = given("value");
    let above = |n: i64, least: i64, name: &str| -> Result<Value> {
        ensure!(n >= least, "'{name}' must be greater than or equal to '{least}'.");
        Ok(json!(n))
    };
    let values = match kind {
        "MonitoredSpecification" => json!({}),
        "OriginalLanguageSpecification" => json!({"value":above(number(value), 0, "Value")?}),
        "QualityProfileSpecification" | "TagSpecification" => json!({"value":above(number(value), 1, "Value")?}),
        "RuntimeSpecification" | "YearSpecification" => {
            let least = i64::from(kind == "YearSpecification");
            let (min, max) = (number(given("min")), number(given("max")));
            above(min, least, "Min")?;
            ensure!(max != 0, "'Max' must not be empty.");
            above(max, min, "Max")?;
            json!({"min":min,"max":max})
        }
        "SeriesTypeSpecification" | "StatusSpecification" => {
            let (key, what) = if kind == "StatusSpecification" { ("status", "status type") } else { ("value", "series type") };
            let n = number(given(key));
            ensure!(choices(kind, tv).iter().any(|c| c.0 == n), "Invalid {what} condition value: {n}");
            json!({key:n})
        }
        "RootFolderSpecification" | TITLE => {
            let text = value.as_str().unwrap_or_default().trim();
            ensure!(!text.is_empty(), "'Value' must not be empty.");
            json!({"value":text})
        }
        _ => {
            let all = texts(value);
            ensure!(!all.is_empty(), "'Value' must not be empty.");
            ensure!(
                kind != "OriginalCountrySpecification" || all.iter().all(|c| c.len() == 3),
                "Country code must be 3 characters long"
            );
            json!({"value":all})
        }
    };
    Ok(json!({"name":name,"implementation":kind,"negate":v["negate"]==true,"required":v["required"]==true,"values":values}))
}
/// Whether a title, as its own API shows it, meets a condition.
fn meets(condition: &Value, title: &Value, tv: bool) -> bool {
    let (value, wanted) = (&condition["values"]["value"], &condition["values"]);
    let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
    let among = |have: &Value| texts(value).iter().any(|w| have.as_str().is_some_and(|h| same(h, w)));
    let any = |have: &Value| have.as_array().is_some_and(|all| all.iter().any(among));
    let within = |n: &Value| n.as_i64().is_some_and(|n| n >= number(&wanted["min"]) && n <= number(&wanted["max"]));
    let coded = |all: &[(i64, &str)], n: &Value, have: &Value| all.iter().any(|c| n == c.0 && have == c.1);
    let met = match condition["implementation"].as_str().unwrap_or_default() {
        "MonitoredSpecification" => title["monitored"] == true,
        "OriginalLanguageSpecification" => *value == title["originalLanguage"]["id"],
        "QualityProfileSpecification" => *value == title["qualityProfileId"],
        "RootFolderSpecification" => {
            let trim = |v: &Value| v.as_str().unwrap_or_default().trim_end_matches(['/', '\\']).to_owned();
            trim(value) == trim(&title["rootFolderPath"])
        }
        "RuntimeSpecification" => within(&title["runtime"]),
        "YearSpecification" => within(&title["year"]),
        "SeriesTypeSpecification" => coded(&SERIES_TYPES, value, &title["seriesType"]),
        "StatusSpecification" => coded(if tv { &SERIES_STATUS } else { &FILM_STATUS }, &wanted["status"], &title["status"]),
        "StudioSpecification" => among(&title["studio"]),
        "NetworkSpecification" => among(&title["network"]),
        "OriginalCountrySpecification" => among(&title["originalCountry"]),
        "GenreSpecification" => any(&title["genres"]),
        "KeywordSpecification" => any(&title["keywords"]),
        "TagSpecification" => title["tags"].as_array().is_some_and(|all| all.contains(value)),
        TITLE => {
            let name = format!("{} {}", title["title"].as_str().unwrap_or_default(), title["year"].as_i64().unwrap_or(0));
            name.to_lowercase().contains(&value.as_str().unwrap_or_default().to_lowercase())
        }
        _ => false,
    };
    met != (condition["negate"] == true)
}
struct Rule {
    kind: String,
    tags: Vec<i64>,
    removes: bool,
    conditions: Vec<Value>,
}
impl Rule {
    /// Conditions of one kind are alternatives, unless one of them is required.
    fn matches(&self, title: &Value, tv: bool) -> bool {
        let mut groups = std::collections::HashMap::<&str, (bool, bool)>::new();
        for c in &self.conditions {
            let met = meets(c, title, tv);
            let group = groups.entry(c["implementation"].as_str().unwrap_or_default()).or_insert((false, true));
            group.0 |= met;
            group.1 &= met || c["required"] != true;
        }
        groups.values().all(|(any, required)| *any && *required)
    }
}
fn rules(db: &Connection) -> Result<Vec<Rule>> {
    db.prepare_cached("SELECT kind,tags,EXISTS(SELECT 1 FROM removable_rules WHERE rule=r.id),body FROM tag_rules r ORDER BY id")?
        .query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?, r.get(2)?, r.get::<_, String>(3)?)))?
        .map(|row| {
            let (kind, tags, removes, body) = row?;
            Ok(Rule { kind, tags: tags::read(&tags), removes, conditions: serde_json::from_str(&body)? })
        })
        .collect()
}
/// Has the rules look at the series that a request changed.
pub fn edited(db: &Connection, body: &Value) -> Result<()> {
    let ids = json!([body["id"], body["seriesIds"]]).to_string();
    db.prepare_cached("INSERT INTO tag_due SELECT DISTINCT min(d.media_id) FROM details d JOIN api_ids a ON a.domain='series' AND a.label=d.series COLLATE NOCASE WHERE EXISTS(SELECT 1 FROM tag_rules) AND a.id IN (SELECT atom FROM json_tree(?)) GROUP BY a.id HAVING min(d.media_id) NOT IN tag_due")?
        .execute([ids])?;
    Ok(())
}
/// Looks at the titles that were added, edited or refreshed since the last time.
pub fn settle(db: &Connection) -> Result<()> {
    if !db.prepare_cached("SELECT 1 FROM tag_due")?.exists([])? {
        return Ok(());
    }
    let mids = db.prepare_cached("SELECT mid FROM tag_due")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
    // Reading the titles comes back here, so nothing may be due then.
    db.execute("DELETE FROM tag_due", [])?;
    apply(db, Some(&mids))?;
    Ok(())
}
/// Applies the rules to these titles, or to all. Returns how many changed.
pub fn apply(db: &Connection, mids: Option<&[i64]>) -> Result<usize> {
    let rules = rules(db)?;
    if rules.is_empty() {
        return Ok(0);
    }
    let list = json!(mids.unwrap_or_default()).to_string();
    let mut changed = 0;
    for (tv, kind, route) in [(false, "movie", "/radarr/api/v3/movie"), (true, "episode", "/sonarr/api/v5/series")] {
        if !rules.iter().any(|r| r.kind.is_empty() || r.kind == kind) {
            continue;
        }
        let ids: Vec<i64> = db
            .prepare_cached(if tv {
                "SELECT DISTINCT a.id FROM details d JOIN api_ids a ON a.domain='series' AND a.label=d.series COLLATE NOCASE WHERE d.media_id IN (SELECT value FROM json_each(?))"
            } else {
                "SELECT id FROM media WHERE kind='movie' AND id IN (SELECT value FROM json_each(?))"
            })?
            .query_map([&list], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let rows: Vec<Value> = if mids.is_none() || ids.len() > 20 {
            let Value::Array(rows) = compat::read(db, route)? else { continue };
            rows.into_iter().filter(|r| mids.is_none() || r["id"].as_i64().is_some_and(|id| ids.contains(&id))).collect()
        } else {
            ids.iter().filter_map(|id| compat::read(db, &format!("{route}/{id}")).ok()).collect()
        };
        for row in &rows {
            let old: Vec<i64> = row["tags"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
            let (mut add, mut remove) = (vec![], vec![]);
            for rule in rules.iter().filter(|r| r.kind.is_empty() || r.kind == kind) {
                if rule.matches(row, tv) {
                    add.extend(&rule.tags);
                } else if rule.removes {
                    remove.extend(&rule.tags);
                }
            }
            let new = tags::store(old.iter().copied().filter(|t| !remove.contains(t)).chain(add));
            if tags::read(&new) == tags::read(&tags::store(old.iter().copied())) {
                continue;
            }
            // The other episodes of the series follow.
            changed += db
                .prepare_cached(if tv {
                    "UPDATE media SET tags=?1 WHERE id=(SELECT min(d.media_id) FROM details d JOIN api_ids a ON a.domain='series' AND a.label=d.series COLLATE NOCASE WHERE a.id=?2)"
                } else {
                    "UPDATE media SET tags=?1 WHERE id=?2"
                })?
                .execute(params![new, row["id"].as_i64()])?;
        }
    }
    db.execute("DELETE FROM tag_due", [])?;
    Ok(changed)
}
pub fn list(db: &Connection, tv: bool) -> Result<Value> {
    let kind = if tv { "episode" } else { "movie" };
    let mut rows = json_rows(
        db,
        &format!("SELECT json_object('id',r.id,'name',coalesce(n.label,json_extract(r.body,'$[0].values.value'),''),'removeTagsAutomatically',json(iif(EXISTS(SELECT 1 FROM removable_rules WHERE rule=r.id),'true','false')),'tags',json(r.tags),'specifications',json(r.body)) FROM tag_rules r LEFT JOIN rule_names n ON n.kind='autotagging' AND n.local_id=r.id WHERE r.kind IN ('','{kind}') ORDER BY r.id"),
    )?;
    for row in rows.as_array_mut().into_iter().flatten() {
        row["specifications"] = row["specifications"].as_array().into_iter().flatten().map(|c| show(c, tv)).collect();
    }
    Ok(rows)
}
/// Saves a rule for films, for series, or for both when `kind` is empty.
pub fn save(db: &Connection, id: Option<i64>, kind: &str, v: &Value) -> Result<i64> {
    let name = v["name"].as_str().unwrap_or_default().trim();
    ensure!(!name.is_empty(), "'Name' must not be empty.");
    let taken = "SELECT 1 FROM rule_names n JOIN tag_rules r ON r.id=n.local_id WHERE n.kind='autotagging' AND n.label=?1 AND n.local_id IS NOT ?2 AND (r.kind='' OR ?3 IN ('',r.kind))";
    ensure!(!db.prepare_cached(taken)?.exists(params![name, id, kind])?, "Must be unique.");
    let tags = tags::chosen(db, &v["tags"])?;
    ensure!(tags != "[]", "'Tags' must not be empty.");
    let specs = v["specifications"].as_array().filter(|a| !a.is_empty()).context("'Specifications' must not be empty.")?;
    let body = specs.iter().map(|c| read(c, kind == "episode")).collect::<Result<Vec<_>>>()?;
    let body = json!(body).to_string();
    let id = if let Some(id) = id {
        // A rule for both stays one.
        let done = db.execute("UPDATE tag_rules SET tags=?1,body=?2 WHERE id=?3 AND kind IN ('',?4)", params![tags, body, id, kind])?;
        ensure!(done == 1, "Record not found");
        id
    } else {
        db.execute("INSERT INTO tag_rules(kind,tags,body) VALUES(?,?,?)", [kind, &tags, &body])?;
        db.last_insert_rowid()
    };
    policy::tag_removal(db, id, v["removeTagsAutomatically"] == true)?;
    db.execute("INSERT OR REPLACE INTO rule_names VALUES('autotagging',?,?,1)", params![id, name])?;
    Ok(id)
}
/// The rules as the web page shows them.
pub fn page(db: &Connection) -> Result<Value> {
    let mut rows = json_rows(
        db,
        &format!("SELECT json_object('id',r.id,'title',coalesce(n.label,json_extract(r.body,'$[0].values.value'),''),'kind',r.kind,'tag',{},'remove',EXISTS(SELECT 1 FROM removable_rules WHERE rule=r.id),'specifications',json(r.body)) FROM tag_rules r LEFT JOIN rule_names n ON n.kind='autotagging' AND n.local_id=r.id ORDER BY r.id", tags::labels("r.tags")),
    )?;
    for row in rows.as_array_mut().into_iter().flatten() {
        let tv = row["kind"] == "episode";
        row["specifications"] = row["specifications"].as_array().into_iter().flatten().map(|c| show(c, tv)).collect();
    }
    Ok(rows)
}
/// Whether a condition asks for this tag, so that it is in use.
pub fn asks_for(db: &Connection, tag: i64) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT 1 FROM tag_rules r,json_each(r.body) c WHERE json_extract(c.value,'$.implementation')='TagSpecification' AND json_extract(c.value,'$.values.value')=?")?
        .exists([tag])?)
}
/// TMDB gives countries two letters, where Sonarr has three.
pub fn country(code: &str) -> Option<String> {
    let code = code.to_ascii_uppercase();
    CODES.split(' ').find(|c| c[..2] == code).map(|c| c[2..].to_lowercase())
}
/// The two letters of a country, from its three.
pub fn region(code: &str) -> Option<&'static str> {
    let code = code.to_ascii_uppercase();
    CODES.split(' ').find(|c| c[2..] == code).map(|c| &c[..2])
}
