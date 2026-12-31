// The made-up library that every program gets. The same number always gives the same title, so all databases match.
export const FILMS = Number(process.env.FILMS || 10000)
export const SERIES = Number(process.env.SERIES || 1000)
export const SEASONS = 5
export const PER_SEASON = 10
export const SEARCHES = 50000
export const REQUESTS = 2000
export const OPEN = 400
export const PEOPLE = 20
export const INDEXERS = 20
export const NOW = Math.floor(Date.now() / 1000)

const FIRST = ['Quiet', 'Amber', 'Northern', 'Hollow', 'Silver', 'Distant', 'Paper', 'Velvet', 'Winter', 'Copper', 'Gentle', 'Crooked', 'Painted', 'Sunken', 'Lantern', 'Marble']
const LAST = ['Harbor', 'Orchard', 'Signal', 'Valley', 'Compass', 'Garden', 'Station', 'Meadow', 'Anchor', 'Bridge', 'Canyon', 'Lighthouse', 'Workshop', 'River', 'Atlas', 'Window']
const WORDS = 'a crew finds the old map under a bridge and follows its river north while winter closes every road behind them so the keeper of the station must choose between his promise and the people who trusted him before the last light goes out over the harbor'.split(' ')
const GENRES = ['Action', 'Adventure', 'Animation', 'Comedy', 'Drama', 'Family', 'Fantasy', 'Mystery', 'Science Fiction', 'Thriller']

// Numbers that look random but are the same on every run.
const pick = (n, salt, most) => ((Math.imul(n + 1, 2654435761) ^ Math.imul(salt + 7, 1597334677)) >>> 4) % most
export const chance = pick
export const name = (n, salt) => `${FIRST[pick(n, salt, 16)]} ${LAST[pick(n, salt + 1, 16)]} ${n}`
export const text = (n, salt, words) => Array.from({length: words}, (_, i) => WORDS[pick(n * 31 + i, salt, WORDS.length)]).join(' ') + '.'
export const genres = n => [...new Set([0, 1, 2].map(i => GENRES[pick(n, 40 + i, 10)]))].sort()
export const image = (n, salt) => `/${(BigInt(n + 1) * 6364136223846793005n + BigInt(salt) * 1442695040888963407n & (1n << 80n) - 1n).toString(36).padStart(16, '0')}.jpg`
export const utc = s => new Date(s * 1000).toISOString().replace('T', ' ').slice(0, 19) + 'Z'
// The ID that a person has at a media server.
export const guid = n => n.toString(16).padStart(32, '0')
export const day = s => new Date(s * 1000).toISOString().slice(0, 10)
export const hash = n => (BigInt(n + 1) * 0x9e3779b97f4a7c15f39cc0605cedc8341082276bn & (1n << 160n) - 1n).toString(16).toUpperCase().padStart(40, '0')

