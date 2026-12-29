import { useEffect, useState } from 'react'
import { QRCodeSVG } from 'qrcode.react'
import { ArrowUpRight, Check, Copy, FileText, LoaderCircle, Smartphone, Wifi } from 'lucide-react'
import { Modal } from './Modal'
import { copyText } from './identity'
import type { Script } from './model'

export function ConnectDialog({ script, onClose }: { script?: Script; onClose: () => void }) {
  const [urls, setUrls] = useState<string[]>([])
  const [selectedUrl, setSelectedUrl] = useState('')
  const [path, setPath] = useState('')
  const [loading, setLoading] = useState(true)
  const [sending, setSending] = useState(false)
  const [error, setError] = useState('')
  const [copied, setCopied] = useState(false)
  useEffect(() => {
    const controller = new AbortController()
    fetch('/api/network', { signal: controller.signal }).then(async response => {
      if (!response.ok) throw new Error('Could not find the network address. Open Cue with Start-Cue.cmd and try again.')
      const info = await response.json()
      const candidates = info.urls as string[]
      if (!candidates.length) throw new Error('Connect this computer to Wi-Fi or Ethernet to find a network address.')
      setUrls(candidates); setSelectedUrl(candidates[0])
    }).catch(error => { if (error.name !== 'AbortError') setError(error.message) }).finally(() => { if (!controller.signal.aborted) setLoading(false) })
    return () => controller.abort()
  }, [])
  const sendScript = async () => {
    if (!script) return
    setSending(true); setError('')
    try {
      const response = await fetch('/api/handoff', { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ title: script.title, text: script.text }) })
      const data = await response.json()
      if (!response.ok) throw new Error(data.error || 'Could not create a script link. Try again.')
      setPath(data.path)
    } catch (error) { setError(error instanceof Error ? error.message : 'Could not create a script link.') }
    finally { setSending(false) }
  }
  const address = `${selectedUrl}${path}`
  return <Modal title="Take your words with you." eyebrow="SAME NETWORK. SAME FLOW." className="connect-modal" onClose={onClose}>
    <p className="modal-description">Connect your phone to the same Wi-Fi, then scan this code with its camera.</p>
    {loading ? <div className="connection-loading"><LoaderCircle className="spin" size={24} /><span>Finding your studio…</span></div> : selectedUrl && <>
      <div className="qr-frame"><QRCodeSVG value={address} size={188} level="M" marginSize={2} title="Scan to open Cue on your phone" /><span><Smartphone size={14} />{path ? 'Your script is ready to open' : 'Your studio, on any screen'}</span></div>
      {urls.length > 1 && <label className="network-picker">Network address<select value={selectedUrl} onChange={e => { setSelectedUrl(e.target.value); setCopied(false) }}>{urls.map(url => <option key={url} value={url}>{url}</option>)}</select></label>}
      <div className="connection-address"><a href={address} target="_blank" rel="noreferrer">{address.replace('http://', '')}<ArrowUpRight size={14} /></a><button className="icon-button" aria-label="Copy network link" onClick={async () => { setCopied(await copyText(address)); setTimeout(() => setCopied(false), 2500) }}>{copied ? <Check size={18} /> : <Copy size={18} />}</button></div>
      {script && <div className="send-script"><span className="send-script-icon"><FileText size={20} /></span><div><strong>{script.title}</strong><span>{path ? 'Link expires in 20 minutes' : 'Bring this script to your phone, too.'}</span></div><button className="button secondary" onClick={() => void sendScript()} disabled={sending || Boolean(path)}>{sending ? <LoaderCircle size={15} className="spin" /> : path ? <Check size={15} /> : <ArrowUpRight size={15} />}{path ? 'Included' : 'Include script'}</button></div>}
    </>}
    {error && <p className="inline-error" role="alert">{error}</p>}
    <div className="connection-note"><Wifi size={16} /><span>Keep Cue running on this computer. Scripts stay on each device; including a script creates a temporary link on your network.</span></div>
  </Modal>
}
