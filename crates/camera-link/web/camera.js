import * as probe from './probe.js'
const $ = id => document.getElementById(id), { wait } = probe
const video = $('picture')

// ------------------------------------------------------------------ words on the screen
let next = null, second = null
function show(now, about = '', { go, other, bar, record = false } = {}) {
  $('pair').hidden = true
  $('work').hidden = false
  if ($('now').textContent !== now) $('now').textContent = now
  if ($('about').textContent !== about) $('about').textContent = about
  $('about').hidden = !about
  $('mark').hidden = !record
  document.body.classList.toggle('recording', record)
  $('bar').hidden = bar === undefined
  if (bar !== undefined) $('bar').value = bar
  for (const [id, a] of [['go', go], ['other', other]]) { $(id).hidden = !a; if (a) { $(id).textContent = a[0]; $(id).disabled = false } }
  next = go?.[1]; second = other?.[1]
}
async function press(button, job) {
  button.disabled = true
  try { await job?.() } catch (e) { problem(e.message) }
  button.disabled = false
}
$('go').onclick = () => press($('go'), next)
$('other').onclick = () => press($('other'), second)
function problem(text) { $('problem').textContent = text || ''; $('problem').hidden = !text }

function rows(list) {
  $('rows').replaceChildren()
  const words = { note: 'Note', bad: 'Problem' }
  let section, group
  for (const r of list || []) {
    if (r.group !== group) {
      section = document.createElement('section')
      const h = document.createElement('h2'); h.textContent = group = r.group
      section.append(h, document.createElement('dl')); $('rows').append(section)
    }
    const row = document.createElement('div'), dt = document.createElement('dt'), dd = document.createElement('dd')
    row.className = r.mark; dt.textContent = r.label; dd.textContent = r.value; if (words[r.mark]) dd.dataset.word = words[r.mark]
    row.append(dt, dd); section.lastChild.append(row)
  }
}

// ------------------------------------------------------------------ storage on this device
class Stored extends Error {}
const worker = new Worker('store.js'), turns = new Map()
let turn = 0
worker.onmessage = ({ data }) => {
  const t = turns.get(data.turn); turns.delete(data.turn)
  data.error ? t.reject(new Stored(data.error)) : t.resolve(data.value)
}
worker.onerror = () => { for (const t of turns.values()) t.reject(new Stored('Storage stopped working.')); turns.clear() }
const store = (job, data = {}, move = []) => new Promise((resolve, reject) => {
  turns.set(++turn, { resolve, reject }); worker.postMessage({ job, turn, ...data }, move)
})

// One tab at a time on this device. A second one could send a recording that the first is still writing.
const alone = () => new Promise((ready, failed) => {
  const told = setTimeout(show, 500, 'Open in another tab', 'This page is already open in another tab on this device. Close that tab and this one continues by itself. If you find no other tab, close this one too and open the page again.')
  navigator.locks.request('recordings', () => { clearTimeout(told); ready(); return new Promise(() => {}) }).catch(failed)
})

// What is kept here, with a way to save it that does not need the PC.
const copies = new Map(), confirmed = new Set()
// Recordings that could not be sent and that the person left here for now. They do not stand in the way of a new test.
const left = new Set()
const unsent = takes => takes.filter(t => t.pieces.length && !t.sent && !left.has(t.id)).at(-1)
// Pieces that are here and that the copy lacks, because the browser cannot read them now.
const unread = t => t.files - (copies.get(t.id)?.files || 0)
async function held() {
  const takes = await store('list'), lines = []
  for (const t of takes) {
    t.sent ||= confirmed.has(t.list)
    if (!t.files) continue
    const type = t.about?.phone?.recording?.asked?.type || '', from = new Date(t.about?.started || 0)
    if (unread(t)) {
      const files = await store('files', { id: t.id }), all = new Blob(files, { type: type.split(';')[0] })
      copies.set(t.id, { url: URL.createObjectURL(all), size: all.size, files: files.length })
    }
    const { url, size } = copies.get(t.id), sent = !t.pieces.length ? 'cannot be sent' : !t.sent ? 'not sent yet' : t.pieces.length < made(t) ? 'partly sent' : 'sent'
    const line = document.createElement('p'), copy = document.createElement('a')
    copy.href = url; copy.textContent = 'Save a copy'
    copy.download = `LogicCut ${from.toLocaleString('sv').replaceAll(':', '-')}.${type.includes('mp4') ? 'mp4' : 'webm'}`
    line.append(`Recording from ${from.toLocaleTimeString([], { timeStyle: 'short' })}, ${(size / 1e6).toFixed(1)} MB, ${sent}${unread(t) ? `, ${unread(t)} of ${t.files} pieces cannot be read now` : ''}`)
    if (size) line.append(copy)
    lines.push(line)
  }
  $('held').replaceChildren(...lines); $('held').hidden = !lines.length
  return takes
}
const weight = t => t.pieces.reduce((n, p) => n + p.size, 0)
// How many pieces the device made. One can be gone, and then the ones after it cannot be joined.
const made = t => Math.max(t.files, t.pieces.length, t.end?.phone?.recording?.pieces || 0)

