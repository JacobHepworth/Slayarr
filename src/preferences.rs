//! Shared configuration. Settings with no equivalent are rejected instead of being silently discarded.
use super::*;
use catalog::option;
fn number(db: &Connection, k: &str, default: i64) -> Result<i64> {
    Ok(option(db, k)?.parse().unwrap_or(default))
}
pub const COUNTRIES: [&str; 13] = [
    "au", "br", "ca", "fr", "de", "gb", "in", "ie", "it", "nz", "ro", "es", "us",
];
pub fn country(db: &Connection) -> Result<String> {
    let country = option(db, "rating_country")?;
    Ok(if COUNTRIES.contains(&country.as_str()) {
        country
    } else {
        "us".into()
    })
}
/// How a setting that is one stored value reads and what it accepts.
#[derive(Clone, Copy)]
enum Kind {
    Flag(bool),
    Whole(i64, i64, i64),
    /// From 0 to 100.
    Percent(f64),
    Text(&'static str),
    /// The first is the default.
    Choice(&'static [&'static str]),
}
use Kind::*;
/// Section, field, stored name, kind, and which library's API has the field ("" is both).
const PLAIN: &[(&str, &str, &str, Kind, &str)] = &[
    ("indexer", "allowHardcodedSubs", "hardcoded_subs", Flag(false), "radarr"),
    ("indexer", "whitelistedHardcodedSubs", "hardcoded_allowed", Text(""), "radarr"),
    ("indexer", "preferIndexerFlags", "prefer_flags", Flag(false), "radarr"),
    ("downloadclient", "downloadClientWorkingFolders", "working_folders", Text("_UNPACK_|_FAILED_"), ""),
    ("mediamanagement", "createEmptyMovieFolders", "create_movie_folders", Flag(false), "radarr"),
    ("mediamanagement", "createEmptySeriesFolders", "create_series_folders", Flag(false), "sonarr"),
    ("mediamanagement", "deleteEmptyFolders", "delete_empty", Flag(false), ""),
    ("mediamanagement", "fileDate", "file_date_movie", Choice(&["none", "cinemas", "release"]), "radarr"),
    ("mediamanagement", "fileDate", "file_date_episode", Choice(&["none", "localAirDate", "utcAirDate"]), "sonarr"),
    ("mediamanagement", "rescanAfterRefresh", "rescan", Choice(&["always", "afterManual", "never"]), ""),
    // Radarr stores this one too, without using it.
    ("mediamanagement", "autoRenameFolders", "rename_folders", Flag(false), "radarr"),
    ("mediamanagement", "setPermissionsLinux", "set_permissions", Flag(false), ""),
    ("mediamanagement", "chmodFolder", "chmod_folder", Text("755"), ""),
    ("mediamanagement", "chownGroup", "chown_group", Text(""), ""),
    ("mediamanagement", "copyUsingHardlinks", "hardlinks", Flag(true), ""),
    ("mediamanagement", "useScriptImport", "script_import", Flag(false), ""),
    ("mediamanagement", "scriptImportPath", "script_import_path", Text(""), ""),
    ("mediamanagement", "recycleBinCleanupDays", "recycle_days", Whole(0, 0, 36500), ""),
    ("mediamanagement", "skipFreeSpaceCheckWhenImporting", "skip_space", Flag(false), ""),
    ("mediamanagement", "minimumFreeSpaceWhenImporting", "min_space", Whole(100, 100, 2147483647), ""),
    ("mediamanagement", "skipFreeSpaceCheckWhenGrabbing", "skip_grab_space", Flag(false), "sonarr"),
    ("mediamanagement", "episodeTitleRequired", "title_required", Choice(&["always", "bulkSeasonReleases", "never"]), "sonarr"),
    ("mediamanagement", "seasonPackUpgrade", "pack_upgrade", Choice(&["all", "threshold", "any"]), "sonarr"),
    ("mediamanagement", "seasonPackUpgradeThreshold", "pack_threshold", Percent(100.), "sonarr"),
    // Only the web page has these, so no API reads their section.
    ("page", "style", "style", Choice(&["hero", "villain"]), ""),
    ("page", "colorBlind", "color_blind", Flag(false), ""),
    ("page", "highContrast", "high_contrast", Flag(false), ""),
    ("page", "proxyWireguard", "proxy_wireguard", Flag(false), ""),
    ("page", "wireguardKillSwitch", "wireguard_killswitch", Flag(true), ""),
    ("ui", "calendarWeekColumnHeader", "week_header", Text("ddd M/D"), ""),
    ("ui", "shortDateFormat", "short_date", Text("MMM D YYYY"), ""),
    ("ui", "longDateFormat", "long_date", Text("dddd, MMMM D YYYY"), ""),
    ("ui", "timeFormat", "time_format", Text("h(:mm)a"), ""),
    ("ui", "showRelativeDates", "relative_dates", Flag(true), ""),
    ("ui", "movieRuntimeFormat", "runtime_format", Choice(&["hoursMinutes", "minutes"]), "radarr"),
    ("ui", "timeZone", "time_zone", Text(""), "sonarr"),
    ("ui", "headerColor", "header_color", Choice(&["fullColor", "gradient"]), "v5"),
    ("host", "instanceName", "instance_name", Text("Slayarr"), ""),
    ("host", "applicationUrl", "application_url", Text(""), ""),
    ("host", "urlBase", "url_base", Text(""), ""),
    ("host", "proxyEnabled", "proxy", Flag(false), ""),
    ("host", "proxyType", "proxy_type", Choice(&["http", "socks4", "socks5"]), ""),
    ("host", "proxyHostname", "proxy_host", Text(""), ""),
    ("host", "proxyPort", "proxy_port", Whole(8080, 1, 65535), ""),
    ("host", "proxyUsername", "proxy_user", Text(""), ""),
    ("host", "proxyBypassFilter", "proxy_skip", Text(""), ""),
    ("host", "proxyBypassLocalAddresses", "proxy_skip_local", Flag(true), ""),
    ("host", "certificateValidation", "certificates", Choice(&["enabled", "disabledForLocalAddresses", "disabled"]), ""),
    ("host", "backupInterval", "backup_days", Whole(7, 1, 7), ""),
    ("host", "backupRetention", "backup_retention", Whole(28, 1, 90), ""),
    ("naming", "renameMovies", "rename_movies", Flag(false), "radarr"),
    ("naming", "renameEpisodes", "rename_episodes", Flag(false), "sonarr"),
    ("naming", "replaceIllegalCharacters", "movie_replace", Flag(true), "radarr"),
    ("naming", "replaceIllegalCharacters", "episode_replace", Flag(true), "sonarr"),
    ("naming", "colonReplacementFormat", "movie_colon", Choice(&["smart", "delete", "dash", "spaceDash", "spaceDashSpace"]), "radarr"),
    ("naming", "colonReplacementFormat", "episode_colon", Whole(4, 0, 5), "sonarr"),
    ("naming", "customColonReplacementFormat", "episode_colon_text", Text(""), "sonarr"),
    ("naming", "multiEpisodeStyle", "multi_style", Whole(5, 0, 5), "sonarr"),
    ("downloadclient", "checkForFinishedDownloadInterval", "check_interval", Whole(1, 1, 1440), "radarr"),
];
fn plain(app: &str, section: &str) -> impl Iterator<Item = &'static (&'static str, &'static str, &'static str, Kind, &'static str)> {
    let newest = section == "ui5";
    let section = match section {
        "general" => "host",
        // Only the newest API has the colour of the header.
        "ui5" => "ui",
        _ => section,
    };
    let (app, section) = (app.to_owned(), section.to_owned());
    PLAIN
        .iter()
        .filter(move |s| s.0 == section && app != "prowlarr" && (s.4.is_empty() || s.4 == app || newest && s.4 == "v5"))
}
fn known(name: &str) -> Kind {
    PLAIN.iter().find(|s| s.2 == name).expect("a setting of the list").3
}
/// The words a setting accepts, if it is a choice.
pub fn choices(app: &str, section: &str, field: &str) -> &'static [&'static str] {
    match plain(app, section).find(|s| s.1 == field).map(|s| s.3) {
        Some(Choice(all)) => all,
        _ => &[],
    }
}
pub fn flag(db: &Connection, name: &str) -> Result<bool> {
    let Flag(default) = known(name) else { unreachable!() };
    Ok(match option(db, name)?.as_str() {
        "" => default,
        value => value == "1",
    })
}
pub fn whole(db: &Connection, name: &str) -> Result<i64> {
    let Whole(default, ..) = known(name) else { unreachable!() };
    number(db, name, default)
}
pub fn percent(db: &Connection, name: &str) -> Result<f64> {
    let Percent(default) = known(name) else { unreachable!() };
    Ok(option(db, name)?.parse().unwrap_or(default))
}
/// An empty text means the default, as upstream.
pub fn text(db: &Connection, name: &str) -> Result<String> {
    let default = match known(name) {
        Text(default) => default,
        Choice(all) => all[0],
        _ => unreachable!(),
    };
    Ok(Some(option(db, name)?).filter(|s| !s.trim().is_empty()).unwrap_or_else(|| default.to_owned()))
}
/// The path in front of every address: empty, or with a slash before it and none after it.
pub fn url_base(db: &Connection) -> Result<String> {
    let base = text(db, "url_base")?;
    let base = base.trim().trim_matches('/');
    Ok(if base.is_empty() { String::new() } else { format!("/{base}") })
}
/// Folders that a download client is still working in.
pub fn working_folders(db: &Connection) -> Result<Vec<String>> {
    Ok(text(db, "working_folders")?.split('|').filter(|s| !s.is_empty()).map(str::to_owned).collect())
}
/// Stands for a secret, as upstream shows it.
const PRIVATE: &str = "********";
fn branch(db: &Connection, tv: bool) -> Result<String> {
    let own = option(db, "update_branch")?;
    Ok(if own.is_empty() { if tv { "main" } else { "master" }.into() } else { own })
}
/// The languages of titles and summaries. Films may also keep the one they were made in.
pub fn info_language(db: &Connection, tv: bool) -> Result<i64> {
    number(db, if tv { "metadata_lang" } else { "movie_lang" }, 1)
}
pub fn read(db: &Connection, app: &str, section: &str) -> Result<Value> {
    let pr = app == "prowlarr";
    let tv = app == "sonarr";
    let lang = words::locale(db)?;
    let lid = words::number(lang, tv);
    let mut conf = match section {
        "importlist" if !pr => return list_sync::read(db, tv),
        "host" | "general" => {
            let mut host = json!({"id":1,"bindAddress":"127.0.0.1","port":crate::PORT.get().copied().unwrap_or(7879),"enableSsl":false,"analyticsEnabled":false,"updateAutomatically":false});
            // What the container and its image decide. Reading them back is all there is to do.
            for (key, value) in [
                ("sslPort", json!(9898)),
                ("launchBrowser", json!(false)),
                ("logLevel", json!("info")),
                ("logSizeLimit", json!(1)),
                ("sslCertPath", json!("")),
                ("sslKeyPath", json!("")),
                ("sslCertPassword", json!("")),
                ("updateMechanism", json!("docker")),
                ("updateScriptPath", json!("")),
                ("backupFolder", json!("Backups")),
            ] {
                host[key] = value;
            }
            let masked = |name: &str| -> Result<Value> { Ok(json!(if option(db, name)?.is_empty() { "" } else { PRIVATE })) };
            host["apiKey"] = masked("api_key")?;
            host["proxyPassword"] = masked("proxy_password")?;
            host["consoleLogLevel"] = json!(option(db, "console_level")?);
            host["branch"] = json!(branch(db, tv)?);
            host
        }
        "ui" | "ui5" => {
            let theme = Some(option(db, "theme")?).filter(|s| !s.is_empty()).unwrap_or_else(|| "auto".into());
            let mut ui = json!({"id":1,"firstDayOfWeek":number(db,"week_start",0)?,"enableColorImpairedMode":option(db,"accessible")?=="1","theme":theme,"uiLanguage":if pr{json!(lang)}else{json!(lid)}});
            if app == "radarr" {
                ui["movieInfoLanguage"] = json!(info_language(db, false)?);
            }
            ui
        }
        "downloadclient" if pr => json!({"id":1}),
        "development" if pr => {
            let level = option(db, "console_level")?;
            json!({"id":1,"consoleLogLevel":if level.is_empty(){"info"}else{&level},"logSql":false,"logIndexerResponse":false,"logRotate":logs::rotation(db)?,"filterSentryEvents":true})
        }
        "update" if tv => {
            json!({"id":1,"branch":branch(db,true)?,"updateAutomatically":false,"updateMechanism":"docker","updateScriptPath":""})
        }
        "downloadclient" if !pr => {
            json!({"id":1,"enableCompletedDownloadHandling":option(db,"auto")?=="1","autoRedownloadFailed":option(db,"retry_failed")?!="0","autoRedownloadFailedFromInteractiveSearch":option(db,"retry_interactive")?!="0"})
        }
        "indexer" if !pr => {
            let mut v = json!({"id":1,"minimumAge":number(db,"minimum_age",0)?,"retention":number(db,"retention",0)?,"maximumSize":number(db,"max_release",0)?,"rssSyncInterval":number(db,"interval",30)?});
            if !tv {
                v["availabilityDelay"] = json!(number(db, "availability_delay", 0)?);
            }
            v
        }
        "mediamanagement" if !pr => {
            let mut m = json!({"id":1,"importExtraFiles":option(db,"import_extras")?=="1","extraFileExtensions":extras::extensions(db)?,"enableMediaInfo":probe::enabled(db)?,"recycleBin":"","downloadPropersAndRepacks":quality::propers_name(db)?});
            if tv {
                m["userRejectedExtensions"] = json!(option(db, "rejected_extensions")?);
            }
            if !tv {
                m["pathsDefaultStatic"] = json!(false);
            }
            m[if tv {
                "autoUnmonitorPreviouslyDownloadedEpisodes"
            } else {
                "autoUnmonitorPreviouslyDownloadedMovies"
            }] = json!(
                option(
                    db,
                    if tv {
                        "unmonitor_episode"
                    } else {
                        "unmonitor_movie"
                    }
                )? == "1"
            );
            m
        }
        "naming" if !pr => {
            let mut n = json!({"id":1});
            for (_, field, ..) in naming::FORMATS.iter().filter(|f| f.0 == tv) {
                n[*field] = json!(naming::pattern(db, field)?);
            }
            for (_, field, name) in folders::FIELDS.iter().filter(|f| f.0 == tv) {
                n[*field] = json!(folders::pattern(db, name)?);
            }
            n
        }
        "metadata" if app == "radarr" => json!({"id":1,"certificationCountry":country(db)?}),
        "metadata" if tv => {
            json!({"id":1,"preferredMetadataLanguage":info_language(db,true)?})
        }
        _ => bail!("Setting has no local equivalent"),
    };
    for (_, field, name, kind, _) in plain(app, section) {
        conf[*field] = match kind {
            Flag(_) => json!(flag(db, name)?),
            Whole(..) => json!(whole(db, name)?),
            Percent(_) => json!(percent(db, name)?),
            Text(_) | Choice(_) => json!(text(db, name)?),
        };
    }
    Ok(conf)
}
pub fn overview(db: &Connection) -> Result<Value> {
    let mut host = read(db, "sonarr", "host")?;
    if flag(db, "proxy_wireguard")? {
        host["proxyType"] = json!("wireguard");
    }
    host["wireguardConfig"] = json!(wireguard::mask(&option(db, "wireguard_config")?));
    host["wireguardKillSwitch"] = json!(flag(db, "wireguard_killswitch")?);
    Ok(
        json!({"locale":words::locale(db)?,"locales":words::choices(),"words":words::dictionary(words::locale(db)?),"style":text(db,"style")?,"colorBlind":flag(db,"color_blind")?,"highContrast":flag(db,"high_contrast")?,"ui":read(db,"prowlarr","ui")?,"look":read(db,"radarr","ui")?,"seriesui":read(db,"sonarr","ui5")?,"host":host,"languages":languages::choices(),"indexer":read(db,"radarr","indexer")?,"media":read(db,"sonarr","mediamanagement")?,"movies":read(db,"radarr","mediamanagement")?,"clients":read(db,"sonarr","downloadclient")?,"filmclients":read(db,"radarr","downloadclient")?,"metadata":read(db,"sonarr","metadata")?,"ratings":read(db,"radarr","metadata")?,"countries":COUNTRIES}),
    )
}
fn put(db: &Connection, k: &str, value: &str) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO options(name,value) VALUES(?,?)",
        [k, value],
    )?;
    Ok(())
}
pub fn update(db: &mut Connection, app: &str, section: &str, v: &Value) -> Result<Value> {
    let tx = writing(db)?;
    if section == "importlist" && app != "prowlarr" {
        let value = list_sync::save(&tx, app == "sonarr", v)?;
        tx.commit()?;
        return Ok(value);
    }
    let old = read(&tx, app, section)?;
    for (key, val) in v.as_object().context("Expected a settings object")? {
        if old.get(key) == Some(val) {
            continue;
        }
        ensure!(old.get(key).is_some(), "Unsupported setting {key}");
        let flag = || -> Result<&'static str> {
            Ok(if val.as_bool().context("Expected boolean")? {
                "1"
            } else {
                "0"
            })
        };
        let integer = |lo: i64, hi: i64| -> Result<String> {
            Ok(val
                .as_i64()
                .filter(|v| (lo..=hi).contains(v))
                .with_context(|| format!("{key} must be between {lo} and {hi}"))?
                .to_string())
        };
        if let Some((_, _, name, kind, _)) = plain(app, section).find(|s| s.1 == key) {
            let value = match kind {
                Flag(_) => flag()?.to_owned(),
                Whole(_, low, high) => integer(*low, *high)?,
                Percent(_) => val
                    .as_f64()
                    .filter(|n| (0. ..=100.).contains(n))
                    .with_context(|| format!("{key} must be between 0 and 100"))?
                    .to_string(),
                Choice(all) => val
                    .as_str()
                    .filter(|s| all.contains(s))
                    .with_context(|| format!("{key} must be one of {}", all.join(", ")))?
                    .to_owned(),
                Text(_) if val.is_null() => String::new(),
                Text(_) => val
                    .as_str()
                    .filter(|s| s.len() <= 1000 && !s.chars().any(char::is_control))
                    .with_context(|| format!("{key} must be a short text"))?
                    .to_owned(),
            };
            if key == "instanceName" {
                let name = value.to_lowercase();
                ensure!(["slayarr", "radarr", "sonarr"].iter().any(|s| name.contains(s)), "The instance name must contain Slayarr");
            }
            if key == "urlBase" {
                // It becomes part of links and headers, so only what a path may hold.
                let fine = |c: char| c.is_ascii_alphanumeric() || "/-._~%".contains(c);
                ensure!(value.chars().all(fine) && !value.contains("//"), "The URL base must be a valid path, such as /slayarr");
            }
            if key == "chmodFolder" && !value.is_empty() {
                attributes::chmod(&value)?;
            }
            if key == "proxyType" {
                put(&tx, "proxy_wireguard", "0")?;
            }
            put(&tx, name, &value)?;
            continue;
        }
        match key.as_str() {
            field if naming::FORMATS.iter().any(|f| f.1 == field) => {
                naming::store_pattern(&tx, field, val.as_str().context("Expected a filename pattern")?)?
            }
            field if folders::option_name(field).is_some() => folders::store_pattern(
                &tx,
                folders::option_name(field).unwrap(),
                val.as_str().context("Expected a folder pattern")?,
            )?,
            "firstDayOfWeek" => put(&tx, "week_start", &integer(0, 6)?)?,
            "theme" => put(
                &tx,
                "theme",
                val.as_str()
                    .filter(|v| matches!(*v, "auto" | "dark" | "light"))
                    .context("Choose light, dark or auto")?,
            )?,
            "uiLanguage" => {
                let code = words::chosen(val, app == "sonarr").context("Unknown language")?;
                put(&tx, "locale", code)?;
            }
            "importExtraFiles" => put(&tx, "import_extras", flag()?)?,
            "extraFileExtensions" | "userRejectedExtensions" => put(
                &tx,
                if key == "extraFileExtensions" { "extra_extensions" } else { "rejected_extensions" },
                val.as_str()
                    .filter(|s| s.len() <= 1000 && !s.contains(['/', '\\']) && !s.chars().any(char::is_control))
                    .context("Provide extensions separated by commas")?,
            )?,
            "enableMediaInfo" => put(&tx, "media_info", flag()?)?,
            "enableColorImpairedMode" => put(&tx, "accessible", flag()?)?,
            "enableCompletedDownloadHandling" => put(&tx, "auto", flag()?)?,
            "autoRedownloadFailed" => put(&tx, "retry_failed", flag()?)?,
            "autoRedownloadFailedFromInteractiveSearch" => put(&tx, "retry_interactive", flag()?)?,
            "minimumAge" => put(&tx, "minimum_age", &integer(0, 525600)?)?,
            "retention" => put(&tx, "retention", &integer(0, 36500)?)?,
            "availabilityDelay" => put(&tx, "availability_delay", &integer(-36500, 36500)?)?,
            "maximumSize" => put(&tx, "max_release", &integer(0, 2147483647)?)?,
            // Zero stops feed checks. Everything else keeps its pace.
            "rssSyncInterval" => put(&tx, "interval", &if val == 0 { "0".into() } else { integer(5, 1440)? })?,
            // Unchanged secrets come back as their stand-in, which was skipped above.
            "proxyPassword" => put(
                &tx,
                "proxy_password",
                val.as_str().filter(|s| s.len() <= 1000 && !s.chars().any(char::is_control)).context("Invalid proxy password")?,
            )?,
            "apiKey" => bail!("Set the API key on the settings page"),
            "branch" => {
                let branch = val
                    .as_str()
                    .filter(|b| {
                        !b.is_empty()
                            && b.len() <= 64
                            && b.bytes().all(|c| {
                                c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.')
                            })
                            && !b.contains("..")
                    })
                    .context("Invalid channel")?;
                put(&tx, "update_branch", branch)?;
            }
            "consoleLogLevel" => {
                let level = val
                    .as_str()
                    .context("Invalid console level")?
                    .to_ascii_lowercase();
                ensure!(
                    matches!(
                        level.as_str(),
                        "" | "off" | "fatal" | "error" | "warn" | "info" | "debug" | "trace"
                    ),
                    "Invalid console level"
                );
                put(&tx, "console_level", &level)?;
            }
            "logRotate" => put(&tx, "log_rotate", &integer(1, 1000)?)?,
            "recycleBin" => bail!("Removed files stay beside the others, where they can be restored"),
            "autoUnmonitorPreviouslyDownloadedMovies" => put(&tx, "unmonitor_movie", flag()?)?,
            "autoUnmonitorPreviouslyDownloadedEpisodes" => put(&tx, "unmonitor_episode", flag()?)?,
            "downloadPropersAndRepacks" => {
                quality::set_propers(&tx, val.as_str().context("Expected a setting name")?)?;
            }
            "certificationCountry" => put(
                &tx,
                "rating_country",
                val.as_str()
                    .filter(|n| COUNTRIES.contains(n))
                    .context("Invalid certification country")?,
            )?,
            "preferredMetadataLanguage" | "movieInfoLanguage" => {
                let films = key == "movieInfoLanguage";
                let id = val.as_i64().filter(|n| films && *n == ORIGINAL || languages::iso(*n).is_some()).context("Unknown language")?;
                put(&tx, if films { "movie_lang" } else { "metadata_lang" }, &id.to_string())?;
            }
            _ => bail!("This cannot be changed here: {key}"),
        }
    }
    let result = read(&tx, app, section)?;
    if section == "naming" {
        naming::check(&tx, app == "sonarr")?;
    }
    if section == "mediamanagement" {
        script::check(&tx)?;
    }
    tx.commit()?;
    if matches!(section, "host" | "general") {
        outbound::configure(db)?;
    }
    Ok(result)
}
/// Naming settings from the form somebody is filling in, taken as they are.
pub fn trial(db: &Connection, app: &str, f: &Fields) -> Result<()> {
    let formats = naming::FORMATS.iter().map(|f| (f.1, f.2)).chain(folders::FIELDS.iter().map(|f| (f.1, f.2)));
    for (field, name) in formats {
        if let Some(value) = f.get(field) {
            // An empty option would stand for the usual format.
            put(db, name, if value.is_empty() { " " } else { value })?;
        }
    }
    for (_, field, name, kind, _) in plain(app, "naming") {
        if let Some(value) = f.get(*field) {
            put(db, name, match (kind, value.as_str()) {
                (Flag(_), v) if v.eq_ignore_ascii_case("true") => "1",
                (Flag(_), _) => "0",
                (_, v) => v,
            })?;
        }
    }
    Ok(())
}
pub fn ui(db: &mut Connection, f: &Fields) -> Result<Value> {
    let section = f.get("section").context("Missing section")?;
    let mut value: Value = serde_json::from_str(f.get("body").context("Missing preferences")?)?;
    let style = value.as_object_mut().filter(|_| section == "ui").and_then(|v| v.remove("style"));
    if let Some(style) = &style {
        ensure!(style.as_str().is_some_and(|s| choices("", "page", "style").contains(&s)), "The theme must be hero or villain");
    }
    let mut looks = Vec::new();
    for (field, name) in [("colorBlind", "color_blind"), ("highContrast", "high_contrast")] {
        if let Some(on) = value.as_object_mut().filter(|_| section == "ui").and_then(|v| v.remove(field)) {
            looks.push((name, on.as_bool().with_context(|| format!("{field} must be true or false"))?));
        }
    }
    let mut wg_mode: Option<bool> = None;
    let mut wg_kill: Option<bool> = None;
    let mut wg_conf: Option<String> = None;
    if section == "host"
        && let Some(obj) = value.as_object_mut()
    {
        if let Some(v) = obj.remove("wireguardKillSwitch") {
            wg_kill = Some(v.as_bool().context("Expected boolean for wireguardKillSwitch")?);
        }
        if let Some(v) = obj.remove("wireguardConfig") {
            let text = v
                .as_str()
                .filter(|s| s.len() <= 32768)
                .context("WireGuard configuration must be text")?;
            wg_conf = Some(wireguard::merge_secrets(text, &option(db, "wireguard_config")?));
        }
        if let Some(pt) = obj.get("proxyType").and_then(Value::as_str) {
            if pt == "wireguard" {
                obj.insert("proxyType".into(), json!("socks5"));
                wg_mode = Some(true);
            } else {
                wg_mode = Some(false);
            }
        }
        let next_enabled = obj.get("proxyEnabled").and_then(Value::as_bool).unwrap_or(flag(db, "proxy")?);
        let next_wg = wg_mode.unwrap_or(flag(db, "proxy_wireguard")?);
        let candidate_conf = match &wg_conf {
            Some(c) => c.clone(),
            None => option(db, "wireguard_config")?,
        };
        if next_wg && (next_enabled || !candidate_conf.trim().is_empty()) {
            wireguard::parse(&candidate_conf)?;
        } else if !next_wg
            && let Some(c) = &wg_conf
            && !c.trim().is_empty()
            && wireguard::parse(c).is_err()
        {
            // Ignore draft text left in the hidden WireGuard field when another proxy type is chosen.
            wg_conf = None;
        }
    }
    let app = match section.as_str() {
        "ui" => "prowlarr",
        "movies" | "ratings" | "indexer" | "movienaming" | "look" | "filmclients" => "radarr",
        "metadata" | "mediamanagement" | "downloadclient" | "naming" | "host" | "seriesui" => "sonarr",
        _ => bail!("Unsupported section"),
    };
    update(
        db,
        app,
        if section == "movies" {
            "mediamanagement"
        } else if section == "filmclients" {
            "downloadclient"
        } else if section == "seriesui" {
            "ui5"
        } else if section == "look" {
            "ui"
        } else if section == "movienaming" {
            "naming"
        } else if section == "ratings" {
            "metadata"
        } else {
            section
        },
        &value,
    )?;
    if let Some(style) = style.as_ref().and_then(Value::as_str) {
        put(db, "style", style)?;
    }
    for (name, on) in looks {
        put(db, name, if on { "1" } else { "0" })?;
    }
    if section == "host" && (wg_mode.is_some() || wg_kill.is_some() || wg_conf.is_some()) {
        let tx = writing(db)?;
        if let Some(on) = wg_mode {
            put(&tx, "proxy_wireguard", if on { "1" } else { "0" })?;
        }
        if let Some(on) = wg_kill {
            put(&tx, "wireguard_killswitch", if on { "1" } else { "0" })?;
        }
        if let Some(conf) = &wg_conf {
            put(&tx, "wireguard_config", conf)?;
        }
        tx.commit()?;
        outbound::configure(db)?;
    }
    overview(db)
}
/// The language in which a film was made.
pub const ORIGINAL: i64 = -2;
/// How TMDB calls a language, if it has a code for it.
pub fn tmdb_language(id: i64) -> Option<&'static str> {
    match id {
        1 => Some("en-US"),
        2 => Some("fr-FR"),
        3 => Some("es-ES"),
        4 => Some("de-DE"),
        id => languages::iso(id),
    }
}
/// The same for films and for series as the settings have it, and whether films keep their own.
pub fn metadata_languages(db: &Connection) -> Result<([String; 2], bool)> {
    let code = |tv| -> Result<String> {
        Ok(tmdb_language(info_language(db, tv)?).unwrap_or("en-US").into())
    };
    Ok(([code(false)?, code(true)?], info_language(db, false)? == ORIGINAL))
}
/// Whether a release would still fit on its drive once it is imported.
pub fn room_for(db: &Connection, home: &std::path::Path, tv: bool, bytes: u64) -> Result<()> {
    if flag(db, if tv { "skip_grab_space" } else { "skip_space" })? {
        return Ok(());
    }
    let Some(Ok((free, _))) = home.ancestors().find(|p| p.is_dir()).map(integration::disk_bytes) else {
        return Ok(());
    };
    ensure!(free > bytes, "Importing after download will exceed available disk space");
    let least = whole(db, "min_space")?;
    ensure!(
        free - bytes >= least as u64 * 1048576,
        "Not enough free space ({least} MiB) to import after download: {} MiB. (Settings: Media management: Minimum free space)",
        (free - bytes) / 1048576
    );
    Ok(())
}
pub fn space_for(db: &Connection, destination: &std::path::Path, bytes: u64) -> Result<()> {
    if !flag(db, "skip_space")? {
        let mib = whole(db, "min_space")? as u64;
        let free = integration::disk_bytes(destination)
            .context("Cannot determine free space")?
            .0;
        ensure!(
            free >= mib.saturating_mul(1048576).saturating_add(bytes),
            "Free space below the configured minimum"
        );
    }
    Ok(())
}

