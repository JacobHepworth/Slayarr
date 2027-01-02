# Radarr and Sonarr parity

Slayarr aims to behave like Radarr for films and like Sonarr for series. Where the two disagree, each one's rule applies to its own kind of title. This page says how far that goes, what is different on purpose, and how it was tested.

**It is not certified as equivalent.** Neither project has reviewed or approved it.

## What works

| Area | State |
| --- | --- |
| Names of films, episodes and releases | Quality, revision, group, edition, languages, season packs, daily, anime and multi-episode names |
| Quality | Every upstream quality, with groups, cutoffs, upgrades and size limits. One list of profiles serves films and series |
| Custom formats | Every upstream condition, scores per profile, and import and export of the JSON of either application |
| Delay and release profiles | Every upstream property |
| Release decisions | Upstream's order of preference, with every reason for a rejection |
| Indexers | Every type of Radarr and Sonarr, shared by both libraries |
| Download clients | Every client of Radarr and Sonarr, any number of each, with priorities, tags and remote path mappings |
| Queue, history, blocklist, wanted | Every upstream properties, filter and sort order. The web page joins films and series |
| Import | Automatic and manual, hard links or copies, extra files, import scripts, checks for samples and free space |
| Naming | Every upstream setting and token. `{TvMazeId}` stays empty, because TMDB does not know it |
| Metadata files | Every kind of both applications, off at first |
| Import lists | The types below, with cleaning levels and exclusions |
| Connections | Webhook, Custom Script, Email, all message services, and Plex, Emby, Jellyfin, Kodi and Synology Indexer |
| Tags and auto tagging | Every upstream condition |
| Calendar | Month, week, forecast, day and agenda, and feeds. Days only, without broadcast times |
| Backups | Create, schedule, verify and restore, and import from a recent Radarr or from Sonarr, older versions included, by backup or from the running program through its API. The API leaves out passwords and keys |
| Live updates | SignalR for both APIs |
| APIs | Radarr v3, and Sonarr v3 and v5. Most operations of the upstream specifications have a handler |

## What is missing or limited

- Series are identified through TMDB, so one that only TheTVDB knows can't be added.
- Only the aired order of episodes is known.
- Ratings are TMDB's only.
- The Wikidata ID of a film comes from TMDB, and expires after 180 days unless it is refreshed, like everything else from there. Wikidata itself is never asked; the page of a film only links to it.
- There are no IMDb or MyAnimeList lists, because their terms rule them out. IMDb IDs still work.
- Some health checks of the originals are missing, such as those of the system time and the recycling folder.
- Several web page texts are in English only, whatever language is chosen.
- When a request breaks several rules of the API, only the first is reported.

## Intended differences

**One application**
- Films and series share one library, queue, history and calendar. The two APIs are at `/radarr` and `/sonarr`.
- They also share the indexers and the quality profiles. Qualities that only Radarr knows are hidden from the Sonarr API.
- API changes are off until you switch them on. Saved passwords and keys are never returned.
- The API names the version of the original it stands for, because clients decide by it what they ask.

**Metadata**
- TMDB identifies films and series. Its texts and pictures expire after 180 days unless they are refreshed, as its terms demand.
- Scene numbers come from TheXEM, only for anime and at most once a day.
- New series are recognised as anime by themselves. You can choose otherwise.
- Trakt, Simkl and AniList need an app that you register there. Upstream signs in through its own servers.

**Files**
- Removing a title keeps its files unless you ask otherwise. A removed file is renamed in place, so that it can be restored.
- After an import script fails, the old file is put back.
- Only downloads that Slayarr sent are imported by themselves. Radarr and Sonarr also take others in their category.
- Every film and episode is marked as standard or abnormal, by whether its name follows your naming format.

**Additions, which you can ignore**
- In qBittorrent and aria2, a torrent with dangerous file types is removed and replaced, and one without progress for six hours is pointed out. This is on at first, and has settings under Download Clients.
- You can prefer or force the audio of a release: dub, original, dual or multi.
- After a season search, Slayarr can go on to look for each missing episode by itself.
- **Auto Import** finds the closest title for new files and asks about the unsure ones.
- A finished download can be checked against the TMDB screenshot of its episode, or by an image classifier that you supply. Both are off at first.
- A [request page](requests.md), a [WireGuard tunnel](networking.md#outgoing-requests), a bell with news, two themes with versions for color blindness and a high contrast mode, and a command interface.

## How it was tested

Nearly all testing is **simulated**. The tests start the real program in a container without any network, and small stand-ins answer as TMDB, indexers, download clients, media servers and message services do.

| Kind | What it does | For 0.1.1 |
| --- | --- | --- |
| Unit tests | Rules on their own, such as names and schema upgrades. They are in `src/` | 136 passed |
| Acceptance tests | A whole service each, used through its web page or APIs | All 409 passed |
| API checks | Answers are compared with the OpenAPI files of Radarr and Sonarr | Part of the acceptance tests |
| Real download clients | A real film through real copies of SABnzbd and qBittorrent, in a closed network | Not repeated for 0.1.1. Done during development |

The acceptance tests are kept outside this repository, because they need reference copies of Radarr and Sonarr and video files. The unit tests run with:

```
docker build --target builder -t slayarr:build .
docker run --rm --network none slayarr:build cargo test --release --locked --offline
```

What this does and doesn't tell you:

- A stand-in answers as the documentation and source code of a service say it should. The real service can differ.
- Only qBittorrent and SABnzbd have been tested as real programs. Every other download client has only met a stand-in.
- The same goes for Plex, for OpenID Connect providers and for most message services. The sign-in with Jellyfin and Ferrofin was checked against real servers.
- Seerr's requests are played through as a whole, without Seerr itself.
- Test files use the names of the open movies of Blender Studio.
