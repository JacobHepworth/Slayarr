// Compares Slayarr with the programs it replaces, on the same made-up library. Needs Docker and Node 22 or later.
//   node benchmark/run.mjs                    make the databases, measure three times, draw the graphs
//   node benchmark/run.mjs prepare            only make the databases
//   node benchmark/run.mjs measure [rounds]   measure again with the databases that are there
//   node benchmark/run.mjs clean              remove the containers and volumes of the benchmark
// Nothing here has a network: the programs and the reader share a loopback of their own.
import {execFile, execFileSync, spawn} from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import readline from 'node:readline'
import {promisify} from 'node:util'
import {fileURLToPath} from 'node:url'
const here = path.dirname(fileURLToPath(import.meta.url)), run = promisify(execFile)
const NODE = 'node:24-alpine', KEY = 'benchmark-made-up-key', CORES = 4, MEMORY = '4g', IDLE = 30
const APPS = {
  radarr: {image: 'lscr.io/linuxserver/radarr:latest', at: '/config', mounts: ['bench-media:/media'], files: ['radarr.db']},
  sonarr: {image: 'lscr.io/linuxserver/sonarr:latest', at: '/config', mounts: ['bench-media:/media'], files: ['sonarr.db']},
  prowlarr: {image: 'lscr.io/linuxserver/prowlarr:latest', at: '/config', mounts: [], files: ['prowlarr.db']},
  seerr: {image: 'ghcr.io/seerr-team/seerr:latest', at: '/app/config', mounts: [], files: ['db/db.sqlite3']},
  slayarr: {image: process.env.SLAYARR_IMAGE || 'slayarr-bench:candidate', at: '/app', mounts: ['bench-media:/app/media'], files: ['slayarr.db']},
}
const names = Object.keys(APPS), upstream = names.filter(n => n !== 'slayarr')
const docker = async (...args) => (await run('docker', args, {maxBuffer: 1 << 26})).stdout.trim()
const quiet = (...args) => docker(...args).catch(() => '')
const sleep = s => new Promise(done => setTimeout(done, s * 1000))
const volumes = [...names, 'media', 'backups'].map(n => 'bench-' + n)

async function clean() {
  await quiet('rm', '-f', 'bench-yardstick', ...names.flatMap(n => ['bench-' + n, 'bench-net-' + n]))
  for (const v of volumes) await quiet('volume', 'rm', v)
}
// The program itself, on the loopback of a container that does nothing else, so that the reader can wait for it.
async function create(name) {
  const a = APPS[name]
  await quiet('rm', '-f', 'bench-' + name, 'bench-net-' + name)
  await docker('run', '-d', '--name', 'bench-net-' + name, '--network', 'none', NODE, 'sleep', 'infinity')
  await docker('create', '--name', 'bench-' + name, '--network', 'container:bench-net-' + name, '--memory', MEMORY, '--memory-swap', MEMORY, '--cpuset-cpus', `0-${CORES - 1}`,
    ...[`bench-${name}:${a.at}`, ...a.mounts].flatMap(m => ['-v', m]), a.image)
}
const seed = (...what) => docker('run', '--rm', '--network', 'none', ...names.flatMap(n => ['-v', `bench-${n}:/${n}`]), '-v', 'bench-media:/media', '-v', 'bench-backups:/backups', '-v', here + ':/b:ro', NODE, 'node', '/b/seed.mjs', ...what)

async function prepare() {
  await clean()
  for (const v of volumes) await docker('volume', 'create', v)
  // Each program makes its own empty database first.
  await Promise.all(names.map(async n => { await create(n); await docker('start', 'bench-' + n) }))
  await sleep(30)
  await Promise.all(upstream.map(n => docker('stop', '-t', '20', 'bench-' + n)))
  console.log((await Promise.all(upstream.map(n => seed(n)))).join('\n'))
  console.log(await seed('pack'))
  console.log(await docker('run', '--rm', '--network', 'container:bench-net-slayarr', '-e', 'KEY=' + KEY, '-v', 'bench-backups:/backups', '-v', here + ':/b:ro', NODE, 'node', '/b/import.mjs'))
  await docker('stop', '-t', '20', 'bench-slayarr')
  console.log(await seed('slayarr'))
}

