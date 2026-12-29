import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { Copy, LoaderCircle, Link2, RefreshCw } from 'lucide-react'
import App from './App'
import { LibrarySave } from './librarySave'
import { LiveSession } from './live'
import type { Draft } from './live'
import { savedName } from './LiveEditor'
import { openDraft } from './openDraft'
import './live.css'

/** The script library of Producer. It is kept there, because this page may open at another port tomorrow. */
export type Library = { saved: unknown; save: LibrarySave }
const SIZE = 60_000
/** Whether this page has the scripts open. */
let opened = false
/** Where the pages of Producer itself come from. */
const STUDIO = /^(tauri:\/\/localhost|https?:\/\/tauri\.localhost|http:\/\/127\.0\.0\.1:\d+)$/

function useLibrary(key: string, host: boolean, live: LiveSession) {
  const [library, setLibrary] = useState<{ saved: unknown } | null>(null)
  const [problem, setProblem] = useState('')
  const [turn, setTurn] = useState(0)
  const ticket = useRef('')
  const [save] = useState(() => new LibrarySave(async (body, last, signal, sequence) => {
    const headers = { 'X-Cue-Key': key, 'X-Cue-Write': `${ticket.current}:${sequence}` }
    const answer = await fetch('/api/workspace', { method: 'PUT', headers, body, signal, keepalive: last && new Blob([body]).size < SIZE })
    if (answer.ok) return null
    const { error } = await answer.json().catch(() => ({}))
    return { error: error || 'Your scripts could not be saved.', final: answer.status === 413 || answer.status === 409 }
  }))
  useEffect(() => {
    if (!host) return
    const controller = new AbortController()
    setProblem('')
    fetch('/api/workspace', { headers: { 'X-Cue-Key': key }, signal: controller.signal }).then(async answer => {
      const body = await answer.json()
      if (controller.signal.aborted) return
      if (!answer.ok) throw new Error(body.error)
      if (!body.ticket) throw new Error('Reopen the teleprompter in Producer to save scripts.')
      ticket.current = body.ticket
      setLibrary({ saved: body.workspace })
    }).catch(error => { if (error.name !== 'AbortError') setProblem(error.message || 'Your scripts could not be read.') })
    return () => controller.abort()
  }, [key, host, turn])
  // Producer asks before it turns this off, and waits for the answer.
  useEffect(() => {
    if (!host) return
    const asked = async (event: MessageEvent) => {
      if (event.source !== window.parent || !STUDIO.test(event.origin)) return
      if (event.data?.cue !== 'save') return
      const sent = await live.settle(2000, event.data.mark)
      // The library takes the live script over when the page is drawn again.
      await new Promise(done => setTimeout(done, 60))
      const kept = await save.sure()
      window.parent.postMessage({ cue: 'saved', id: event.data.id, ok: sent && kept, draft: openDraft.dirty ? openDraft.turn : 0 }, event.origin)
    }
    opened = true
    window.addEventListener('message', asked)
    const studio = location.ancestorOrigins?.[0] || ''
    if (STUDIO.test(studio)) window.parent.postMessage({ cue: 'ready' }, studio)
    return () => { opened = false; window.removeEventListener('message', asked) }
  }, [host, live, save])
  return { library, problem, save, again: () => setTurn(turn => turn + 1) }
}

/** Words that could not go into the script. They stay here until whoever wrote them is done with them. */
function Drafts({ live, drafts, kept }: { live: LiveSession; drafts: Draft[]; kept: boolean }) {
  const field = useRef<HTMLTextAreaElement>(null)
  const [copied, setCopied] = useState('')
  const draft = drafts.at(-1)
  if (!draft) return kept || live.settled ? null : <div className="storage-notice live-unsaved" role="alert">This tab cannot keep a backup. Copy your changes before reloading.</div>
  const copy = async () => {
    // A page on the network has no clipboard of its own. Selected text can be copied anywhere.
    const box = field.current!
    box.focus(); box.select()
    try { await navigator.clipboard.writeText(draft.text); setCopied(draft.id) }
    catch { if (document.execCommand('copy')) setCopied(draft.id) }
  }
  return <section className="live-draft" aria-label="Changes that were not added">
    <p role="alert"><strong>{draft.unconfirmed
      ? `Producer did not confirm your changes to “${draft.title || 'Untitled script'}”.`
      : `Your last changes to “${draft.title || 'Untitled script'}” were not added.`}</strong> This is your version{drafts.length > 1 ? `, and there ${drafts.length === 2 ? 'is 1 more' : `are ${drafts.length - 1} more`}` : ''}.{!kept && ' This browser cannot keep it. Copy it before you close this page.'}</p>
    <textarea ref={field} readOnly value={draft.text} aria-label="Your version" />
    <div><button className="button primary" onClick={() => void copy()}><Copy size={16} />{copied === draft.id ? 'Copied' : 'Copy my version'}</button><button className="button secondary" onClick={() => live.dropDraft(draft.id)}>Discard it</button></div>
  </section>
}

