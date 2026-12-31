// Draws docs/images/benchmark-*.svg from results.json and writes the tables into README.md, between the two marks there.
import fs from 'node:fs'
import path from 'node:path'
import {fileURLToPath} from 'node:url'
const here = path.dirname(fileURLToPath(import.meta.url)), top = path.dirname(here)
const {facts, rounds} = JSON.parse(fs.readFileSync(path.join(here, 'results.json')))
const OLD = ['radarr', 'sonarr', 'prowlarr', 'seerr']
const middle = list => { const l = [...list].sort((a, b) => a - b), n = l.length >> 1; return l.length % 2 ? l[n] : (l[n - 1] + l[n]) / 2 }
const of = (app, key) => middle(rounds.map(r => r[app][key]))
const all = key => middle(rounds.map(r => OLD.reduce((n, a) => n + r[a][key], 0)))
const comma = n => Math.round(n).toLocaleString('en-US')
const short = n => n >= 100 ? comma(n) : n >= 10 ? n.toFixed(0) : n >= 1 ? n.toFixed(1) : n.toFixed(2)
const sum = key => OLD.reduce((n, a) => n + facts.apps[a][key], 0)

const measures = [
  ['Memory at rest', 'MB', all('idleMemory'), of('slayarr', 'idleMemory')],
  ['Memory after the work', 'MB', all('busyMemory'), of('slayarr', 'busyMemory')],
  ['CPU time for the same work', 's', all('cpu') / 1000, of('slayarr', 'cpu') / 1000],
  ['CPU at rest', '% of a core', all('idleCpu'), of('slayarr', 'idleCpu')],
  ['Software on disk', 'MB', sum('software'), facts.apps.slayarr.software],
  ['Databases on disk', 'MB', sum('database'), facts.apps.slayarr.database],
]
const reads = rounds[0].slayarr.reads.map(({name}) => {
  const time = app => middle(rounds.flatMap(r => r[app].reads.find(x => x.name === name)?.times ?? []))
  const old = OLD.find(a => rounds[0][a].reads.some(x => x.name === name))
  return {name, old, was: time(old), now: time('slayarr')}
})
const looks = {
  light: {back: '#ffffff', ink: '#191919', soft: '#666666', line: '#e4e4e4', old: '#f47230', own: '#257de0'},
  dark: {back: '#191919', ink: '#efefef', soft: '#9c9c9c', line: '#383838', old: '#e76624', own: '#338ced'},
}
const LABEL = {radarr: 'Radarr', sonarr: 'Sonarr', prowlarr: 'Prowlarr', seerr: 'Seerr'}
function draw(c) {
  const W = 880, out = [], put = (x, y, text, {size = 13, fill = c.ink, at = 'start', weight = 400} = {}) => out.push(`<text x="${x}" y="${y}" font-size="${size}" fill="${fill}" text-anchor="${at}" font-weight="${weight}">${text}</text>`)
  const bar = (x, y, w, h, fill) => out.push(`<path d="M${x} ${y}h${Math.max(0, w - 4).toFixed(1)}q4 0 4 4v${h - 8}q0 4 -4 4H${x}z" fill="${fill}"/>`)
  put(24, 36, 'Slayarr and the four programs it replaces', {size: 20, weight: 600})
  put(24, 58, 'Simulated: a made-up library of 10,000 films and 50,000 episodes. Real programs, no internet. Shorter is better.', {fill: c.soft})
  out.push(`<circle cx="30" cy="80" r="5" fill="${c.old}"/>`); put(42, 84.5, 'Radarr, Sonarr, Prowlarr and Seerr')
  out.push(`<circle cx="282" cy="80" r="5" fill="${c.own}"/>`); put(294, 84.5, 'Slayarr')
  measures.forEach(([title, unit, was, now], i) => {
    const x = 24 + (i % 2) * 432, y = 122 + (i >> 1) * 92, most = Math.max(was, now), wide = 310
    put(x, y, title, {weight: 600})
    out.push(`<path d="M${x} ${y + 8}v50" stroke="${c.line}"/>`)
    for (const [n, value, fill] of [[0, was, c.old], [1, now, c.own]]) {
      bar(x, y + 12 + n * 22, Math.max(8, value / most * wide), 20, fill)
      put(x + Math.max(8, value / most * wide) + 8, y + 27 + n * 22, `${short(value)} ${unit}`)
    }
  })
  const Y = 410, left = 250, right = 850, low = 10 ** Math.floor(Math.log10(Math.min(...reads.flatMap(r => [r.was, r.now])))), high = 3000, scale = v => left + Math.log(v / low) / Math.log(high / low) * (right - left)
  put(24, Y, 'Time to answer', {weight: 600}); put(24, Y + 19, 'Median, in milliseconds. Each step on the scale is ten times the last. Left is better. A single dot means both are level.', {fill: c.soft})
  const bottom = Y + 44 + reads.length * 26
  for (let v = low; v <= 1000; v *= 10) { out.push(`<path d="M${scale(v).toFixed(1)} ${Y + 36}V${bottom}" stroke="${c.line}"/>`); put(scale(v), bottom + 18, v < 1 ? String(v) : comma(v), {size: 12, fill: c.soft, at: 'middle'}) }
  reads.forEach((r, i) => {
    const y = Y + 54 + i * 26, a = scale(r.was), b = scale(r.now)
    put(24, y + 4.5, r.name)
    out.push(`<path d="M${a.toFixed(1)} ${y}H${b.toFixed(1)}" stroke="${c.soft}" stroke-width="2" opacity=".45"/>`)
    for (const [x, fill] of [[a, c.old], [b, c.own]]) out.push(`<circle cx="${x.toFixed(1)}" cy="${y}" r="6" fill="${fill}" stroke="${c.back}" stroke-width="2"/>`)
  })
  const H = bottom + 40
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${W} ${H}" width="${W}" height="${H}" role="img" aria-label="Memory, CPU time, disk space and answer times of Slayarr beside Radarr, Sonarr, Prowlarr and Seerr. The same figures are in the tables below." font-family="system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif"><rect width="${W}" height="${H}" rx="8" fill="${c.back}"/>${out.join('')}</svg>\n`
}
for (const [name, c] of Object.entries(looks)) fs.writeFileSync(path.join(top, `docs/images/benchmark-${name}.svg`), draw(c))