// ------------------------------------------------------------------ talking to the PC
class Refused extends Error { constructor(status, text) { super(text); this.status = status } }
class Away extends Error {}
async function ask(path, options = {}) {
  // Wi-Fi can go away without a word. Give up after a while, so that sending can start again.
  const signal = AbortSignal.timeout?.(options.method === 'PUT' ? 180000 : 30000)
  let r, body
  try { r = await fetch(path, { cache: 'no-store', signal, ...options }); body = await r.json() } catch { if (!r || r.ok) throw new Away('The PC did not answer.') }
  if (!r.ok) throw new Refused(r.status, body?.error || 'The PC did not accept this.')
  return body
}
const send = (path, value) => ask(path, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(value) })

let hello, me, socket, retry = 1000, stage = { stage: 'waiting' }
const link = { secure: location.protocol === 'https:', worked: false, ms: 0 }
let pong
function tell(message) { if (socket?.readyState === 1) { socket.send(JSON.stringify(message)); return true } return false }
function at(name, extra = {}) { stage = { type: 'stage', stage: name, ...extra }; tell(stage) }
function online(yes, text) { $('dot').classList.toggle('on', yes); $('link').textContent = text }

function connect() {
  if (!me || socket?.readyState < 2) return
  online(false, 'Connecting')
  const s = socket = new WebSocket(`wss://${location.host}/api/live`)
  s.onopen = async () => {
    retry = 1000; online(true, 'Connected'); tell(stage.type ? stage : { type: 'stage', stage: 'waiting' })
    if (stream) offer()
    const times = []
    for (let i = 0; i < 5; i++) {
      const began = performance.now(), back = new Promise(r => { pong = r })
      tell({ type: 'ping', t: began })
      if (await Promise.race([back, wait(2000)]) !== began) break
      times.push(performance.now() - began)
    }
    if (times.length) { link.worked = true; link.ms = times.sort((a, b) => a - b)[times.length >> 1] }
  }
  s.onmessage = ({ data }) => {
    if (s !== socket) return
    const m = JSON.parse(data)
    if (m.type === 'pong') pong?.(m.t)
    if (m.type === 'signal') heard(m.data)
    if (m.type === 'result') results.get(m.take)?.()
    if (m.type === 'you') { Object.assign(me, m); named() }
  }
  s.onclose = async e => {
    if (s !== socket) return
    online(false, 'Reconnecting')
    // The PC may have removed this device. Ask, rather than guess.
    if (e.code === 4001 || e.code === 1006) {
      try { await ask('/api/me') } catch (x) { if (x.status === 401) return unpaired(GONE) }
    }
    setTimeout(connect, retry); retry = Math.min(retry * 1.7, 8000)
  }
}

