# Prowlarr

**Slayarr is not meant to match Prowlarr feature for feature.** It manages its own indexers, so it takes over only the parts of Prowlarr that its library needs. What it shares with Prowlarr is the format of the indexers: Slayarr has a Cardigann engine of its own, and once you import a definition file that Prowlarr uses, that indexer works in Slayarr itself. Prowlarr doesn't have to be running.

In Slayarr, indexers belong to the application. You add one once, and choose what films and series do with it. This page explains the decisions behind that, how the [Cardigann engine](#how-the-cardigann-engine-works) works, and [what you need](#use-a-definition) to use it.

## Decisions

| Decision | Why |
| --- | --- |
| One list of indexers, no application sync | Prowlarr copies its indexers to Radarr and Sonarr. Here both libraries read the same list, so there is nothing to copy or to get out of step |
| Separate use by films and series | Each library has its own RSS, automatic and interactive switches, priority, categories and tags for an indexer |
| Definitions are read, not supplied | Slayarr understands the definition files that Prowlarr uses (Cardigann, `.yml`). None ship with it, and it doesn't suggest where to get them |
| One definition at a time | Even with an address that lists many, only the definition you choose is fetched. No others are added by themselves |
| Captchas are never solved | If a site asks for one, Slayarr says so and stops. There is no FlareSolverr support |
| Credentials stay with their site | Cookies, keys and passwords are only sent to the host they belong to, and never shown again once saved |
| Every request is paced | Indexers use the same queue as everything else, with pauses after failures and the delay a definition asks for. See [Networking](networking.md#outgoing-requests) |
| It says who it is | Requests identify themselves as Slayarr, unless a definition names another client |

## What is there

- **Newznab, Torznab and RSS**, with any address you enter.
- **Named types**, as Radarr, Sonarr and Prowlarr have them, with their usual address filled in. None is active until you add it with your own account.
- **Definition files**, run by the Cardigann engine described below.
- **Statistics, history and a search page** for all indexers.
- **Limits for queries and grabs** of each indexer, by day or hour, under **Show Advanced** in its settings. An indexer that reached its query limit is left out until it may be asked again, and releases wait for the grab limit.
- **Indexer proxies**, limited to an HTTP proxy on the same host. For anything else use the proxy under **Settings → General**.
- **An API at `/prowlarr`**, for the parts that the web page uses. Programs written for Prowlarr are not expected to work with it.

## How the Cardigann engine works

Many sites have no API for programs. Cardigann is a format that describes such a site in a text file: where to sign in, which address to ask, and where on the page each detail of a result stands. Prowlarr describes most of its indexers this way. The file holds no program, only a description, and the engine is what carries it out. Slayarr's engine is written in Rust and built in.

**Importing** a definition reads its name, its categories, the kinds of search it knows and the settings it wants from you. Slayarr stores the file in its database and makes a settings form from it. Nothing is asked of the site until you add the indexer.

After that, the indexer is used like any other, for new releases, automatic searches and Interactive Search. Each search goes through these steps:

| Step | What the engine does |
| --- | --- |
| 1. Fill in | The words, season, episode, year or IDs of the search, and your settings, are put into the templates of the definition. Slayarr's categories are translated into those of the site |
| 2. Sign in | If the definition has a sign-in and there is no session yet, the engine signs in by form, by a direct request or with your cookie, and checks the result if the definition says how. The session is kept. When it has ended, the engine signs in again once |
| 3. Ask | It requests the search pages, through the same [queue](networking.md#outgoing-requests) as everything else |
| 4. Read | It finds the rows of the answer, which can be a web page, XML or JSON. From each row it takes the title, link, size, date, seeders, category and so on |
| 5. Clean up | The filters of the definition turn the text into usable values, such as "2 hours ago" into a time |
| 6. Hand over | Every row becomes a release like that of any other indexer. Your quality profiles, custom formats and the other rules then decide about it |

When a release is chosen, the engine follows the definition to the torrent file or magnet link, with the session of that site, and Slayarr passes it to your download client.

If a site reports an error in the way the definition describes, Slayarr shows you its message.

### Which indexers of Prowlarr work

- **Those with a definition file** are what the engine is for. Import the file, enter your settings, and use it.
- **Those with an API** are partly built in, as named types. They need no file.
- **Those that Prowlarr reads with program code of its own**, without an API or a definition, don't work. There is no file to import.

The engine covers the format as Prowlarr's definitions use it, but not every definition has been tried. One that needs a captcha solved, or uses something the engine doesn't know, stops with a message that says so.

Testing is thinner here than elsewhere. The engine has been tested with made-up sites, one of them with a sign-in, a search and a download, and the trackers with an API have no acceptance tests yet.

## Use a definition

You need three things:

1. **The definition file** of the site, in Cardigann's `.yml` format, as Prowlarr uses it. You can also write one for a site of your own.
2. **An account** at that site, if it asks for one, and whatever the definition wants from it: a name and password, a cookie, an API key or a passkey.
3. **Permission** from the site to use it with automatic tools. Many set limits for that.

### From a file

1. Open **Indexers → Add Indexer → Import definitions** and choose one or more `.yml` files.
2. The site now stands under **More indexers**. Choose it and fill in its settings.
3. Save. Slayarr tries the indexer first, and says why if it doesn't work.

### From an address

If you have an `https` address that offers definitions, such as a folder on your own web server, enter it under **Settings → Indexers → Tracker Definitions**. It has to answer in this way:

| Address | Answer |
| --- | --- |
| The address itself | A JSON list, with `id`, `file` and `name` for each definition, and optionally `type` and `language` |
| The address, a slash and `file` | The definition as YAML. If you write `{id}` in the address, `file` takes its place |

**Add Indexer** then shows what the address lists. The list is read at most once a day. With **Update definitions daily**, Slayarr fetches newer versions of the definitions that your indexers use, and no others.

### If it doesn't work

- **It asks for a captcha:** sign in with your browser and use its cookie, if the definition accepts one.
- **Definition missing:** the file was removed. Import it again.
- **Paused after failures:** Slayarr leaves the site alone for a while. Saving correct credentials ends a pause after a refused sign-in, but not a limit that the site set.
