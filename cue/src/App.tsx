import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import type { CSSProperties, ReactNode } from 'react'
import {
  AlignCenter, AlignLeft, ArrowLeft, ArrowRight, AudioLines,
  Check, ChevronDown, ChevronRight, Copy, Download, Expand,
  FileText, FlipHorizontal2, FlipVertical2, FolderOpen, Gauge, Keyboard, ListMusic,
  Maximize2, Mic, Minimize2, Minus, MoreHorizontal, Pause, Play, Plus, Repeat2, RotateCcw, Smartphone,
  Search, Settings2, SkipBack, SkipForward, Timer, Trash2,
  Type, Users, X,
} from 'lucide-react'
import { clamp, countWords as plainWordCount, formatTime, lineAtWord } from './engine.mjs'
import { layoutMarkdown, markdownText, markdownWordCount as countWords, parseMarkdown } from './markdown'
import { RichText } from './MarkdownText'
import { ScriptEditor } from './ScriptEditor'
import { makeReadingTempo, clockAtWord, wordAtClock } from './pacing'
import { readingOffset } from './scrolling'
import { useSmoothScroll } from './useSmoothScroll'
import { useVoiceFollow } from './useVoiceFollow'
import { useVoicePace } from './useVoicePace'
import { VoiceSetup } from './VoiceSetup'
import { defaultSettings, loadWorkspace, readWorkspace, STORAGE_KEY } from './model'
import type { Script, Settings } from './model'
import { Modal } from './Modal'
import { ConnectDialog } from './ConnectDialog'
import { createId } from './identity'
import { LiveEditor } from './LiveEditor'
import type { LiveSession } from './live'
import type { Library } from './LiveApp'

type ModalType = 'editor' | 'shortcuts' | 'delete' | 'connect' | 'receive' | 'voice-setup' | null
type View = 'studio' | 'library'

function IconButton({ label, children, onClick, className = '', active = false, disabled = false, caption, id, expanded, popup }: {
  label: string; children: ReactNode; onClick?: () => void; className?: string; active?: boolean; disabled?: boolean; caption?: string; id?: string; expanded?: boolean; popup?: 'menu' | 'dialog'
}) {
  return <button type="button" id={id} className={`icon-button ${active ? 'is-active' : ''} ${className}`} title={label} aria-label={label} aria-pressed={active || undefined} aria-expanded={expanded} aria-haspopup={popup} onClick={onClick} disabled={disabled}>{children}{caption && <span className="mobile-caption">{caption}</span>}</button>
}

function Toggle({ label, checked, onChange, icon, detail }: { label: string; checked: boolean; onChange: () => void; icon: ReactNode; detail?: string }) {
  return <button type="button" role="switch" aria-checked={checked} onClick={onChange} className="toggle-row">
    <span className="toggle-label">{icon}<span>{label}{detail && <small>{detail}</small>}</span></span>
    <span className={`switch ${checked ? 'checked' : ''}`}><span /></span>
  </button>
}

const shortcuts = [
  ['Play / pause', ['Space']], ['Previous / next line', ['←', '→']], ['Slower / faster', ['↓', '↑']],
  ['Back / forward 10 seconds', ['J', 'L']], ['Smaller / larger text', ['−', '+']],
  ['Restart script', ['Home']], ['Focus mode', ['F']], ['Mirror text', ['M']],
  ['Leave focus mode / close dialog', ['Esc']], ['Keyboard shortcuts', ['?']],
]

/** How a script looks on a screen belongs to that screen. Its pace belongs to everyone. */
const LIVE_LOOK = 'cue-live-look'
const readLook = () => { try { return JSON.parse(localStorage.getItem(LIVE_LOOK) || 'null') || {} } catch { return {} } }
const quiet = () => () => {}
const alone = () => null