// ------------------------------------------------------------------ pairing
function named() { $('who').hidden = false; $('name').textContent = me.name; $('role').textContent = me.role }
function guessName() {
  const a = navigator.userAgent
  return /iphone/i.test(a) ? 'iPhone' : /ipad/i.test(a) || (/macintosh/i.test(a) && navigator.maxTouchPoints > 1) ? 'iPad' : /android/i.test(a) ? 'Android phone' : 'Camera'
}
const GONE = 'The PC no longer knows this device. Pair it again to continue.'
function unpaired(reason, code = '') {
  me = null; socket?.close(); socket = null; call?.close(); call = null
  // A recording goes on and is saved here. The form comes after it.
  if (testing) return online(false, 'Not paired')
  flow++; stopCamera(); held().catch(() => {})
  $('who').hidden = $('work').hidden = true; $('pair').hidden = false; rows()
  if (code) $('code').value = code
  problem(reason)
  if (!code) $('code').focus()
}
$('pairForm').onsubmit = async e => {
  e.preventDefault()
  const button = $('pairForm').querySelector('button'); button.disabled = true; problem()
  try {
    me = await send('/api/pair', { code: $('code').value, name: $('newName').value, role: $('newRole').value })
    $('code').value = ''; home()
  } catch (x) { problem(x instanceof Refused ? x.message : 'The PC did not answer. Check that both are on the same Wi-Fi.') }
  button.disabled = false
}

async function start() {
  const code = location.hash.slice(1)
  if (code) history.replaceState(null, '', location.pathname) // Keep the code out of the history.
  show('Connecting')
  if (!window.isSecureContext) return show('This connection is not secure', 'Finish the certificate setup from the PC, then open this page again.')
  if (!navigator.locks) return show('This browser is too old for the test', 'Update this device, then open this page again.')
  await alone()
  show('Connecting'); held().catch(() => {})
  for (;;) try { hello = await ask('/api/hello'); break } catch { show('Looking for the PC', 'Check that the camera test is open on the PC and that both are on the same network.'); await wait(3000) }
  $('newRole').replaceChildren(...hello.roles.map(r => new Option(r))); $('newName').value = guessName()
  try { me = await ask('/api/me') } catch (x) { if (x.status !== 401) return show('The PC did not answer', x.message, { go: ['Try again', () => location.reload()] }) }
  if (!me) {
    const kept = await store('list').catch(() => [])
    // The PC's name stays the same when its address changes, so what is saved there is not stranded.
    if (!kept.length && hello.camera !== location.origin && location.hostname !== new URL(hello.camera).hostname) try {
      const same = await fetch(hello.camera + '/api/hello', { credentials: 'omit', signal: AbortSignal.timeout(2500) })
      if ((await same.json()).label === hello.label) return location.replace(hello.camera + '/' + (code ? '#' + code : ''))
    } catch {}
    return unpaired('', code)
  }
  return home()
}

// What this device should do now, worked out from what is stored on it.
async function home() {
  if (!me) return unpaired(GONE)
  const mine = ++flow
  stopCamera(); problem(); named(); connect()
  let takes
  try { takes = await held() } catch (e) { return show('This browser cannot open its storage', `Recordings on this device may still be there. (${e.message})`, { go: ['Try again', () => location.reload()] }) }
  const empty = takes.filter(t => !t.files)
  for (const t of empty) await store('remove', { id: t.id }).catch(() => {})
  const waiting = unsent(takes)
  if (waiting) return deliver(waiting, true)
  const last = takes.filter(t => t.files).at(-1)
  if (last) {
    const have = await onPc(last)
    if (mine !== flow) return
    if (have) return finished(last, have)
    at('waiting'); rows()
    const why = unread(last) ? 'This browser cannot read all of it now. Reload this page to try again before you save a copy or remove it.'
      : !last.pieces.length ? 'It cannot be sent, because its first piece or the list of its pieces is missing. Save a copy holds everything that is still here. Check that it plays before you remove it.'
      : last.sent ? 'It was sent to the PC before, but the PC does not confirm that it still has it. Look in the results folder, or choose Save a copy, before you remove it.'
      : 'It could not be sent to the PC. Reload this page to try again, or choose Save a copy before you remove it.'
    return show('An earlier recording is still here', why, { go: ['Test this camera', ready], other: ['Remove it', () => removal(last.id)] })
  }
  ready()
  if (empty.length) problem('The last recording stopped before its first piece was saved, so nothing of it could be kept.')
}

