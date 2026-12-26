// Keeps recordings on this device. Each piece is written and flushed before it is listed,
// so everything on the list is safe after a crash.
//   takes/<id>/about.json, list.jsonl, 000001.piece ..., end.json, sent.json
const FULL = 'This device ran out of room.'
const hex = b => [...new Uint8Array(b)].map(x => x.toString(16).padStart(2, '0')).join('')
const piece = n => String(n).padStart(6, '0') + '.piece'
const folder = async (id, create = false) => (await (await navigator.storage.getDirectory()).getDirectoryHandle('takes', { create: true })).getDirectoryHandle(id, { create })

async function write(dir, name, bytes, add = false) {
  const h = await (await dir.getFileHandle(name, { create: true })).createSyncAccessHandle()
  try {
    // Some older Safari versions return promises here. Waiting is harmless elsewhere.
    const at = add ? await h.getSize() : 0
    if (!add) await h.truncate(0)
    if (await h.write(bytes, { at }) !== bytes.byteLength) throw Error(FULL)
    await h.flush()
  } finally { await h.close() }
}
const text = v => new TextEncoder().encode(JSON.stringify(v))
async function read(dir, name) { try { return await (await dir.getFileHandle(name)).getFile() } catch { return null } }
async function json(dir, name) { try { return JSON.parse(await (await read(dir, name)).text()) } catch { return null } }

// Every piece here that holds anything, also those after a lost one: a copy must not hold less than this device.
// One that cannot be read now is null. It counts too, because only what is surely empty may be cleared away.
// The others are handles, not contents, so a large recording does not fill the memory.
async function kept(dir) {
  const names = []
  for await (const name of dir.keys()) if (name.endsWith('.piece')) names.push(name)
  return (await Promise.all(names.sort().map(name => read(dir, name)))).filter(file => !file || file.size)
}
async function pieces(dir) {
  const list = []
  const lines = await read(dir, 'list.jsonl')
  for (const line of lines ? (await lines.text()).split('\n') : []) {
    let p
    try { p = JSON.parse(line) } catch { continue } // The last line can be half written.
    const file = p.n === list.length + 1 && await read(dir, piece(p.n))
    if (!file || file.size !== p.size) break // Only an unbroken run from the start is usable.
    list.push(p)
  }
  return list
}

const jobs = {
  async test() {
    const dir = await folder('test', true), bytes = new Uint8Array(4 << 20).fill(7), began = performance.now()
    try {
      await write(dir, 'x', bytes)
      if ((await read(dir, 'x'))?.size !== bytes.length) throw Error('A test file did not read back.')
      return { mbps: bytes.length * 8 / 1000 / (performance.now() - began) }
    } finally { await jobs.remove({ id: 'test' }).catch(() => {}) }
  },
  async begin({ id, about }) { await write(await folder(id, true), 'about.json', text(about)) },
  async add({ id, n, bytes }) {
    const dir = await folder(id), sha256 = hex(await crypto.subtle.digest('SHA-256', bytes)), began = performance.now()
    try {
      await write(dir, piece(n), new Uint8Array(bytes))
      await write(dir, 'list.jsonl', new TextEncoder().encode(JSON.stringify({ n, size: bytes.byteLength, sha256 }) + '\n'), true)
    } catch (e) { await dir.removeEntry(piece(n)).catch(() => {}); throw e }
    return performance.now() - began
  },
  async end({ id, end }) { await write(await folder(id), 'end.json', text(end)) },
  async sent({ id, list }) { await write(await folder(id), 'sent.json', text({ list })) },
  async list() {
    const found = [], all = await (await navigator.storage.getDirectory()).getDirectoryHandle('takes', { create: true })
    for await (const [id, dir] of all.entries()) {
      if (!/^[0-9a-f]{32}$/.test(id)) continue
      const run = await pieces(dir)
      // Stands for exactly these pieces. The PC works it out in the same way.
      const list = hex(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(run.map(p => p.sha256).join(' '))))
      found.push({ id, list, about: await json(dir, 'about.json'), pieces: run, files: (await kept(dir)).length, end: await json(dir, 'end.json'), sent: (await json(dir, 'sent.json'))?.list === list })
    }
    return found.sort((a, b) => (a.about?.started || 0) - (b.about?.started || 0))
  },
  async read({ id, n }) {
    const file = await read(await folder(id), piece(n))
    if (!file) throw Error('A piece of the recording is missing on this device.')
    return file.arrayBuffer()
  },
  async files({ id }) { return (await kept(await folder(id))).filter(Boolean) },
  async remove({ id }) { await (await (await navigator.storage.getDirectory()).getDirectoryHandle('takes')).removeEntry(id, { recursive: true }) },
}

// One at a time, in order. The list file must never be open twice.
let line = Promise.resolve()
onmessage = ({ data }) => {
  line = line.then(async () => {
    try {
      const value = await jobs[data.job](data)
      postMessage({ turn: data.turn, value }, value instanceof ArrayBuffer ? [value] : [])
    } catch (e) { postMessage({ turn: data.turn, error: e.name === 'QuotaExceededError' ? FULL : e.message || String(e) }) }
  })
}
