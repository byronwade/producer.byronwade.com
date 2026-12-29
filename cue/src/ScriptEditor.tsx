import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { ArrowRight, Bold, Heading2, Italic, List, Quote, Upload } from 'lucide-react'
import { Modal } from './Modal'
import { MarkdownText } from './MarkdownText'
import { markdownWordCount, scriptName } from './markdown'
import { formatTime } from './engine.mjs'
import type { Script } from './model'
import { format as formatted } from './formatting'
import type { Format } from './formatting'
import { apply } from './liveText'
import { openDraft } from './openDraft'

export function ScriptEditor({ script, onSave, onClose, notify }: { script: Script | null; onSave: (title: string, text: string) => void; onClose: () => void; notify: (message: string) => void }) {
  const [name, setName] = useState(script?.title || '')
  const [text, setText] = useState(script?.text || '')
  const [preview, setPreview] = useState(false)
  const [discarding, setDiscarding] = useState(false)
  const [importError, setImportError] = useState('')
  const textarea = useRef<HTMLTextAreaElement>(null)
  const fileInput = useRef<HTMLInputElement>(null)
  const keepEditing = useRef<HTMLButtonElement>(null)
  const wasDiscarding = useRef(false)
  const selection = useRef({ start: 0, end: 0 })
  const tabId = useId()
  const words = useMemo(() => markdownWordCount(text), [text])
  const dirty = name !== (script?.title || '') || text !== (script?.text || '')
  useEffect(() => { openDraft.dirty = dirty; openDraft.turn++; return () => { openDraft.dirty = false } }, [dirty, name, text])
  const requestClose = () => {
    if (discarding) { setDiscarding(false); return }
    if (!dirty) { onClose(); return }
    if (textarea.current) selection.current = { start: textarea.current.selectionStart, end: textarea.current.selectionEnd }
    setDiscarding(true)
  }
  useLayoutEffect(() => {
    if (discarding) keepEditing.current?.focus()
    else if (wasDiscarding.current) {
      if (textarea.current) { textarea.current.focus(); textarea.current.setSelectionRange(selection.current.start, selection.current.end) }
      else document.getElementById(`${tabId}-preview-tab`)?.focus()
    }
    wasDiscarding.current = discarding
  }, [discarding, tabId])
  const changeTab = (next: boolean) => {
    setPreview(next)
    requestAnimationFrame(() => document.getElementById(`${tabId}-${next ? 'preview' : 'write'}-tab`)?.focus())
  }
  const format = (kind: Format) => {
    const field = textarea.current
    if (!field) return
    const { change, from, to } = formatted(text, field.selectionStart, field.selectionEnd, kind)
    setText(apply(text, change))
    requestAnimationFrame(() => { field.focus(); field.setSelectionRange(from, to) })
  }
  const importFile = async (file?: File) => {
    if (!file) return
    setImportError('')
    if (file.size > 200_000 || !/\.(txt|md)$/i.test(file.name)) { setImportError('Choose a .txt or .md file smaller than 200 KB.'); return }
    try { setText(await file.text()); setPreview(false); if (!name) setName(file.name.replace(/\.(txt|md)$/i, '')); notify('Script imported.') }
    catch { setImportError('This file could not be read. Try pasting the text.') }
  }
  return <Modal title={discarding ? 'Discard your changes?' : script ? 'Edit script' : 'New script'} eyebrow="" className={`editor-modal ${discarding ? 'confirm-discard' : ''}`} onClose={requestClose}>
    {discarding ? <div className="discard-content"><p>Your edits haven’t been saved. You can keep editing or discard them.</p><div className="modal-footer"><button type="button" className="button secondary" onClick={onClose}>Discard changes</button><button ref={keepEditing} type="button" className="button primary" onClick={() => setDiscarding(false)}>Keep editing</button></div></div> : <form onSubmit={event => { event.preventDefault(); if (words) onSave(name.trim() || scriptName(text), text.trim()) }}>
      <div className="editor-topline">
        <div className="editor-tabs" role="tablist" aria-label="Script editor view" onKeyDown={event => {
          if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return
          event.preventDefault(); changeTab(event.key === 'Home' ? false : event.key === 'End' ? true : !preview)
        }}><button id={`${tabId}-write-tab`} type="button" role="tab" aria-selected={!preview} aria-controls={`${tabId}-write-panel`} tabIndex={preview ? -1 : 0} onClick={() => setPreview(false)}>Write</button><button id={`${tabId}-preview-tab`} type="button" role="tab" aria-selected={preview} aria-controls={`${tabId}-preview-panel`} tabIndex={preview ? 0 : -1} onClick={() => setPreview(true)}>Preview</button></div>
        <button type="button" className="import-button" onClick={() => fileInput.current?.click()}><Upload size={15} />Import</button>
      </div>
      {importError && <p className="editor-import-error" role="alert">{importError}</p>}
      {preview ? <div id={`${tabId}-preview-panel`} className="editor-preview" role="tabpanel" aria-labelledby={`${tabId}-preview-tab`} tabIndex={0}><MarkdownText text={text} /></div> : <div id={`${tabId}-write-panel`} className="editor-write-panel" role="tabpanel" aria-labelledby={`${tabId}-write-tab`}>
        <div className="format-toolbar" role="toolbar" aria-label="Markdown formatting">{([{ kind: 'bold', label: 'Bold', Icon: Bold }, { kind: 'italic', label: 'Italic', Icon: Italic }, { kind: 'heading', label: 'Heading', Icon: Heading2 }, { kind: 'list', label: 'Bullet list', Icon: List }, { kind: 'quote', label: 'Quote', Icon: Quote }] as const).map(({ kind, label, Icon }) => <button key={kind} type="button" aria-label={label} title={label} onMouseDown={event => event.preventDefault()} onClick={() => format(kind)}><Icon size={17} /></button>)}<span>Markdown</span></div>
        <textarea data-autofocus aria-label="Your script" ref={textarea} placeholder={'Paste or write your script…\n\nUse **bold**, *italics*, # headings, and lists.'} value={text} onChange={event => setText(event.target.value)} maxLength={200_000} required spellCheck onKeyDown={event => { if ((event.ctrlKey || event.metaKey) && ['b', 'i'].includes(event.key.toLowerCase())) { event.preventDefault(); format(event.key.toLowerCase() === 'b' ? 'bold' : 'italic') } }} />
      </div>}
      <input ref={fileInput} type="file" accept=".txt,.md,text/plain,text/markdown" hidden onChange={event => { void importFile(event.target.files?.[0]); event.target.value = '' }} />
      <div className="editor-meta"><span>{words} words · {formatTime(words / 140 * 60)} at 140 wpm</span><span>Formatting isn’t read aloud</span></div>
      <details className="optional-name"><summary>Library name <span>optional</span></summary><input aria-label="Library name" value={name} onChange={event => setName(event.target.value)} maxLength={100} placeholder={scriptName(text)} /></details>
      <div className="modal-footer"><button className="button secondary" type="button" onClick={requestClose}>Cancel</button><button className="button primary" type="submit" disabled={!words}>{script ? 'Save changes' : 'Create script'}<ArrowRight size={16} /></button></div>
    </form>}
  </Modal>
}
