// Fills the databases that Radarr, Sonarr, Prowlarr and Seerr made at their first start, and packs the first two as backups
// for Slayarr. Afterwards, `seed.mjs slayarr` adds what a backup doesn't carry over: details from TMDB, media information,
// requests and searches.
import {DatabaseSync} from 'node:sqlite'
import fs from 'node:fs'
import path from 'node:path'
import zlib from 'node:zlib'
import * as lib from './library.mjs'
import {address} from './feed.mjs'
const {FILMS, SERIES, NOW, utc, day} = lib

function open(file) {
  const db = new DatabaseSync(file, {timeout: 5000})
  db.exec('PRAGMA synchronous=OFF')
  return db
}
// Inserts rows with a statement for each set of columns.
function writer(db, verb = 'INSERT') {
  const ready = new Map()
  return (table, row) => {
    const names = Object.keys(row), key = table + names
    if (!ready.has(key)) ready.set(key, db.prepare(`${verb} INTO "${table}"(${names.map(n => `"${n}"`)}) VALUES(${names.map(() => '?')})`))
    ready.get(key).run(...Object.values(row).map(v => typeof v === 'boolean' ? Number(v) : v !== null && typeof v === 'object' && !(v instanceof Uint8Array) ? JSON.stringify(v) : v ?? null))
  }
}
// Every database is packed tightly before its size counts.
function finish(db) { db.exec('COMMIT; ANALYZE; VACUUM; PRAGMA wal_checkpoint(TRUNCATE)'); db.close() }
const covers = (poster, backdrop) => [['poster', poster], ['fanart', backdrop]].map(([coverType, leaf]) => ({coverType, url: '', remoteUrl: 'https://image.tmdb.org/t/p/original' + leaf}))
const quality = n => ({quality: n, revision: {version: 1, real: 0, isRepack: false}})
const media = (revision, seconds) => ({schemaRevision: revision, containerFormat: 'matroska,webm', videoFormat: 'h264', videoCodecID: 'avc1', videoProfile: 'High', videoBitrate: 6000000, videoBitDepth: 8, videoMultiViewCount: 0, videoColourPrimaries: 'bt709', videoTransferCharacteristics: 'bt709', videoHdrFormat: 'none', height: 1080, width: 1920,
  audioStreams: lib.audio.map(([language, format, codecId, bitrate, channels, channelPositions]) => ({language, format, codecId, profile: '', bitrate, channels, channelPositions, title: ''})), subtitleStreams: ['eng', 'deu'].map(language => ({language, format: 'subrip', title: '', forced: false, hearingImpaired: false})),
  audioFormat: 'eac3', audioCodecID: 'ec-3', audioProfile: '', audioBitrate: 640000, audioChannels: 6, audioChannelPositions: '5.1(side)', audioStreamCount: 2, audioLanguages: ['eng', 'deu'], subtitles: ['eng', 'deu'], runTime: new Date(seconds * 1000).toISOString().slice(11, 19), videoFps: 23.976, scanType: 'Progressive'})
// Files with a size but no contents take no space.
const place = (file, size) => { fs.writeFileSync(file, ''); fs.truncateSync(file, size) }
// Nothing is overdue, so that no program catches up on tasks while it is measured.
const rest = db => db.prepare('UPDATE ScheduledTasks SET LastExecution=?, LastStartTime=?').run(utc(NOW), utc(NOW))