// One shell stays open in each container and reads the counters of the kernel, so that looking costs next to nothing.
const shells = {}
async function look(name) {
  if (!shells[name]) {
    const child = spawn('docker', ['exec', '-i', 'bench-' + name, 'sh', '-c', 'cd /sys/fs/cgroup; while read x; do cat cpu.stat memory.stat; echo current $(cat memory.current); echo end; done'], {stdio: ['pipe', 'pipe', 'inherit']})
    shells[name] = {child, lines: readline.createInterface({input: child.stdout})[Symbol.asyncIterator]()}
    await look(name)
  }
  const {child, lines} = shells[name], v = {}
  child.stdin.write('\n')
  for (;;) {
    const l = await lines.next()
    if (l.done) throw Error(name + ' stopped')
    if (l.value === 'end') break
    const [k, n] = l.value.split(' ')
    v[k] = Number(n)
  }
  // What docker stats shows: everything but the file cache that can go at any time.
  return {cpu: v.usage_usec / 1000, used: (v.current - v.inactive_file) / 2 ** 20, own: v.anon / 2 ** 20, at: Date.now()}
}
const between = (a, b) => b.cpu - a.cpu

async function reader(name, key) {
  const child = spawn('docker', ['run', '--rm', '-i', '--network', 'container:bench-net-' + name, '--cpuset-cpus', `${CORES}-${CORES + 3}`, '-v', 'bench-backups:/backups:ro', '-v', here + ':/b:ro', NODE, 'node', '/b/client.mjs', name, key], {stdio: ['pipe', 'pipe', 'inherit']})
  const lines = readline.createInterface({input: child.stdout})[Symbol.asyncIterator]()
  return {next: async () => { const l = await lines.next(); if (l.done) throw Error(name + ': the reader stopped'); return JSON.parse(l.value) }, go: () => child.stdin.write('\n')}
}
async function secret(name) {
  if (name === 'slayarr') return KEY
  const at = `bench-${name}:/x:ro`
  if (name === 'seerr') return JSON.parse(await docker('run', '--rm', '--network', 'none', '-v', at, NODE, 'cat', '/x/settings.json')).main.apiKey
  return (await docker('run', '--rm', '--network', 'none', '-v', at, NODE, 'cat', '/x/config.xml')).match(/<ApiKey>(.*)<\/ApiKey>/)[1]
}
// The same calculation every time, on the cores of the programs. It takes longer while the computer is busy with something else.
const SUM = 'let best=1e9;for(let r=0;r<5;r++){const t=performance.now();let x=1;for(let i=0;i<1.5e8;i++)x=Math.imul(x,1103515245)+12345|0;best=Math.min(best,performance.now()-t+(x&0))}console.log(best)'
const yardstick = async () => Number(await docker('exec', 'bench-yardstick', 'node', '-e', SUM))
let usual = 0
async function calm() {
  let now
  for (let n = 0; n < 15; n++) {
    now = await yardstick()
    usual = usual ? Math.min(usual, now) : now
    if (now <= usual * 1.15) break
    await sleep(2)
  }
  return now
}
// How many cores the whole computer is using, with the benchmark itself.
const busy = () => os.cpus().reduce((n, c) => ({idle: n.idle + c.times.idle, all: n.all + Object.values(c.times).reduce((a, b) => a + b)}), {idle: 0, all: 0})
const cores = (a, b) => (1 - (b.idle - a.idle) / (b.all - a.all)) * os.cpus().length

