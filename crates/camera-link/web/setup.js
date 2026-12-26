const $ = s => document.querySelector(s), all = s => document.querySelectorAll(s)
const agent = navigator.userAgent
// An iPad introduces itself as a Mac, but a Mac has no touch screen.
const guess = /android/i.test(agent) ? 'android' : /ipad/i.test(agent) || (/macintosh/i.test(agent) && navigator.maxTouchPoints > 1) ? 'ipad' : 'iphone'

function show(kind) {
  for (const b of all('[data-kind]')) b.setAttribute('aria-pressed', b.dataset.kind === kind)
  for (const e of all('[data-for]')) e.hidden = (e.dataset.for === 'android') !== (kind === 'android')
  $('#title').textContent = `Let this ${kind === 'ipad' ? 'iPad' : 'phone'} trust your PC`
}
for (const b of all('[data-kind]')) b.onclick = () => show(b.dataset.kind)
show(guess)

// The connection only opens when the phone accepts the certificate.
let busy = false
async function check() {
  if (busy) return
  busy = true
  $('#check').textContent = 'Checking.'
  let ok = false
  try {
    const stop = AbortSignal.timeout ? AbortSignal.timeout(6000) : undefined
    ok = (await fetch(`https://${location.hostname}:${document.documentElement.dataset.port}/api/hello`, { signal: stop, credentials: 'omit', cache: 'no-store' })).ok
  } catch {}
  // The steps stay. Comparing the fingerprints is one of them, and only the person can do it.
  $('#trusted').hidden = !ok
  $('#check').textContent = ok ? 'Trusted.' : 'Not trusted yet.'
  $('#again').hidden = ok
  busy = false
}
$('#again').onclick = check
document.addEventListener('visibilitychange', () => { if (!document.hidden) check() })
check()