export function film(n) {
  const title = name(n, 1), year = 1960 + pick(n, 3, 66), folder = `${title} (${year})`
  const release = `${title.replaceAll(' ', '.')}.${year}.1080p.BluRay.x264-BENCH`
  const cinema = Date.UTC(year, pick(n, 4, 12), 1 + pick(n, 5, 28)) / 1000
  return {n, id: n + 1, tmdb: 1000000 + n, title, year, folder, release, cinema, digital: cinema + 90 * 86400,
    imdb: `tt${9000000 + n}`, runtime: 80 + pick(n, 6, 80), vote: pick(n, 7, 100) / 10, votes: pick(n, 8, 20000), summary: text(n, 9, 50),
    poster: image(n, 1), backdrop: image(n, 2), genres: genres(n), studio: `${LAST[pick(n, 10, 16)]} Pictures`, original: title,
    titles: [1, 2, 3].map(i => `${title} Cut ${i}`), keywords: [1, 2, 3, 4, 5].map(i => WORDS[pick(n, 60 + i, WORDS.length)]),
    translations: [['de', 4], ['fr', 2], ['es', 3]].map(([code, number]) => ({code, number, title: `${title} ${code}`, plot: text(n, 20 + number, 50)})),
    recommended: Array.from({length: 10}, (_, i) => 1000000 + pick(n, 80 + i, FILMS)),
    credits: Array.from({length: 15}, (_, i) => ({crew: i >= 10, credit: hash(n * 15 + i).slice(0, 24).toLowerCase(), person: 1 + pick(n * 15 + i, 11, 40000), name: `${FIRST[pick(n * 15 + i, 12, 16)]} ${LAST[pick(n * 15 + i, 13, 16)]}son`, role: `${FIRST[pick(n * 15 + i, 14, 16)]} Keeper`, order: i, photo: image(n * 15 + i, 3)})),
    monitored: n % 7 !== 0, file: n % 10 !== 0, size: 4e9 + pick(n, 15, 8e8) * 10, added: NOW - 86400 * (1 + pick(n, 16, 700)), grabbed: NOW - 3600 * (24 + pick(n, 17, 8000))}
}
export function show(n) {
  const title = name(n, 101), year = 2000 + pick(n, 103, 20)
  return {n, id: n + 1, tmdb: 2000000 + n, tvdb: 3000000 + n, imdb: `tt${8000000 + n}`, title, year, folder: title, summary: text(n, 104, 50), poster: image(n, 5), backdrop: image(n, 6), genres: genres(n + 77777),
    network: `${LAST[pick(n, 105, 16)]} TV`, runtime: 45, vote: pick(n, 106, 100) / 10, votes: pick(n, 107, 9000), first: Date.UTC(year, 0, 5) / 1000, ended: n % 3 !== 0, added: NOW - 86400 * (1 + pick(n, 108, 700)),
    actors: Array.from({length: 10}, (_, i) => ({name: `${FIRST[pick(n * 10 + i, 109, 16)]} ${LAST[pick(n * 10 + i, 110, 16)]}son`, role: 'Keeper', photo: image(n * 10 + i, 7)}))}
}
// The last season of a third of the series is running now, so that the calendar has something to show.
export function episodes(s) {
  const out = []
  for (let season = 1; season <= SEASONS; season++) for (let e = 1; e <= PER_SEASON; e++) {
    const at = (season - 1) * PER_SEASON + e - 1, n = s.n * SEASONS * PER_SEASON + at
    const aired = !s.ended && season === SEASONS ? NOW + 86400 * (7 * (e - 6) + s.n % 7) : s.first + 86400 * (365 * (season - 1) + 7 * e)
    const code = `S${String(season).padStart(2, '0')}E${String(e).padStart(2, '0')}`
    out.push({n, id: n + 1, tmdb: 5000000 + n, tvdb: 7000000 + n, season, e, aired, title: name(n, 201), summary: text(n, 202, 30), still: image(n, 8), file: aired < NOW - 86400 && n % 10 !== 0,
      release: `${s.title.replaceAll(' ', '.')}.${code}.1080p.WEB-DL.x264-BENCH`, path: `Season ${season}/${s.title} - ${code} - WEBDL-1080p.mkv`, size: 1e9 + pick(n, 203, 1e8) * 10, grabbed: NOW - 3600 * (24 + pick(n, 204, 8000))})
  }
  return out
}
export const audio = [['eng', 'eac3', 'ec-3', 640000, 6, '5.1(side)'], ['deu', 'aac', 'mp4a', 192000, 2, 'stereo']]
export const grab = (n, x) => ({indexer: `Indexer ${1 + n % INDEXERS}`, nzbInfoUrl: `https://indexer.invalid/details/${n}`, releaseGroup: 'BENCH', age: '12', ageHours: '288.5', ageMinutes: '17310.2', publishedDate: utc(x.grabbed - 1036800), downloadClient: 'Client', downloadClientName: 'Client', size: String(x.size), downloadUrl: `https://indexer.invalid/get/${n}`, guid: `https://indexer.invalid/guid/${n}`, protocol: '2', indexerFlags: '0', torrentInfoHash: hash(n)})
export const landed = (n, x, path) => ({fileId: String(n + 1), droppedPath: `/downloads/${x.release}/${x.release}.mkv`, importedPath: path, downloadClient: 'Client', downloadClientName: 'Client', releaseGroup: 'BENCH', size: String(x.size), indexerFlags: '0'})
