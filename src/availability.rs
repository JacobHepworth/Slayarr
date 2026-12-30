//! When a film counts as released. The rules live in the film_release view of schema.sql.
use super::*;

/// Whether the choice exists, returned in its usual spelling.
pub fn read(v: &Value) -> Result<Option<&'static str>> {
    if v.is_null() {
        return Ok(None);
    }
    let text = v.as_str().context("Invalid minimum availability")?;
    Ok(Some(
        ["tba", "announced", "inCinemas", "released"]
            .into_iter()
            .find(|name| name.eq_ignore_ascii_case(text))
            .context("Choose announced, inCinemas or released")?,
    ))
}
pub fn set(db: &Connection, mid: i64, v: &Value) -> Result<()> {
    if let Some(minimum) = read(v)? {
        db.prepare_cached("INSERT INTO films(media_id,minimum) SELECT id,?2 FROM media WHERE id=?1 AND kind='movie' ON CONFLICT(media_id) DO UPDATE SET minimum=excluded.minimum")?
            .execute(params![mid, minimum])?;
    }
    Ok(())
}
pub fn of_list(db: &Connection, list: i64, v: &Value) -> Result<()> {
    if let Some(minimum) = read(v)? {
        db.prepare_cached("INSERT OR REPLACE INTO list_availability(list,minimum) VALUES(?,?)")?
            .execute(params![list, minimum])?;
    }
    Ok(())
}
/// The earliest cinema, digital and physical date of any country. Premieres and television
/// showings are not releases.
pub fn dates(movie: &Value) -> [Option<&str>; 3] {
    let mut dates: [Option<&str>; 3] = [None; 3];
    for release in movie["release_dates"]["results"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|area| area["release_dates"].as_array().into_iter().flatten())
    {
        let slot = match release["type"].as_i64() {
            Some(2 | 3) => 0,
            Some(4) => 1,
            Some(5) => 2,
            _ => continue,
        };
        let Some(day) = release["release_date"].as_str().and_then(|s| s.get(..10)) else {
            continue;
        };
        if dates[slot].is_none_or(|old| day < old) {
            dates[slot] = Some(day);
        }
    }
    dates
}
/// Without dated releases the primary date stands for the cinema.
pub fn store(db: &Connection, mid: i64, movie: &Value) -> Result<()> {
    let dates = dates(movie);
    db.prepare_cached("INSERT INTO films(media_id,cinema,digital,physical) VALUES(?,?,?,?) ON CONFLICT(media_id) DO UPDATE SET cinema=excluded.cinema,digital=excluded.digital,physical=excluded.physical")?
        .execute(params![mid, dates[0], dates[1], dates[2]])?;
    Ok(())
}
/// Reject a film that is not out yet, with the reason.
pub fn check(db: &Connection, mid: i64) -> Result<()> {
    let (title, minimum, available, delay): (String, String, bool, i64) = db
        .prepare_cached("SELECT m.title,r.minimum,r.available,r.delay FROM film_release r JOIN media m ON m.id=r.id WHERE r.id=?")?
        .query_row([mid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    let after = match minimum.as_str() {
        "inCinemas" => "InCinemas",
        "announced" => "Announced",
        "tba" => "TBA",
        _ => "Released",
    };
    ensure!(
        available,
        "Movie {title} will only be considered available {delay} days after {after}"
    );
    Ok(())
}