// ------------------------------------------------------------------ camera
let stream, wake = null, wakeLost = 0, wakeOffered = 'wakeLock' in navigator, events = [], clock = 0, recording = false, testing = false
function ready() {
  rows(); at('waiting')
  const safari = /iphone|ipad|macintosh/i.test(navigator.userAgent) && navigator.maxTouchPoints > 1 && navigator.userAgent.match(/Version\/(\d+)\.(\d+)/)
  const old = safari && +safari[1] * 100 + +safari[2] < 2703 ? ' Update this device to version 27.3 or later first if you can. Earlier versions can drop frames in recordings.' : ''
  show('Ready to test this camera', `It takes about two minutes and records ${hello.seconds} seconds. Hold the device sideways and plug it in if you can.${old}`, { go: ['Open the camera', open] })
}
function stopCamera() {
  stream?.getTracks().forEach(t => { t.onended = t.onmute = null; t.stop() })
  stream = null; video.srcObject = null; document.body.classList.add('no-picture'); $('lensRow').hidden = true
  call?.close(); call = null; wake?.release().catch(() => {}); wake = null
}
async function awake() {
  if (!wakeOffered || wake || document.hidden) return
  try { const w = wake = await navigator.wakeLock.request('screen'); w.onrelease = () => { if (wake === w) { wake = null; if (recording) wakeLost++ } } } catch {}
}
function happened(what) {
  if (!testing) return
  events.push({ at: clock ? (performance.now() - clock) / 1000 : null, what })
  if (recording) problem(`${what}. Part of the recording may be missing.`)
}
const hid = () => happened('The page was hidden or the screen locked')
const paused = t => happened(`The ${t.kind === 'video' ? 'camera' : 'microphone'} was paused by the system`)
let away = document.hidden
document.addEventListener('visibilitychange', () => {
  // A device can lock so fast that only the return is told.
  if (document.hidden || !away) hid()
  away = document.hidden
  if (!away) { awake(); connect() }
})

async function open(deviceId) {
  problem()
  stream?.getTracks().forEach(t => { t.onended = t.onmute = null; t.stop() })
  const pick = typeof deviceId === 'string' ? { deviceId: { exact: deviceId } } : { facingMode: { ideal: 'environment' } }
  try {
    stream = await navigator.mediaDevices.getUserMedia({ video: { ...pick, ...probe.wish(probe.SIZES[0]) }, audio: { ...probe.untouched, channelCount: { ideal: 2 } } })
  } catch (e) {
    stream = null; at('problem', { text: 'The camera did not open' })
    const no = e.name === 'NotAllowedError'
    return show(no ? 'The camera is blocked' : 'The camera did not open',
      no ? 'Allow the camera and microphone for this page in the browser’s site settings, then try again.' : `Close other apps that use the camera, then try again. (${e.name})`, { go: ['Try again', () => open()] })
  }
  const [track] = stream.getVideoTracks()
  for (const t of stream.getTracks()) {
    t.onended = () => happened(`The ${t.kind === 'video' ? 'camera' : 'microphone'} stopped`)
    t.onmute = () => paused(t)
  }
  video.srcObject = stream; document.body.classList.remove('no-picture')
  await video.play().catch(() => {})
  awake()
  const cameras = (await navigator.mediaDevices.enumerateDevices()).filter(d => d.kind === 'videoinput')
  $('lens').replaceChildren(...cameras.map((c, i) => new Option(c.label || `Camera ${i + 1}`, c.deviceId, false, c.deviceId === track.getSettings().deviceId)))
  $('lensRow').hidden = cameras.length < 2
  at('ready'); offer()
  show('Check the picture', 'Point the camera at something that moves. Keep this page open and the screen on until the test is done.', { go: ['Start test', test] })
}
$('lens').onchange = () => open($('lens').value)

