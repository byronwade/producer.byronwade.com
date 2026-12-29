import type { Recognition, ResultEvent } from './useVoiceFollow'

export class LocalRecognition implements Recognition {
  continuous = true; interimResults = true; lang = 'en-US'; maxAlternatives = 1
  onstart: (() => void) | null = null
  onend: (() => void) | null = null
  onresult: ((event: ResultEvent) => void) | null = null
  onerror: ((event: { error: string }) => void) | null = null
  onspeechstart: (() => void) | null = null
  onspeechend: (() => void) | null = null
  private active = false
  private socket: WebSocket | null = null
  private context: AudioContext | null = null
  private stream: MediaStream | null = null
  private node: AudioWorkletNode | null = null
  private final: string[] = []
  private lastSound = 0
  private speaking = false
  private ready = false
  start() {
    this.active = true
    this.context = new AudioContext()
    void this.context.resume()
    void this.begin()
  }
  private async begin() {
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true }, video: false })
      if (!this.active) { stream.getTracks().forEach(track => track.stop()); return }
      this.stream = stream
      const context = this.context!
      await context.audioWorklet.addModule('/voice-worklet.js')
      if (!this.active) return
      const node = new AudioWorkletNode(context, 'cue-pcm')
      this.node = node
      const url = new URL('/api/listen', location.href); url.protocol = location.protocol === 'https:' ? 'wss:' : 'ws:'
      const socket = new WebSocket(url)
      this.socket = socket
      socket.onmessage = event => {
        if (!this.active) return
        const data = JSON.parse(event.data)
        if (data.type === 'ready') { this.ready = true; this.onstart?.(); return }
        if (data.type === 'error') { this.onerror?.({ error: data.error }); return }
        if (!data.text) return
        if (data.type === 'final') this.final.push(data.text)
        const entries = [...this.final.map(text => ({ text, final: true })), ...(data.type === 'partial' ? [{ text: data.text, final: false }] : [])]
        const results = entries.map(entry => Object.assign([{ transcript: entry.text, confidence: 1 }], { isFinal: entry.final }))
        this.onresult?.({ results, resultIndex: Math.max(0, results.length - 1) })
      }
      socket.onerror = () => { if (this.active) this.onerror?.({ error: 'local-service' }) }
      socket.onclose = () => { const active = this.active; this.release(); if (active) this.onend?.() }
      node.port.onmessage = event => {
        if (!this.active || !this.ready || socket.readyState !== WebSocket.OPEN) return
        socket.send(event.data.pcm)
        if (event.data.level > .012) {
          this.lastSound = performance.now()
          if (!this.speaking) { this.speaking = true; this.onspeechstart?.() }
        } else if (this.speaking && performance.now() - this.lastSound > 650) { this.speaking = false; this.onspeechend?.() }
      }
      context.createMediaStreamSource(stream).connect(node)
      node.connect(context.destination)
      await context.resume()
    } catch (error) {
      if (!this.active) return
      const name = error instanceof DOMException ? error.name : ''
      this.onerror?.({ error: name === 'NotAllowedError' ? 'not-allowed' : name === 'NotFoundError' ? 'audio-capture' : 'local-service' })
      this.release()
    }
  }
  private release() {
    this.active = false; this.ready = false
    this.stream?.getTracks().forEach(track => track.stop()); this.stream = null
    this.node?.disconnect(); this.node = null
    if (this.context) { void this.context.close().catch(() => {}); this.context = null }
    if (this.socket) { this.socket.onclose = this.socket.onerror = this.socket.onmessage = null; this.socket.close(); this.socket = null }
  }
  stop() { this.release() }
  abort() { this.release() }
}
