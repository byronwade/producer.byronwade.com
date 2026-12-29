import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { RefObject } from 'react'
import { alignSpeech, normalizeSpeech, speechScript } from './speechAlignment'
import { LocalRecognition } from './LocalRecognition'

type Alternative = { transcript: string; confidence?: number }
type Result = { isFinal: boolean; length: number; [index: number]: Alternative }
export type ResultEvent = { results: { length: number; [index: number]: Result }; resultIndex: number }
export type Recognition = {
  continuous: boolean; interimResults: boolean; lang: string; maxAlternatives: number;
  onstart: (() => void) | null; onend: (() => void) | null; onresult: ((event: ResultEvent) => void) | null;
  onerror: ((event: { error: string }) => void) | null; onspeechstart: (() => void) | null; onspeechend: (() => void) | null;
  start(): void; stop(): void; abort(): void;
}
type SpeechWindow = Window & { SpeechRecognition?: new () => Recognition; webkitSpeechRecognition?: new () => Recognition }
export type VoiceStatus = 'idle' | 'starting' | 'listening' | 'following' | 'waiting' | 'error'

export function useVoiceFollow({ text, wordRef, onAdvance, onStop, language, live = false }: {
  live?: boolean; text: string; wordRef: RefObject<number>; onAdvance: (word: number) => void; onStop: () => void; language: string
}) {
  const words = useMemo(() => speechScript(text), [text])
  const current = useRef({ words, onAdvance, onStop, language })
  current.current = { words, onAdvance, onStop, language }
  const [status, setStatus] = useState<VoiceStatus>('idle')
  const [speaking, setSpeaking] = useState(false)
  const [error, setError] = useState('')
  const [localAvailable, setLocalAvailable] = useState(false)
  const [ready, setReady] = useState(false)
  const running = useRef(false)
  const recognition = useRef<Recognition | null>(null)
  const retry = useRef<ReturnType<typeof setTimeout> | null>(null)
  const silence = useRef<ReturnType<typeof setTimeout> | null>(null)
  const watchdog = useRef<ReturnType<typeof setTimeout> | null>(null)
  const prefix = useRef('')
  const signature = useRef('')
  const attempts = useRef<number[]>([])
  const generation = useRef(0)
  const sessionStart = useRef(0)
  const spawnRef = useRef<() => void>(() => {})
  const ctor = (window as SpeechWindow).SpeechRecognition || (window as SpeechWindow).webkitSpeechRecognition
  const local = localAvailable && /^en-/i.test(language) && typeof AudioContext !== 'undefined'
  const supported = local || Boolean(ctor)
  const secure = window.isSecureContext

  useEffect(() => {
    const controller = new AbortController()
    fetch('/api/network', { signal: controller.signal }).then(response => response.json()).then(info => setLocalAvailable(info.localSpeech?.available === true)).catch(() => {}).finally(() => { if (!controller.signal.aborted) setReady(true) })
    return () => controller.abort()
  }, [])

  const stop = useCallback((preserveError = false) => {
    running.current = false
    setSpeaking(false)
    generation.current++
    if (retry.current) clearTimeout(retry.current)
    if (silence.current) clearTimeout(silence.current)
    if (watchdog.current) clearTimeout(watchdog.current)
    const engine = recognition.current
    recognition.current = null
    if (engine) {
      engine.onend = engine.onresult = engine.onerror = engine.onstart = engine.onspeechend = engine.onspeechstart = null
      try { engine.abort() } catch { /* already stopped */ }
    }
    if (!preserveError) setStatus('idle')
  }, [])

  const fail = useCallback((message: string) => {
    stop(true); setError(message); setStatus('error'); current.current.onStop()
  }, [stop])

  const spawn = useCallback(() => {
    const Constructor = local ? LocalRecognition : (window as SpeechWindow).SpeechRecognition || (window as SpeechWindow).webkitSpeechRecognition
    if (!running.current || !Constructor) return
    const id = generation.current
    const now = Date.now()
    attempts.current = attempts.current.filter(time => now - time < 60_000)
    if (attempts.current.length >= 10) { fail('The speech service keeps disconnecting. Press play to try again.'); return }
    attempts.current.push(now)
    const engine = new Constructor()
    const startedAt = Date.now()
    recognition.current = engine
    engine.continuous = true; engine.interimResults = true; engine.maxAlternatives = 1; engine.lang = current.current.language
    let finalText = ''
    const alive = () => running.current && generation.current === id && recognition.current === engine
    engine.onstart = () => { if (alive()) { if (watchdog.current) clearTimeout(watchdog.current); setStatus('listening') } }
    engine.onspeechstart = () => { if (alive()) { setSpeaking(true); setStatus('listening') } }
    engine.onspeechend = () => { if (alive()) { setSpeaking(false); setStatus('waiting') } }
    engine.onresult = event => {
      if (!alive()) return
      const all: string[] = [], final: string[] = []
      for (let i = 0; i < event.results.length; i++) {
        const transcript = event.results[i][0]?.transcript || ''
        all.push(transcript)
        if (event.results[i].isFinal) final.push(transcript)
      }
      finalText = final.join(' ')
      const transcript = `${prefix.current} ${all.join(' ')}`.trim()
      const nextSignature = normalizeSpeech(transcript).join(' ')
      if (nextSignature !== signature.current) {
        signature.current = nextSignature
        const position = alignSpeech(current.current.words, transcript, wordRef.current, sessionStart.current)
        if (position !== null && position > wordRef.current) { current.current.onAdvance(position); setStatus('following') }
        else setStatus('listening')
      }
      if (silence.current) clearTimeout(silence.current)
      silence.current = setTimeout(() => { if (alive()) setStatus('waiting') }, 1000)
    }
    engine.onerror = event => {
      if (!alive()) return
      if (event.error === 'no-speech' || event.error === 'aborted') { setStatus('waiting'); return }
      const message: Record<string, string> = {
        'not-allowed': 'Microphone access was not allowed. Enable it in your browser’s site settings, then press play.',
        'service-not-allowed': 'Speech recognition is not available here. Try the latest Chrome, Edge, or Safari.',
        'audio-capture': 'No microphone was found. Connect one, then press play.',
        'network': 'The speech service could not connect. Check your connection, or use timed scrolling.',
        'language-not-supported': 'This speech language is not supported by your browser.',
        'local-service': 'The local speech engine could not connect. Restart Cue and press play again.',
      }
      fail(message[event.error] || 'Speech recognition stopped. Press play to try again.')
    }
    engine.onend = () => {
      if (!alive()) return
      if (watchdog.current) clearTimeout(watchdog.current)
      if (Date.now() - startedAt > 1500) attempts.current = []
      prefix.current = `${prefix.current} ${finalText}`.trim().split(/\s+/u).slice(-100).join(' ')
      recognition.current = null
      setSpeaking(false)
      setStatus('waiting')
      retry.current = setTimeout(() => { if (running.current && generation.current === id) spawnRef.current() }, 350)
    }
    try {
      setStatus('starting'); engine.start()
      watchdog.current = setTimeout(() => { if (alive()) fail('The microphone did not start. Check its permission and press play again.') }, 12_000)
    } catch { fail('The speech service could not start. Check microphone access and try again.') }
  }, [fail, wordRef, local])
  spawnRef.current = spawn

  const start = useCallback(() => {
    stop(); setError('')
    if (!supported) { fail('Voice following is not supported in this browser. Use current Chrome, Edge, or Safari.'); return false }
    if (!secure) { fail('Microphone access needs a secure page. Use localhost on this computer, or set up the secure phone link.'); return false }
    prefix.current = ''; signature.current = ''; attempts.current = []
    sessionStart.current = Math.floor(wordRef.current)
    running.current = true
    spawnRef.current()
    return running.current
  }, [stop, fail, supported, secure])

  const reanchor = useCallback(() => {
    if (running.current) start()
  }, [start])

  useEffect(() => {
    // People change a live script while it is read. Keep listening, from the same words.
    if (live) sessionStart.current = Math.min(sessionStart.current, Math.floor(wordRef.current))
    else stop()
  }, [text, stop, live, wordRef])
  useEffect(() => () => {
    running.current = false
    if (retry.current) clearTimeout(retry.current)
    if (silence.current) clearTimeout(silence.current)
    if (watchdog.current) clearTimeout(watchdog.current)
    const engine = recognition.current
    if (engine) { engine.onend = engine.onerror = engine.onresult = null; try { engine.abort() } catch { /* closed */ } }
  }, [])
  return { start, stop, reanchor, status, error, supported, secure, local, ready, speaking }
}