async function round(order) {
  const out = {}, readers = {}
  // One program starts at a time. Then all of them rest together, and are read one at a time.
  for (const name of names) {
    await create(name)
    const r = readers[name] = await reader(name, await secret(name))
    await r.next()
    await docker('start', 'bench-' + name)
    const {ready} = await r.next()
    const started = Date.parse(await docker('inspect', '-f', '{{.State.StartedAt}}', 'bench-' + name))
    out[name] = {start: (ready - started) / 1000}
  }
  await sleep(20)
  const before = Object.fromEntries(await Promise.all(names.map(async n => [n, await look(n)])))
  await sleep(IDLE)
  await Promise.all(names.map(async n => {
    const now = await look(n)
    Object.assign(out[n], {idleMemory: now.used, idleOwn: now.own, idleCpu: between(before[n], now) / (now.at - before[n].at) * 100})
  }))
  for (const name of order) {
    const r = readers[name], speed = [await calm()]
    r.go()
    await r.next()
    const host = busy(), from = await look(name)
    r.go()
    const parts = {}
    let to = from, reads
    for (;;) {
      const said = await r.next()
      if (said.done) { reads = said.reads; break }
      const now = await look(name)
      parts[said.part] = between(to, now)
      to = now
      r.go()
    }
    const used = cores(host, busy()), own = (to.cpu - from.cpu) / (to.at - from.at)
    speed.push(await yardstick())
    r.go()
    Object.assign(out[name], {yardstick: speed, coresOfComputer: used, coresOfProgram: own, cpu: between(from, to), parts, busyMemory: to.used, busyOwn: to.own, reads})
  }
  for (const n of names) { shells[n].child.stdin.end(); delete shells[n] }
  await Promise.all(names.map(n => docker('stop', '-t', '20', 'bench-' + n)))
  return out
}
async function measure(rounds) {
  const all = []
  await quiet('rm', '-f', 'bench-yardstick')
  await docker('run', '-d', '--name', 'bench-yardstick', '--network', 'none', '--cpuset-cpus', `0-${CORES - 1}`, NODE, 'sleep', 'infinity')
  for (let n = 0; n < 8; n++) { const t = await yardstick(); usual = usual ? Math.min(usual, t) : t }
  // Every second round goes the other way around, so that nobody always comes last.
  for (let n = 0; n < rounds; n++) { all.push(await round(n % 2 ? [...names].reverse() : names)); console.log(`Round ${n + 1} of ${rounds} done`) }
  const facts = {date: new Date().toISOString().slice(0, 10), rounds, cores: CORES, memory: MEMORY, processor: os.cpus()[0].model, yardstick: usual, host: await docker('info', '--format', '{{.NCPU}} CPUs, {{.MemTotal}} bytes, {{.OperatingSystem}}, Docker {{.ServerVersion}}'), apps: {}}
  for (const name of names) {
    const a = APPS[name]
    const sizes = await docker('run', '--rm', '--network', 'none', '-v', `bench-${name}:/x:ro`, NODE, 'stat', '-c', '%s', ...a.files.map(f => '/x/' + f))
    const [{Id: id, Config: config}] = JSON.parse(await docker('image', 'inspect', a.image))
    const version = config.Labels?.['org.opencontainers.image.version'] ?? fs.readFileSync(path.join(here, '../Cargo.toml'), 'utf8').match(/^version *= *"(.*)"/m)[1]
    // Everything in the image, unpacked, as it lies on the disk. The volumes are empty.
    const software = parseInt(await docker('run', '--rm', '--network', 'none', '--entrypoint', 'sh', a.image, '-c', 'du -sxk / 2>/dev/null; true')) / 1024
    facts.apps[name] = {image: a.image, id, version, software, database: sizes.split('\n').reduce((n, s) => n + Number(s), 0) / 2 ** 20}
  }
  fs.writeFileSync(path.join(here, 'results.json'), JSON.stringify({facts, rounds: all}, (k, v) => typeof v === 'number' ? Math.round(v * 1000) / 1000 : v, 1) + '\n')
}
const [what, n] = process.argv.slice(2)
if (what === 'clean') await clean()
else {
  if (what !== 'measure') await prepare()
  if (what !== 'prepare') await measure(Number(n) || 3)
}
