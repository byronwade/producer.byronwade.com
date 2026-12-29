import { useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore } from 'react'
import { Bold, Check, Heading2, Italic, List, Quote, X } from 'lucide-react'
import { format } from './formatting'
import type { Format } from './formatting'
import { apply, difference, moved, rebase } from './liveText'
import type { Splice } from './liveText'
import type { LibrarySave } from './librarySave'
import type { LiveSession, LiveState } from './live'

const NAME = 'cue-live-name'
const tools = [['bold', 'Bold', Bold], ['italic', 'Italic', Italic], ['heading', 'Heading', Heading2], ['list', 'Bullet list', List], ['quote', 'Quote', Quote]] as const

const never = () => () => {}
const alone = { kind: 'saved' }
const nothing = () => alone

export const savedName = () => { try { return localStorage.getItem(NAME) || '' } catch { return '' } }

/** The script itself, for everyone who may write in it. What you type is on every screen at once. */
export function LiveEditor({ live, state, words, save, onClose }: { live: LiveSession; state: LiveState; words: number; save?: LibrarySave; onClose: () => void }) {
  const { kind } = useSyncExternalStore(save?.subscribe || never, save?.snapshot || nothing)
  const field = useRef<HTMLTextAreaElement>(null)
  const [first] = useState(state.text)
  // An input method shows letters that are not chosen yet. Nothing may touch the field until they are.
  const composing = useRef<{ from: string; since: Splice[] } | null>(null)
  const [name, setName] = useState(savedName)
  const others = state.people.filter(person => person.role === 'editor' && person.id !== state.id)

  useLayoutEffect(() => live.onText(changes => {
    if (composing.current) { composing.current.since.push(...changes); return }
    const box = field.current!, { selectionStart, selectionEnd, scrollTop, selectionDirection } = box
    const [from, to] = [selectionStart, selectionEnd].map(caret => changes.reduce(moved, caret))
    box.value = live.state.text
    box.setSelectionRange(from, to, selectionDirection)
    box.scrollTop = scrollTop
  }), [live])
  useEffect(() => { field.current?.focus({ preventScroll: true }); field.current?.setSelectionRange(0, 0) }, [])

  const typed = () => { if (!composing.current) live.edit(field.current!.value) }
  const composed = () => {
    const { from, since } = composing.current!, box = field.current!
    composing.current = null
    const change = difference(from, box.value)
    if (!since.length) { typed(); return }
    const caret = since.reduce(moved, box.selectionStart)
    if (change) live.change(since.reduce(rebase, change))
    box.value = live.state.text
    box.setSelectionRange(caret, caret)
  }
  const use = (kind: Format) => {
    const box = field.current!, { change, from, to } = format(box.value, box.selectionStart, box.selectionEnd, kind)
    const top = box.scrollTop
    box.value = apply(box.value, change)
    box.focus(); box.setSelectionRange(from, to); box.scrollTop = top
    typed()
  }
  const keepName = () => {
    const kept = name.trim().slice(0, 40)
    setName(kept)
    try { localStorage.setItem(NAME, kept) } catch { /* it lasts for this visit */ }
    live.introduce(kept)
  }
  return <section className="live-editor" aria-label="Edit the live script">
    <header>
      <input className="live-title" aria-label="Script name" value={state.title} maxLength={100} placeholder="Untitled script" onChange={event => live.rename(event.target.value)} />
      <button type="button" className="icon-button" aria-label="Close editor" title="Close editor" onClick={onClose}><X size={18} /></button>
    </header>
    <div className="format-toolbar" role="toolbar" aria-label="Markdown formatting">{tools.map(([kind, label, Icon]) => <button key={kind} type="button" aria-label={label} title={label} onMouseDown={event => event.preventDefault()} onClick={() => use(kind)}><Icon size={17} /></button>)}<span className={state.status === 'on' && kind !== 'failed' ? 'live-saved' : ''}>{state.status !== 'on' ? 'Waiting for the connection' : kind === 'failed' ? 'Live, but not saved' : kind === 'saving' ? 'Live · saving…' : <><Check size={13} />{save ? 'Live and saved' : 'Live on every screen'}</>}</span></div>
    <textarea ref={field} aria-label="Live script" defaultValue={first} maxLength={200_000} spellCheck placeholder="Write or paste your script. It appears on every screen as you type." onChange={typed}
      onCompositionStart={() => { composing.current = { from: live.state.text, since: [] } }} onCompositionEnd={composed}
      onKeyDown={event => { const key = event.key.toLowerCase(); if ((event.ctrlKey || event.metaKey) && !event.altKey && (key === 'b' || key === 'i')) { event.preventDefault(); use(key === 'b' ? 'bold' : 'italic') } }} />
    <footer>
      <span>{words} {words === 1 ? 'word' : 'words'}{others.length > 0 && <> · with {others.map(person => person.name || 'a guest').join(', ')}</>}</span>
      {state.role === 'editor' && <label>Your name<input value={name} maxLength={40} placeholder="Guest" onChange={event => setName(event.target.value)} onBlur={keepName} onKeyDown={event => { if (event.key === 'Enter') event.currentTarget.blur() }} /></label>}
    </footer>
  </section>
}