pub struct ReleaseLimits {
    minimum: i64,
    retention: i64,
    max_bytes: u64,
    now: i64,
}
pub fn published(db: &Connection, date: &str) -> Result<Option<i64>> {
    let date = date.trim();
    if date.is_empty() || date.len() > 128 {
        return Ok(None);
    }
    // RSS publishers often use numeric offsets instead of GMT.
    if date.as_bytes().get(4) == Some(&b'-') && date.as_bytes().get(7) == Some(&b'-') {
        return Ok(db
            .prepare_cached("SELECT unixepoch(?)")?
            .query_row([date], |r| r.get(0))?);
    }
    Ok(feed_time(date))
}
/// The time in an RSS date.
pub fn feed_time(date: &str) -> Option<i64> {
    if let Some((base, zone)) = date.trim().rsplit_once(' ') {
        let mut offset = 0;
        if zone.len() == 5
            && matches!(zone.as_bytes()[0], b'+' | b'-')
            && zone.as_bytes()[1..].iter().all(u8::is_ascii_digit)
        {
            let hours = zone[1..3].parse::<i64>().ok()?;
            let mins = zone[3..].parse::<i64>().ok()?;
            if hours > 23 || mins > 59 {
                return None;
            }
            offset = (hours * 60 + mins) * 60 * if zone.starts_with('-') { -1 } else { 1 };
        } else if !matches!(zone, "GMT" | "UTC") {
            return None;
        }
        if let Ok(t) = httpdate::parse_http_date(&format!("{base} GMT"))
            && let Ok(delta) = t.duration_since(std::time::UNIX_EPOCH)
        {
            return Some(delta.as_secs() as i64 - offset);
        }
    }
    None
}
impl ReleaseLimits {
    pub fn load(db: &Connection) -> Result<Self> {
        Ok(Self {
            minimum: number(db, "minimum_age", 0)?.saturating_mul(60),
            retention: number(db, "retention", 0)?.saturating_mul(86400),
            max_bytes: (number(db, "max_release", 0)?.max(0) as u64).saturating_mul(1048576),
            now: db.query_row("SELECT unixepoch()", [], |r| r.get(0))?,
        })
    }
    pub fn check(&self, db: &Connection, date: &str, size: u64) -> Result<()> {
        if self.max_bytes > 0 {
            ensure!(size > 0, "Missing release size");
            ensure!(size <= self.max_bytes, "Release exceeds maximum size");
        }
        if self.minimum > 0 || self.retention > 0 {
            let time = published(db, date)?.context("Missing or invalid publication date")?;
            let age = self.now - time;
            ensure!(age >= self.minimum, "Release is too recent");
            ensure!(
                self.retention == 0 || age <= self.retention,
                "Release is older than retention"
            );
        }
        Ok(())
    }
}