function Notice({ busy = false, title, children, action }: { busy?: boolean; title: string; children?: React.ReactNode; action?: () => void }) {
  return <main className="live-notice"><div role="status">
    <span className="brand" aria-label="Cue"><span className="brand-symbol"><i /><i /><i /></span>cue<span className="brand-period">.</span></span>
    <h1>{busy ? <LoaderCircle size={20} className="spinner" /> : <Link2 size={20} />}{title}</h1>
    {children && <p>{children}</p>}
    {action && <button className="button primary" onClick={action}><RefreshCw size={16} />Try again</button>}
  </div></main>
}

function Hosted({ live, saved, save, children }: { live: LiveSession; children: React.ReactNode } & Library) {
  const [library] = useState<Library>({ saved, save })
  const { kind, error } = useSyncExternalStore(save.subscribe, save.snapshot)
  return <><App live={live} library={library} />
    {kind === 'failed' && <>{children}<div className="storage-notice live-unsaved" role="alert"><span>Your scripts are not saved. {error}</span><button onClick={() => void save.sure()}>Try again</button></div></>}</>
}

function Joined({ live, linkKey }: { live: LiveSession; linkKey: string }) {
  const state = useSyncExternalStore(live.subscribe, live.snapshot)
  const { library, problem, save, again } = useLibrary(linkKey, state.role === 'host', live)
  useEffect(() => {
    const name = savedName()
    if (name) live.introduce(name)
    const back = () => { if (!document.hidden) live.retry() }
    window.addEventListener('online', back)
    document.addEventListener('visibilitychange', back)
    return () => { window.removeEventListener('online', back); document.removeEventListener('visibilitychange', back) }
  }, [live])
  const drafts = <Drafts live={live} drafts={state.drafts} kept={state.draftsKept} />
  if (state.status === 'ended') return <><Notice title="This link has ended">Ask whoever runs the show for a new one.</Notice>{drafts}</>
  if (!state.role) return <>{state.status === 'off'
    ? <Notice busy title="The teleprompter is off">This screen joins by itself when it is turned on in Producer.</Notice>
    : <Notice busy title="Joining…" />}{drafts}</>
  if (state.role !== 'host') return <><App live={live} />{drafts}</>
  if (library) return <Hosted live={live} saved={library.saved} save={save}>{drafts}</Hosted>
  return problem ? <Notice title="Your scripts did not open" action={again}>{problem}</Notice> : <Notice busy title="Opening your scripts…" />
}

export function LiveApp({ linkKey }: { linkKey: string }) {
  const [live, setLive] = useState<LiveSession | null>(null)
  // Producer asks whether scripts are open here that it has to wait for.
  useEffect(() => {
    const greeted = (event: MessageEvent) => {
      if (event.source === window.parent && STUDIO.test(event.origin) && event.data?.cue === 'hello') window.parent.postMessage({ cue: opened ? 'ready' : 'empty' }, event.origin)
    }
    window.addEventListener('message', greeted)
    return () => window.removeEventListener('message', greeted)
  }, [])
  useEffect(() => {
    if (!linkKey) return
    const session = new LiveSession(linkKey)
    setLive(session)
    return () => session.close()
  }, [linkKey])
  if (!linkKey) return <Notice title="Open the link from Producer">Scan the code or use the link under Teleprompter in Producer. This address alone does not show a script.</Notice>
  return live ? <Joined live={live} linkKey={linkKey} /> : null
}