const row = (...cells) => `| ${cells.join(' | ')} |`
const each = (name, show, whole, own) => row(name, ...OLD.map(show), whole, own)
const tables = [
  row('', ...OLD.map(a => LABEL[a]), 'All four', 'Slayarr'), row('---', ...Array(6).fill('---:')),
  each('Memory at rest, MB', a => comma(of(a, 'idleMemory')), comma(all('idleMemory')), comma(of('slayarr', 'idleMemory'))),
  each('Memory after the work, MB', a => comma(of(a, 'busyMemory')), comma(all('busyMemory')), comma(of('slayarr', 'busyMemory'))),
  each('CPU time for the same work, s', a => (of(a, 'cpu') / 1000).toFixed(of(a, 'cpu') < 100 ? 2 : 1), (all('cpu') / 1000).toFixed(1), (of('slayarr', 'cpu') / 1000).toFixed(1)),
  each('CPU at rest, % of one core', a => of(a, 'idleCpu').toFixed(2), all('idleCpu').toFixed(2), of('slayarr', 'idleCpu').toFixed(2)),
  each('Database, MB', a => comma(facts.apps[a].database), comma(sum('database')), comma(facts.apps.slayarr.database)),
  each('Software, MB', a => comma(facts.apps[a].software), comma(sum('software')), comma(facts.apps.slayarr.software)),
  each('Start to first answer, s', a => of(a, 'start').toFixed(1), '–', of('slayarr', 'start').toFixed(1)),
  '',
  row('CPU time by part, s', 'Replaced program', 'Slayarr'), row('---', '---:', '---:'),
  ...Object.entries({Films: 'radarr', Series: 'sonarr', Indexers: 'prowlarr', Requests: 'seerr'}).map(([part, a]) => {
    const [was, now] = [a, 'slayarr'].map(x => middle(rounds.map(r => r[x].parts[part])) / 1000)
    return row(part, `${short(was)} (${LABEL[a]})`, short(now))
  }),
  '',
  row('Median time to answer, ms', 'Replaced program', 'Slayarr'), row('---', '---:', '---:'),
  ...reads.map(r => row(r.name, `${short(r.was)} (${LABEL[r.old]})`, short(r.now))),
].join('\n')
const file = path.join(top, 'README.md'), text = fs.readFileSync(file, 'utf8')
const next = text.replace(/(<!-- benchmark -->\n)[\s\S]*?(<!-- \/benchmark -->)/, (_, a, b) => `${a}${tables}\n${b}`)
if (next === text && !text.includes('<!-- benchmark -->')) console.log(tables); else fs.writeFileSync(file, next)