/** Alone, or in a live session of Producer: then the script, the pace and the place come from there. */
export default function App({ live, library }: { live?: LiveSession; library?: Library } = {}) {
  const [initial] = useState(() => !live ? loadWorkspace() : library ? readWorkspace(library.saved) : { ...readWorkspace({ scripts: [], settings: readLook() }), activeId: '' })
  const session = useSyncExternalStore(live?.subscribe || quiet, live?.snapshot || alone)
  const reader = session?.role === 'reader'
  const [editing, setEditing] = useState(session?.role === 'editor')
  const [idle, setIdle] = useState(false)
  const [scripts, setScripts] = useState<Script[]>(initial.scripts)
  const [deleting, setDeleting] = useState<string | null>(null)
  const [ownId, setActiveId] = useState(initial.activeId)
  const activeId = live ? library ? session!.script : 'live' : ownId
  const [ownSettings, setOwnSettings] = useState<Settings>(initial.settings)
  const { speed: livePace, natural: liveNatural, loop: liveLoop } = session?.play || ownSettings
  const settings = useMemo<Settings>(() => live ? { ...ownSettings, speed: livePace, natural: liveNatural, loop: liveLoop, follow: reader ? 'timed' : ownSettings.follow } : ownSettings, [live, ownSettings, livePace, liveNatural, liveLoop, reader])
  const settingsRef = useRef(settings)
  settingsRef.current = settings
  const setSettings = useCallback((change: Settings | ((previous: Settings) => Settings)) => {
    const before = settingsRef.current, next = typeof change === 'function' ? change(before) : change
    settingsRef.current = next
    setOwnSettings(next)
    if (live && (next.speed !== before.speed || next.natural !== before.natural || next.loop !== before.loop)) live.control({ speed: next.speed, natural: next.natural, loop: next.loop })
  }, [live])
  const [speedInput, setSpeedInput] = useState(String(initial.settings.speed))
  const [word, setWord] = useState(initial.positions[initial.activeId] || 0)
  const wordRef = useRef(word)
  const voiceControl = useRef<{ stop: () => void } | null>(null)
  const positions = useRef<Record<string, number>>(initial.positions)
  const [ownPlaying, setPlaying] = useState(false)
  const [countdown, setCountdown] = useState<number | null>(null)
  const [focusMode, setFocusMode] = useState(false)
  const [view, setView] = useState<View>('studio')
  const [modal, setModal] = useState<ModalType>(location.pathname === '/voice-setup' ? 'voice-setup' : null)
  const [editingScript, setEditingScript] = useState<Script | null>(null)
  const [menuOpen, setMenuOpen] = useState(false)
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [query, setQuery] = useState('')
  const [toast, setToast] = useState('')
  const [storageAvailable, setStorageAvailable] = useState(initial.storageAvailable)
  const [stageSize, setStageSize] = useState({ width: 0, height: 0 })
  const [fontReady, setFontReady] = useState(false)
  const [received, setReceived] = useState<{ title: string; text: string; error?: string } | null>(null)
  const gesture = useRef<{ y: number; word: number; moved: boolean; ratio: number } | null>(null)
  const ignoreClick = useRef(false)
  const stageRef = useRef<HTMLDivElement>(null)
  const studioRef = useRef<HTMLDivElement>(null)
  const lastSave = useRef(0)
  const liveTitle = session?.title || '', liveText = session?.text || ''
  const activeScript = useMemo<Script | undefined>(() => {
    const own = scripts.find(script => script.id === activeId)
    if (!live) return own
    return activeId ? { id: activeId, title: liveTitle, text: liveText, updated: own?.updated || 0, color: own?.color || 'green' } : undefined
  }, [scripts, activeId, live, liveTitle, liveText])
  const voiceEnabled = settings.follow === 'voice'
  const playing = live && !voiceEnabled ? session!.play.playing : ownPlaying
  const plainText = useMemo(() => markdownText(activeScript?.text || ''), [activeScript?.text])
  const blocks = useMemo(() => parseMarkdown(activeScript?.text || ''), [activeScript?.text])
  const total = useMemo(() => blocks.reduce((count, block) => count + plainWordCount(block.runs.map(run => run.text).join('')), 0), [blocks])
  const tempo = useMemo(() => makeReadingTempo(blocks, settings.natural), [blocks, settings.natural])
  const [readingClock, setReadingClock] = useState(() => clockAtWord(word, tempo))
  const clockRef = useRef(readingClock)
  useEffect(() => {
    if (live) return
    const boundedWord = clamp(wordRef.current, 0, tempo.total)
    wordRef.current = boundedWord; setWord(boundedWord)
    clockRef.current = clockAtWord(boundedWord, tempo); setReadingClock(clockRef.current)
    // A copy has the same words, so the tempo alone does not tell that another script is open.
  }, [tempo, live, activeId, activeScript?.updated])
  const actualFontSize = settings.fontSize * (stageSize.width < 500 ? 0.75 : 1)
  const lineHeight = actualFontSize * settings.spacing
  const elapsed = readingClock / settings.speed * 60
  const duration = total / settings.speed * 60
  const progress = total ? word / total * 100 : 0
  const complete = total > 0 && word >= total
  const filteredScripts = scripts.filter(script => `${script.title} ${script.text}`.toLowerCase().includes(query.toLowerCase())).sort((a, b) => b.updated - a.updated)
  const updateSetting = <K extends keyof Settings>(key: K, value: Settings[K]) => setSettings(prev => ({ ...prev, [key]: value }))
  const notify = useCallback((message: string) => setToast(message), [])

  useEffect(() => { if (!toast) return; const id = window.setTimeout(() => setToast(''), 4000); return () => clearTimeout(id) }, [toast])
  useEffect(() => {
    if (!menuOpen) return
    const menu = document.getElementById('script-options-menu')!
    const items = () => Array.from(menu.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')).filter(item => item.offsetParent !== null)
    items()[0]?.focus({ preventScroll: true })
    const keydown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault(); event.stopPropagation(); setMenuOpen(false)
        document.getElementById('script-options-button')?.focus({ preventScroll: true })
      } else if (['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) {
        event.preventDefault(); event.stopPropagation()
        const options = items(), current = options.indexOf(document.activeElement as HTMLButtonElement)
        const index = event.key === 'Home' ? 0 : event.key === 'End' ? options.length - 1 : (current + (event.key === 'ArrowDown' ? 1 : -1) + options.length) % options.length
        options[index]?.focus({ preventScroll: true })
      } else if (event.key === 'Tab') setMenuOpen(false)
    }
    menu.addEventListener('keydown', keydown)
    return () => menu.removeEventListener('keydown', keydown)
  }, [menuOpen])
  useEffect(() => { void document.fonts.ready.then(() => setFontReady(true)) }, [])
  useEffect(() => { setSpeedInput(String(settings.speed)) }, [settings.speed])
  useEffect(() => {
    const resize = () => {
      document.documentElement.style.setProperty('--visual-height', `${window.visualViewport?.height || innerHeight}px`)
    }
    resize()
    window.addEventListener('resize', resize)
    window.visualViewport?.addEventListener('resize', resize)
    return () => { window.removeEventListener('resize', resize); window.visualViewport?.removeEventListener('resize', resize) }
  }, [])
  useEffect(() => {
    const token = location.pathname.match(/^\/receive\/([A-Za-z0-9_-]{32})$/)?.[1]
    if (!token) return
    const controller = new AbortController()
    fetch(`/api/handoff/${token}`, { signal: controller.signal }).then(async response => {
      const data = await response.json()
      if (!response.ok) throw new Error(data.error || 'This script link is unavailable.')
      setReceived({ title: data.title, text: data.text }); setEditingScript(null); setModal('receive')
    }).catch(error => { if (error.name !== 'AbortError') { setReceived({ title: '', text: '', error: error.message }); setModal('receive') } })
    return () => controller.abort()
  }, [])

  const persist = useCallback(() => {
    positions.current[activeId] = wordRef.current
    if (library) { library.save.save({ scripts, activeId, settings, positions: positions.current }); return }
    try {
      if (live) { localStorage.setItem(LIVE_LOOK, JSON.stringify(settings)); return }
      localStorage.setItem(STORAGE_KEY, JSON.stringify({ scripts, activeId, settings, positions: positions.current }))
      setStorageAvailable(true)
    } catch { setStorageAvailable(false) }
  }, [scripts, activeId, settings, live, library])
  useEffect(() => { persist() }, [persist])
  useEffect(() => {
    if (live ? performance.now() - lastSave.current > 5000 : !playing || performance.now() - lastSave.current > 2500) { persist(); lastSave.current = performance.now() }
  }, [word, playing, persist, live])
  useEffect(() => {
    const save = () => { persist(); library?.save.leave() }
    const visibility = () => { if (document.hidden) { if (!live) { setPlaying(false); setCountdown(null) } persist() } }
    window.addEventListener('pagehide', save)
    document.addEventListener('visibilitychange', visibility)
    return () => { window.removeEventListener('pagehide', save); document.removeEventListener('visibilitychange', visibility) }
  }, [persist, live, library])

  useLayoutEffect(() => {
    if (!stageRef.current) return
    const observer = new ResizeObserver(entries => {
      const { width, height } = entries[0].contentRect
      setStageSize({ width, height })
    })
    observer.observe(stageRef.current)
    return () => observer.disconnect()
  }, [view, activeId])

  const lines = useMemo(() => {
    const context = document.createElement('canvas').getContext('2d')!
    const padding = focusMode && stageSize.width >= 760 ? stageSize.width * .16 : stageSize.width < 500 ? 52 : 112
    return layoutMarkdown(blocks, Math.max(100, stageSize.width - padding), actualFontSize, settings.spacing, (run, size, heading) => {
      context.font = `${run.italic ? 'italic ' : ''}${run.bold || heading ? 800 : 600} ${run.code ? size * .86 : size}px ${run.code ? 'monospace' : 'Manrope, sans-serif'}`
      return context.measureText(run.text).width
    })
  }, [blocks, actualFontSize, settings.spacing, stageSize.width, fontReady, focusMode])
  useEffect(() => {
    if (live || !playing || !total || voiceEnabled) return
    let frame = 0
    let previous = performance.now()
    let lastUpdate = previous
    const tick = (now: number) => {
      const delta = Math.max(0, Math.min(1, (now - previous) / 1000))
      previous = now
      clockRef.current += delta * settings.speed / 60
      let position = wordAtClock(clockRef.current, tempo)
      if (position >= total) {
        if (settings.loop) { position = 0; clockRef.current = 0 }
        else { clockRef.current = total; setReadingClock(total); wordRef.current = total; setWord(total); setPlaying(false); notify('That’s a wrap. Nicely done.'); return }
      }
      wordRef.current = position
      if (now - lastUpdate >= 28) { setWord(position); setReadingClock(clockRef.current); lastUpdate = now }
      frame = requestAnimationFrame(tick)
    }
    frame = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(frame)
  }, [live, playing, voiceEnabled, settings.speed, settings.loop, total, tempo, notify])
  const livePlay = session?.play, liveDelay = (session?.delay || 0) + (session?.extraDelay || 0)
  useLayoutEffect(() => {
    if (!live) return
    let frame = 0, last = -Infinity
    const tick = (now: number) => {
      if (now - last >= 28) {
        const position = live.position(), left = live.countdown()
        last = now
        wordRef.current = position; setWord(position)
        clockRef.current = clockAtWord(position, live.tempo()); setReadingClock(clockRef.current)
        // A screen that joins during a long delay has nothing to count down to yet.
        setCountdown(left > 0 && left <= 11 ? Math.ceil(left) : null)
      }
      if (live.state.play.playing) frame = requestAnimationFrame(tick)
    }
    tick(performance.now())
    return () => cancelAnimationFrame(frame)
  }, [live, livePlay, liveText, liveDelay])

  useEffect(() => {
    if (live || countdown === null) return
    if (countdown <= 0) { setCountdown(null); setPlaying(true); return }
    const id = window.setTimeout(() => setCountdown(value => value === null ? null : value - 1), 1000)
    return () => clearTimeout(id)
  }, [countdown, live])

  const seek = useCallback((position: number) => {
    if (reader) return
    const value = clamp(position, 0, total)
    wordRef.current = value
    clockRef.current = clockAtWord(value, tempo)
    setReadingClock(clockRef.current)
    setWord(value)
    setCountdown(null)
    if (voiceEnabled) { voiceControl.current?.stop(); setPlaying(false) }
    if (value >= total) setPlaying(false)
    live?.control({ pos: value, ...(voiceEnabled || value >= total || live.countdown() > 0 ? { playing: false } : {}) })
  }, [total, tempo, voiceEnabled, live, reader])

  const seekByTime = useCallback((seconds: number) => {
    const target = clamp(clockRef.current + seconds * settings.speed / 60, 0, total)
    seek(wordAtClock(target, tempo))
    clockRef.current = target
    setReadingClock(target)
  }, [settings.speed, total, tempo, seek])

  const voiceAdvance = useCallback((position: number) => {
    const next = clamp(position, 0, total)
    if (next <= wordRef.current) return
    wordRef.current = next; setWord(next)
    clockRef.current = clockAtWord(next, tempo); setReadingClock(clockRef.current)
    live?.control({ pos: next, playing: false })
    if (next >= total) { setPlaying(false); notify('End of script.') }
  }, [total, tempo, notify, live])
  const voiceStopped = useCallback(() => setPlaying(false), [])
  const voice = useVoiceFollow({ text: plainText, wordRef, onAdvance: voiceAdvance, onStop: voiceStopped, language: settings.language, live: Boolean(live) })
  const voicePosition = useVoicePace(word, voiceEnabled && playing, voice.speaking, total, `${activeId}:${session?.epoch ?? activeScript?.updated}:${voiceEnabled}`)
  const readingPosition = voiceEnabled ? voicePosition : word
  const activeLine = lineAtWord(lines, readingPosition)
  const activeLineInfo = lines[activeLine]
  const activeLineHeight = activeLineInfo?.lineHeight || lineHeight
  const offset = readingOffset(lines, readingPosition, stageSize.height, settings.mode === 'continuous' || voiceEnabled)
  const scrollingRef = useSmoothScroll(offset, `${activeId}:${view}:${stageSize.width}:${stageSize.height}:${fontReady}`, voiceEnabled)
  voiceControl.current = voice
  useEffect(() => { if (!playing) voice.stop() }, [playing, voice.stop])
  // A new live take, even with identical words, must never inherit a microphone or transcript.
  useLayoutEffect(() => { setPlaying(false); setCountdown(null); voice.stop() }, [voiceEnabled, settings.language, voice.stop, session?.epoch])
  const wasVoice = useRef(voiceEnabled)
  useEffect(() => {
    if (voiceEnabled && !wasVoice.current) live?.control({ playing: false })
    wasVoice.current = voiceEnabled
  }, [voiceEnabled, live])
  // Someone else started the script at a pace. Two leaders would pull it apart.
  useEffect(() => { if (live && voiceEnabled && livePlay?.playing) { setPlaying(false); voiceControl.current?.stop() } }, [live, voiceEnabled, livePlay])

  const togglePlay = useCallback(() => {
    if (!total || !fontReady || !stageSize.height) return
    if (voiceEnabled && !voice.ready) return
    if (reader) return
    if (live && !voiceEnabled) {
      const { play } = live.state, position = live.position()
      live.control(play.playing ? { playing: false } : { playing: true, pos: position >= total ? 0 : position, countdown: settings.countdown })
      return
    }
    if (countdown !== null) { setCountdown(null); return }
    if (playing) { voice.stop(); setPlaying(false); return }
    if (wordRef.current >= total) { wordRef.current = 0; clockRef.current = 0; setReadingClock(0); setWord(0) }
    if (voiceEnabled) { setCountdown(null); if (voice.start()) setPlaying(true); return }
    if (settings.countdown) setCountdown(settings.countdown)
    else setPlaying(true)
  }, [live, reader, countdown, playing, total, settings.countdown, voiceEnabled, voice.ready, voice.start, voice.stop, fontReady, stageSize.height])

  const goLine = useCallback((direction: number) => {
    const current = lineAtWord(lines, wordRef.current)
    seek(lines[clamp(current + direction, 0, Math.max(0, lines.length - 1))]?.start || 0)
  }, [lines, seek])

  const leaveFocus = useCallback(async () => {
    setFocusMode(false)
    if (document.fullscreenElement) { try { await document.exitFullscreen() } catch { /* focus layout remains usable */ } }
  }, [])

  const toggleFocus = useCallback(() => {
    if (focusMode) void leaveFocus()
    else setFocusMode(true)
  }, [focusMode, leaveFocus])

  const fullscreen = async () => {
    if (document.fullscreenElement) { await leaveFocus(); return }
    setFocusMode(true)
    try { await studioRef.current?.requestFullscreen() }
    catch { notify('Focus mode is on. Your browser did not allow fullscreen.') }
  }
  useEffect(() => {
    const onChange = () => { if (!document.fullscreenElement) setFocusMode(false) }
    document.addEventListener('fullscreenchange', onChange)
    return () => document.removeEventListener('fullscreenchange', onChange)
  }, [])
  useEffect(() => {
    if ((modal || settingsOpen) && document.fullscreenElement) void document.exitFullscreen().catch(() => {})
    if ((modal || settingsOpen) && !live) { setPlaying(false); setCountdown(null); voiceControl.current?.stop() }
  }, [modal, settingsOpen, live])

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented) return
      const target = event.target as HTMLElement
      if (modal || settingsOpen || menuOpen) return
      if (event.key === 'Escape') {
        event.preventDefault(); void leaveFocus(); setSettingsOpen(false); setMenuOpen(false); return
      }
      if (event.metaKey || event.ctrlKey || event.altKey || target.matches('input, textarea, select, [contenteditable="true"]')) return
      if (event.code === 'Space' && target.closest('button, a')) return
      const key = event.key.toLowerCase()
      if ([' ', 'arrowleft', 'arrowright', 'arrowup', 'arrowdown', 'home', 'j', 'l', 'f', 'm', '?', '+', '=', '-', 'escape'].includes(key)) event.preventDefault()
      switch (key) {
        case ' ': if (!event.repeat) togglePlay(); break
        case 'arrowleft': goLine(-1); break
        case 'arrowright': goLine(1); break
        case 'arrowup': setSettings(prev => ({ ...prev, speed: clamp(prev.speed + 10, 40, 300) })); break
        case 'arrowdown': setSettings(prev => ({ ...prev, speed: clamp(prev.speed - 10, 40, 300) })); break
        case 'j': seekByTime(-10); break
        case 'l': seekByTime(10); break
        case 'home': seek(0); break
        case '+': case '=': setSettings(prev => ({ ...prev, fontSize: clamp(prev.fontSize + 2, 28, 88) })); break
        case '-': setSettings(prev => ({ ...prev, fontSize: clamp(prev.fontSize - 2, 28, 88) })); break
        case 'f': toggleFocus(); break
        case 'm': setSettings(prev => ({ ...prev, mirror: !prev.mirror })); break
        case '?': setModal('shortcuts'); break
      }
    }
    document.addEventListener('keydown', onKey)
    return () => document.removeEventListener('keydown', onKey)
  }, [modal, settingsOpen, menuOpen, togglePlay, goLine, seek, seekByTime, settings.speed, toggleFocus, leaveFocus])

  // Studio opened for the first time: put the first script on the stage.
  const begun = useRef(false)
  useEffect(() => {
    if (!live || !library || begun.current) return
    begun.current = true
    const first = initial.scripts.find(script => script.id === initial.activeId)
    if (!live.state.script && first) live.load(first, initial.positions[first.id] || 0)
  }, [live, library, initial])
  // The library keeps what everyone wrote in the live script, once Producer has it there.
  // It must never know more than the live script, which replaces it after a restart.
  const { title: agreedTitle, text: agreedText } = session?.agreed || { title: '', text: '' }
  useEffect(() => {
    if (!library || !activeId) return
    setScripts(previous => {
      const own = previous.find(script => script.id === activeId)
      if (own?.title === agreedTitle && own.text === agreedText) return previous
      const kept: Script = { id: activeId, title: agreedTitle, text: agreedText, updated: Date.now(), color: own?.color || 'green' }
      return own ? previous.map(script => script.id === activeId ? kept : script) : [...previous, kept]
    })
  }, [library, activeId, agreedTitle, agreedText])
  // Producer can still acknowledge edits to the old script while a switch is
  // waiting. Keep it until the replacement (or an empty stage) is confirmed.
  useEffect(() => {
    if (!library || !deleting || activeId === deleting) return
    if (scripts.some(script => script.id === deleting)) {
      delete positions.current[deleting]
      setScripts(previous => previous.filter(script => script.id !== deleting))
      return
    }
    // The persistence effect above has now queued the library without this script.
    setDeleting(null)
    void library.save.sure().then(kept => { if (kept) notify('Script deleted.') })
  }, [library, activeId, deleting, scripts, notify])
  // Words that found no place in the live script become a script here, where they last.
  // The draft goes only when that script is saved.
  const drafts = session?.drafts
  const saving = useSyncExternalStore(library?.save.subscribe || quiet, library?.save.snapshot || alone)
  useEffect(() => {
    if (!live || !library || !drafts?.length) return
    const added = drafts.filter(draft => !scripts.some(script => script.id === draft.id))
    if (added.length) {
      setScripts(previous => [...previous, ...added.map(({ id, title, text }): Script => ({ id, title: `${title || 'Untitled script'} (your version)`, text, updated: Date.now(), color: 'orange' }))])
      notify('Changes that did not fit are in your scripts, as “your version”.')
      return
    }
    const saved = drafts.find(draft => library.save.holds(draft.id))
    if (saved) live.dropDraft(saved.id)
  }, [live, library, drafts, scripts, saving, notify])
  useEffect(() => live?.onNotice(notify), [live, notify])
  // A screen in front of a camera must not fall asleep.
  useEffect(() => {
    if (!reader || !('wakeLock' in navigator)) return
    let lock: WakeLockSentinel | null = null, gone = false
    const hold = () => { if (!document.hidden) navigator.wakeLock.request('screen').then(held => { if (gone) void held.release(); else lock = held }).catch(() => {}) }
    hold()
    document.addEventListener('visibilitychange', hold)
    return () => { gone = true; document.removeEventListener('visibilitychange', hold); void lock?.release() }
  }, [reader])
  useEffect(() => {
    if (!reader) return
    let timer = 0
    const wake = () => { setIdle(false); clearTimeout(timer); timer = window.setTimeout(() => setIdle(true), 3500) }
    wake()
    const events = ['pointermove', 'pointerdown', 'keydown', 'focusin']
    events.forEach(name => document.addEventListener(name, wake))
    return () => { clearTimeout(timer); events.forEach(name => document.removeEventListener(name, wake)) }
  }, [reader])

  const selectScript = (script: Script) => {
    positions.current[activeId] = wordRef.current
    voice.stop(); setPlaying(false); setCountdown(null)
    if (script.id === deleting) { setDeleting(null); notify('Script kept.') }
    if (live) { live.load(script, positions.current[script.id] || 0); setView('studio'); setMenuOpen(false); return }
    setActiveId(script.id)
    const nextWord = positions.current[script.id] || 0
    wordRef.current = nextWord; setWord(nextWord)
    setView('studio'); setMenuOpen(false)
  }
  const openEditor = (script: Script | null) => {
    if (live && script) { setEditing(!editing || view !== 'studio'); setView('studio'); setMenuOpen(false); return }
    setPlaying(false); setCountdown(null); setEditingScript(script); setModal('editor'); setMenuOpen(false)
  }
  const saveScript = (title: string, text: string) => {
    const id = editingScript?.id || createId()
    const saved: Script = { id, title, text, updated: Date.now(), color: editingScript?.color || ['green', 'purple', 'orange'][scripts.length % 3] }
    setScripts(prev => editingScript ? prev.map(s => s.id === id ? saved : s) : [...prev, saved])
    positions.current[id] = 0
    if (live) {
      live.load(saved); setModal(null); setView('studio')
      // It says so when it is true. Until then the page shows what is wrong.
      setTimeout(() => void library?.save.sure().then(kept => { if (kept) notify('Script saved.') }), 60)
      return
    }
    wordRef.current = 0; setWord(0)
    setActiveId(id); setModal(null); setView('studio')
    notify(editingScript ? 'Changes saved.' : 'Script saved.')
  }
  const exportScript = () => {
    if (!activeScript) return
    const url = URL.createObjectURL(new Blob([activeScript.text], { type: 'text/markdown;charset=utf-8' }))
    const anchor = document.createElement('a'); anchor.href = url
    anchor.download = `${activeScript.title.replace(/[^a-z0-9 _-]/gi, '').trim() || 'script'}.md`
    anchor.click(); setTimeout(() => URL.revokeObjectURL(url), 1000)
    setMenuOpen(false); notify('Markdown script exported.')
  }
  const duplicateScript = () => {
    if (!activeScript) return
    const copy = { ...activeScript, id: createId(), title: `${activeScript.title} (copy)`, updated: Date.now() }
    setScripts(prev => [...prev, copy]); selectScript(copy); notify('Script duplicated.')
  }
  const deleteScript = () => {
    const next = scripts.filter(s => s.id !== activeId)
    voice.stop(); setPlaying(false); setCountdown(null)
    if (live) {
      setDeleting(activeId)
      live.load(next[0] || { id: '', title: '', text: '' }, positions.current[next[0]?.id] || 0)
      setModal(null); notify('Deleting script…')
      return
    }
    setScripts(next); delete positions.current[activeId]
    const nextId = next[0]?.id || ''; setActiveId(nextId)
    wordRef.current = positions.current[nextId] || 0; setWord(wordRef.current)
    setModal(null); notify('Script deleted from this device.')
  }

  const settingsPanel = <>
    {reader ? <section className="setting-section"><div className="setting-title"><label htmlFor="screen-delay"><Timer size={15} /> Delay this screen</label><span>{session.delay ? `${session.delay} s from Producer +` : ''} {session.extraDelay}<small> s</small></span></div><input id="screen-delay" className="range" type="range" min={0} max={30} step={.5} value={session.extraDelay} onChange={event => live!.waitLonger(Number(event.target.value))} style={{ '--range-progress': `${session.extraDelay / 30 * 100}%` } as CSSProperties} /><p className="voice-setting-note">For a screen that must match a delayed stream.</p></section> : <><section className="setting-section follow-section"><div className="setting-title">Follow</div><div className="segmented follow-options"><button aria-pressed={!voiceEnabled} className={!voiceEnabled ? 'selected' : ''} onClick={() => updateSetting('follow', 'timed')}>Set pace</button><button aria-pressed={voiceEnabled} className={voiceEnabled ? 'selected' : ''} onClick={() => updateSetting('follow', 'voice')}>My voice</button></div>{voiceEnabled && <><label className="voice-language">Speech language<select aria-label="Speech language" value={settings.language} onChange={event => updateSetting('language', event.target.value)}><option value="en-US">English (US)</option><option value="en-GB">English (UK)</option><option value="en-AU">English (Australia)</option><option value="es-ES">Español</option><option value="fr-FR">Français</option><option value="de-DE">Deutsch</option><option value="pt-BR">Português</option></select></label><p className="voice-setting-note">{voice.local ? 'Only matched words move the script. Speech stays on this computer.' : 'Only matched words move the script. Your browser’s speech service may process audio online.'}</p></>}</section>
    {!voiceEnabled && <section className="setting-section speed-section">
      <div className="setting-title"><label htmlFor="reading-speed"><Gauge size={15} /> Reading speed</label><span className="shortcut-hint">↓ ↑</span></div>
      <div className="speed-adjust"><IconButton label="Decrease speed" onClick={() => updateSetting('speed', clamp(settings.speed - 10, 40, 300))} disabled={settings.speed <= 40}><Minus size={17} /></IconButton><div><input aria-label="Words per minute" type="number" min={40} max={300} value={speedInput} onChange={e => setSpeedInput(e.target.value)} onBlur={() => { const speed = clamp(Number(speedInput) || settings.speed, 40, 300); updateSetting('speed', speed); setSpeedInput(String(speed)) }} onKeyDown={e => { if (e.key === 'Enter') e.currentTarget.blur() }} /><span>words / min</span></div><IconButton label="Increase speed" onClick={() => updateSetting('speed', clamp(settings.speed + 10, 40, 300))} disabled={settings.speed >= 300}><Plus size={17} /></IconButton></div>
      <input id="reading-speed" aria-label="Reading speed" className="range mint-range" type="range" min={40} max={300} step={5} value={settings.speed} onChange={e => updateSetting('speed', Number(e.target.value))} style={{ '--range-progress': `${(settings.speed - 40) / 260 * 100}%` } as CSSProperties} />
      <div className="range-captions"><span>Take it slow</span><span>Pick up the pace</span></div>
    </section>}</>}
    <section className="setting-section">
      <div className="setting-title"><label htmlFor="font-size"><Type size={15} /> Text size</label><span>{Math.round(actualFontSize)}<small> px</small></span></div>
      <div className="font-slider"><span>Aa</span><input id="font-size" className="range" type="range" min={28} max={88} step={2} value={settings.fontSize} onChange={e => updateSetting('fontSize', Number(e.target.value))} style={{ '--range-progress': `${(settings.fontSize - 28) / 60 * 100}%` } as CSSProperties} /><span>Aa</span></div>
      <div className="setting-title subsetting"><span>Line spacing</span><span className="setting-value">{settings.spacing === 1.3 ? 'Compact' : settings.spacing === 1.55 ? 'Comfortable' : 'Spacious'}</span></div>
      <div className="segmented spacing-options">{[1.3, 1.55, 1.85].map((spacing, i) => <button key={spacing} onClick={() => updateSetting('spacing', spacing)} className={settings.spacing === spacing ? 'selected' : ''} aria-pressed={settings.spacing === spacing} aria-label={['Compact line spacing', 'Comfortable line spacing', 'Spacious line spacing'][i]}><span className={`spacing-icon spacing-${i}`}><i /><i /><i /></span></button>)}</div>
      <div className="setting-title subsetting"><span>Alignment</span><div className="segmented align-options"><button title="Align left" aria-label="Align left" aria-pressed={settings.align === 'left'} onClick={() => updateSetting('align', 'left')} className={settings.align === 'left' ? 'selected' : ''}><AlignLeft size={15} /></button><button title="Align center" aria-label="Align center" aria-pressed={settings.align === 'center'} onClick={() => updateSetting('align', 'center')} className={settings.align === 'center' ? 'selected' : ''}><AlignCenter size={15} /></button></div></div>
    </section>
    <section className="setting-section theme-section"><div className="setting-title"><span>Reading background</span></div><div className="theme-options">{(['forest', 'dusk', 'ember', 'mono'] as const).map(theme => <button key={theme} onClick={() => updateSetting('theme', theme)} aria-label={`${theme} theme`} title={`${theme[0].toUpperCase() + theme.slice(1)} theme`} aria-pressed={settings.theme === theme} className={`theme-swatch ${theme} ${settings.theme === theme ? 'selected' : ''}`}><span className="swatch-color">{settings.theme === theme && <Check size={17} />}</span><span className="swatch-label">{theme[0].toUpperCase() + theme.slice(1)}</span></button>)}</div></section>
    <section className="setting-section extras-section">
      {!voiceEnabled && !reader && <Toggle label="Natural pacing" icon={<AudioLines size={16} />} checked={settings.natural} onChange={() => updateSetting('natural', !settings.natural)} detail="Pauses at punctuation and paragraph breaks" />}
      <Toggle label="Mirror text" icon={<FlipHorizontal2 size={16} />} checked={settings.mirror} onChange={() => updateSetting('mirror', !settings.mirror)} />
      <Toggle label="Reading guide" icon={<ListMusic size={16} />} checked={settings.guide} onChange={() => updateSetting('guide', !settings.guide)} />
      {!voiceEnabled && !reader && <div className="countdown-setting"><span><Timer size={16} /> Start countdown</span><select aria-label="Start countdown" value={settings.countdown} onChange={e => updateSetting('countdown', Number(e.target.value))}><option value={0}>Off</option><option value={3}>3 sec</option><option value={5}>5 sec</option><option value={10}>10 sec</option></select></div>}
      <details className="more-settings"><summary>More options<ChevronDown size={14} /></summary><Toggle label="Flip vertically" icon={<FlipVertical2 size={16} />} checked={settings.flip} onChange={() => updateSetting('flip', !settings.flip)} />{!voiceEnabled && <>{!reader && <Toggle label="Loop script" icon={<Repeat2 size={16} />} checked={settings.loop} onChange={() => updateSetting('loop', !settings.loop)} />}<label className="scroll-mode-label">Scroll style<select value={settings.mode} onChange={e => updateSetting('mode', e.target.value as Settings['mode'])}><option value="lyrics">Lyrics · line by line</option><option value="continuous">Continuous · smooth</option></select></label></>}</details>
    </section>
  </>

  return <div className={`app simple-app view-${view} ${voiceEnabled ? 'voice-mode' : ''} ${playing ? 'is-reading' : ''} ${focusMode ? 'focus-mode' : ''} ${reader ? `live-reader ${idle && !settingsOpen ? 'is-idle' : ''}` : ''}`}>
    {!reader && <header className="topbar">
      <a className="brand" href="#" onClick={event => { event.preventDefault(); setView('studio') }} aria-label="Cue studio"><span className="brand-symbol"><i /><i /><i /></span>cue<span className="brand-period">.</span></a>
      <nav className="reader-actions" aria-label="Reader actions">
        {live && <span className={`live-status ${session!.status}`} role="status" title={session!.status === 'on' ? 'Screens and people that are connected' : undefined}>{session!.status === 'on' ? <><Users size={15} />{session!.people.length}<span> connected</span></> : 'Reconnecting…'}</span>}
        {(!live || library) && <button className={`button library-button ${view === 'library' ? 'selected' : ''}`} aria-label={view === 'library' ? 'Back to prompter' : 'Script library'} onClick={() => { setView(view === 'library' ? 'studio' : 'library'); setPlaying(false); setCountdown(null) }}>{view === 'library' ? <ArrowLeft size={18} /> : <FolderOpen size={18} />}<span>{view === 'library' ? 'Back' : 'Scripts'}</span></button>}
        <button className={`button edit-script ${editing && live && view === 'studio' ? 'selected' : ''}`} aria-expanded={live ? editing && view === 'studio' : undefined} onClick={() => openEditor(activeScript || null)} aria-label={activeScript ? 'Edit script' : 'New script'}><FileText size={17} /><span>{activeScript ? 'Edit' : 'New'}</span></button>
        <button className={`button voice-button ${voiceEnabled ? 'selected' : ''}`} aria-label="Voice follow" aria-pressed={voiceEnabled} onClick={() => updateSetting('follow', voiceEnabled ? 'timed' : 'voice')}><Mic size={18} /><span>Voice</span></button>
        <IconButton label="Reading settings" className="header-settings-button" onClick={() => setSettingsOpen(true)}><Settings2 size={19} /></IconButton>
        <div className="more-menu-wrap"><IconButton id="script-options-button" label="Script options" caption="More" expanded={menuOpen} popup="menu" onClick={() => setMenuOpen(!menuOpen)}><MoreHorizontal size={22} /></IconButton>{menuOpen && <><div className="menu-dismiss" onClick={() => { setMenuOpen(false); document.getElementById('script-options-button')?.focus({ preventScroll: true }) }} /><div id="script-options-menu" className="dropdown-menu" role="menu" aria-label="Script options">
          {!live && <button role="menuitem" onClick={() => { setMenuOpen(false); setModal('connect') }}><Smartphone size={16} />Open on another device</button>}
          <button role="menuitem" onClick={() => { setMenuOpen(false); toggleFocus() }}><Expand size={16} />Focus mode<kbd>F</kbd></button>
          <button role="menuitem" className="menu-fullscreen" onClick={() => { setMenuOpen(false); void fullscreen() }}><Maximize2 size={16} />Enter fullscreen</button>
          <button role="menuitem" onClick={() => { setMenuOpen(false); setModal('shortcuts') }}><Keyboard size={16} />Keyboard shortcuts</button>
          <div className="menu-divider" role="separator" />
          <button role="menuitem" onClick={exportScript} disabled={!activeScript}><Download size={16} />Export Markdown</button>
          {(!live || library) && <><button role="menuitem" onClick={duplicateScript} disabled={!activeScript}><Copy size={16} />Duplicate script</button>
          <button role="menuitem" className="danger" disabled={!activeScript || !!deleting} onClick={() => { setPlaying(false); setCountdown(null); setMenuOpen(false); setModal('delete') }}><Trash2 size={16} />Delete script</button></>}
        </div></>}</div>
      </nav>
    </header>}
    <main className="main-content">
      {view === 'library' ? <section className="library-view" aria-label="Script library">
        <div className="library-heading"><h1>Scripts</h1><button className="button primary" onClick={() => openEditor(null)}><Plus size={17} />New script</button></div>
        <div className="search-field library-search" role="search"><Search size={18} /><input id="library-search-input" aria-label="Search your library" placeholder="Search scripts" value={query} onChange={event => setQuery(event.target.value)} />{query && <button className="clear-search" aria-label="Clear search" onClick={() => { setQuery(''); document.getElementById('library-search-input')?.focus() }}><X size={16} /></button>}</div>
        <div className="library-grid">{filteredScripts.map(script => <article className={`library-card ${script.id === activeId ? 'is-current' : ''}`} key={script.id}><button className="library-card-main" aria-current={script.id === activeId ? 'true' : undefined} onClick={() => selectScript(script)}><FileText size={20} /><div><div className="library-card-title"><h2>{script.title}</h2>{script.id === activeId && <span>Current</span>}</div><p>{markdownText(script.text).replace(/\n/g, ' ')}</p><small>{countWords(script.text)} words · {formatTime(countWords(script.text) / settings.speed * 60)}</small></div><ChevronRight size={17} /></button></article>)}</div>
        {!filteredScripts.length && <p className="library-empty">{query ? 'No matching scripts.' : 'Add a script to start reading.'}</p>}
      </section> : <div className={`workspace ${editing && live && !focusMode ? 'with-editor' : ''}`}>{editing && live && !focusMode && <LiveEditor key={session!.epoch} live={live} state={session!} words={total} save={library?.save} onClose={() => setEditing(false)} />}<div className={`studio ${focusMode ? 'is-focused' : ''}`} ref={studioRef}>
        <div className={`lyric-stage ${settings.theme} ${settings.mode} ${settings.guide ? 'with-guide' : ''}`} ref={stageRef} aria-label="Teleprompter reading area" onWheel={event => { if (total && countdown === null) seek(wordRef.current + event.deltaY / 20) }} onPointerDown={event => { if (event.pointerType === 'touch' && event.isPrimary && countdown === null) gesture.current = { y: event.clientY, word: wordRef.current, moved: false, ratio: Math.max(3, activeLineInfo?.count || 4) / activeLineHeight } }} onPointerMove={event => {
          const start = gesture.current
          if (!start || event.pointerType !== 'touch' || !event.isPrimary) return
          const delta = start.y - event.clientY
          if (Math.abs(delta) < 8 && !start.moved) return
          start.moved = true; setPlaying(false); seek(start.word + delta * start.ratio)
        }} onPointerUp={() => { if (gesture.current?.moved) { ignoreClick.current = true; setTimeout(() => { ignoreClick.current = false }, 200) }; gesture.current = null }} onPointerCancel={() => { gesture.current = null }}>
          {activeScript ? <>
            <div className="lyric-viewport">
              {settings.guide && <div className="reading-guide" style={{ top: `${stageSize.height * .36 - activeLineHeight / 2 - 2}px`, height: `${activeLineHeight + 4}px` }} />}
              <div className="mirror-layer" style={{ transform: `scaleX(${settings.mirror ? -1 : 1}) scaleY(${settings.flip ? -1 : 1})` }}><div className="lyric-track" ref={scrollingRef} style={{ textAlign: settings.align, visibility: fontReady && stageSize.width > 0 ? 'visible' : 'hidden' }}>
                {lines.map((line, index) => Math.abs(index - activeLine) <= 8 && <button key={`${activeId}-${index}`} className={`lyric-line markdown-line kind-${line.kind} ${index === activeLine ? 'current' : index < activeLine ? 'past' : 'upcoming'}`} style={{ top: `${line.top}px`, height: `${line.lineHeight}px`, lineHeight: `${line.lineHeight}px`, fontSize: `${line.fontSize}px`, paddingLeft: `${line.inset}px` }} onClick={() => { if (!ignoreClick.current) seek(line.start) }} aria-label={`Read from: ${line.text}`} disabled={reader} aria-current={index === activeLine ? 'step' : undefined}><span className="cue-mark" />{line.marker && <span className="markdown-marker" aria-hidden="true">{line.marker}</span>}<RichText runs={line.runs} /></button>)}
              </div></div>
            </div>
            {countdown !== null && <div className="countdown-overlay"><span>Ready in</span><strong key={countdown}>{countdown}</strong>{!reader && <button onClick={() => { if (live) live.control({ playing: false }); setCountdown(null) }}>Cancel countdown</button>}</div>}
          </> : reader ? null : <div className="empty-stage"><FileText size={32} strokeWidth={1.3} /><h1>Start with your words.</h1><p>Paste a script. Markdown formatting is supported.</p><button className="button primary" onClick={() => openEditor(null)}><Plus size={17} />New script</button></div>}
        </div>
        {reader && <><div className="screen-tools"><IconButton label="Screen settings" onClick={() => setSettingsOpen(true)}><Settings2 size={20} /></IconButton><IconButton label={focusMode ? 'Leave fullscreen' : 'Fullscreen'} onClick={() => void fullscreen()}>{focusMode ? <Minimize2 size={19} /> : <Maximize2 size={19} />}</IconButton></div>
          {session.status !== 'on' ? <p className="screen-note" role="status">{session.status === 'off' ? 'Producer is not reachable. This screen comes back by itself.' : 'Reconnecting…'}</p> : !total && <p className="screen-note is-waiting" role="status">Connected. The script appears here.</p>}</>}
        {!reader && <div className="playback-panel">
          <div className="timeline"><span>{voiceEnabled ? `${Math.round(progress)}%` : formatTime(elapsed)}</span><input aria-label="Script progress" aria-valuetext={`${Math.floor(word)} of ${total} words`} className="range progress-range" type="range" min={0} max={Math.max(total, 1)} step={0.05} value={word} disabled={!total} onChange={event => seek(Number(event.target.value))} style={{ '--range-progress': `${progress}%` } as CSSProperties} /><span>{voiceEnabled ? `${total} words` : formatTime(duration)}</span></div>
          <div className="transport">
            <div className="transport-left"><IconButton label="Restart script" onClick={() => seek(0)} disabled={!total}><RotateCcw size={19} /></IconButton></div>
            <div className="transport-main">
              <IconButton label="Previous line" onClick={() => goLine(-1)} disabled={!total || activeLine === 0}><SkipBack size={20} fill="currentColor" /></IconButton>
              <button className="play-button" aria-label={countdown !== null ? 'Cancel countdown' : playing ? 'Pause' : complete ? 'Replay' : 'Play'} title="Play / pause (Space)" disabled={!total || !fontReady || !stageSize.height || (voiceEnabled && !voice.ready)} onClick={togglePlay}>{playing || countdown !== null ? <Pause size={25} fill="currentColor" /> : voiceEnabled ? <Mic size={25} /> : <Play size={25} fill="currentColor" className="play-icon" />}</button>
              <IconButton label="Next line" onClick={() => goLine(1)} disabled={!total || activeLine >= lines.length - 1}><SkipForward size={20} fill="currentColor" /></IconButton>
            </div>
            <div className="transport-right">
              <button className="pace-button" aria-label="Open reading settings" aria-haspopup="dialog" onClick={() => setSettingsOpen(true)}><strong>{voiceEnabled ? 'Voice' : settings.speed}</strong>{!voiceEnabled && <small>wpm</small>}</button>
              {focusMode ? <button className="focus-exit" aria-label="Exit focus mode" onClick={() => void leaveFocus()}><Minimize2 size={17} /><span>Exit</span></button> : <IconButton className="desktop-fullscreen" label="Enter fullscreen" onClick={() => void fullscreen()}><Maximize2 size={18} /></IconButton>}
            </div>
          </div>
          {voiceEnabled && <div className={`voice-status ${voice.error ? 'has-error' : ''}`} data-state={playing ? voice.status : 'idle'} role="status"><span className="voice-indicator" aria-hidden="true" /><span>{voice.error || (!voice.secure ? 'Microphone access needs the secure Cue link.' : !voice.supported ? 'Use Chrome, Edge, or Safari for voice following.' : playing ? voice.status === 'waiting' ? 'Paused with you · listening for the next words' : voice.status === 'following' ? 'Following your voice' : voice.status === 'starting' ? 'Starting microphone…' : 'Listening · read the next words' : voice.local ? 'Ready to listen · speech stays on this computer' : 'Ready to listen · your browser may process audio online')}</span>{!voice.secure && <button onClick={() => setModal('voice-setup')}>Set up phone voice</button>}</div>}
        </div>}
      </div></div>}
    </main>
    {!storageAvailable && <div className="storage-notice" role="status">Changes can’t be saved in this browser. Export a copy from the menu.</div>}
    {settingsOpen && <Modal title="Reading settings" eyebrow="" closeLabel="Close settings" className="settings-sheet" onClose={() => setSettingsOpen(false)}><div className="settings-content">{settingsPanel}</div><div className="settings-utilities"><button onClick={() => { setSettings(defaultSettings); notify('Reading settings reset.') }}><RotateCcw size={16} />Reset settings</button><button className="button primary" onClick={() => setSettingsOpen(false)}>Done<Check size={16} /></button></div></Modal>}
    {modal === 'connect' && <ConnectDialog script={activeScript} onClose={() => setModal(null)} />}
    {modal === 'voice-setup' && <VoiceSetup script={activeScript} onClose={() => setModal(null)} />}
    {modal === 'receive' && received && <Modal title={received.error ? 'Script unavailable' : 'Open shared script'} eyebrow="" className="receive-modal" onClose={() => { setModal(null); history.replaceState({}, '', '/') }}>{received.error ? <p className="inline-error">{received.error}</p> : <><div className="received-script"><h3>{received.title}</h3><p>{countWords(received.text)} words</p><blockquote>{markdownText(received.text).slice(0, 240)}{received.text.length > 240 ? '…' : ''}</blockquote></div><button className="button primary receive-button" onClick={() => { saveScript(received.title, received.text); history.replaceState({}, '', '/') }}>Open script<ArrowRight size={17} /></button></>}</Modal>}
    {modal === 'editor' && <ScriptEditor key={editingScript?.id || 'new'} script={editingScript} onSave={saveScript} onClose={() => setModal(null)} notify={notify} />}
    {modal === 'shortcuts' && <Modal title="Keyboard shortcuts" eyebrow="" onClose={() => setModal(null)} className="shortcuts-modal"><div className="shortcut-list">{shortcuts.map(([label, keys]) => <div key={label as string}><span>{label}</span><span>{(keys as string[]).map(key => <kbd key={key}>{key}</kbd>)}</span></div>)}</div><p className="shortcut-note">Shortcuts are paused while typing. Arrow-key presentation remotes work too.</p></Modal>}
    {modal === 'delete' && <Modal title="Delete this script?" eyebrow="" onClose={() => setModal(null)} className="delete-modal"><p className="modal-description">“{activeScript?.title}” will be removed from this device.</p><div className="modal-footer"><button className="button secondary" onClick={() => setModal(null)}>Keep script</button><button className="button danger-button" onClick={deleteScript}><Trash2 size={15} />Delete script</button></div></Modal>}
    {toast && <div className="toast" role="status"><Check size={16} /><span>{toast}</span><button aria-label="Dismiss notification" onClick={() => setToast('')}><X size={14} /></button></div>}
  </div>
}
