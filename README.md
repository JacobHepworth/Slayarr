<p align="center"><img src="src/hero.svg" width="96" alt="The Slayarr sword"></p>
<h1 align="center">Slayarr</h1>
<p align="center">One media manager for the films and series in your home lab.</p>

![The library, with the open movies of Blender Studio](docs/images/library.jpg)

Slayarr brings the jobs of Radarr, Sonarr and a request page together in one application, with indexers managed in the same place. It keeps films and series in one library, follows the sources you connect, passes downloads to your own client, and names and files what arrives. It is a single service written in Rust, with an SQLite database and a built-in web page, and it runs in Docker.

It starts empty. You choose the sources, the download clients, the notifications and the media server it works with, and you can add more as your home lab grows.

> **Version 0.1.0 is an alpha.** Things can break or change between versions. Make backups, and expect rough edges. What has been tested, and how, is in [Radarr and Sonarr parity](docs/radarr-sonarr.md#how-it-was-tested).

## What it does

| Area | In Slayarr |
| --- | --- |
| Library | Films, series, seasons and episodes in one place, with collections, a calendar, statistics, tags and saved filters |
| Quality | Quality profiles, custom formats, delay profiles and release profiles, as in Radarr and Sonarr |
| Files | Import, renaming, extra files, metadata files, a recycle bin, and Library Import for folders you already have |
| Sources | Newznab, Torznab, RSS and further indexer types, in one list for films and series |
| Download clients | qBittorrent, SABnzbd, NZBGet, Transmission, Deluge, rTorrent, aria2 and the other clients of Radarr and Sonarr |
| Lists | TMDB, Trakt, Simkl, AniList, MDBList, Plex, RSS and other installations |
| Connections | Discord, Telegram, email, webhooks, scripts and more, and library updates for Plex, Emby, Jellyfin and Kodi |
| Requests | A page where the people in your household ask for titles, with accounts of its own or from Jellyfin or Plex |
| APIs | The Radarr and Sonarr APIs, so that apps made for them can connect |

## How it compares

| Program | In 0.1.0 | More |
| --- | --- | --- |
| Radarr, Sonarr | Most of what they do, in one application | [Parity and testing](docs/radarr-sonarr.md) |
| Prowlarr | Parity isn't the goal. Indexers are managed in Slayarr itself, and its Cardigann engine runs the definition files of Prowlarr's indexers once you import them | [Prowlarr and the Cardigann engine](docs/prowlarr.md) |
| Seerr, Ombi | A request page, and a plugin for Jellyfin and Ferrofin | [Requests](docs/requests.md) |
| Bazarr | Not at parity yet, but meant to become a replacement. Subtitles that come with a file are kept, but searching for them is still a plan | [Bazarr and future plans](docs/bazarr.md) |

How Slayarr handles its own connections, a reverse proxy and the built-in WireGuard tunnel is in [Networking](docs/networking.md), with the [hardening behind a reverse proxy](docs/networking.md#how-it-is-hardened).

## Install

You need Docker with Compose, on a 64-bit Intel or AMD computer.

```
git clone https://github.com/JacobHepworth/Slayarr.git
cd Slayarr
docker compose up -d
```

This downloads the published image. To compile it yourself instead, which takes a while, use `docker compose up -d --build`. Then:

1. Open `http://<this computer>:7879`.
2. Slayarr asks for a code that only its log has: `docker compose logs slayarr`. This keeps others on your network from creating the first account.
3. Create the administrator's account.

| Folder | Contents |
| --- | --- |
| `data` | The database and backups. Keep it private: it holds your keys in plain text |
| `media` | Your library |
| `inbox` | Finished downloads |

They are created beside `docker-compose.yml`. To use folders you already have, change the left side of the lines under `volumes`.

**To update,** make a backup under **System → Backup**, then run `git pull`, `docker compose pull` and `docker compose up -d`.

## Set up

1. **Settings → Metadata Source:** enter your own TMDB key. Titles, descriptions and posters come from there.
2. **Library:** import a backup of Radarr or Sonarr under **System → Backup**, match existing folders with **Library Import**, or add titles one by one. Your files stay where they are.
3. **Settings → Download Clients:** add your client. If it sees other paths than Slayarr, add a remote path mapping.
4. **Indexers:** add the services you have an account with, or the address of a feed.
5. **Settings → Connect:** add your media server and notifications.

Radarr and Sonarr apps connect to `http://<this computer>:7879/radarr` and `/sonarr`, with the key from **Settings → General**. They can only read until you switch on **Allow changes through the API**.

Slayarr is a tool for organising media. It comes without any content. What you connect to it, and your right to use it, are up to you.

## Screenshots

| | |
| --- | --- |
| ![The page of a film](docs/images/title.jpg) | ![The page of a series](docs/images/series.jpg) |
| A film | A series |
| ![Interactive Search](docs/images/search.jpg) | ![The queue](docs/images/queue.jpg) |
| Interactive Search | Queue |
| ![The request page](docs/images/portal.jpg) | ![Requests, as the administrator sees them](docs/images/requests.jpg) |
| The request page, for everybody else | Requests, for the administrator |

![The library in the Villain theme](docs/images/villain.jpg)

The library again, in the Villain theme.

The library, requests and releases in these pictures are made up. The posters are the real ones of openly licensed films. See the [credits](docs/images/CREDITS.md).

## Settings of the container

| Variable | Purpose |
| --- | --- |
| `SLAYARR_BIND`, `SLAYARR_PORT` | Where Slayarr listens. The image uses `0.0.0.0` and `7879` |
| `SLAYARR_SETUP_CODE` | `1` asks for a code from the log before the first account is made. On in the supplied file |
| `SLAYARR_ALLOWED_HOSTS` | The names people use in the browser, behind a reverse proxy |
| `SLAYARR_TRUSTED_NETWORKS` | Where your reverse proxy's requests come from |
| `SLAYARR_DISABLE_SCRIPTS` | `1` never runs import scripts or Custom Script connections |
| `SLAYARR_CONTROL_KEY` | Switches on Slayarr's own command interface over HTTP, the command line and MCP. Off without a key |

The supplied `docker-compose.yml` runs with a read-only system and few privileges.

## How it was made

Slayarr is a product of agentic coding. AI coding agents wrote the code, the tests and these documents, directed by one person who set the goals, made the decisions and runs it at home.

The rule for the agents was simple: the source code and tests of Radarr and Sonarr define the correct behaviour. They read how a feature works there, wrote an acceptance test for it, and then wrote an implementation of their own in Rust. Differences are deliberate and [listed](docs/radarr-sonarr.md#intended-differences).

Read the code with that in mind before you rely on it, and please report what behaves differently from what you expect.

## Credits

This product uses TMDB and the TMDB APIs but is not endorsed, certified, or otherwise approved by TMDB. The terms of its free key allow non-commercial use only.

Slayarr is a project of its own. It is not affiliated with Radarr, Sonarr, Prowlarr, Bazarr, Seerr, Ombi, Jellyfin or Plex. Thanks to the people behind them, whose work it follows.

## Licence

Slayarr is released under the [GNU General Public License, version 3](LICENSE), the licence of Radarr and Sonarr. You may use, change and share it. If you share a version of it, changed or not, pass on its source code under the same licence.

The film pictures in the screenshots have [licences of their own](docs/images/CREDITS.md). The names and logos of other services belong to their owners.
