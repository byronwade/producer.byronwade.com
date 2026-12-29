import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { LoaderCircle, Link2, RefreshCw } from 'lucide-react'
import App from './App'
import { LiveSession } from './live'
import { savedName } from './LiveEditor'
import './live.css'

/** The script library of Producer. It is kept there, because this page may open at another port tomorrow. */
export type Library = { saved: unknown; save: (workspace: unknown) => void }
const SIZE = 60_000

function useLibrary(key: string, host: boolean) {
  const [library, setLibrary] = useState<{ saved: unknown } | null>(null)
  const [problem, setProblem] = useState('')
  const [turn, setTurn] = useState(0)
  const next = useRef<string | null>(null)
  const busy = useRef(false)
  useEffect(() => {
    if (!host) return
    const controller = new AbortController()
    setProblem('')
    fetch('/api/workspace', { headers: { 'X-Cue-Key': key }, signal: controller.signal }).then(async answer => {
      const body = await answer.json()
      if (!answer.ok) throw new Error(body.error)
      setLibrary({ saved: body.workspace })
    }).catch(error => { if (error.name !== 'AbortError') setProblem(error.message || 'Your scripts could not be read.') })
    return () => controller.abort()
  }, [key, host, turn])
  const send = useCallback(async (last = false) => {
    if (busy.current || next.current === null) return
    const body = next.current
    next.current = null
    busy.current = true
    try {
      const answer = await fetch('/api/workspace', { method: 'PUT', headers: { 'X-Cue-Key': key }, body, keepalive: last && body.length < SIZE })
      if (!answer.ok) next.current ??= body
    } catch { next.current ??= body }
    busy.current = false
  }, [key])
  useEffect(() => {
    if (!host) return
    const timer = setInterval(() => void send(), 1000), leave = () => void send(true)
    window.addEventListener('pagehide', leave)
    return () => { clearInterval(timer); window.removeEventListener('pagehide', leave) }
  }, [host, send])
  const save = useCallback((workspace: unknown) => { next.current = JSON.stringify(workspace) }, [])
  return { library, problem, save, again: () => setTurn(turn => turn + 1) }
}

function Notice({ busy = false, title, children, action }: { busy?: boolean; title: string; children?: React.ReactNode; action?: () => void }) {
  return <main className="live-notice"><div role="status">
    <span className="brand" aria-label="Cue"><span className="brand-symbol"><i /><i /><i /></span>cue<span className="brand-period">.</span></span>
    <h1>{busy ? <LoaderCircle size={20} className="spinner" /> : <Link2 size={20} />}{title}</h1>
    {children && <p>{children}</p>}
    {action && <button className="button primary" onClick={action}><RefreshCw size={16} />Try again</button>}
  </div></main>
}

function Joined({ live, linkKey }: { live: LiveSession; linkKey: string }) {
  const state = useSyncExternalStore(live.subscribe, live.snapshot)
  const { library, problem, save, again } = useLibrary(linkKey, state.role === 'host')
  useEffect(() => {
    const name = savedName()
    if (name) live.introduce(name)
    const back = () => { if (!document.hidden) live.retry() }
    window.addEventListener('online', back)
    document.addEventListener('visibilitychange', back)
    return () => { window.removeEventListener('online', back); document.removeEventListener('visibilitychange', back) }
  }, [live])
  if (state.status === 'ended') return <Notice title="This link has ended">Ask whoever runs the show for a new one.</Notice>
  if (!state.role) return state.status === 'off'
    ? <Notice busy title="The teleprompter is off">This screen joins by itself when it is turned on in Producer.</Notice>
    : <Notice busy title="Joining…" />
  if (state.role !== 'host') return <App live={live} />
  if (library) return <App live={live} library={{ saved: library.saved, save }} />
  return problem ? <Notice title="Your scripts did not open" action={again}>{problem}</Notice> : <Notice busy title="Opening your scripts…" />
}

export function LiveApp({ linkKey }: { linkKey: string }) {
  const [live, setLive] = useState<LiveSession | null>(null)
  useEffect(() => {
    if (!linkKey) return
    const session = new LiveSession(linkKey)
    setLive(session)
    return () => session.close()
  }, [linkKey])
  if (!linkKey) return <Notice title="Open the link from Producer">Scan the code or use the link under Teleprompter in Producer. This address alone does not show a script.</Notice>
  return live ? <Joined live={live} linkKey={linkKey} /> : null
}