// ------------------------------------------------------------------ live picture on the PC
// The PC page answers. The picture is scaled for sending only, never at the camera, so the recording keeps its size.
let call = null, callNumber = 0
async function offer() {
  if (!stream || socket?.readyState !== 1) return
  call?.close()
  const c = call = new RTCPeerConnection({ iceServers: [] }), number = ++callNumber
  c.onicecandidate = e => { if (e.candidate) tell({ type: 'signal', data: { ice: e.candidate.toJSON(), call: number } }) }
  c.addTransceiver(stream.getVideoTracks()[0], { direction: 'sendonly', streams: [stream] })
  await c.setLocalDescription(await c.createOffer())
  if (c === call) { tell({ type: 'signal', data: { sdp: { type: 'offer', sdp: c.localDescription.sdp }, call: number } }); scale() }
}
async function scale() {
  const sender = call?.getSenders()[0], p = sender?.getParameters()
  if (!p?.encodings?.length) return
  const side = Math.min(video.videoWidth, video.videoHeight) || 720
  Object.assign(p.encodings[0], { maxBitrate: 2_500_000, maxFramerate: 30, scaleResolutionDownBy: Math.max(1, side / 720) })
  await sender.setParameters(p).catch(() => {})
}
video.onresize = scale
async function heard(d) {
  if (d.want) return offer()
  if (!call || d.call !== callNumber) return
  try {
    if (d.sdp) { await call.setRemoteDescription(d.sdp); await scale() }
    if (d.ice) await call.addIceCandidate(d.ice)
  } catch (e) { console.warn('preview', e.message) }
}

// ------------------------------------------------------------------ the test
async function test() {
  testing = true; events = []; clock = 0; wakeLost = 0; problem(); $('lensRow').hidden = $('held').hidden = true
  let take
  try { take = await steps() } catch (e) {
    at('problem', { text: e.message })
    return show('The test stopped', e.message, { go: ['Try again', home] })
  } finally { testing = recording = false }
  stopCamera()
  await deliver(take)
}
async function steps() {
  const [track] = stream.getVideoTracks(), [mic] = stream.getAudioTracks()
  const can = track.getCapabilities?.() || {}
  const phone = {
    browser: await probe.describe(), secureContext: isSecureContext, socket: link,
    reached: location.hostname === new URL(hello.camera).hostname ? 'name' : 'address',
    camera: { label: track.label, offered: { width: can.width?.max || 0, height: can.height?.max || 0, fps: can.frameRate?.max || 0 } },
    cameras: [...$('lens').options].map(o => o.text),
    sound: { asked: probe.untouched, reported: mic ? mic.getSettings() : {} },
    wakeLock: { offered: wakeOffered, held: false, lost: 0 }, storage: { works: false, persisted: false, quota: 0 }, events,
  }
  for (const k of ['deviceId', 'groupId']) delete phone.sound.reported[k]

  try {
    phone.storage.persisted = !!await navigator.storage.persist?.()
    phone.storage.quota = (await navigator.storage.estimate?.())?.quota || 0
    phone.storage.writeMbps = (await store('test')).mbps
    phone.storage.works = true
  } catch (e) {
    throw Error('This browser cannot keep files, so a recording would not be safe. Leave Private Browsing and check for free space. ' + e.message)
  }

  const part = (name, title) => (i, n, text) => { at(name, { done: i, total: n }); show(title, text, { bar: i / n }) }
  phone.modes = await probe.sizes(track, video, part('sizes', 'Checking picture sizes'))
  const chosen = probe.best(phone.modes) || { width: video.videoWidth, height: video.videoHeight, fps: 30 }
  await probe.apply(track, probe.wish(chosen))
  phone.controls = await probe.controls(track)
  await probe.apply(track, probe.wish(chosen))
  await probe.delivered(video, 300)
  phone.formats = await probe.formats(stream, chosen, part('formats', 'Trying recording formats'))
  const type = phone.formats.find(f => f.recorded)?.type
  if (!type) throw Error('This browser could not record any video format.')

  await awake()
  phone.wakeLock.held = !!wake
  const id = await record(type, chosen, phone)
  phone.wakeLock.lost = wakeLost
  // Saved with the pieces, so that a refresh during sending loses nothing. A full device can still send from memory.
  const end = { phone, interrupted: phone.recording.cut }
  await store('end', { id, end }).catch(() => {})
  return { ...(await store('list')).find(t => t.id === id), end }
}

