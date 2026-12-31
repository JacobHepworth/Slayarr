// Made-up indexers that speak Newznab, one at each address from 127.0.1.1 on, so that no program waits between two of them.
import http from 'node:http'
export const PORT = 9117, RESULTS = 50, address = n => `http://127.0.1.${n}:${PORT}`
const CAPS = '<?xml version="1.0" encoding="UTF-8"?><caps><server title="Made up"/><limits max="100" default="100"/><searching><search available="yes" supportedParams="q"/><tv-search available="yes" supportedParams="q,season,ep"/><movie-search available="yes" supportedParams="q"/></searching><categories><category id="2000" name="Movies"><subcat id="2040" name="HD"/></category><category id="5000" name="TV"><subcat id="5040" name="HD"/></category></categories></caps>'
export function start() {
  let asked = 0
  const server = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://x'), n = Number(req.headers.host.split(':')[0].split('.')[3]), q = (url.searchParams.get('q') ?? 'Nothing').trim()
    res.setHeader('Content-Type', 'application/xml')
    if (url.searchParams.get('t') === 'caps') return res.end(CAPS)
    asked++
    const items = Array.from({length: RESULTS}, (_, i) => {
      const title = `${q.replaceAll(' ', '.')}.${1960 + i}.1080p.BluRay.x264-GROUP${n}x${i}`, id = `${n}-${asked}-${i}`, size = 4e9 + i * 1e7
      return `<item><title>${title}</title><guid isPermaLink="true">${address(n)}/details/${id}</guid><link>${address(n)}/get/${id}</link><comments>${address(n)}/details/${id}</comments><pubDate>${new Date(Date.now() - i * 864e5).toUTCString()}</pubDate><category>Movies</category><enclosure url="${address(n)}/get/${id}" length="${size}" type="application/x-nzb"/><newznab:attr name="category" value="2000"/><newznab:attr name="category" value="2040"/><newznab:attr name="size" value="${size}"/><newznab:attr name="grabs" value="${i}"/></item>`
    })
    res.end(`<?xml version="1.0" encoding="UTF-8"?><rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/"><channel><title>Made up</title><newznab:response offset="0" total="${RESULTS}"/>${items.join('')}</channel></rss>`)
  })
  return new Promise(done => server.listen(PORT, '0.0.0.0', done))
}
