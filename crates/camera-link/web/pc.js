const $ = id => document.getElementById(id)
// The key stays in this tab only, so a refresh works and nothing else on the PC can use the page.
const key = location.hash.slice(1) || sessionStorage.getItem('key') || ''
if (location.hash) { sessionStorage.setItem('key', key); history.replaceState(null, '', '/') }

let state, socket, chosen = null, step = 'setup', timer, asked, networkSeen = '', closing = false, fresh = null
const calls = new Map()

async function act(what, more = {}) {
  const r = await fetch('/pc/do', { method: 'POST', headers: { 'content-type': 'application/json', 'x-key': key }, body: JSON.stringify({ do: what, ...more }) })
  const body = await r.json().catch(() => ({}))
  if (!r.ok) throw Error(body.error || 'That did not work.')
  return body
}
const press = (id, job) => { $(id).onclick = async () => { $(id).disabled = true; warn(); try { await job() } catch (e) { warn(e.message) } $(id).disabled = false } }
let warning = ''
function warn(text = '') { warning = text; const t = text || state?.certificate.error || state?.notice || ''; $('notice').textContent = t; $('notice').hidden = !t }
function over(title, text) { for (const id of ['begin', 'desk']) $(id).hidden = true; $('over').hidden = false; $('overTitle').textContent = title; $('overText').textContent = text; $('stop').hidden = $('quit').hidden = true; $('where').textContent = ''; warn() }

function connect() {
  const s = socket = new WebSocket(`ws://${location.host}/pc/live`)
  s.onopen = () => s.send(JSON.stringify({ key }))
  s.onmessage = ({ data }) => {
    if (closing) return
    const m = JSON.parse(data)
    if (m.type === 'state') { state = m; draw() }
    if (m.type === 'paired') { chosen = fresh = m.device; clearInterval(timer); $('editing').hidden = true }
    if (m.type === 'signal') heard(m.device, m.data)
    if (m.type === 'stage') { const d = state?.devices.find(d => d.id === m.device); if (d) { d.stage = m.stage; list(); if (chosen === d.id) status(d) } }
  }
  s.onclose = e => {
    if (closing) return
    if (e.code === 4001) return over('Open the camera test again', 'This page belongs to an earlier start of the program.')
    over('The camera test is closed', 'Start it again from its file. Phones cannot reach this PC now.')
    setTimeout(retry, 1500)
  }
}
async function retry() { try { await fetch('/', { cache: 'no-store' }); location.reload() } catch { setTimeout(retry, 3000) } }