const PIECE = 8 << 20
async function record(type, asked, phone) {
  const id = [...crypto.getRandomValues(new Uint8Array(16))].map(b => b.toString(16).padStart(2, '0')).join('')
  const bits = probe.bitsFor(asked), seconds = hello.seconds
  phone.recording = { asked: { ...asked, seconds, bitsPerSecond: bits, type }, pieces: 0, slowestSaveMs: 0, longestWait: 0, cut: false }
  await store('begin', { id, about: { started: Date.now(), phone } })
  const r = new MediaRecorder(stream, { mimeType: type, videoBitsPerSecond: bits, videoKeyFrameIntervalDuration: 2000, audioBitsPerSecond: 192000 })
  let saving = Promise.resolve(), failed = null, n = 0
  const ended = new Promise(done => {
    r.onstop = done
    r.onerror = e => { failed = e.error || Error('The recorder stopped.'); setTimeout(done, 500) }
  })
  r.ondataavailable = e => {
    if (!e.data.size) return
    saving = saving.then(async () => {
      // A browser may hold back data and hand over a lot at once. The PC takes pieces of limited size.
      for (let from = 0; from < e.data.size && !failed; from += PIECE) {
        const bytes = await e.data.slice(from, from + PIECE).arrayBuffer()
        phone.recording.slowestSaveMs = Math.max(phone.recording.slowestSaveMs, await store('add', { id, n: ++n, bytes }, [bytes]))
        phone.recording.pieces = n
      }
      const now = performance.now()
      phone.recording.longestWait = Math.max(phone.recording.longestWait, (now - lastSaved) / 1000); lastSaved = now
    }).catch(x => { failed = x; if (r.state !== 'inactive') r.stop() })
  }
  // The browser may still wait for a key frame, so the real time between pieces is measured.
  let lastSaved = performance.now()
  r.start(1000)
  recording = true; clock = performance.now()
  // What began before the recording is not told again.
  if (document.hidden) hid()
  stream.getTracks().filter(t => t.muted).forEach(paused)
  let last = -1, whole = false
  while (r.state === 'recording') {
    const t = (performance.now() - clock) / 1000, s = Math.min(seconds, Math.floor(t))
    if (s !== last) { last = s; at('recording', { done: s, total: seconds }); show(`Recording ${s} of ${seconds} s`, `Asked for ${asked.width} × ${asked.height}. The PC will measure what the file really holds.`, { bar: s / seconds, record: true }) }
    if (t >= seconds) { whole = true; r.stop() }
    await wait(100)
  }
  phone.recording.seconds = (performance.now() - clock) / 1000
  await probe.within(ended, 20000, 'The browser did not finish the recording.').catch(x => { failed ??= x })
  await saving
  phone.recording.cut = !whole || !!failed
  if (!phone.recording.pieces) throw failed || Error('The recording stopped before any of it was saved.')
  if (failed) events.push({ at: phone.recording.seconds, what: failed.message })
  return id
}

// ------------------------------------------------------------------ sending
const results = new Map()
// Counts up whenever something new begins, so that sending which still waits for the PC knows it is over.
let flow = 0
// The number the PC knows a recording by. It stands for this pairing and for exactly these pieces,
// so the PC can never take a part of a recording for the whole.
async function sendAs(take) {
  const b = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(`${me.id} ${take.id} ${take.list}`))
  return [...new Uint8Array(b)].slice(0, 16).map(x => x.toString(16).padStart(2, '0')).join('')
}
// What the PC says now, not what this device remembers.
async function onPc(take) {
  const have = me && await ask('/api/takes/' + await sendAs(take)).catch(() => null)
  return have?.stage === 'done' && have.list === take.list ? have : null
}
// Recordings belong to the address this page was opened from.
const patience = () => 'The recording is safe on this device. ' + (/^[\d.]+$/.test(location.hostname)
  ? `Sending continues by itself if the PC still has the address ${location.hostname}. If that address changed, this page cannot find the PC again. Then choose Save a copy before you close it.`
  : 'Sending continues by itself when the PC answers. If it never does, choose Save a copy.')

