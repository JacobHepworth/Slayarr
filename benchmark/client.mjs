// Reads one program the way its web page and other apps do. Prints a line of JSON for each step, and waits for a line
// on its input before the next one, so that the caller can take the memory and CPU figures in between. For Prowlarr and
// Slayarr it also plays the indexers.
import fs from 'node:fs'
import readline from 'node:readline'
import * as feed from './feed.mjs'
import {PEOPLE, guid, name as titled} from './library.mjs'
const [app, key] = process.argv.slice(2)
const ports = {radarr: 7878, sonarr: 8989, prowlarr: 9696, seerr: 5055, slayarr: 7879}
const base = `http://127.0.0.1:${ports[app]}`, own = app === 'slayarr'
const ROUNDS = 20, SEARCHES = 8, APART = 2500, day = n => new Date(Date.now() + n * 864e5).toISOString()
const kept = file => own ? fs.readFileSync('/backups/' + file, 'utf8') : ''
const cookie = kept('cookie'), asking = kept('request-key')
if (own || app === 'prowlarr') await feed.start()
const say = v => console.log(JSON.stringify(v))
const input = readline.createInterface({input: process.stdin})[Symbol.asyncIterator]()

let searched = 0
async function get(route, {post, search} = {}) {
  // Programs leave an indexer alone for up to two seconds after a request. Nobody should have to wait for that here.
  if (search) await new Promise(done => setTimeout(done, Math.max(0, searched + APART - Date.now())))
  const from = performance.now()
  const form = own && post, [at, fields] = form ? route.split('?') : [route]
  const res = await fetch(base + at, {method: post ? 'POST' : 'GET', body: form ? new URLSearchParams(fields) : undefined, headers: form ? {'X-Slayarr': '1', Cookie: cookie} : {'X-Api-Key': route.startsWith('/api/slayarr/') ? asking : key}})
  const body = await res.text()
  const ms = performance.now() - from
  if (search) searched = Date.now()
  if (!res.ok) throw Error(`${app} ${route}: ${res.status} ${body.slice(0, 300)}`)
  return {ms, bytes: body.length, data: body}
}
// Ready means that a real question about the library is answered, not only that the port is open.
const first = {radarr: '/api/v3/movie/1', sonarr: '/api/v3/series/1', prowlarr: '/api/v1/history?page=1&pageSize=1', seerr: '/api/v1/request?take=1', slayarr: '/radarr/api/v3/history?page=1&pageSize=1'}[app]
say({waiting: true})
for (;;) {
  const res = await fetch(base + first, {headers: {'X-Api-Key': key}}).catch(() => null)
  if (res?.ok) { await res.text(); break }
  await new Promise(done => setTimeout(done, 10))
}
say({ready: Date.now()})
await input.next()

const radarr = (own ? '/radarr' : '') + '/api/v3', sonarr = (own ? '/sonarr' : '') + '/api/v3', prowlarr = (own ? '/prowlarr' : '') + '/api/v1'
const count = v => Array.isArray(v) ? v.length : v.records?.length ?? v.results?.length ?? v.items?.length ?? v.indexers?.length ?? 1
const parts = {}, spread = (ids, n) => ids[(n * 7919 + 13) % ids.length], person = n => 2 + n % PEOPLE
let films, shows, open
if (own || app === 'radarr') parts.Films = [
  ['All films', () => `${radarr}/movie`, {look: d => { films = d.map(f => f.id) }}],
  ['One film', n => `${radarr}/movie/${spread(films, n)}`],
  ['Film history, 50 rows', n => `${radarr}/history?page=${n + 1}&pageSize=50&sortKey=date&sortDirection=descending`],
  ['Missing films, 50 rows', n => `${radarr}/wanted/missing?page=${n % 10 + 1}&pageSize=50&monitored=true`]]
if (own || app === 'sonarr') parts.Series = [
  ['All series', () => `${sonarr}/series`, {look: d => { shows = d.map(s => s.id) }}],
  ['Episodes of a series', n => `${sonarr}/episode?seriesId=${spread(shows, n)}`],
  ['Calendar, 30 days', () => `${sonarr}/calendar?start=${day(-15)}&end=${day(15)}`],
  ['Episode history, 50 rows', n => `${sonarr}/history?page=${n + 1}&pageSize=50&sortKey=date&sortDirection=descending`],
  ['Missing episodes, 50 rows', n => `${sonarr}/wanted/missing?page=${n % 10 + 1}&pageSize=50&monitored=true`]]
if (own || app === 'prowlarr') parts.Indexers = [
  ['Search of 20 indexers', n => `${prowlarr}/search?type=search&limit=1000&query=${encodeURIComponent(titled(n + Date.now() % 1e6, 1))}`, {search: true}],
  ['All indexers', () => `${prowlarr}/indexer`],
  ['Indexer statistics', () => `${prowlarr}/indexerstats`],
  ['Indexer history, 50 rows', n => `${prowlarr}/history?page=${n + 1}&pageSize=50&sortKey=date&sortDirection=descending`]]
if (own || app === 'seerr') parts.Requests = [
  ['500 requests', () => own ? '/requests' : '/api/v1/request?take=500&skip=0&sort=added', {post: own, look: d => { open = (d.items ?? []).filter(r => r.state === 'pending').map(r => r.id) }}],
  ['Requests of one person', n => own ? `/api/slayarr/v1/requests?user=${guid(person(n))}` : `/api/v1/user/${person(n)}/requests?take=500`],
  ['Number of open requests', () => own ? '/requests?count=1' : '/api/v1/request/count', {post: own}],
  ['All users', () => own ? '/people' : '/api/v1/user?take=100', {post: own}],
  ['Decline a request', n => own ? `/decide-request?decision=decline&id=${open[n]}` : `/api/v1/request/${open[n]}/decline`, {post: true}]]

// Every read is tried a few times first. That shows how much each program answers, and doesn't count.
const out = []
for (const [part, reads] of Object.entries(parts)) for (const [name, route, how] of reads) {
  if (app === 'seerr' && name === 'Decline a request') open = JSON.parse((await get('/api/v1/request?take=500&filter=pending')).data).results.map(r => r.id)
  const one = await get(route(0), how), data = JSON.parse(one.data)
  how?.look?.(data)
  out.push({part, name, route, how, first: one.ms, items: count(data), total: data.totalRecords ?? data.pageInfo?.results, kb: one.bytes / 1024, times: []})
}
for (let n = 1; n <= 3; n++) for (const {route, how} of out) await get(route(n), how)
say({warm: true})
await input.next()
// The same number of the same reads for every program, one after another, and one part after another.
for (const part of Object.keys(parts)) {
  const mine = out.filter(r => r.part === part)
  for (let n = 4; n < 4 + ROUNDS; n++) for (const r of mine) if (!r.how?.search || n < 4 + SEARCHES) r.times.push((await get(r.route(n), r.how)).ms)
  say({part})
  await input.next()
}
say({done: true, reads: out.map(({route, how, ...r}) => r)})
await input.next()
process.exit()
