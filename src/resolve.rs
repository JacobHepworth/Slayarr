//! Finds the library titles that a release or file name stands for.
use super::*;
use episode::Info;
use rusqlite::OptionalExtension;
use std::{
    cell::{OnceCell, RefCell},
    rc::Rc,
};

/// The numerals from 1 that upstream takes for the same as the number.
const ROMAN: [&str; 21] = [
    "i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x", "xi", "xii", "xiii", "xiv", "xv", "xvi", "xvii", "xviii", "xix", "xx", "xxi",
];
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Standard,
    Daily,
    Anime,
}
impl Kind {
    pub fn read(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "standard" => Some(Self::Standard),
            "daily" => Some(Self::Daily),
            "anime" => Some(Self::Anime),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Daily => "daily",
            Self::Anime => "anime",
        }
    }
}
pub fn set_kind(db: &Connection, series: &str, name: &str) -> Result<()> {
    let kind = Kind::read(name).context("Unknown series type")?;
    db.execute(
        "INSERT OR REPLACE INTO series_types(series,type) VALUES(?,?)",
        params![series, kind.name()],
    )?;
    Ok(())
}
pub fn kind(db: &Connection, series: &str) -> Result<Kind> {
    Ok(db
        .prepare_cached("SELECT type FROM series_types WHERE series=?")?
        .query_row([series], |r| r.get::<_, String>(0))
        .optional()?
        .and_then(|s| Kind::read(&s))
        .unwrap_or(Kind::Standard))
}
#[derive(Clone, Debug)]
pub struct Episode {
    pub mid: i64,
    pub season: i64,
    pub number: i64,
    pub air: String,
}
pub fn episodes(db: &Connection, series: &str) -> Result<Vec<Episode>> {
    Ok(db.prepare_cached("SELECT m.id,d.season,d.episode,m.air FROM details d JOIN media m ON m.id=d.media_id WHERE d.series=? COLLATE NOCASE ORDER BY d.season,d.episode")?
        .query_map([series], |r| {
            Ok(Episode {
                mid: r.get(0)?,
                season: r.get(1)?,
                number: r.get(2)?,
                air: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}
/// Absolute numbers count through every season. TMDB does not provide them, so they are worked out:
/// a season that carries on from the last one's numbers is taken to be numbered absolutely already.
pub fn absolute(all: &[Episode]) -> HashMap<i64, i64> {
    let mut found = HashMap::new();
    let mut last = 0;
    for season in all.chunk_by(|a, b| a.season == b.season) {
        if season[0].season < 1 {
            continue;
        }
        let offset = if season[0].number > last { 0 } else { last };
        for e in season {
            found.insert(e.mid, offset + e.number);
            last = last.max(offset + e.number);
        }
    }
    found
}
#[derive(Default)]
struct Names {
    own: HashMap<String, Option<String>>,
    other: HashMap<String, Option<String>>,
}
/// A name shared by two titles identifies neither.
fn insert(map: &mut HashMap<String, Option<String>>, name: &str, to: &str) {
    let name = episode::clean(name);
    if name.is_empty() {
        return;
    }
    map.entry(name)
        .and_modify(|old| {
            if old.as_deref() != Some(to) {
                *old = None
            }
        })
        .or_insert_with(|| Some(to.to_owned()));
}
impl Names {
    fn find(&self, name: &str) -> Option<&str> {
        let name = episode::clean(name);
        match self.own.get(&name) {
            Some(found) => found.as_deref(),
            None => self.other.get(&name)?.as_deref(),
        }
    }
}
pub struct Index {
    series: Names,
    kinds: HashMap<String, Kind>,
    /// TMDB IDs by lowercase series name, and series by TheTVDB ID, for what TheXEM knows.
    tmdb: HashMap<String, i64>,
    tvdb: HashMap<i64, Option<String>>,
    imdb: HashMap<i64, Option<String>>,
    /// Films by TMDB ID and by the number of their IMDb ID, with their year.
    known: OnceCell<[HashMap<i64, (i64, i64)>; 2]>,
    scenes: RefCell<HashMap<i64, Rc<Vec<scene::Row>>>>,
    /// Loaded only when a film is not found under its own name.
    films: OnceCell<Names>,
    episodes: RefCell<HashMap<String, Rc<Vec<Episode>>>>,
    /// Loaded only when library files are read.
    homes: OnceCell<folders::Homes>,
}
/// What a release or file name turned out to be.
pub struct Look {
    pub info: Option<Info>,
    /// Library name of the series.
    pub series: Option<String>,
    pub mids: Vec<i64>,
    /// The name from TheXEM that led to the series.
    pub name: Option<scene::Name>,
    /// TheTVDB ID of a series outside the library that the title belongs to.
    pub other: Option<i64>,
    /// Matched with numbers or names from TheXEM, so the numbers in the name are not the library's.
    scene: bool,
    /// Every number in the name was found.
    complete: bool,
    /// Films that share the name, when it is not enough to choose one.
    pub same: Vec<i64>,
    /// Matched by the exact name, so that name can be kept.
    direct: bool,
}
/// The series a title stands for.
#[derive(Default)]
struct Owner {
    series: Option<String>,
    /// Season written as part of the title.
    season: Option<i64>,
    name: Option<scene::Name>,
    other: Option<i64>,
}
/// Joins what each number stands for, without repeats, and tells whether each stood for something.
fn collect(found: impl Iterator<Item = Vec<i64>>) -> (Vec<i64>, bool) {
    let mut all = vec![];
    let mut complete = true;
    for mids in found {
        complete &= !mids.is_empty();
        for mid in mids {
            if !all.contains(&mid) {
                all.push(mid);
            }
        }
    }
    (all, complete)
}
/// A library title in a form that can also be a file name.
pub fn writable(title: String) -> String {
    if !title.contains(['\\', '/', ':', '?', '*', '<', '>', '"', '|']) {
        return title;
    }
    let plain = library::plain(&title);
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn year_of(date: &str) -> Option<&str> {
    date.get(..4).filter(|y| y.parse::<i64>().is_ok())
}
fn titles(raw: Option<String>) -> Vec<String> {
    raw.and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}
impl Index {
    pub fn load(db: &Connection) -> Result<Self> {
        let mut series = Names::default();
        let mut tmdb = HashMap::new();
        let mut tvdb = HashMap::new();
        let mut imdb = HashMap::new();
        let mut st = db.prepare_cached("SELECT n.series,s.name,s.premiered,json_extract(t.body,'$.titles'),s.tmdb,json_extract(t.body,'$.tvdb'),EXISTS(SELECT 1 FROM series_names o WHERE o.series=s.name AND o.series<>n.series),json_extract(t.body,'$.imdb') FROM series_names n LEFT JOIN shows s ON s.series=n.series LEFT JOIN metadata t ON t.kind='series' AND t.tmdb=s.tmdb")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            let label: String = r.get(0)?;
            // Another series may already go by the plain name.
            let taken: bool = r.get(6)?;
            let name = r.get::<_, Option<String>>(1)?.filter(|_| !taken);
            let premiered = r.get::<_, Option<String>>(2)?.unwrap_or_default();
            let year = year_of(&premiered);
            if let Some(id) = r.get::<_, Option<i64>>(4)? {
                tmdb.insert(label.to_lowercase(), id);
            }
            if let Some(id) = r.get::<_, Option<i64>>(5)? {
                tvdb.entry(id)
                    .and_modify(|old| *old = None)
                    .or_insert_with(|| Some(label.clone()));
            }
            if let Some(id) = r.get::<_, Option<String>>(7)?.as_deref().and_then(trackers::number) {
                imdb.entry(id)
                    .and_modify(|old| *old = None)
                    .or_insert_with(|| Some(label.clone()));
            }
            for (map, names) in [
                (
                    &mut series.own,
                    std::iter::once(label.clone()).chain(name).collect(),
                ),
                (&mut series.other, titles(r.get(3)?)),
            ] {
                for name in names {
                    insert(map, &name, &label);
                    if let Some(year) = year.filter(|y| !name.trim_end_matches(')').ends_with(y)) {
                        insert(map, &format!("{name} {year}"), &label);
                    }
                }
            }
        }
        let mut kinds = HashMap::new();
        let mut st = db.prepare_cached("SELECT series,type FROM series_types")?;
        let mut rows = st.query([])?;
        while let Some(r) = rows.next()? {
            if let Some(kind) = Kind::read(&r.get::<_, String>(1)?) {
                kinds.insert(r.get::<_, String>(0)?.to_lowercase(), kind);
            }
        }
        Ok(Self {
            series,
            kinds,
            tmdb,
            tvdb,
            imdb,
            known: OnceCell::new(),
            scenes: RefCell::default(),
            films: OnceCell::new(),
            episodes: RefCell::default(),
            homes: OnceCell::new(),
        })
    }
    pub fn kind(&self, series: &str) -> Kind {
        self.kinds
            .get(&series.to_lowercase())
            .copied()
            .unwrap_or(Kind::Standard)
    }
    pub fn is_anime(&self, db: &Connection, mid: i64) -> bool {
        self.kinds.values().any(|k| *k == Kind::Anime)
            && db
                .prepare_cached("SELECT series FROM details WHERE media_id=?")
                .and_then(|mut st| st.query_row([mid], |r| r.get::<_, Option<String>>(0)))
                .is_ok_and(|s| s.is_some_and(|s| self.kind(&s) == Kind::Anime))
    }
    /// The series a title belongs to. TheXEM's names go before the library's, but only for releases.
    fn owner(&self, db: &Connection, title: &str, scene: bool) -> Result<Owner> {
        let own = self.series.find(title);
        let mut found = Owner {
            series: own.map(str::to_owned),
            ..Owner::default()
        };
        if !scene {
            return Ok(found);
        }
        match scene::named(db, title)? {
            None => (),
            Some(Err(_)) => found.series = None,
            Some(Ok(name)) => match self.tvdb.get(&name.tvdb) {
                Some(Some(series)) => {
                    found.series = Some(series.clone());
                    found.name = Some(name);
                }
                // A library series without a TheTVDB ID can't be told apart, so its own title counts.
                _ if own.is_some_and(|own| !self.linked(own)) => (),
                _ => {
                    found.series = None;
                    found.other = Some(name.tvdb);
                }
            },
        }
        Ok(found)
    }
    fn linked(&self, series: &str) -> bool {
        self.tvdb.values().flatten().any(|s| s == series)
    }
    /// The same, with a season when the title itself names one.
    fn series(&self, db: &Connection, title: &str, scene: bool) -> Result<Owner> {
        let found = self.owner(db, title, scene)?;
        if found.series.is_some() || found.other.is_some() {
            return Ok(found);
        }
        // Anime releases number later seasons as "Title S2 - 05".
        if let Some((base, season)) = title.rsplit_once(' ')
            && let Some(season) = season.strip_prefix(['S', 's']).and_then(|s| s.parse().ok())
        {
            let base = self.owner(db, base, scene)?;
            if base.series.as_ref().is_some_and(|s| self.kind(s) == Kind::Anime) {
                return Ok(Owner { season: Some(season), ..base });
            }
        }
        Ok(found)
    }
    fn scenes(&self, db: &Connection, series: &str) -> Result<Rc<Vec<scene::Row>>> {
        let Some(id) = self.tmdb.get(&series.to_lowercase()) else {
            return Ok(Rc::default());
        };
        if let Some(found) = self.scenes.borrow().get(id) {
            return Ok(found.clone());
        }
        let found = Rc::new(scene::rows(db, *id)?);
        self.scenes.borrow_mut().insert(*id, found.clone());
        Ok(found)
    }
    fn all(&self, db: &Connection, series: &str) -> Result<Rc<Vec<Episode>>> {
        if let Some(found) = self.episodes.borrow().get(series) {
            return Ok(found.clone());
        }
        let found = Rc::new(episodes(db, series)?);
        self.episodes
            .borrow_mut()
            .insert(series.to_owned(), found.clone());
        Ok(found)
    }
    /// The episodes, and whether every number in the name was found.
    fn matching(
        &self,
        db: &Connection,
        series: &str,
        owner: &Owner,
        info: &Info,
        scene: bool,
    ) -> Result<(Vec<i64>, bool)> {
        let whole = |mids: Vec<i64>| {
            let found = !mids.is_empty();
            Ok((mids, found))
        };
        let rows = if scene { self.scenes(db, series)? } else { Rc::default() };
        // Episodes that releases number this way. None when TheXEM says nothing about it, and an
        // empty list when it means an episode the library can't identify.
        let released = |wanted: &dyn Fn(&scene::Row) -> bool| {
            let mut hits = rows.iter().filter(|r| wanted(r)).peekable();
            hits.peek()?;
            Some(hits.filter_map(|r| r.mid).collect::<Vec<_>>())
        };
        let numbered_there = |season: i64, number: i64| {
            released(&|r| r.season == Some(season) && r.episode == Some(number))
        };
        let named = owner.name.as_ref().map(|n| n.season);
        // The season a name stands for. "Title of season 3 S01" is season 3.
        let actual = |season: i64| match named {
            Some(n) if n >= 0 && season == 1 => n,
            _ => season,
        };
        let all = self.all(db, series)?;
        let kind = self.kind(series);
        let numbered = |season: i64, number: i64| {
            all.iter()
                .find(|e| e.season == season && e.number == number)
                .map(|e| e.mid)
        };
        if info.full {
            let mut seasons: Vec<i64> = info.seasons.iter().map(|s| actual(*s)).collect();
            if seasons.is_empty() {
                seasons.extend(named.filter(|n| *n >= 0));
            }
            let mut mids = vec![];
            for season in seasons {
                let own = || all.iter().filter(|e| e.season == season).map(|e| e.mid).collect();
                for mid in released(&|r| r.season == Some(season)).unwrap_or_else(own) {
                    if !mids.contains(&mid) {
                        mids.push(mid);
                    }
                }
            }
            return whole(mids);
        }
        if let Some(date) = &info.date {
            if kind == Kind::Standard {
                return whole(vec![]);
            }
            let same: Vec<_> = all
                .iter()
                .filter(|e| e.season > 0 && &e.air == date)
                .map(|e| e.mid)
                .collect();
            // Several episodes on one day can only be told apart by their part number.
            return whole(match (info.part, same.len()) {
                (Some(part), 2..) => same.get(part as usize - 1).copied().into_iter().collect(),
                (_, 1) => same,
                _ => vec![],
            });
        }
        if !info.absolute.is_empty() && info.episodes.is_empty() {
            let written = owner.season.or(info.seasons.first().copied()).filter(|n| *n > 1);
            // The season of the name itself goes first.
            let season = named.or(written);
            let counted = absolute(&all);
            return Ok(collect(info.absolute.iter().map(|n| {
                if info.special {
                    return numbered(0, *n).into_iter().collect();
                }
                if kind != Kind::Anime {
                    return vec![];
                }
                let found = match season {
                    Some(s) => numbered_there(s, *n)
                        .or_else(|| numbered(s, *n).map(|mid| vec![mid]))
                        // TMDB has no such season, so the number could mean any episode.
                        .or_else(|| {
                            let missing = s > 0 && !all.iter().any(|e| e.season == s);
                            (named.is_some() && missing).then(Vec::new)
                        }),
                    None => released(&|r| r.absolute == Some(*n)).filter(|mids| mids.len() < 2),
                };
                found.unwrap_or_else(|| {
                    all.iter()
                        .find(|e| counted.get(&e.mid) == Some(n))
                        .map(|e| e.mid)
                        .into_iter()
                        .collect()
                })
            })));
        }
        let Some(season) = info.seasons.first().map(|s| actual(*s)) else {
            return whole(vec![]);
        };
        Ok(collect(info.episodes.iter().map(|n| {
            numbered_there(season, *n)
                .unwrap_or_else(|| numbered(season, *n).into_iter().collect())
        })))
    }
    fn known(&self, db: &Connection, title: &str, kind: &str) -> Result<Option<i64>> {
        let key = library::resolved_key(db, title, kind)?;
        Ok(db
            .prepare_cached("SELECT id FROM media WHERE key=?")?
            .query_row([key], |r| r.get(0))
            .optional()?)
    }
    /// A film by its own name, or by any other title it was released under.
    pub fn film(&self, db: &Connection, name: &str) -> Result<Option<i64>> {
        Ok(match self.films(db, name)?.as_slice() {
            [mid] => Some(*mid),
            _ => None,
        })
    }
    /// All films that go by a name.
    fn films(&self, db: &Connection, name: &str) -> Result<Vec<i64>> {
        let found = library::same_film(db, name)?;
        if !found.is_empty() {
            return Ok(found);
        }
        if self.films.get().is_none() {
            let mut films = Names::default();
            let mut st = db.prepare_cached("SELECT m.id,m.title,m.air,json_extract(t.body,'$.titles'),json_extract(t.body,'$.original'),json_extract(t.body,'$.names') FROM details d JOIN media m ON m.id=d.media_id JOIN metadata t ON t.kind='movie' AND t.tmdb=d.external_id WHERE d.provider='tmdb' AND d.series IS NULL")?;
            let mut rows = st.query([])?;
            while let Some(r) = rows.next()? {
                let id = r.get::<_, i64>(0)?.to_string();
                let title: String = r.get(1)?;
                insert(&mut films.own, &title, &id);
                let air: String = r.get(2)?;
                let year = title
                    .rsplit_once(' ')
                    .map(|(_, y)| y)
                    .filter(|y| y.len() == 4 && y.parse::<i64>().is_ok())
                    .or_else(|| year_of(&air));
                if let Some(year) = year {
                    // The original title and those in other languages are names of it as well.
                    let mut others = titles(r.get(3)?);
                    others.extend(r.get::<_, Option<String>>(4)?);
                    let names: Value = r.get::<_, Option<String>>(5)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
                    others.extend(names.as_object().into_iter().flatten().filter_map(|(_, n)| n.as_str()).map(str::to_owned));
                    for other in others {
                        insert(&mut films.other, &format!("{other} {year}"), &id);
                    }
                }
            }
            let _ = self.films.set(films);
        }
        let Some(films) = self.films.get() else { return Ok(vec![]) };
        // As upstream, a number in a release also stands for a Roman numeral in a title.
        let roman = || {
            let (title, year) = name.rsplit_once(' ').filter(|(_, y)| y.len() == 4 && y.parse::<i64>().is_ok())?;
            let title = episode::clean(title);
            let other = (1..10).fold(title.clone(), |s, n| s.replace(&n.to_string(), ROMAN[n - 1]));
            (other != title).then(|| films.find(&format!("{other} {year}")))?
        };
        Ok(films
            .find(name)
            .or_else(roman)
            .and_then(|id| id.parse().ok())
            .into_iter()
            .collect())
    }
    fn place(&self, db: &Connection, info: Info, scene: bool) -> Result<Look> {
        let owner = self.series(db, &info.title, scene)?;
        let scene = scene
            && (owner.name.is_some()
                || owner.other.is_some()
                || match &owner.series {
                    Some(series) => !self.scenes(db, series)?.is_empty(),
                    None => false,
                });
        // A name learned from an import names one exact episode, so it goes first.
        if !scene && !info.episodes.is_empty() && !info.full {
            let mids = info
                .names(&info.episodes)
                .iter()
                .map(|name| self.known(db, name, "episode"))
                .collect::<Result<Option<Vec<_>>>>()?;
            if let Some(mids) = mids {
                let series = db
                    .prepare_cached("SELECT series FROM details WHERE media_id=?")?
                    .query_row([mids[0]], |r| r.get::<_, Option<String>>(0))
                    .optional()?
                    .flatten();
                return Ok(Look {
                    series: series.or_else(|| Some(info.library_title())),
                    info: Some(info),
                    mids,
                    name: None,
                    other: None,
                    scene: false,
                    complete: true,
                    same: vec![],
                    direct: true,
                });
            }
        }
        let (mids, complete) = match &owner.series {
            Some(series) => self.matching(db, series, &owner, &info, scene)?,
            None => (vec![], false),
        };
        Ok(Look {
            info: Some(info),
            series: owner.series,
            mids,
            name: owner.name,
            other: owner.other,
            scene,
            complete,
            same: vec![],
            direct: false,
        })
    }
    /// What a release name refers to. Styles that also occur in film names, such as "Title 103",
    /// only count as an episode when the library has that series and no such film.
    pub fn release(&self, db: &Connection, name: &str) -> Result<Look> {
        if let Some(info) = episode::read(name) {
            return self.sort(db, name, Some(info), true);
        }
        let film = self.sort(db, name, None, true)?;
        // Whole seasons are also released under a title of their own, without any number.
        if film.mids.is_empty()
            && let Some(info) = episode::season_title(name)
        {
            let look = self.place(db, info, true)?;
            if look.name.is_some() {
                return Ok(look);
            }
        }
        Ok(film)
    }
    /// The same for a release whose indexer also gave its IDs. As upstream, they go before a film's
    /// name when the year agrees, and only count for a series that isn't found by name.
    pub fn identify(&self, db: &Connection, name: &str, item: &Value) -> Result<Look> {
        let mut look = self.release(db, name)?;
        let id = |k: &str| item[k].as_i64().filter(|n| *n > 0);
        let Some(info) = &look.info else {
            if let Some(mid) = self.film_by_id(db, name, id("imdb"), id("tmdb"))? {
                look.mids = vec![mid];
                look.same.clear();
            }
            return Ok(look);
        };
        if look.series.is_none() && look.other.is_none() {
            let found = match id("tvdb") {
                Some(tvdb) => self.tvdb.get(&tvdb),
                None => id("imdb").and_then(|n| self.imdb.get(&n)),
            };
            if let Some(Some(series)) = found {
                let owner = Owner { series: Some(series.clone()), ..Owner::default() };
                let scene = !self.scenes(db, series)?.is_empty();
                (look.mids, look.complete) = self.matching(db, series, &owner, info, scene)?;
                look.scene = scene;
                look.series = owner.series;
            }
        }
        Ok(look)
    }
    fn film_by_id(&self, db: &Connection, name: &str, imdb: Option<i64>, tmdb: Option<i64>) -> Result<Option<i64>> {
        if imdb.is_none() && tmdb.is_none() {
            return Ok(None);
        }
        let year = |title: &str| title.rsplit(' ').next().filter(|y| y.len() == 4).and_then(|y| y.parse::<i64>().ok());
        if self.known.get().is_none() {
            let mut known = [HashMap::new(), HashMap::new()];
            let mut st = db.prepare_cached("SELECT m.id,m.title,m.air,d.external_id,json_extract(t.body,'$.imdb') FROM details d JOIN media m ON m.id=d.media_id LEFT JOIN metadata t ON t.kind='movie' AND t.tmdb=d.external_id WHERE d.provider='tmdb' AND d.series IS NULL AND m.kind='movie'")?;
            let mut rows = st.query([])?;
            while let Some(r) = rows.next()? {
                let air: String = r.get(2)?;
                let own = year(&r.get::<_, String>(1)?).or_else(|| year_of(&air)?.parse().ok()).unwrap_or(0);
                let film = (r.get(0)?, own);
                if let Some(id) = r.get(3)? {
                    known[0].insert(id, film);
                }
                if let Some(id) = r.get::<_, Option<String>>(4)?.as_deref().and_then(trackers::number) {
                    known[1].insert(id, film);
                }
            }
            let _ = self.known.set(known);
        }
        let released = year(&library::film(name));
        let Some([by_tmdb, by_imdb]) = self.known.get() else { return Ok(None) };
        let agrees = |film: Option<&(i64, i64)>| film.filter(|f| released.is_none_or(|y| y == f.1)).map(|f| f.0);
        Ok(agrees(imdb.and_then(|n| by_imdb.get(&n))).or_else(|| agrees(tmdb.and_then(|n| by_tmdb.get(&n)))))
    }
    /// Whether a release that was found in a search for a film is that film. As upstream, only this
    /// film's own names count then, so it doesn't matter that another film shares one of them, and
    /// its ID is enough on its own.
    pub fn asked(&self, db: &Connection, name: &str, item: &Value, mid: i64) -> Result<bool> {
        let Some(film) = films::read(name, false) else { return Ok(false) };
        let Some((title, air, tmdb, body)) = db
            .prepare_cached("SELECT m.title,m.air,d.external_id,t.body FROM media m LEFT JOIN details d ON d.media_id=m.id AND d.provider='tmdb' AND d.series IS NULL LEFT JOIN metadata t ON t.kind='movie' AND t.tmdb=d.external_id WHERE m.id=? AND m.kind='movie'")?
            .query_row([mid], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, Option<String>>(3)?))
            })
            .optional()?
        else {
            return Ok(false);
        };
        let body: Value = body.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let same = |given: &Value, own: Option<i64>| given.as_i64().is_some_and(|n| n > 0 && Some(n) == own);
        if same(&item["tmdb"], tmdb) || same(&item["imdb"], body["imdb"].as_str().and_then(trackers::number)) {
            return Ok(true);
        }
        let (own, year) = match title.rsplit_once(' ').filter(|(_, y)| y.len() == 4 && y.parse::<i64>().is_ok()) {
            Some((own, year)) => (own, year.parse().ok()),
            None => (title.as_str(), year_of(&air).and_then(|y| y.parse().ok())),
        };
        if year != Some(film.year) {
            return Ok(false);
        }
        let given: Vec<String> = film.titles().iter().map(|t| episode::clean(t)).collect();
        let others = body["titles"].as_array().into_iter().flatten();
        let translated = body["names"].as_object().into_iter().flatten().map(|(_, n)| n);
        Ok(others
            .chain(translated)
            .chain([&body["original"]])
            .filter_map(Value::as_str)
            .chain([own])
            .map(episode::clean)
            .filter(|t| !t.is_empty())
            .any(|t| {
                given.contains(&t)
                    || ROMAN.iter().enumerate().any(|(n, roman)| {
                        let number = (n + 1).to_string();
                        given.contains(&t.replace(&number, roman)) || given.iter().any(|g| g.replace(&number, roman) == t)
                    })
            }))
    }
    fn sort(&self, db: &Connection, name: &str, info: Option<Info>, scene: bool) -> Result<Look> {
        let film = |look: Option<Look>| -> Result<Look> {
            let mut title = library::film(name);
            let mut same = vec![];
            for other in library::film_names(name) {
                same = self.films(db, &other)?;
                if !same.is_empty() {
                    title = other;
                    break;
                }
            }
            if same.len() == 1 {
                same.clear();
            }
            if !same.is_empty() {
                return Ok(Look {
                    info: None,
                    series: None,
                    mids: vec![],
                    same,
                    name: None,
                    other: None,
                    scene: false,
                    complete: true,
                    direct: false,
                });
            }
            let mid = self.film(db, &title)?;
            Ok(match (mid, look) {
                (None, Some(look)) => look,
                (mid, _) => Look {
                    info: None,
                    series: None,
                    name: None,
                    other: None,
                    scene: false,
                    complete: true,
                    same,
                    direct: mid.is_some() && self.known(db, &title, "movie")? == mid,
                    mids: mid.into_iter().collect(),
                },
            })
        };
        let Some(info) = info else {
            return film(None);
        };
        let sure = info.sure;
        let look = self.place(db, info, scene)?;
        if look.series.is_some() {
            if look.mids.is_empty() || !sure {
                return film(Some(look));
            }
            return Ok(look);
        }
        film(sure.then_some(look))
    }
    /// The title in whose folder a library file lies, and the rest of its path.
    pub fn home<'a>(&self, db: &Connection, path: &'a str) -> Result<Option<(&folders::Home, &'a std::path::Path)>> {
        if self.homes.get().is_none() && path.starts_with("media") {
            let _ = self.homes.set(folders::Homes::load(db)?);
        }
        Ok(self.homes.get().and_then(|homes| homes.find(std::path::Path::new(path))))
    }
    /// Whether the library has this film, or the series of this episode.
    pub fn has(&self, db: &Connection, kind: &str, title: &str) -> Result<bool> {
        if kind == "movie" {
            return Ok(!library::same_film(db, title)?.is_empty());
        }
        let own = library::resolved_key(db, title, kind)?;
        if db.prepare_cached("SELECT 1 FROM media WHERE key=?")?.exists([own])? {
            return Ok(true);
        }
        Ok(episode::read(title).is_some_and(|info| self.series.find(&info.title).is_some()))
    }
    /// The library titles in a file, using its folders where its own name says too little.
    /// Nothing is returned for a file that belongs to a series but not to known episodes.
    /// Files in the library carry its own numbers. New ones, marked by `scene`, carry a release's.
    pub fn file(
        &self,
        db: &Connection,
        path: &str,
        scene: bool,
    ) -> Result<Option<(&'static str, Vec<String>)>> {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        if episode::impossible(name) {
            return Ok(None);
        }
        let home = self.home(db, path)?;
        if home.is_some_and(|(home, below)| {
            folders::bonus(below, matches!(home, folders::Home::Series(_)))
        }) {
            return Ok(None);
        }
        let info = episode::read_path(path);
        let look = match home {
            Some((folders::Home::Film(mid), _)) => Look {
                info: None,
                series: None,
                mids: vec![*mid],
                same: vec![],
                name: None,
                other: None,
                scene: false,
                complete: true,
                direct: false,
            },
            Some((folders::Home::Series(series), _)) => {
                let Some(mut info) = info else {
                    return Ok(None);
                };
                if self.series(db, &info.title, scene)?.series.as_ref() != Some(series) {
                    info.title = series.clone();
                }
                self.place(db, info, scene)?
            }
            None => self.sort(db, name, info, scene)?,
        };
        let title = |mid: &i64| -> Result<String> {
            Ok(writable(
                db.prepare_cached("SELECT title FROM media WHERE id=?")?
                    .query_row([mid], |r| r.get(0))?,
            ))
        };
        let Some(info) = look.info else {
            if !look.same.is_empty() {
                // A file that already belongs to one of them stays with it.
                let owner: Option<i64> = db
                    .prepare_cached("SELECT id FROM media WHERE path=?")?
                    .query_row([path], |r| r.get(0))
                    .optional()?;
                return Ok(match owner.filter(|mid| look.same.contains(mid)) {
                    Some(mid) => Some(("movie", vec![writable(library::identity(db, mid)?)])),
                    None => None,
                });
            }
            return Ok(Some((
                "movie",
                vec![match look.mids.first() {
                    Some(mid) if !look.direct => writable(library::identity(db, *mid)?),
                    _ => library::film(crate::files::bare(name)),
                }],
            )));
        };
        if info.full || info.extra || info.partial || info.split || info.title.is_empty() {
            return Ok(None);
        }
        if look.scene {
            // The numbers in the name must never become the library's own.
            return Ok(match look.complete {
                true => Some((
                    "episode",
                    look.mids.iter().map(title).collect::<Result<_>>()?,
                )),
                false => None,
            });
        }
        let expected = info.listed.len().max(info.absolute.len()).max(1);
        // Shared files made by Slayarr list exactly the episodes inside.
        let listed = info.listed.len() < info.episodes.len();
        if !listed && !look.direct && look.mids.len() == expected {
            return Ok(Some((
                "episode",
                look.mids.iter().map(title).collect::<Result<_>>()?,
            )));
        }
        if info.episodes.is_empty() || !info.sure && look.series.is_none() || info.listed.len() > 100
        {
            return Ok(None);
        }
        let mut info = info;
        // Episodes new to the library join the series it already has.
        if let Some(series) = look.series.filter(|_| !look.direct) {
            info.title = writable(series);
        }
        Ok(Some(("episode", info.names(&info.listed))))
    }
}
