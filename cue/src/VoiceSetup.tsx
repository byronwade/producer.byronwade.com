import { useEffect, useState } from 'react'
import { Download, ExternalLink } from 'lucide-react'
import { Modal } from './Modal'
import type { Script } from './model'

export function VoiceSetup({ onClose, script }: { onClose: () => void; script?: Script }) {
  const [info, setInfo] = useState<{ secureUrls?: string[]; certificateUrl?: string; fingerprint?: string } | null>(null)
  const [error, setError] = useState('')
  const [opening, setOpening] = useState(false)
  const openSecure = async () => {
    if (!info?.secureUrls?.[0] || opening) return
    setOpening(true); setError('')
    try {
      let path = '/'
      if (script) {
        const response = await fetch('/api/handoff', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ title: script.title, text: script.text }) })
        const data = await response.json()
        if (!response.ok) throw new Error(data.error || 'Could not copy the script to the secure address.')
        path = data.path
      }
      location.assign(info.secureUrls[0] + path)
    } catch (error) { setError(error instanceof Error ? error.message : 'Could not open the secure address.'); setOpening(false) }
  }
  useEffect(() => {
    const controller = new AbortController()
    fetch('/api/network', { signal: controller.signal }).then(response => response.json()).then(setInfo).catch(error => { if (error.name !== 'AbortError') setError('Could not find the secure connection. Restart Cue with Start-Cue.cmd.') })
    return () => controller.abort()
  }, [])
  return <Modal title="Voice on your phone" eyebrow="" className="voice-setup" onClose={onClose}>
    <p className="modal-description">Phone browsers need a trusted HTTPS connection to use the microphone. Cue creates a private certificate for this computer.</p>
    <ol className="voice-setup-steps">
      <li><strong>Install Cue’s certificate on your phone.</strong><p>Use this link on your phone. The certificate is unique to this computer.</p>{info?.certificateUrl && <a className="button secondary" href={info.certificateUrl}><Download size={16} />Download certificate</a>}</li>
      <li><strong>Trust the certificate in phone settings.</strong><p><b>iPhone:</b> install the downloaded profile in Settings → General → VPN & Device Management. Then enable “Cue Local Voice” under General → About → Certificate Trust Settings.</p><p><b>Android:</b> install it as a CA certificate under Security → Encryption & credentials. The names vary by phone.</p></li>
      <li><strong>Open the secure studio.</strong>{script && <p>This also transfers a temporary copy of your current script.</p>}{info?.secureUrls?.[0] ? <a className="button primary" href={info.secureUrls[0]} onClick={event => { event.preventDefault(); void openSecure() }} aria-disabled={opening}>{opening ? 'Opening…' : 'Open secure Cue'}<ExternalLink size={15} /></a> : <p>Start Cue with Start-Cue.cmd to enable its HTTPS server.</p>}</li>
    </ol>
    <p className="voice-setup-note">This trusts a local certificate authority. Install it only on your own devices, keep this computer’s private key safe, and remove “Cue Local Voice” from your phone when you no longer need it. Scripts on the HTTP and HTTPS addresses have separate storage; use the script handoff to move a copy.</p>
    {info?.fingerprint && <details className="certificate-fingerprint"><summary>Certificate fingerprint</summary><code>{info.fingerprint}</code></details>}
    {error && <p className="inline-error">{error}</p>}
  </Modal>
}