function radarr() {
  const db = open('/radarr/radarr.db'), add = writer(db)
  db.exec('BEGIN')
  add('RootFolders', {Path: '/media/Movies/'})
  for (let n = 0; n < FILMS; n++) {
    const f = lib.film(n), dir = '/media/Movies/' + f.folder
    add('MovieMetadata', {Id: f.id, TmdbId: f.tmdb, ImdbId: f.imdb, Images: covers(f.poster, f.backdrop), Genres: f.genres, Title: f.title, SortTitle: f.title.toLowerCase(), CleanTitle: f.title.toLowerCase().replaceAll(' ', ''), OriginalTitle: f.title, CleanOriginalTitle: f.title.toLowerCase().replaceAll(' ', ''), OriginalLanguage: 1, Status: 3, LastInfoSync: utc(NOW), Runtime: f.runtime, InCinemas: utc(f.cinema), DigitalRelease: utc(f.digital), Year: f.year,
      Ratings: {tmdb: {votes: f.votes, value: f.vote, type: 'user'}}, Recommendations: f.recommended, Certification: 'PG', Studio: f.studio, Overview: f.summary, Popularity: f.vote, Keywords: f.keywords})
    add('Movies', {Id: f.id, Path: dir, Monitored: f.monitored, QualityProfileId: 4, Added: utc(f.added), Tags: [], MovieFileId: f.file ? f.id : 0, MinimumAvailability: 3, MovieMetadataId: f.id})
    for (const title of f.titles) add('AlternativeTitles', {Title: title, CleanTitle: title.toLowerCase().replaceAll(' ', ''), SourceType: 0, MovieMetadataId: f.id})
    for (const t of f.translations) add('MovieTranslations', {Title: t.title, CleanTitle: t.title.toLowerCase().replaceAll(' ', ''), Overview: t.plot, Language: t.number, MovieMetadataId: f.id})
    for (const c of f.credits) add('Credits', {CreditTmdbId: c.credit, PersonTmdbId: c.person, Name: c.name, Images: [{coverType: 'headshot', url: '', remoteUrl: 'https://image.tmdb.org/t/p/original' + c.photo}], Character: c.crew ? null : c.role, Order: c.order, Job: c.crew ? 'Producer' : null, Department: c.crew ? 'Production' : null, Type: Number(c.crew), MovieMetadataId: f.id})
    fs.mkdirSync(dir, {recursive: true})
    if (!f.file) continue
    const leaf = `${f.folder} Bluray-1080p.mkv`
    place(`${dir}/${leaf}`, f.size)
    add('MovieFiles', {Id: f.id, MovieId: f.id, Quality: quality(7), Size: f.size, DateAdded: utc(f.grabbed + 3600), SceneName: f.release, MediaInfo: media(16, f.runtime * 60), ReleaseGroup: 'BENCH', RelativePath: leaf, Languages: [1], IndexerFlags: 0})
    for (const [EventType, late, Data] of [[1, 0, lib.grab(n, f)], [3, 3600, lib.landed(n, f, `${dir}/${leaf}`)]])
      add('History', {SourceTitle: f.release, Date: utc(f.grabbed + late), Quality: quality(7), Data, EventType, DownloadId: lib.hash(n), MovieId: f.id, Languages: [1]})
  }
  rest(db)
  finish(db)
}
function sonarr() {
  const db = open('/sonarr/sonarr.db'), add = writer(db)
  db.exec('BEGIN')
  add('RootFolders', {Path: '/media/Series/'})
  for (let n = 0; n < SERIES; n++) {
    const s = lib.show(n), dir = '/media/Series/' + s.folder, all = lib.episodes(s), clean = s.title.toLowerCase().replaceAll(' ', '')
    add('Series', {Id: s.id, TvdbId: s.tvdb, TvRageId: 0, TvMazeId: 0, TmdbId: s.tmdb, ImdbId: s.imdb, Title: s.title, TitleSlug: s.title.toLowerCase().replaceAll(' ', '-'), CleanTitle: clean, SortTitle: s.title.toLowerCase(), Status: Number(s.ended), Overview: s.summary, Images: covers(s.poster, s.backdrop), Path: dir, Monitored: 1, SeasonFolder: 1, LastInfoSync: utc(NOW), Runtime: s.runtime, SeriesType: 0, Network: s.network, UseSceneNumbering: 0, FirstAired: utc(s.first), LastAired: utc(all.at(-1).aired), Year: s.year,
      Seasons: Array.from({length: lib.SEASONS}, (_, i) => ({seasonNumber: i + 1, monitored: true, images: []})), Actors: s.actors.map(a => ({name: a.name, character: a.role, images: [{coverType: 'headshot', url: 'https://image.tmdb.org/t/p/original' + a.photo}]})), Ratings: {votes: s.votes, value: s.vote}, Genres: s.genres, Certification: 'TV-PG', QualityProfileId: 4, Tags: [], Added: utc(s.added), OriginalLanguage: 1})
    for (let i = 1; i <= lib.SEASONS; i++) fs.mkdirSync(`${dir}/Season ${i}`, {recursive: true})
    for (const e of all) {
      add('Episodes', {Id: e.id, SeriesId: s.id, SeasonNumber: e.season, EpisodeNumber: e.e, Title: e.title, Overview: e.summary, EpisodeFileId: e.file ? e.id : 0, Monitored: 1, AirDateUtc: utc(e.aired), AirDate: day(e.aired), Ratings: {votes: 0, value: 0}, Images: [{coverType: 'screenshot', url: 'https://image.tmdb.org/t/p/original' + e.still}], UnverifiedSceneNumbering: 0, TvdbId: e.tvdb, Runtime: 45})
      if (!e.file) continue
      place(`${dir}/${e.path}`, e.size)
      add('EpisodeFiles', {Id: e.id, SeriesId: s.id, SeasonNumber: e.season, Quality: quality(3), Size: e.size, DateAdded: utc(e.grabbed + 3600), SceneName: e.release, ReleaseGroup: 'BENCH', MediaInfo: media(14, 2700), RelativePath: e.path, Languages: [1], ReleaseType: 1})
      for (const [EventType, late, Data] of [[1, 0, lib.grab(e.n, e)], [3, 3600, lib.landed(e.n, e, `${dir}/${e.path}`)]])
        add('History', {EpisodeId: e.id, SeriesId: s.id, SourceTitle: e.release, Date: utc(e.grabbed + late), Quality: quality(3), Data, EventType, DownloadId: lib.hash(e.n), Languages: [1]})
    }
  }
  rest(db)
  finish(db)
}
const search = n => ({indexer: 1 + n % lib.INDEXERS, at: NOW - 60 * (n + 5), ok: n % 50 !== 0, elapsed: 80 + lib.chance(n, 301, 900), hits: lib.chance(n, 302, 100), rss: n % 2 === 0})
function prowlarr() {
  const db = open('/prowlarr/prowlarr.db'), add = writer(db)
  db.exec('BEGIN')
  for (let n = 1; n <= lib.INDEXERS; n++) add('Indexers', {Name: `Indexer ${n}`, Implementation: 'Newznab', ConfigContract: 'NewznabSettings', Settings: {baseUrl: address(n), apiPath: '/api', apiKey: 'made-up'}, Enable: 1, Priority: 25, Added: utc(NOW), Redirect: 0, AppProfileId: 1, Tags: [], DownloadClientId: 0})
  for (let n = lib.SEARCHES - 1; n >= 0; n--) {
    const s = search(n)
    add('History', {IndexerId: s.indexer, Date: utc(s.at), EventType: s.rss ? 3 : 2, Successful: s.ok, Data: {query: s.rss ? '' : lib.name(n % FILMS, 1), queryType: 'search', categories: '2000', source: 'Radarr', host: '127.0.0.1', limit: '100', offset: '0', queryResults: String(s.hits), elapsedTime: String(s.elapsed), url: `http://127.0.0.1:1/api?t=search&cat=2000&limit=100&offset=0&n=${n}`}})
  }
  rest(db)
  finish(db)
}
const asked = n => ({person: 2 + n % lib.PEOPLE, movie: n % 2 === 0, x: n % 2 === 0 ? lib.film(n / 2) : lib.show((n - 1) / 2), at: NOW - 3600 * (n + 1) * 2, open: n < lib.OPEN})
function seerr() {
  const db = open('/seerr/db/db.sqlite3'), add = writer(db), at = s => utc(s).slice(0, 19)
  db.exec('BEGIN')
  for (let n = 1; n <= lib.PEOPLE + 1; n++) add('user', {id: n, email: `person${n}@example.invalid`, username: `Person ${n}`, permissions: n === 1 ? 2 : 32, avatar: '/avatar.png', userType: 2})
  for (let n = lib.REQUESTS - 1; n >= 0; n--) {
    const r = asked(n), id = lib.REQUESTS - n, made = at(r.at)
    add('media', {id, mediaType: r.movie ? 'movie' : 'tv', tmdbId: r.x.tmdb, tvdbId: r.movie ? null : r.x.tvdb, imdbId: r.x.imdb, status: r.open ? 2 : 5, status4k: 1, createdAt: made, updatedAt: made, lastSeasonChange: made, mediaAddedAt: made})
    add('media_request', {id, status: r.open ? 1 : 5, createdAt: made, updatedAt: made, type: r.movie ? 'movie' : 'tv', mediaId: id, requestedById: r.person, is4k: 0})
    if (!r.movie) for (let season = 1; season <= 2; season++) {
      add('season_request', {seasonNumber: season, status: r.open ? 1 : 5, createdAt: made, updatedAt: made, requestId: id})
      add('season', {seasonNumber: season, status: r.open ? 2 : 5, status4k: 1, createdAt: made, updatedAt: made, mediaId: id})
    }
  }
  finish(db)
  const file = '/seerr/settings.json', settings = JSON.parse(fs.readFileSync(file))
  settings.public.initialized = true
  fs.writeFileSync(file, JSON.stringify(settings))
}
// A zip file with one compressed file in it, like the backups of Radarr and Sonarr.
function pack(from, name, to) {
  const data = fs.readFileSync(from), body = zlib.deflateRawSync(data, {level: 6}), sum = zlib.crc32(data), leaf = Buffer.from(name)
  const fields = Buffer.alloc(26)
  fields.writeUInt16LE(20, 0); fields.writeUInt16LE(8, 4); fields.writeUInt32LE(sum, 10); fields.writeUInt32LE(body.length, 14); fields.writeUInt32LE(data.length, 18); fields.writeUInt16LE(leaf.length, 22)
  const local = Buffer.concat([Buffer.from('PK\x03\x04'), fields, leaf])
  const entry = Buffer.concat([Buffer.from('PK\x01\x02'), Buffer.from([20, 0]), fields, Buffer.alloc(14), leaf])
  const end = Buffer.alloc(22)
  end.write('PK\x05\x06'); end.writeUInt16LE(1, 8); end.writeUInt16LE(1, 10); end.writeUInt32LE(entry.length, 12); end.writeUInt32LE(local.length + body.length, 16)
  fs.writeFileSync(to, Buffer.concat([local, body, entry, end]))
}