async function deliver(take, earlier = false) {
  const mine = ++flow, { id, pieces, end } = take, total = pieces.length
  const title = earlier ? 'Sending an earlier recording' : 'Sending to the PC'
  let failures = 0, rounds = 0
  await held().catch(() => {}); awake()
  while (mine === flow) try {
    if (!me) return unpaired('The PC no longer knows this device. The recording is still here. Pair again to send it.')
    const to = '/api/takes/' + await sendAs(take)
    let have = await send(to, {})
    if (have.stage === 'receiving' || have.stage === 'failed') {
      const there = new Map(have.pieces.map(p => [p.n, p.sha256]))
      for (const p of pieces) {
        if (mine !== flow) return
        at('sending', { done: p.n - 1, total }); show(title, `${(weight(take) / 1e6).toFixed(0)} MB. It is also kept on this device.`, { bar: (p.n - 1) / total })
        if (there.get(p.n) === p.sha256) continue
        const body = await store('read', { id, n: p.n })
        await ask(`${to}/pieces/${p.n}`, { method: 'PUT', body, headers: { 'x-sha256': p.sha256, 'content-type': 'application/octet-stream' } })
        failures = 0; problem()
      }
      have = await send(`${to}/finish`, { pieces: pieces.map(p => p.sha256), interrupted: !end || !!end.interrupted, phone: end?.phone || { ...take.about?.phone, note: 'The page closed during the recording.' } })
    }
    at('checking'); show('The PC is checking the recording', 'It plays the whole file, then a copy with the end missing. This can take a minute.')
    while (have.stage === 'checking') {
      await Promise.race([new Promise(r => results.set(have.id, r)), wait(4000)])
      have = await ask(to)
    }
    if (mine !== flow) return
    // A piece went bad on the PC after it arrived. Send that one again.
    if (have.stage === 'receiving' && ++rounds < 4) continue
    if (have.stage !== 'done' || have.list !== take.list) {
      const why = end?.phone?.events?.at(-1)?.what
      throw new Refused(409, (why ? why.replace(/\.$/, '') + '. ' : '') + (have.error || 'The PC has other pieces than this device.'))
    }
    confirmed.add(take.list)
    await store('sent', { id, list: take.list }).catch(() => {}) // Only a note. The PC is asked again before anything is removed.
    const next = unsent(await held().catch(() => []))
    return next ? deliver(next, true) : finished(take, have)
  } catch (e) {
    if (mine !== flow) return
    if (e.status === 401) return unpaired('The PC no longer knows this device. The recording is still here. Pair again to send it.')
    failures++
    at('problem', { text: e.message })
    // No answer, or a damaged or interrupted piece, is worth another try. Anything else is for the person.
    if (e instanceof Away || [408, 422, 400].includes(e.status) && failures < 6) {
      show('Waiting for the PC', patience())
      await wait(Math.min(1000 * failures, 8000))
      continue
    }
    problem(e.message)
    return show(e instanceof Refused ? 'The recording was not accepted' : 'The recording could not be sent', 'It is still on this device.', { go: ['Send again', () => e instanceof Stored ? home() : deliver(take, earlier)], other: ['Leave it here', () => { left.add(id); return home() }] })
  }
}

function finished(take, have) {
  at('done'); wake?.release().catch(() => {}); wake = null
  // The PC decides. Nothing here may sound surer than its answer.
  const { complete, why } = have.report
  const said = complete === 'yes' ? 'The PC has the whole recording and saved this report.'
    : complete === 'no' ? `The recording is not complete. ${why} The PC has what this device could send.`
    : `This may not be the whole recording. ${why || ''} Play the file on the PC to be sure.`
  show('Test finished', said + ' The copy on this device stays until you remove it.', { go: ['Test again', ready], other: ['Remove the copy from this device', () => removal(take.id)] })
  rows(have.report.rows)
}
async function removal(id) {
  const take = (await held()).find(t => t.id === id)
  if (!take) return home()
  const all = made(take), there = await onPc(take)
  show('Remove the recording from this device?', !there ? `The PC did not confirm that it has this recording${take.sent ? ' now, but it was sent there before' : ''}. It will be gone from this device.`
    : take.pieces.length < all ? `The PC has ${take.pieces.length} of ${all} pieces. The rest will be gone.` : 'The PC has everything this device saved, and checked it.', {
    go: ['Keep it', home],
    other: ['Remove', async () => { await store('remove', { id }); URL.revokeObjectURL(copies.get(id)?.url); copies.delete(id); await home() }],
  })
}

window.addEventListener('beforeunload', e => { if (recording) e.preventDefault() })
start().catch(e => show('This page stopped', e.message, { go: ['Try again', () => location.reload()] }))
