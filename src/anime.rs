//! Tells anime from other series when they are new, by what TMDB says and the list of TheXEM that is already here.
use super::*;

/// The numbers TMDB gives the genre Animation and the keyword "anime".
const ANIMATION: i64 = 16;
const KEYWORD: i64 = 210024;

/// Whether TMDB's answer, about one series or in a list, describes anime. It has to be animated, and Japanese or called
/// anime by TMDB. Animation from China and Korea counts when TheXEM numbers it. TheXEM alone proves nothing,
/// because it lists other series, too.
pub fn is(db: &Connection, v: &Value) -> Result<bool> {
    let has = |list: &Value, id: i64| list.as_array().into_iter().flatten().any(|row| row.as_i64().or_else(|| row["id"].as_i64()) == Some(id));
    if !has(&v["genres"], ANIMATION) && !has(&v["genre_ids"], ANIMATION) {
        return Ok(false);
    }
    let (language, country) = (v["original_language"].as_str().unwrap_or_default(), v["origin_country"][0].as_str().unwrap_or_default());
    if language == "ja" || country == "JP" || has(&v["keywords"]["results"], KEYWORD) {
        return Ok(true);
    }
    let near = matches!(language, "zh" | "cn" | "ko") || matches!(country, "CN" | "TW" | "HK" | "KR");
    let tvdb = v["external_ids"]["tvdb_id"].as_i64();
    Ok(near && scene::on(db)? && db.prepare_cached("SELECT 1 FROM scene_known WHERE tvdb=?")?.exists([tvdb])?)
}
/// The type for a new series.
pub fn kind(db: &Connection, v: &Value) -> Result<&'static str> {
    Ok(if is(db, v)? { "anime" } else { "standard" })
}
/// The same for a series that is known by its TMDB ID only.
pub fn look(db: &Connection, source: &impl tmdb::Source, id: i64) -> Result<&'static str> {
    kind(db, &source.get(&format!("tv/{id}"), None)?)
}
/// Whether a root folder is meant for anime, by its name.
pub fn named(path: &str) -> bool {
    path.rsplit(['/', '\\']).next().is_some_and(|name| name.to_lowercase().contains("anime"))
}
