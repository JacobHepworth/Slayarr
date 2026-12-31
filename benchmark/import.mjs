// Makes the first account of a throwaway Slayarr, gives it an API key, then the two backups through the same route as System → Backup.
import fs from 'node:fs'
const base = 'http://127.0.0.1:7879'
for (let n = 0; ; n++) {
  const up = await fetch(base + '/ping').catch(() => null)
  if (up?.ok) break
  if (n > 300) throw Error('Slayarr does not answer')
  await new Promise(done => setTimeout(done, 100))
}
let cookie = ''
const post = async (route, body) => {
  const res = await fetch(`${base}/${route}`, {method: 'POST', headers: {'X-Slayarr': '1', Cookie: cookie}, body})
  cookie = res.headers.getSetCookie().find(c => c.startsWith('SlayarrAuth='))?.split(';')[0] ?? cookie
  const text = await res.text()
  if (!res.ok) throw Error(`${route}: ${res.status} ${text.slice(0, 500)}`)
  return JSON.parse(text)
}
const password = crypto.randomUUID()
await post('setup', new URLSearchParams({username: 'benchmark', password, again: password}))
await post('configure', new URLSearchParams({api_key: process.env.KEY}))
for (const [app, own] of [['radarr', 'Movies'], ['sonarr', 'Series']]) {
  const from = Date.now()
  const v = await post('import-backup?' + new URLSearchParams({['/media/' + own]: 'media/' + own}), fs.readFileSync(`/backups/${app}.zip`))
  console.log(`${app}: ${v.added} added, ${v.files} files, ${v.notes.length} notes in ${((Date.now() - from) / 1000).toFixed(1)} s`, v.notes.slice(0, 3))
}
fs.writeFileSync('/backups/request-key', (await post('request-key', new URLSearchParams({action: 'new'}))).key)
fs.writeFileSync('/backups/cookie', cookie)
