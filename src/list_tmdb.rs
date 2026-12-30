//! Import lists that TMDB answers: searches, credits, public lists and a person's own account.
//! Radarr and Sonarr sign in through their own servers. Here the person's own TMDB key asks for the
//! sign-in, so it has to be a read access token.
use super::*;
use fields::{Choices, Settings, field};
use fields::Input::{Choose, Flag, Hidden, Number, Pick, Several, SignIn, Text};
use list_kinds::{Item, Kind, PLAIN, Reach, described, wanted, whole};

const FILMS: Kind = Kind { app: "radarr", group: ("tmdb", 1), minutes: 720, action: sign_in, ..PLAIN };
const SERIES: Kind = Kind { app: "sonarr", group: ("tmdb", 4), minutes: 360, action: sign_in, ..PLAIN };
const START: &str = "\"startOAuth\"";
const POPULAR: Choices = &[(1, "In theaters"), (2, "Popular"), (3, "Top rated"), (4, "Upcoming")];
const USER: Choices = &[(1, "Watchlist"), (2, "Recommendations"), (3, "Rated"), (4, "Favorites")];
const ACCOUNT: Choices = &[(0, "Favorites"), (1, "Rated"), (2, "Recommended"), (3, "Watchlist")];
const DEPARTMENTS: Choices = &[
    (0, "Art"), (1, "Camera"), (2, "Costume & Make-Up"), (3, "Crew"), (4, "Directing"), (5, "Editing"),
    (6, "Lighting"), (7, "Production"), (8, "Sound"), (9, "Visual Effects"), (10, "Writing"),
];
const GENRES: Choices = &[
    (10759, "Action & Adventure"), (16, "Animation"), (35, "Comedy"), (80, "Crime"), (99, "Documentary"), (18, "Drama"),
    (10751, "Family"), (10762, "Kids"), (9648, "Mystery"), (10763, "News"), (10764, "Reality"), (10765, "Sci-Fi & Fantasy"),
    (10766, "Soap"), (10767, "Talk"), (10768, "War & Politics"), (37, "Western"),
];
const SORT: Choices = &[
    (0, "First aired, oldest first"), (1, "First aired, newest first"), (2, "Name, A to Z"), (3, "Name, Z to A"),
    (4, "Original name, A to Z"), (5, "Original name, Z to A"), (6, "Least popular first"), (7, "Most popular first"),
    (8, "Lowest rating first"), (9, "Highest rating first"), (10, "Fewest votes first"), (11, "Most votes first"),
];
const SORTED: [&str; 12] = [
    "first_air_date.asc", "first_air_date.desc", "name.asc", "name.desc", "original_name.asc", "original_name.desc",
    "popularity.asc", "popularity.desc", "vote_average.asc", "vote_average.desc", "vote_count.asc", "vote_count.desc",
];
pub const KINDS: &[Kind] = &[
    Kind {
        name: "TMDbCompanyImport",
        title: "TMDb Company",
        fields: &[field("companyId", "Company ID", Text).needed().help("TMDb ID of the company to follow")],
        check: |s| whole("Company ID", &s.text("companyId")),
        fetch: |s, reach| search(reach, "movie", &[("with_companies", s.text("companyId"))], usize::MAX, false),
        ..FILMS
    },
    Kind {
        name: "TMDbKeywordImport",
        title: "TMDb Keyword",
        fields: &[field("keywordId", "Keyword ID", Text).needed().help("TMDb ID of the keyword to follow")],
        check: |s| whole("Keyword ID", &s.text("keywordId")),
        fetch: |s, reach| search(reach, "movie", &[("with_keywords", s.text("keywordId"))], usize::MAX, false),
        ..FILMS
    },
    Kind {
        name: "TMDbListImport",
        title: "TMDb List",
        fields: &[field("listId", "ListId", Text).needed().help("TMDb ID of the list to follow")],
        check: |s| whole("ListId", &s.text("listId")),
        fetch: |s, reach| public_list(&s.text("listId"), false, reach),
        ..FILMS
    },
    Kind {
        name: "TMDbPersonImport",
        title: "TMDb Person",
        fields: &[
            field("personId", "Person ID", Text).needed().help("TMDb ID of the person to follow"),
            field("personCast", "Cast", Flag).help("Films in which the person acts"),
            field("personCastDirector", "Director", Flag).help("Films with a directing credit"),
            field("personCastProducer", "Producer", Flag).help("Films with a production credit"),
            field("personCastSound", "Sound", Flag).help("Films with a sound credit"),
            field("personCastWriting", "Writing", Flag).help("Films with a writing credit"),
        ],
        check: |s| {
            whole("Person ID", &s.text("personId"))?;
            ensure!(s.flag("personCast") || !crew(s).is_empty(), "Choose at least one type of credit");
            Ok(())
        },
        fetch: |s, reach| credits(reach, &s.text("personId"), false, s.flag("personCast"), &crew(s)),
        ..FILMS
    },
    Kind {
        name: "TMDbPopularImport",
        title: "TMDb Popular",
        fields: &[
            field("tMDbListType", "List type", Pick(POPULAR)).or("2"),
            field("filterCriteria.minVoteAverage", "Minimum vote average", Text).or("\"5\"").help("From 0.0 to 10.0"),
            field("filterCriteria.minVotes", "Minimum number of votes", Text).or("\"1\""),
            field("filterCriteria.certification", "Certification", Text).help("One of NR, G, PG, PG-13, R and NC-17"),
            field("filterCriteria.includeGenreIds", "Include genre IDs", Text).help("TMDb IDs. A comma means and, | means or."),
            field("filterCriteria.excludeGenreIds", "Exclude genre IDs", Text).help("TMDb IDs. A comma means and, | means or."),
            field("filterCriteria.includeCompanyIds", "Include company IDs", Text).help("TMDb IDs. A comma means and, | means or."),
            field("filterCriteria.excludeCompanyIds", "Exclude company IDs", Text).help("TMDb IDs. A comma means and, | means or."),
            field("filterCriteria.languageCode", "Original language", Pick(FILM_LANGUAGES)).or("null"),
        ],
        check: |s| {
            let text = |key: &str| s.text(&format!("filterCriteria.{key}"));
            let average = text("minVoteAverage");
            let (whole, part) = average.split_once('.').map_or((average.as_str(), None), |(a, b)| (a, Some(b)));
            let digits = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
            ensure!(digits(whole) && !(whole.len() > 1 && whole.starts_with('0')) && part.is_none_or(|p| p.len() == 1 && digits(p)), "Minimum vote average must be between 0 and 10, with at most one decimal");
            let votes = text("minVotes");
            ensure!(votes.is_empty() || digits(&votes) && !votes.starts_with('0'), "Minimum votes must be greater than 0");
            let rating = text("certification");
            ensure!(rating.is_empty() || ["NR", "G", "PG", "PG-13", "R", "NC-17"].iter().any(|r| r.eq_ignore_ascii_case(&rating)), "Certification is not valid");
            for (key, label) in [("includeGenreIds", "Genre IDs"), ("excludeGenreIds", "Genre IDs"), ("includeCompanyIds", "Company IDs"), ("excludeCompanyIds", "Company IDs")] {
                ids(label, &text(key))?;
            }
            Ok(())
        },
        fetch: popular,
        ..FILMS
    },
    Kind {
        name: "TMDbUserImport",
        title: "TMDb User",
        fields: &[
            field("accountId", "Account ID", Hidden),
            field("accessToken", "Access token", Hidden),
            field("listType", "List type", Pick(USER)),
            field("signIn", "Sign in with TMDB", SignIn).or(START),
        ],
        check: |s| signed(s, "accessToken"),
        fetch: |s, reach| {
            let (list, sorted) = [("watchlist", true), ("recommendations", false), ("rated", true), ("favorites", true)][s.number("listType").clamp(1, 4) as usize - 1];
            account(reach, s, "accessToken", &format!("movie/{list}"), sorted)
        },
        ..FILMS
    },
    Kind {
        name: "TmdbAccountImport",
        title: "TMDb Account",
        fields: &[
            field("accountId", "Account ID", Hidden),
            field("authToken", "Access token", Hidden),
            field("accountListType", "Account list", Pick(ACCOUNT)).or("3"),
            field("signIn", "Sign in with TMDB", SignIn).or(START),
        ],
        check: |s| signed(s, "authToken"),
        fetch: |s, reach| {
            let (list, sorted) = [("favorites", true), ("rated", true), ("recommendations", false), ("watchlist", true)][s.number("accountListType").clamp(0, 3) as usize];
            account(reach, s, "authToken", &format!("tv/{list}"), sorted)
        },
        ..SERIES
    },
    Kind {
        name: "TmdbDiscoverImport",
        title: "TMDb Discover",
        fields: &[
            field("originalLanguage", "Original language", Pick(LANGUAGES)),
            field("sortByType", "Sort by", Pick(SORT)).or("7"),
            field("voteAverageMinimum", "Minimum vote average", Text).help("From 0.00 to 10.00"),
            field("voteCountMinimum", "Minimum number of votes", Text),
            field("airDateMinimumDays", "Earliest air date", Number).or("null").help("In days from today. Negative numbers are in the past."),
            field("airDateMaximumDays", "Latest air date", Number).or("null").help("In days from today. Negative numbers are in the past."),
            field("withGenreTypes", "Genres", Several(GENRES)),
            field("withKeywords", "Keyword IDs", Text).help("TMDb IDs. A comma means and, | means or."),
            field("withCompanies", "Company IDs", Text).help("TMDb IDs. A comma means and, | means or."),
            field("withNetworks", "Network IDs", Text).help("TMDb IDs. A comma means and, | means or."),
            field("includeNullFirstAirDates", "Include series without a first air date", Flag).help("With an air date filter this adds thousands of series"),
        ],
        presets: &[
            ("Airing Today", r#"{"airDateMinimumDays":0,"airDateMaximumDays":0}"#),
            ("On The Air", r#"{"airDateMinimumDays":0,"airDateMaximumDays":7}"#),
            ("Top Rated", r#"{"voteCountMinimum":"200","sortByType":9}"#),
        ],
        check: |s| {
            let average = s.text("voteAverageMinimum");
            ensure!(average.is_empty() || average.parse::<f32>().is_ok_and(|n| (0. ..=10.).contains(&n)), "Minimum vote average must be between 0 and 10");
            let votes = s.text("voteCountMinimum");
            ensure!(votes.is_empty() || votes.parse::<i32>().is_ok_and(|n| n >= 0), "Minimum number of votes must be a whole number of zero or more");
            let days = ["airDateMinimumDays", "airDateMaximumDays"].map(|key| s.get(key).as_i64());
            ensure!(days.iter().flatten().all(|n| (-36500..=36500).contains(n)), "Air date must be within 36500 days of today");
            ensure!(!matches!(days, [Some(from), Some(to)] if to < from), "Latest air date must not come before the earliest air date");
            ids("Keyword IDs", &s.text("withKeywords"))?;
            ids("Company IDs", &s.text("withCompanies"))?;
            ids("Network IDs", &s.text("withNetworks"))
        },
        fetch: discover,
        ..SERIES
    },
    Kind {
        name: "TmdbListImport",
        title: "TMDb List",
        fields: &[
            field("accountId", "Account ID", Hidden),
            field("authToken", "Access token", Hidden),
            field("accountListId", "Account list", Choose("getAccountLists")).or("0").help("One of your own lists, after signing in"),
            field("listId", "List ID", Number).help("Or the TMDb ID of a public list"),
            field("signIn", "Sign in with TMDB", SignIn).or(START),
        ],
        check: |s| {
            let (own, public) = (s.number("accountListId"), s.number("listId"));
            ensure!(own > 0 || public != 0, "Enter a list ID or choose an account list");
            ensure!(own <= 0 || public == 0, "Enter a list ID or choose an account list, not both");
            if own > 0 { signed(s, "authToken") } else { whole("List ID", &public.to_string()) }
        },
        fetch: |s, reach| match s.number("accountListId") {
            own if own > 0 => paged(50, reach, true, |page| reach.signed(&format!("4/list/{own}?page={page}"), &s.text("authToken"))),
            _ => public_list(&s.number("listId").to_string(), true, reach),
        },
        action: |s, name, query, reach| if name == "getAccountLists" { own_lists(s, reach) } else { sign_in(s, name, query, reach) },
        ..SERIES
    },
    Kind {
        name: "TmdbPersonImport",
        title: "TMDb Person",
        fields: &[
            field("personId", "Person ID", Number).needed().help("TMDb ID of the person to follow"),
            field("includingCastCredits", "Include cast credits", Flag).or("true"),
            field("includeDepartmentTypes", "Include departments", Several(DEPARTMENTS)).help("Series with a credit in these departments"),
        ],
        check: |s| {
            whole("Person ID", &s.number("personId").to_string())?;
            ensure!(s.flag("includingCastCredits") || !s.numbers("includeDepartmentTypes").is_empty(), "Include cast credits or choose at least one department");
            Ok(())
        },
        fetch: |s, reach| {
            let chosen = s.numbers("includeDepartmentTypes");
            let departments: Vec<_> = DEPARTMENTS.iter().filter(|d| chosen.contains(&d.0)).map(|d| d.1).collect();
            credits(reach, &s.number("personId").to_string(), true, s.flag("includingCastCredits"), &departments)
        },
        ..SERIES
    },
];
fn ids(label: &str, text: &str) -> Result<()> {
    ensure!(text.is_empty() || text.split([',', '|']).all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())), "{label} must be numbers separated by a comma or |");
    Ok(())
}
fn signed(s: &Settings, token: &str) -> Result<()> {
    ensure!(!s.text("accountId").is_empty() && !s.text(token).is_empty(), "Sign in with TMDB first");
    Ok(())
}
fn crew(s: &Settings) -> Vec<&'static str> {
    [("personCastDirector", "Directing"), ("personCastProducer", "Production"), ("personCastSound", "Sound"), ("personCastWriting", "Writing")]
        .into_iter()
        .filter(|(key, _)| s.flag(key))
        .map(|(_, department)| department)
        .collect()
}
/// Reads numbered pages until the last one, or until `most` of them were read.
fn paged(most: usize, reach: &Reach, tv: bool, read: impl Fn(usize) -> Result<Value>) -> Result<Vec<Item>> {
    reach.pages(0, |page| {
        let data = read(page)?;
        let rows = data["results"].as_array().context("TMDB sent no results")?;
        let items = rows.iter().filter(|r| !tv || r["media_type"].as_str().is_none_or(|t| t == "tv")).filter_map(|r| described(r, tv)).collect();
        Ok((items, page < most && data["total_pages"].as_u64().unwrap_or(1) > page as u64))
    })
}
/// `undated` keeps films without a release date.
fn search(reach: &Reach, kind: &str, query: &[(&str, String)], most: usize, undated: bool) -> Result<Vec<Item>> {
    let query: Vec<_> = query.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (*k, v.as_str())).collect();
    let mut found = paged(most, reach, kind == "tv", |page| reach.tmdb(&http::with_query(&format!("discover/{kind}?page={page}"), &query)))?;
    found.retain(|i| undated || i.year > 0);
    Ok(found)
}
fn popular(s: &Settings, reach: &Reach) -> Result<Vec<Item>> {
    let text = |key: &str| s.text(&format!("filterCriteria.{key}"));
    let mut query = match s.number("tMDbListType") {
        1 => vec![("primary_release_date.gte", months(-3)), ("primary_release_date.lte", days(0))],
        3 => vec![("sort_by", "vote_average.desc".into())],
        4 => vec![("primary_release_date.gte", days(0)), ("primary_release_date.lte", months(3))],
        _ => vec![("sort_by", "popularity.desc".into())],
    };
    let rating = text("certification");
    if !rating.is_empty() {
        query.push(("certification_country", "US".into()));
    }
    query.push(("certification", rating));
    for (name, key) in [("vote_count.gte", "minVotes"), ("vote_average.gte", "minVoteAverage"), ("with_genres", "includeGenreIds"), ("without_genres", "excludeGenreIds"), ("with_companies", "includeCompanyIds"), ("without_companies", "excludeCompanyIds")] {
        query.push((name, text(key)));
    }
    if let Some(code) = s.get("filterCriteria.languageCode").as_i64().and_then(|n| FILM_CODES.split(' ').nth(n as usize)) {
        query.push(("with_original_language", code.into()));
    }
    search(reach, "movie", &query, 3, true)
}
fn discover(s: &Settings, reach: &Reach) -> Result<Vec<Item>> {
    let mut query = vec![
        ("include_null_first_air_dates", s.flag("includeNullFirstAirDates").to_string()),
        ("sort_by", SORTED[s.number("sortByType").clamp(0, 11) as usize].into()),
        ("with_genres", s.numbers("withGenreTypes").iter().map(i64::to_string).collect::<Vec<_>>().join("|")),
    ];
    if let Some(code) = CODES.split(' ').nth(s.number("originalLanguage") as usize).filter(|c| *c != "any") {
        query.push(("with_original_language", code.into()));
    }
    for (name, key) in [("air_date.gte", "airDateMinimumDays"), ("air_date.lte", "airDateMaximumDays")] {
        if let Some(n) = s.get(key).as_i64() {
            query.push((name, days(n)));
        }
    }
    for (name, key) in [("vote_average.gte", "voteAverageMinimum"), ("vote_count.gte", "voteCountMinimum"), ("with_networks", "withNetworks"), ("with_companies", "withCompanies"), ("with_keywords", "withKeywords")] {
        query.push((name, s.text(key)));
    }
    search(reach, "tv", &query, 10, true)
}
fn credits(reach: &Reach, person: &str, tv: bool, cast: bool, crew: &[&str]) -> Result<Vec<Item>> {
    let data = reach.tmdb(&format!("person/{person}/{}_credits", if tv { "tv" } else { "movie" }))?;
    let mut found = if cast { wanted(&data["cast"], tv) } else { vec![] };
    let behind: Value = data["crew"].as_array().into_iter().flatten().filter(|c| c["department"].as_str().is_some_and(|d| crew.contains(&d))).cloned().collect();
    found.extend(wanted(&behind, tv));
    Ok(found)
}
fn public_list(id: &str, tv: bool, reach: &Reach) -> Result<Vec<Item>> {
    reach.pages(0, |page| {
        let data = reach.tmdb(&format!("list/{id}?page={page}"))?;
        let rows: Value = data["items"].as_array().context("TMDB sent no list")?.iter().filter(|r| r["media_type"] == if tv { "tv" } else { "movie" }).cloned().collect();
        Ok((wanted(&rows, tv), data["total_pages"].as_u64().unwrap_or(1) > page as u64))
    })
}
fn account(reach: &Reach, s: &Settings, token: &str, list: &str, sorted: bool) -> Result<Vec<Item>> {
    let place = format!("4/account/{}/{list}?{}page=", http::segment(&s.text("accountId")), if sorted { "sort_by=created_at.desc&" } else { "" });
    paged(50, reach, list.starts_with("tv/"), |page| reach.signed(&format!("{place}{page}"), &s.text(token)))
}
fn own_lists(s: &Settings, reach: &Reach) -> Result<Value> {
    let mut options = vec![json!({"value":0,"name":"None"})];
    if signed(s, "authToken").is_ok() {
        for page in 1..=3 {
            let data = reach.signed(&format!("4/account/{}/lists?page={page}", http::segment(&s.text("accountId"))), &s.text("authToken"))?;
            for list in data["results"].as_array().into_iter().flatten() {
                options.push(json!({"value":list["id"],"name":list["name"],"hint":format!("{} titles", list["number_of_items"].as_i64().unwrap_or(0))}));
            }
            if data["total_pages"].as_i64().unwrap_or(1) <= page {
                break;
            }
        }
    }
    Ok(json!({"options":options}))
}
fn sign_in(s: &Settings, name: &str, query: &Fields, reach: &Reach) -> Result<Value> {
    let get = |key: &str| query.get(key).filter(|v| !v.is_empty()).with_context(|| format!("Missing {key}"));
    let token = |data: &Value, key: &str| data[key].as_str().filter(|t| !t.is_empty()).map(str::to_owned).context("TMDB did not accept the sign-in");
    Ok(match name {
        "startOAuth" | "signIn" => {
            let data = reach.sign_in("request_token", &json!({"redirect_to":get("callbackUrl")?}))?;
            let request = token(&data, "request_token")?;
            json!({"oauthUrl":http::with_query("https://www.themoviedb.org/auth/access", &[("request_token", &request)]),"requestToken":request})
        }
        "getOAuthToken" => {
            let data = reach.sign_in("access_token", &json!({"request_token":get("requestToken")?}))?;
            let key = if s.fields.iter().any(|f| f.name == "accessToken") { "accessToken" } else { "authToken" };
            json!({"accountId":token(&data, "account_id")?, key:token(&data, "access_token")?})
        }
        _ => Value::Null,
    })
}
/// The date `n` days from today in UTC.
fn days(n: i64) -> String {
    let (y, m, d) = civil(today() + n);
    format!("{y:04}-{m:02}-{d:02}")
}
/// The date `n` months from today, or the last day of that month if it is shorter.
fn months(n: i64) -> String {
    let (y, m, d) = civil(today());
    let month = y * 12 + m - 1 + n;
    let (y, m) = (month.div_euclid(12), month.rem_euclid(12) + 1);
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let last = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][m as usize - 1];
    format!("{y:04}-{m:02}-{:02}", d.min(last))
}
fn today() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64 / 86400)
}
/// Year, month and day of a number of days since 1970, by counting in years that start in March.
fn civil(day: i64) -> (i64, i64, i64) {
    let z = day + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (m <= 2) as i64, m, doy - (153 * mp + 2) / 5 + 1)
}
// ISO 639 codes. A choice is stored as its position, as upstream does.
const CODES: &str = "any ab aa af ak sq am ar an hy as av ae ay az bm ba eu be bn bi bs br bg my cn ca ch ce ny cv kw co cr hr cs da dv nl dz en eo et ee fo fj fi fr fy ff gd gl lg ka de el gn gu ht ha he hz hi ho hu is io ig id ia ie iu ik ga it ja jv kl kn kr ks kk km ki rw ky kv kg ko kj ku lo la lv lb li ln lt lu mk mg ms ml mt zh gv mi mr mh mo mn na nv nr nd ng ne xx se no nb nn oc oj or om os pi fa pl pt pa ps qu rm ro rn ru sm sg sa sc sr sh sn sd si cu sk sl so st es su sw ss sv tl ty tg ta tt te th bo ti to ts tn tr tk tw ug uk ur uz ve vi vo wa cy wo xh ii yi yo za zu";
const LANGUAGES: Choices = &[
    (0, "Any Language"), (1, "Abkhazian"), (2, "Afar"), (3, "Afrikaans"), (4, "Akan"), (5, "Albanian"), (6, "Amharic"), (7, "Arabic"),
    (8, "Aragonese"), (9, "Armenian"), (10, "Assamese"), (11, "Avaric"), (12, "Avestan"), (13, "Aymara"), (14, "Azerbaijani"), (15, "Bambara"),
    (16, "Bashkir"), (17, "Basque"), (18, "Belarusian"), (19, "Bengali"), (20, "Bislama"), (21, "Bosnian"), (22, "Breton"), (23, "Bulgarian"),
    (24, "Burmese"), (25, "Cantonese"), (26, "Catalan"), (27, "Chamorro"), (28, "Chechen"), (29, "Chichewa; Nyanja"), (30, "Chuvash"), (31, "Cornish"),
    (32, "Corsican"), (33, "Cree"), (34, "Croatian"), (35, "Czech"), (36, "Danish"), (37, "Divehi"), (38, "Dutch"), (39, "Dzongkha"),
    (40, "English"), (41, "Esperanto"), (42, "Estonian"), (43, "Ewe"), (44, "Faroese"), (45, "Fijian"), (46, "Finnish"), (47, "French"),
    (48, "Frisian"), (49, "Fulah"), (50, "Gaelic"), (51, "Galician"), (52, "Ganda"), (53, "Georgian"), (54, "German"), (55, "Greek"),
    (56, "Guarani"), (57, "Gujarati"), (58, "Haitian; Haitian Creole"), (59, "Hausa"), (60, "Hebrew"), (61, "Herero"), (62, "Hindi"), (63, "Hiri Motu"),
    (64, "Hungarian"), (65, "Icelandic"), (66, "Ido"), (67, "Igbo"), (68, "Indonesian"), (69, "Interlingua"), (70, "Interlingue"), (71, "Inuktitut"),
    (72, "Inupiaq"), (73, "Irish"), (74, "Italian"), (75, "Japanese"), (76, "Javanese"), (77, "Kalaallisut"), (78, "Kannada"), (79, "Kanuri"),
    (80, "Kashmiri"), (81, "Kazakh"), (82, "Khmer"), (83, "Kikuyu"), (84, "Kinyarwanda"), (85, "Kirghiz"), (86, "Komi"), (87, "Kongo"),
    (88, "Korean"), (89, "Kuanyama"), (90, "Kurdish"), (91, "Lao"), (92, "Latin"), (93, "Latvian"), (94, "Letzeburgesch"), (95, "Limburgish"),
    (96, "Lingala"), (97, "Lithuanian"), (98, "Luba-Katanga"), (99, "Macedonian"), (100, "Malagasy"), (101, "Malay"), (102, "Malayalam"), (103, "Maltese"),
    (104, "Mandarin"), (105, "Manx"), (106, "Maori"), (107, "Marathi"), (108, "Marshall"), (109, "Moldavian"), (110, "Mongolian"), (111, "Nauru"),
    (112, "Navajo"), (113, "South Ndebele"), (114, "North Ndebele"), (115, "Ndonga"), (116, "Nepali"), (117, "No Language"), (118, "Northern Sami"), (119, "Norwegian"),
    (120, "Norwegian Bokmål"), (121, "Norwegian Nynorsk"), (122, "Occitan"), (123, "Ojibwa"), (124, "Oriya"), (125, "Oromo"), (126, "Ossetian; Ossetic"), (127, "Pali"),
    (128, "Persian"), (129, "Polish"), (130, "Portuguese"), (131, "Punjabi"), (132, "Pushto"), (133, "Quechua"), (134, "Raeto-Romance"), (135, "Romanian"),
    (136, "Rundi"), (137, "Russian"), (138, "Samoan"), (139, "Sango"), (140, "Sanskrit"), (141, "Sardinian"), (142, "Serbian"), (143, "Serbo-Croatian"),
    (144, "Shona"), (145, "Sindhi"), (146, "Sinhalese"), (147, "Slavic"), (148, "Slovak"), (149, "Slovenian"), (150, "Somali"), (151, "Sotho"),
    (152, "Spanish"), (153, "Sundanese"), (154, "Swahili"), (155, "Swati"), (156, "Swedish"), (157, "Tagalog"), (158, "Tahitian"), (159, "Tajik"),
    (160, "Tamil"), (161, "Tatar"), (162, "Telugu"), (163, "Thai"), (164, "Tibetan"), (165, "Tigrinya"), (166, "Tonga"), (167, "Tsonga"),
    (168, "Tswana"), (169, "Turkish"), (170, "Turkmen"), (171, "Twi"), (172, "Uighur"), (173, "Ukrainian"), (174, "Urdu"), (175, "Uzbek"),
    (176, "Venda"), (177, "Vietnamese"), (178, "Volapük"), (179, "Walloon"), (180, "Welsh"), (181, "Wolof"), (182, "Xhosa"), (183, "Yi"),
    (184, "Yiddish"), (185, "Yoruba"), (186, "Zhuang"), (187, "Zulu"),
];
const FILM_CODES: &str = "da nl en fi fr de el hu it ja ko no pl pt ru es sv tr vi zh ta te hi bn ro mk sl ml kn sq af mr tl ur rm mn ka ga nb nn mo";
const FILM_LANGUAGES: Choices = &[
    (0, "Danish"), (1, "Dutch"), (2, "English"), (3, "Finnish"), (4, "French"), (5, "German"), (6, "Greek"), (7, "Hungarian"),
    (8, "Italian"), (9, "Japanese"), (10, "Korean"), (11, "Norwegian"), (12, "Polish"), (13, "Portuguese"), (14, "Russian"), (15, "Spanish"),
    (16, "Swedish"), (17, "Turkish"), (18, "Vietnamese"), (19, "Chinese"), (20, "Tamil"), (21, "Telugu"), (22, "Hindi"), (23, "Bengali"),
    (24, "Romanian"), (25, "Macedonian"), (26, "Slovenian"), (27, "Malayalam"), (28, "Kannada"), (29, "Albanian"), (30, "Afrikaans"), (31, "Marathi"),
    (32, "Tagalog"), (33, "Urdu"), (34, "Raeto-Romance"), (35, "Mongolian"), (36, "Georgian"), (37, "Irish"), (38, "Norwegian Bokmål"), (39, "Norwegian Nynorsk"),
    (40, "Moldovan"),
];
