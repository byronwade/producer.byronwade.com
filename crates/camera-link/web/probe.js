// Finds out what this browser and camera really do. Asked and delivered are always kept apart.
export const wait = ms => new Promise(r => setTimeout(r, ms))
const why = e => (e?.message || e?.name || String(e)).slice(0, 140)

export const untouched = { echoCancellation: false, noiseSuppression: false, autoGainControl: false }
export const SIZES = [[3840, 2160, 30], [3840, 2160, 60], [1920, 1080, 30], [1920, 1080, 60], [1280, 720, 30]].map(([width, height, fps]) => ({ width, height, fps }))
const FORMATS = [
  'video/mp4;codecs="hvc1.1.6.L153.B0,mp4a.40.2"', 'video/mp4;codecs="avc1.640033,mp4a.40.2"', 'video/mp4;codecs="avc1.640033,opus"',
  'video/mp4', 'video/webm;codecs="vp9,opus"', 'video/webm;codecs="vp8,opus"',
]
// "ideal" on purpose: the browser then opens what it can, and the picture shows what that was.
export const wish = m => ({ width: { ideal: m.width }, height: { ideal: m.height }, frameRate: { ideal: m.fps } })

/** Some browsers never answer. The test must go on, or say so. */
export const within = (job, ms, what) => Promise.race([job, wait(ms).then(() => { throw Error(what) })])
export const apply = (track, wanted) => within(track.applyConstraints(wanted), 8000, 'The camera did not answer.')

/** The size and rate of the pictures that arrive, not the settings the browser states. */
export async function delivered(video, ms = 1500) {
  let size = ''
  for (let i = 0, still = 0; i < 25 && still < 4; i++) {
    await wait(100)
    const now = video.videoWidth + 'x' + video.videoHeight
    still = now === size && video.videoWidth ? still + 1 : 0
    size = now
  }
  const result = { width: video.videoWidth, height: video.videoHeight, fps: 0 }
  if (!video.requestVideoFrameCallback) return result
  let first, last, count = 0
  await Promise.race([wait(ms + 1500), new Promise(done => {
    const each = (now, m) => {
      first ??= [now, m.presentedFrames]
      last = [now, m.presentedFrames]
      if (++count > 1 && now - first[0] >= ms) return done()
      video.requestVideoFrameCallback(each)
    }
    video.requestVideoFrameCallback(each)
  })])
  if (last && last[0] > first[0]) result.fps = Math.round((last[1] - first[1]) * 10000 / (last[0] - first[0])) / 10
  return result
}

const long = m => Math.max(m.width, m.height), short = m => Math.min(m.width, m.height)
export const matches = (asked, got) => !!got && long(asked) === long(got) && short(asked) === short(got)

export async function sizes(track, video, step) {
  const modes = []
  for (const [i, asked] of SIZES.entries()) {
    step(i, SIZES.length, `${asked.width} × ${asked.height} at ${asked.fps}`)
    try {
      await apply(track, wish(asked))
      modes.push({ asked, delivered: await delivered(video) })
    } catch (e) { modes.push({ asked, delivered: null, reason: why(e) }) }
  }
  return modes
}

/** The largest size that truly arrived, near 30 frames a second. Faster modes only win when nothing else works. */
export function best(modes) {
  const good = modes.filter(m => matches(m.asked, m.delivered))
  const score = m => long(m.delivered) * short(m.delivered) * (m.delivered.fps === 0 || m.delivered.fps >= 27 ? 1 : .2) + (m.asked.fps === 30 ? 1 : 0)
  return good.sort((a, b) => score(b) - score(a))[0]?.asked
}

export const bitsFor = m => Math.round(Math.min(60, Math.max(8, m.width * m.height * m.fps * .2 / 1e6))) * 1e6

/** isTypeSupported is only a claim, so record a moment with each. */
export async function formats(stream, mode, step) {
  const list = []
  for (const [i, type] of FORMATS.entries()) {
    step(i, FORMATS.length, '')
    const claimed = !!window.MediaRecorder?.isTypeSupported(type)
    const one = { type, claimed, recorded: false, bytes: 0 }
    if (claimed) try {
      const r = new MediaRecorder(stream, { mimeType: type, videoBitsPerSecond: bitsFor(mode), videoKeyFrameIntervalDuration: 2000, audioBitsPerSecond: 192000 })
      await new Promise((done, fail) => {
        const late = setTimeout(() => fail(Error('It did not finish in time.')), 9000)
        r.ondataavailable = e => { one.bytes += e.data.size }
        r.onerror = e => { clearTimeout(late); fail(e.error || Error('The recorder stopped.')) }
        r.onstop = () => { clearTimeout(late); done() }
        r.start()
        setTimeout(() => { if (r.state !== 'inactive') r.stop() }, 1200)
      })
      one.recorded = one.bytes > 1000
      if (!one.recorded) one.reason = 'It made no file.'
    } catch (e) { one.reason = why(e) }
    list.push(one)
  }
  return list
}

/** Try each control the browser lists, read it back, then return to automatic. */
export async function controls(track) {
  const can = track.getCapabilities?.() || {}, out = {}
  const attempt = async (key, value, label, into) => {
    try {
      await apply(track, { advanced: [{ [key]: value }] })
      await wait(150)
      const now = track.getSettings()[key]
      const held = typeof value === 'number' ? Math.abs(now - value) <= Math.abs(value) * .1 + .01 : now === value
      into[held ? 'worked' : 'refused'].push(label)
    } catch { into.refused.push(label) }
  }
  for (const [name, key] of [['focus', 'focusMode'], ['exposure', 'exposureMode'], ['whiteBalance', 'whiteBalanceMode']]) {
    const modes = [can[key] || []].flat(), c = out[name] = { offered: modes.length > 0, worked: [], refused: [] }
    // Automatic goes last, so the camera is left that way.
    for (const m of [...modes].sort((a, b) => (a === 'continuous') - (b === 'continuous'))) await attempt(key, m, m, c)
  }
  out.torch = { offered: can.torch === true || (Array.isArray(can.torch) && can.torch.includes(true)), worked: [], refused: [] }
  if (out.torch.offered) { await attempt('torch', true, 'on', out.torch); await attempt('torch', false, 'off', out.torch) }
  out.zoom = { offered: can.zoom?.max > can.zoom?.min, worked: [], refused: [] }
  if (out.zoom.offered) {
    const from = track.getSettings().zoom ?? can.zoom.min, to = Math.min(can.zoom.max, from * 2 || can.zoom.max)
    await attempt('zoom', to, `${+from.toFixed(1)} to ${+to.toFixed(1)}`, out.zoom)
    await apply(track, { advanced: [{ zoom: from }] }).catch(() => {})
  }
  return out
}

export async function describe() {
  let extra = ''
  try {
    const d = await navigator.userAgentData?.getHighEntropyValues(['model', 'platformVersion', 'fullVersionList'])
    if (d) extra = [d.model, d.platform, d.platformVersion].filter(Boolean).join(' ') + ' | '
  } catch {}
  return extra + navigator.userAgent
}