function slayarr() {
  const db = open('/slayarr/slayarr.db'), add = writer(db, 'INSERT OR REPLACE')
  const stamp = file => { const s = fs.statSync('/' + file, {bigint: true}); return `${s.size}-${s.mtimeNs}` }
  const info = (file, seconds) => add('media_info', {path: file, stamp: stamp(file), body: {title: '', seconds, width: 1920, height: 1080, codec: 'h264', codecId: 'avc1', bitrate: 6000000, depth: 8, three: false, fps: 23.976, range: '', interlaced: false,
    audio: lib.audio.map(([language, codec, codecId, bitrate, channels, layout]) => ({language, codec, codecId, profile: '', bitrate, channels, layout, title: ''})), subtitles: ['eng', 'deu'].map(language => ({language, codec: 'subrip', title: '', forced: false, hearingImpaired: false}))}})
  db.exec('BEGIN')
  const film = db.prepare("SELECT m.id,m.path FROM details d JOIN media m ON m.id=d.media_id WHERE d.provider='tmdb' AND d.series IS NULL AND d.external_id=?")
  const shown = db.prepare('SELECT s.series,a.id FROM shows s JOIN api_ids a ON a.domain=\'series\' AND a.label=s.series WHERE s.tmdb=?')
  const episode = db.prepare('SELECT m.id,m.path FROM details d JOIN media m ON m.id=d.media_id WHERE d.series=? AND d.season=? AND d.episode=?')
  const described = db.prepare("UPDATE details SET provider='tmdb',external_id=?,subtitle=?,summary=? WHERE media_id=?")
  const plot = db.prepare('UPDATE shows SET summary=? WHERE tmdb=?')
  const films = new Map(), shows = new Map()
  for (let n = 0; n < FILMS; n++) {
    const f = lib.film(n), here = film.get(f.tmdb)
    films.set(f.tmdb, here.id)
    add('metadata', {kind: 'movie', tmdb: f.tmdb, poster: f.poster, body: {imdb: f.imdb, original: f.title, vote: f.vote, votes: f.votes, ratings: {us: 'PG'}, genres: f.genres, cast: f.credits.filter(c => !c.crew).map(c => ({name: c.name, role: c.role, photo: c.photo})), runtime: f.runtime, language: 'en', status: 'Released', collection: null, backdrop: f.backdrop, poster: f.poster, summary: f.summary, titles: f.titles, wikidata: null,
      names: Object.fromEntries(f.translations.map(t => [t.code, t.title])), plots: Object.fromEntries(f.translations.map(t => [t.code, t.plot])), keywords: f.keywords, website: null, trailer: null, studio: f.studio, popularity: f.vote, premiere: null}})
    for (const c of f.credits) add('credits', {tmdb: f.tmdb, crew: c.crew, credit: c.credit, person: c.person, name: c.name, role: c.crew ? null : c.role, department: c.crew ? 'Production' : null, job: c.crew ? 'Producer' : null, position: c.order, photo: c.photo})
    for (const other of f.recommended) add('recommended', {film: f.tmdb, tmdb: other})
    add('tmdb_fetched', {kind: 'movie', tmdb: f.tmdb, fetched: NOW})
    if (here.path) info(here.path, f.runtime * 60)
  }
  for (let n = 0; n < SERIES; n++) {
    const s = lib.show(n), here = shown.get(s.tmdb), all = lib.episodes(s), numbers = Array.from({length: lib.SEASONS}, (_, i) => String(i + 1))
    shows.set(s.tmdb, here.id)
    plot.run(s.summary, s.tmdb)
    add('metadata', {kind: 'series', tmdb: s.tmdb, poster: s.poster, body: {imdb: s.imdb, original: s.title, vote: s.vote, votes: s.votes, ratings: {us: 'TV-PG'}, genres: s.genres, cast: s.actors, runtime: s.runtime, language: 'en', status: s.ended ? 'Ended' : 'Returning Series', collection: null, backdrop: s.backdrop, poster: s.poster, summary: s.summary, titles: [], tvdb: s.tvdb, network: s.network, country: 'us', last: day(all.at(-1).aired), season_posters: {}, translated: [], names: Object.fromEntries(numbers.map(i => [i, `Season ${i}`]))}})
    add('tmdb_fetched', {kind: 'series', tmdb: s.tmdb, fetched: NOW})
    for (const e of all) {
      const row = episode.get(here.series, e.season, e.e)
      described.run(e.tmdb, e.title, e.summary, row.id)
      add('episode_runtime', {media_id: row.id, minutes: 45})
      add('episode_extra', {media_id: row.id, still: e.still, finale: null})
      if (row.path) info(row.path, 2700)
    }
  }
  // They answer searches of a person. The regular checks for new releases are off, because Prowlarr alone makes none either.
  const totals = Array.from({length: lib.INDEXERS + 1}, () => ({calls: 0, failed: 0, results: 0, elapsed: 0}))
  for (let n = 1; n <= lib.INDEXERS; n++) {
    add('providers', {name: `Indexer ${n}`, url: address(n) + '/api?apikey=made-up', enabled: 1})
    add('indexer_policy', {source: `Indexer ${n}`, rss: 0, automatic: 0})
  }
  for (let n = lib.SEARCHES - 1; n >= 0; n--) {
    const s = search(n), t = totals[s.indexer]
    t.calls++; t.failed += Number(!s.ok); t.results += s.hits; t.elapsed += s.elapsed
    add('indexer_events', {source: `Indexer ${s.indexer}`, stamp: utc(s.at).slice(0, 19), success: s.ok, elapsed: s.elapsed, hits: s.hits, mode: s.rss ? 'rss' : 'automatic'})
  }
  for (let n = 1; n <= lib.INDEXERS; n++) add('metrics', {provider: `Indexer ${n}`, ...totals[n], last_run: utc(NOW).slice(0, 19), last_ok: 1})
  for (let n = 1; n <= lib.PEOPLE + 1; n++) {
    add('people', {id: n, name: `Person ${n}`, salt: new Uint8Array(32).fill(n), verifier: new Uint8Array(32).fill(n)})
    add('person_details', {person: n, tags: [], jellyfin: lib.guid(n)})
  }
  for (let n = lib.REQUESTS - 1; n >= 0; n--) {
    const r = asked(n), id = lib.REQUESTS - n
    add('requests', {id, person: r.person, action: 'add', kind: r.movie ? 'movie' : 'series', tmdb: r.x.tmdb, item: (r.movie ? films : shows).get(r.x.tmdb), title: r.x.title, year: String(r.x.year), poster: r.x.poster, parts: r.movie ? [] : [1, 2], state: r.open ? 'pending' : 'approved', created: r.at})
    add('request_texts', {request: id, summary: r.x.summary})
  }
  // As in the others, nothing is overdue.
  db.exec(`DELETE FROM command_inputs; DELETE FROM command_details; DELETE FROM commands; UPDATE refresh_queue SET due=${NOW + 30 * 86400}; UPDATE settings SET last_run=${NOW}`)
  finish(db)
}
const jobs = {radarr, sonarr, prowlarr, seerr, slayarr, pack() { pack('/radarr/radarr.db', 'radarr.db', '/backups/radarr.zip'); pack('/sonarr/sonarr.db', 'sonarr.db', '/backups/sonarr.zip') }}
for (const what of process.argv.slice(2)) {
  const from = Date.now()
  jobs[what]()
  console.log(`${what}: filled in ${((Date.now() - from) / 1000).toFixed(1)} s`)
}
