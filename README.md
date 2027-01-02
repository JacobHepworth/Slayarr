<p align="center"><img src="src/hero.svg" width="96" alt="The Slayarr sword"></p>
<h1 align="center">Slayarr</h1>
<p align="center">One media manager for the films and series in your home lab.</p>

![The library, with the open movies of Blender Studio](docs/images/library.jpg)

Slayarr brings the jobs of Radarr, Sonarr and a request page together in one application, with indexers managed in the same place. It keeps films and series in one library, follows the sources you connect, passes downloads to your own client, and names and files what arrives. It is a single service written in Rust, with an SQLite database and a built-in web page, and it runs in Docker.

It starts empty. You choose the sources, the download clients, the notifications and the media server it works with, and you can add more as your home lab grows.

> **Version 0.1.8 is an alpha.** Things can break or change between versions. Make backups, and expect rough edges. What has been tested, and how, is in [Radarr and Sonarr parity](docs/radarr-sonarr.md#how-it-was-tested).

## What it does

### Library and files

| Area | In Slayarr |
| --- | --- |
| Library | Films, series, seasons and episodes in one place, with collections, a calendar, statistics, tags and saved filters |
| Files | Import, renaming, extra files, metadata files, a recycle bin, and Library Import for folders you already have |
| Lists | TMDB, Trakt, Simkl, AniList, MDBList, Plex, RSS and other installations |

| A film | A series |
| --- | --- |
| ![The page of a film](docs/images/title.jpg) | ![The page of a series](docs/images/series.jpg) |

### Searching and downloading

| Area | In Slayarr |
| --- | --- |
| Sources | Newznab, Torznab, RSS and further indexer types, in one list for films and series |
| Quality | Quality profiles, custom formats, delay profiles and release profiles, as in Radarr and Sonarr |
| Download clients | qBittorrent, SABnzbd, NZBGet, Transmission, Deluge, rTorrent, aria2 and the other clients of Radarr and Sonarr |

| Interactive Search | Queue |
| --- | --- |
| ![Interactive Search](docs/images/search.jpg) | ![The queue](docs/images/queue.jpg) |

### Requests

| Area | In Slayarr |
| --- | --- |
| Requests | A page where the people in your household ask for titles, with accounts of its own or from Jellyfin, Plex or both |

| The request page, for everybody else | Requests, for the administrator |
| --- | --- |
| ![The request page](docs/images/portal.jpg) | ![Requests, as the administrator sees them](docs/images/requests.jpg) |

### Everything around it

| Area | In Slayarr |
| --- | --- |
| Connections | Discord, Telegram, email, webhooks, scripts and more, and library updates for Plex, Emby, Jellyfin and Kodi |
| APIs | The Radarr and Sonarr APIs, so that apps made for them can connect |

![The library in the Villain theme](docs/images/villain.jpg)

The library again, in the Villain theme, which is one of two. Each is light or dark, has a version for color blindness, and can be shown in high contrast.

The library, requests and releases in these pictures are made up. The posters are the real ones of openly licensed films. See the [credits](docs/images/CREDITS.md).

## Install and set up

From nothing to a working library:

1. [Install Slayarr](#1-install)
2. [Create the administrator](#2-create-the-administrator)
3. [Enter a TMDB key](#3-enter-a-tmdb-key)
4. [Bring your library](#4-bring-your-library), from Radarr and Sonarr, from folders, or title by title
5. [Connect a download client](#5-connect-a-download-client)
6. [Add indexers](#6-add-indexers) if you want them, with definition files if you need them
7. [Connect the rest](#7-connect-the-rest): media server, notifications and other apps

Slayarr is a tool for organising media. It comes without any content. What you connect to it, and your right to use it, are up to you.

### 1. Install

You need Docker with Compose, on a 64-bit Intel or AMD computer.

```
git clone https://github.com/JacobHepworth/Slayarr.git
cd Slayarr
```

Slayarr sees three folders. They are created beside `docker-compose.yml`:

| Folder | In the container | Contents |
| --- | --- | --- |
| `data` | `/app` | The database and backups. Keep it private: it holds your keys in plain text |
| `media` | `/app/media` | Your library |
| `downloads` | `/downloads` | Finished downloads |

**If you already have media or a download folder,** open `docker-compose.yml` before the first start and change the left side of the lines under `volumes`. Every library folder has to end up inside `/app/media`. For the folder of finished downloads, use the same path on the right side as your download client does, such as `/downloads`. For example:

```
    volumes:
      - ./data:/app
      - /srv/films:/app/media/Movies
      - /srv/series:/app/media/Series
      - /srv/downloads:/downloads
```

Films go to `media/Movies` and series to `media/Series`. If your folders have other names, choose them under **Settings → Media Management** with **Add movie folder** and **Add series folder**. An installation that still has `/app/inbox` in this file can keep it.

On a NAS, you may also want to set `user` in that file to the user and group that own these folders. Then start it:

```
docker compose up -d
```

This downloads the published image. To compile it yourself instead, which takes a while, use `docker compose up -d --build`.

**To update,** make a backup under **System → Backup**, then run `git pull`, `docker compose pull` and `docker compose up -d`.

### 2. Create the administrator

1. Open `http://<this computer>:7879`.
2. Slayarr asks for a code that only its log has: `docker compose logs slayarr`. This keeps others on your network from creating the first account.
3. Choose a name and password.

After that, Slayarr opens **Setup**, which leads you through the steps below: TMDB key, folders, import, indexers and download clients. The import and indexers are optional, and you can skip any other step for now. Until you finish, the dashboard links back to it. Later it is under **System → Setup**.

To reach Slayarr from outside your home, read [Networking](docs/networking.md) first.

### 3. Enter a TMDB key

Titles, descriptions, dates and posters come from [TMDB](https://www.themoviedb.org), with a key of your own. It is free for non-commercial use.

1. Create an account at [themoviedb.org](https://www.themoviedb.org/signup) and confirm your email address.
2. Open your account's **Settings → API** there, and request a key for personal use. TMDB asks what it is for and wants you to accept its terms.
3. Copy the **API Key** or the **API Read Access Token**. Slayarr takes either.
4. In Slayarr, open **Settings → Metadata Source**, paste it and save. **Test TMDB** shows whether it works.

One key serves films and series. If TMDB refuses it, Slayarr stops asking. Enter the right key and choose **Resume TMDB** on the same page.

### 4. Bring your library

Your files stay where they are, whichever way you choose.

#### From Radarr and Sonarr

Slayarr takes over titles, files, quality profiles, custom formats, tags, rules, settings, history and the blocklist. It needs Radarr 5 or newer, or Sonarr 3 or newer. There are two ways:

| | From the running program | From a backup |
| --- | --- | --- |
| What you need | Its address and API key | The `.zip` file from **System → Backup** there |
| Passwords and keys of indexers and download clients | Not included, because Radarr and Sonarr don't give them away | Included |
| Since | 0.1.3 | 0.1.1 |

1. Make sure Slayarr sees the same media files, as in [step 1](#1-install).
2. In Slayarr, open **System → Backup → Import from Radarr or Sonarr**.
3. **From the running program:** enter its address, such as `http://192.168.1.10:7878` for Radarr or `http://192.168.1.10:8989` for Sonarr, with the URL base if it has one. Don't use `localhost`, which means Slayarr's own container. The API key is under **Settings → General** in Radarr and Sonarr. Slayarr only reads there, and doesn't save the key.

   **From a backup:** choose the file.
4. For each root folder, choose where the same files are in Slayarr, such as `media/Movies` for `/movies`. You can choose several folders, each with tags for its titles. Then choose **Import**. Titles without a TMDB match are left out and named at the end, so that you can add them with **Library Import**. Older versions of Sonarr have no TMDB IDs, so save your TMDB key before you import from one. A large series library takes some minutes, because Slayarr asks for the episodes of each series in turn. A progress bar shows how far it is, with the time left. You can close that window, and the import goes on.
5. Read the list at the end. It names everything that needs your attention, such as files that weren't found, or a series without a TMDB match. Pictures and details of the imported titles come from TMDB one title after another, which can take a few hours for a large library.
6. After an import from the running program, enter the missing passwords and keys under **Settings → Download Clients** and **Settings → Indexers**, and switch those entries on. They stay off until then. In **Setup**, the next steps show what was imported, mark what needs a password or key, and have the rest filled in.
7. Do the same for the other program.

Notifications, import lists and accounts are not taken over. Slayarr makes a backup of itself before each import, and you can import again later: titles that are already there are updated.

Once you are happy with the result, stop Radarr and Sonarr. Otherwise both sides look for the same titles.

#### From folders

Open **Library Import** and choose the folder that has a folder for each title. It matches each folder with TMDB, and you correct what it got wrong.

#### One by one

Use **Add Movie** and **Add Series**.

### 5. Connect a download client

1. Open **Settings → Download Clients**, add yours and enter its address and sign-in. qBittorrent takes a username and password, or from 5.2 an API key. Saving tests the connection.
2. Make sure that Slayarr sees the folder in which the client saves, under the path that the client uses. As in Radarr and Sonarr, Slayarr reads each finished download there, and leaves other files alone. You can import those with **Manual Import**.
3. If the client has another name for that folder than Slayarr, add a **Remote Path Mapping** on the same page:

   | Field | Example |
   | --- | --- |
   | Host | `192.168.1.10`, exactly as in the settings of the client |
   | Remote Path | `/downloads`, the folder as the client names it |
   | Local Path | `/data/downloads`, the same folder as Slayarr sees it |

### 6. Add indexers

This step is optional. Without indexers, Slayarr manages your library and imports what you choose, but doesn't look for releases.

Open **Settings → Indexers → Add Indexer**. Each indexer serves films and series, and you choose for each library what it is used for.

**Newznab, Torznab, RSS and the named types** need only an address and the key of your account.

**Indexers that Prowlarr describes with a definition file** work in Slayarr itself, without Prowlarr. You need the definition (`.yml`, in Cardigann's format), an account at the site if it asks for one, and its permission for automatic tools. Slayarr supplies no definitions and doesn't suggest where to get them.

- **From a file:** choose **Import definitions** and your `.yml` files. The sites then stand under Add Indexer, in **More indexers**. Choose one, fill in its settings and save.
- **From an address:** enter an `https` address that lists definitions under **Settings → Indexers → Tracker Definitions**. Add Indexer then shows what it offers, and fetches only what you choose.

[Use a definition](docs/prowlarr.md#use-a-definition) has the details, and what to do if one doesn't work.

### 7. Connect the rest

- **Media server and notifications:** **Settings → Connect**.
- **Requests from your household:** add people under **Requests → Users**, or connect Jellyfin, Plex or both under **Requests → Media Server**. See [Requests](docs/requests.md).
- **Apps made for Radarr and Sonarr:** generate a key under **Settings → General**, and use `http://<this computer>:7879/radarr` and `/sonarr` as their addresses. They can only read until you switch on **Allow changes through the API**.

From here on, Slayarr works by itself: it reads the indexers every 30 minutes, sends what fits your quality profiles to the download client, and imports what is finished. Each of these can be switched off under **Settings** and **System → Tasks**.

### If something doesn't work

| What you see | What to do |
| --- | --- |
| The import finds the titles but not their files | The folder isn't the same one that Radarr or Sonarr uses. Check `volumes` and the folder you chose for the root folder, then import again |
| The address of Radarr or Sonarr leads somewhere else | Add its URL base, such as `http://192.168.1.10:7878/radarr` |
| The API key was refused | Copy it again from **Settings → General** of that program. Radarr and Sonarr have different keys |
| No titles or posters | Use **Test TMDB** under **Settings → Metadata Source** |
| Downloads finish but aren't imported | Slayarr doesn't see the folder that the client names. Add it under `volumes`, or add or correct the remote path mapping. **Queue** shows the reason for each download |
| Something you added to the client yourself isn't imported | Slayarr only follows downloads that it sent. Use **Manual Import** |
| Anything else | **System** lists problems, and `docker compose logs slayarr` shows the log |

## How it compares

| Program | In 0.1.8 | More |
| --- | --- | --- |
| Radarr, Sonarr | Most of what they do, in one application | [Parity and testing](docs/radarr-sonarr.md) |
| Prowlarr | Parity isn't the goal. Indexers are managed in Slayarr itself, and its Cardigann engine runs the definition files of Prowlarr's indexers once you import them | [Prowlarr and the Cardigann engine](docs/prowlarr.md) |
| Seerr, Ombi | A request page, and a plugin for Jellyfin and Ferrofin | [Requests](docs/requests.md) |
| Bazarr | Not at parity yet, but meant to become a replacement. Subtitles that come with a file are kept, but searching for them is still a plan | [Bazarr and future plans](docs/bazarr.md) |

How much memory, processor time and disk space it needs beside these programs is in the [benchmark](#benchmark) at the end.

How Slayarr handles its own connections, a reverse proxy and the built-in WireGuard tunnel is in [Networking](docs/networking.md), with the [hardening behind a reverse proxy](docs/networking.md#how-it-is-hardened).

## Why TMDB and not TheTVDB

Sonarr identifies series through TheTVDB. Slayarr takes all its metadata, for films and series, from the TMDB API instead. That was a deliberate decision, because the [terms of TheTVDB](https://www.thetvdb.com/tos) were too limiting for this project:

- The licence covers only the product it was requested for. It can't be transferred, and the data can't be passed on to others. Slayarr is free software that everyone runs, changes and shares for themselves, which is hard to fit into that.
- It doesn't include the right to show images. That has to come from the owner of each one.
- Access is [free below a certain revenue](https://thetvdb.com/api-information/signup) and paid above it, and both the terms and the fees can change.

With TMDB, everyone enters a free key of their own, and films and series come from one place. TMDB has limits too: its free key is for non-commercial use, asks for attribution, and allows data to be kept for six months at most. Slayarr is built around these.

The price is that a series only TheTVDB knows can't be added, and that seasons are numbered as TMDB does it. TheTVDB's IDs still work for matching, as far as TMDB knows them.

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

## Benchmark

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/benchmark-dark.svg">
  <img src="docs/images/benchmark-light.svg" alt="Memory, CPU time, disk space and answer times of Slayarr beside Radarr, Sonarr, Prowlarr and Seerr">
</picture>

**This is a simulation.** The programs are the real releases, but the library, its history, the searches, the requests and the load are made up by a script. Nobody's real library was measured, and yours will give other numbers.

**What came out:** at rest, Slayarr needs 39 MB of memory where the four programs need 520 MB together. After the same work it is 478 MB against 969 MB. It answers every one of the 18 questions sooner, some only just. It uses a fifth less CPU time in total, but that comes from indexers and requests: for films and series it still needs slightly more than Radarr and Sonarr. Its software takes about half the disk space of the four, while its database is about 18% larger.

<!-- benchmark -->
|  | Radarr | Sonarr | Prowlarr | Seerr | All four | Slayarr |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Memory at rest, MB | 164 | 97 | 88 | 170 | 520 | 39 |
| Memory after the work, MB | 240 | 157 | 266 | 307 | 969 | 478 |
| CPU time for the same work, s | 18.7 | 9.4 | 9.8 | 2.2 | 40.0 | 32.0 |
| CPU at rest, % of one core | 0.23 | 0.72 | 0.19 | 0.02 | 1.39 | 0.12 |
| Database, MB | 95 | 151 | 16 | 1 | 263 | 310 |
| Software, MB | 221 | 200 | 192 | 631 | 1,245 | 591 |
| Start to first answer, s | 2.3 | 2.3 | 2.1 | 2.2 | – | 0.2 |

| CPU time by part, s | Replaced program | Slayarr |
| --- | ---: | ---: |
| Films | 19 (Radarr) | 21 |
| Series | 9.4 (Sonarr) | 9.7 |
| Indexers | 9.8 (Prowlarr) | 1.0 |
| Requests | 2.2 (Seerr) | 0.53 |

| Median time to answer, ms | Replaced program | Slayarr |
| --- | ---: | ---: |
| All films | 1,027 (Radarr) | 701 |
| One film | 5.5 (Radarr) | 3.7 |
| Film history, 50 rows | 27 (Radarr) | 25 |
| Missing films, 50 rows | 38 (Radarr) | 11 |
| All series | 337 (Sonarr) | 154 |
| Episodes of a series | 2.9 (Sonarr) | 2.3 |
| Calendar, 30 days | 57 (Sonarr) | 53 |
| Episode history, 50 rows | 54 (Sonarr) | 26 |
| Missing episodes, 50 rows | 29 (Sonarr) | 25 |
| Search of 20 indexers | 147 (Prowlarr) | 47 |
| All indexers | 5.1 (Prowlarr) | 0.94 |
| Indexer statistics | 365 (Prowlarr) | 0.81 |
| Indexer history, 50 rows | 2.9 (Prowlarr) | 2.6 |
| 500 requests | 55 (Seerr) | 22 |
| Requests of one person | 16 (Seerr) | 6.7 |
| Number of open requests | 5.5 (Seerr) | 0.82 |
| All users | 3.8 (Seerr) | 1.1 |
| Decline a request | 19 (Seerr) | 0.67 |
<!-- /benchmark -->

### Parameters of the test

| Parameter | Value |
| --- | --- |
| Films | 10,000, of which 9,000 have a file, with 150,000 cast and crew credits |
| Series | 1,000 with 50,000 episodes, of which 43,282 have a file |
| History | 18,000 events for films and 86,564 for episodes |
| Indexers | 20 made-up ones that answer on the same computer with 50 releases each, and 50,000 past searches |
| Requests | 2,000 from 20 people, of which 400 are open at first |
| Media files | Empty files that only claim a size. No video is read |
| Versions | Radarr 7.1.2.11103, Sonarr 4.0.20.3014, Prowlarr 3.2.1.5871, Seerr 3.5.2 and Slayarr 0.1.1, measured on 2026-12-31 |
| Limits | Each program has 4 processor cores and 4 GB of memory in Docker, and no internet |
| Computer | Intel Core Ultra 9 275HX with Windows 11 and Docker Desktop, whose virtual machine has 24 cores and 15.5 GB |
| Rounds | 3, each with freshly started programs. The figures are medians |

How each figure is taken:

- **Same data:** the script fills the databases of Radarr, Sonarr, Prowlarr and Seerr directly. Slayarr imports the first two through its own backup import. The script then adds what a backup leaves out, such as descriptions and credits, and the searches and requests.
- **Other load:** the computer was also in normal use, and Windows shares its processor with everything else that runs. So a fixed calculation is timed on the same cores before and after each program is read, and reading waits until the computer is as fast as usual. In this run that calculation never took more than 8% longer than at its fastest. The programs are read one at a time, by a reader on other cores, and every second round goes in the reverse order.
- **Memory** is what `docker stats` shows. At rest, a program has been running for at least 50 seconds without being asked anything.
- **CPU time** is what the kernel counts for the container during 20 rounds of the questions in the table, one at a time. Searches are the exception, with 8 rounds. The four programs each do their own part, and Slayarr does all of them.
- **Answer times** run from sending a question to having the whole answer, through the API. Most of the request questions are the exception: there Slayarr gets the calls that its own page makes.
- **Searches** go through all 20 indexers and bring back 1,000 releases. They are 2.5 seconds apart, because programs leave an indexer alone for a moment after each request, and that waiting shouldn't count.
- **Databases** are the main database files, tightly packed before the first round. Posters, logs and backups don't count.
- **Software** is everything in the Docker image, unpacked. For Slayarr that is 55 MB for the program itself, and the rest is Debian with ffmpeg.

What it doesn't show: downloading, importing, scanning folders, making new requests (which needs TMDB), many people at once, or the web pages themselves.

The programs also don't do exactly the same work. Slayarr keeps and returns less detail about searches, releases and indexers than Prowlarr. It keeps running totals for the statistics, where Prowlarr adds up its whole history. For requests it keeps the title and plot, which Seerr doesn't. Seerr also tries to look up each declined title at TMDB for its notifications, which fails here without the internet.

To repeat it, you need Docker and Node 22 or later. Build the image with `docker build -t slayarr-bench:candidate .`, then run `node benchmark/run.mjs` and `node benchmark/chart.mjs`. It takes about fifteen minutes and downloads the images of the other programs. `node benchmark/run.mjs clean` removes its containers and volumes. The raw figures are in [benchmark/results.json](benchmark/results.json).