// ------------------------------------------------------------------ page
function draw() {
  $('over').hidden = true
  const on = state.sharing
  $('begin').hidden = !!on; $('desk').hidden = !on; $('stop').hidden = !on
  $('where').textContent = on ? `${on.open ? 'Sharing on' : 'Waiting for'} ${on.name}, ${on.ip}` : 'Not sharing'
  warn(warning)
  const nets = JSON.stringify(state.networks)
  if (nets !== networkSeen) {
    networkSeen = nets
    const had = $('network').value
    $('network').replaceChildren(...state.networks.map(n => new Option(`${n.name} · ${n.ip}${n.likely ? '' : ' (probably not this one)'}`, n.ip)))
    if (state.networks.some(n => n.ip === had)) $('network').value = had
    if (!state.networks.length) $('network').append(new Option('No home or office network found', ''))
  }
  $('share').disabled = !state.networks.length || !!state.certificate.error
  $('renew').hidden = !state.certificate.error
  if (!on) { asked = null; for (const id of calls.keys()) hang(id); return }
  $('label').textContent = state.certificate.label; $('fingerprint').textContent = state.certificate.fingerprint
  if (chosen !== 'add' && !state.devices.some(d => d.id === chosen)) chosen = state.devices[0]?.id || 'add'
  for (const d of state.devices) if (d.online && !calls.has(d.id)) { calls.set(d.id, {}); say(d.id, { want: true }) }
  for (const id of calls.keys()) if (!state.devices.some(d => d.id === id && d.online)) hang(id)
  list(); main()
}
function main() {
  const add = chosen === 'add', scan = add && state.sharing.open
  $('adding').hidden = !scan; $('device').hidden = add
  if (scan) { if (asked !== step + state.sharing.camera) adding() } else { clearInterval(timer); asked = null; if (!add) device() }
}
const stages = { waiting: 'Connected', ready: 'Camera open', sizes: 'Checking picture sizes', formats: 'Trying formats', recording: 'Recording', sending: 'Sending', checking: 'Checking the recording', done: 'Test finished', problem: 'Needs attention on the phone' }
function describe(d) {
  if (!d.online) return 'Not connected'
  const s = d.stage || {}, name = stages[s.stage] || 'Connected'
  if (s.stage === 'recording') return `${name} ${s.done} of ${s.total} s`
  if (s.stage === 'sending') return `${name} ${s.done} of ${s.total}`
  return s.stage === 'problem' && s.text ? s.text : name
}
function list() {
  const focus = document.activeElement?.dataset?.id
  $('devices').replaceChildren(...state.devices.map(d => {
    const li = document.createElement('li'), b = document.createElement('button'), dot = document.createElement('span'), name = document.createElement('b'), text = document.createElement('span')
    dot.className = 'dot' + (d.stage?.stage === 'recording' && d.online ? ' rec' : d.online ? ' on' : ''); text.className = 'state'
    name.textContent = d.name; text.textContent = `${d.role} · ${describe(d)}`; b.dataset.id = d.id
    b.setAttribute('aria-current', chosen === d.id); b.onclick = () => { chosen = d.id; $('editing').hidden = true; list(); main() }
    b.append(dot, name, text); li.append(b); return li
  }))
  if (focus) $('devices').querySelector(`[data-id="${focus}"]`)?.focus()
}

// ------------------------------------------------------------------ adding a phone
async function adding() {
  asked = step + state.sharing.camera; clearInterval(timer)
  for (const b of $('tabs').querySelectorAll('button')) b.dataset.step === step ? b.setAttribute('aria-current', 'step') : b.removeAttribute('aria-current')
  const setup = step === 'setup'
  $('stepTitle').textContent = setup ? 'Scan this once on each phone' : 'Scan this to pair'
  $('stepText').textContent = setup ? 'It installs a certificate from this PC, so the phone’s browser may open its camera here. The page on the phone shows each step. When both fingerprints are the same, choose They match.' : 'Use the phone’s own camera app. The code works once and lasts five minutes. If the phone warns about the certificate, go back to step 1.'
  $('typedLabel').textContent = 'Or type this address in the phone’s browser'
  $('typed').textContent = setup ? state.sharing.setup : state.sharing.camera
  $('codeRow').hidden = setup
  $('forward').textContent = setup ? 'They match' : 'New code'
  $('forward').classList.toggle('main', setup)
  try {
    const r = await act(setup ? 'setup' : 'code')
    draw2(r.qr)
    if (setup) return
    $('code').textContent = r.code.slice(0, 4) + ' ' + r.code.slice(4)
    const until = performance.now() + r.expires - r.now
    const tick = () => {
      const s = Math.max(0, Math.round((until - performance.now()) / 1000))
      $('left').textContent = s ? `Works for ${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}` : 'Expired. Choose New code.'
      $('qr').style.opacity = s ? 1 : .15
      if (!s) clearInterval(timer)
    }
    timer = setInterval(tick, 1000); tick()
  } catch (e) { warn(e.message) }
}
function draw2({ width, bits, text }) {
  const c = $('qr'), quiet = 4, all = width + quiet * 2, size = 8
  c.width = c.height = all * size; c.style.opacity = 1; c.dataset.text = text
  const g = c.getContext('2d'); g.fillStyle = '#fff'; g.fillRect(0, 0, c.width, c.height); g.fillStyle = '#000'
  for (let i = 0; i < bits.length; i++) if (bits[i] === '1') g.fillRect((i % width + quiet) * size, (Math.floor(i / width) + quiet) * size, size, size)
}
for (const b of $('tabs').querySelectorAll('button')) b.onclick = () => { step = b.dataset.step; adding() }
press('forward', async () => { step = 'code'; await adding() })
press('add', async () => { chosen = 'add'; step = state.devices.length ? 'setup' : step; list(); main() })

// ------------------------------------------------------------------ one device
function device() {
  const d = state.devices.find(d => d.id === chosen)
  if (!d) return
  $('deviceName').textContent = d.name
  if ($('editing').hidden) {
    $('editName').value = d.name; $('editSystem').value = d.system
    $('editRole').replaceChildren(...state.roles.map(r => new Option(r, r, false, r === d.role)))
    $('revoke').textContent = 'Remove this device'
    // The browser on a phone does not tell its model, so ask while the phone is at hand.
    if (fresh === d.id && !d.system) { $('editing').hidden = false; $('editSystem').focus() }
    fresh = null
  }
  const takes = state.takes.filter(t => t.device === d.id), had = $('take').value
  $('take').replaceChildren(...takes.map(t => new Option(new Date(t.started).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' }) + ({ receiving: ' (arriving)', checking: ' (checking)', failed: ' (failed)' }[t.stage] || ''), t.id)))
  // A new test comes to the front. Otherwise stay on the one being read.
  if (takes.some(t => t.id === had) && $('take').dataset.newest === takes[0].id) $('take').value = had
  $('take').dataset.newest = takes[0]?.id || ''; $('takeRow').hidden = takes.length < 2
  status(d); report()
}
function status(d) {
  $('deviceState').textContent = `${d.role} · ${describe(d)}`
  const s = d.stage || {}, counting = d.online && s.total > 0
  $('deviceBar').hidden = !counting; if (counting) $('deviceBar').value = s.done / s.total
  const video = calls.get(d.id)?.video, live = d.online && video?.videoWidth
  const screen = $('screen'), shown = screen.querySelector('video')
  if (shown !== video) shown?.remove()
  if (live && !video.isConnected) { screen.append(video); video.play().catch(() => {}) }
  $('noPicture').hidden = !!live
  // Once there is a report and no camera, the report gets the room.
  screen.hidden = !live && (!d.online || ['waiting', 'done', undefined].includes(s.stage)) && state.takes.some(t => t.device === d.id && t.stage === 'done')
  $('noPicture').textContent = !d.online ? 'This device is not connected. Open the camera page on it again.' : ['sending', 'checking', 'done'].includes(s.stage) ? 'The camera is off. The recording is being handled below.' : 'On the phone, choose Open the camera.'
}
function report() {
  const t = state.takes.find(t => t.id === $('take').value), box = $('rows'), mark = JSON.stringify(t || 0)
  if (box.dataset.mark === mark) return
  box.dataset.mark = mark; box.replaceChildren()
  if (!t) return
  if (t.stage !== 'done') { const p = document.createElement('p'); p.className = 'quiet'; p.textContent = { receiving: 'A recording is arriving. If it stops, open the camera page on the phone and it continues.', checking: 'This PC is playing the whole file and measuring it.', failed: t.error }[t.stage]; box.append(p); return }
  const words = { note: 'Note', bad: 'Problem' }
  let section, group
  for (const r of t.rows || []) {
    if (r.group !== group) { section = document.createElement('section'); const h = document.createElement('h2'); h.textContent = group = r.group; section.append(h, document.createElement('dl')); box.append(section) }
    const row = document.createElement('div'), dt = document.createElement('dt'), dd = document.createElement('dd')
    row.className = r.mark; dt.textContent = r.label; dd.textContent = r.value; if (words[r.mark]) dd.dataset.word = words[r.mark]
    row.append(dt, dd); section.lastChild.append(row)
  }
}
$('take').onchange = report
$('edit').onclick = () => { $('editing').hidden = !$('editing').hidden; if (!$('editing').hidden) $('editName').focus() }
$('editing').onsubmit = async e => {
  e.preventDefault(); warn()
  try { await act('edit', { id: chosen, name: $('editName').value, role: $('editRole').value, system: $('editSystem').value }); $('editing').hidden = true; draw() } catch (x) { warn(x.message) }
}
press('revoke', async () => {
  if ($('revoke').textContent === 'Remove this device') { $('revoke').textContent = 'Remove it now. It must pair again to come back.'; return }
  hang(chosen); $('editing').hidden = true; await act('revoke', { id: chosen })
})

// ------------------------------------------------------------------ live picture
const say = (device, data) => socket.readyState === 1 && socket.send(JSON.stringify({ type: 'signal', device, data }))
function hang(id) { const c = calls.get(id); c?.pc?.close(); c?.video?.remove(); calls.delete(id) }
async function heard(id, d) {
  if (!state?.devices.some(x => x.id === id)) return
  if (d.sdp?.type === 'offer') {
    hang(id)
    const pc = new RTCPeerConnection({ iceServers: [] }), video = document.createElement('video')
    const c = { pc, video, call: d.call, ice: [] }; calls.set(id, c)
    video.muted = video.playsInline = video.autoplay = true
    video.onresize = () => { const x = state.devices.find(x => x.id === chosen); if (x) status(x) }
    pc.ontrack = e => { video.srcObject = e.streams[0] || new MediaStream([e.track]); video.play().catch(() => {}) }
    pc.onicecandidate = e => { if (e.candidate) say(id, { ice: e.candidate.toJSON(), call: d.call }) }
    try {
      await pc.setRemoteDescription(d.sdp); await pc.setLocalDescription(await pc.createAnswer())
      say(id, { sdp: { type: 'answer', sdp: pc.localDescription.sdp }, call: d.call })
      for (const i of c.ice.splice(0)) await pc.addIceCandidate(i)
      c.open = true
    } catch (e) { console.warn('preview', e.message) }
  }
  const c = calls.get(id)
  if (d.ice && c?.call === d.call) c.open ? c.pc.addIceCandidate(d.ice).catch(() => {}) : c.ice.push(d.ice)
}
// While a phone records, note what truly arrives here.
setInterval(async () => {
  for (const [id, c] of calls) {
    const d = state?.devices.find(d => d.id === id)
    if (!c.pc || !d) continue
    if (d.stage?.stage !== 'recording') { c.from = null; continue }
    const stats = [...(await c.pc.getStats()).values()].find(s => s.type === 'inbound-rtp' && s.kind === 'video')
    if (!stats) continue
    c.from ??= stats
    const seconds = (stats.timestamp - c.from.timestamp) / 1000, frames = stats.framesDecoded - c.from.framesDecoded
    if (seconds > 0 && socket.readyState === 1) socket.send(JSON.stringify({ type: 'preview', device: id, width: stats.frameWidth, height: stats.frameHeight, fps: frames / seconds, frames, lost: Math.max(0, stats.packetsLost - c.from.packetsLost) }))
  }
}, 1000)

press('share', async () => { await act('share', { ip: $('network').value }) })
press('stop', () => act('unshare'))
press('results', () => act('results'))
press('quit', async () => { closing = true; await act('quit').catch(() => {}); over('The camera test is closed', 'You can close this tab. Phones can no longer reach this PC.') })
press('saveCertificate', async () => {
  const r = await fetch('/pc/certificate', { headers: { 'x-key': key } }), a = document.createElement('a')
  a.href = URL.createObjectURL(await r.blob()); a.download = 'producer-cameras.crt'; a.click(); setTimeout(() => URL.revokeObjectURL(a.href), 5000)
})
press('forget', async () => {
  const b = $('forget')
  if (b.dataset.sure) { delete b.dataset.sure; b.textContent = 'Start over with a new one'; return act('forget') }
  b.dataset.sure = 1; b.textContent = 'Every phone must be set up again. Make a new one'
})
press('renew', () => act('forget'))
if (key) connect(); else over('Open the camera test from its file', 'This page works only when the program opens it.')
