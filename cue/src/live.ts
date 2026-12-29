import { apply, difference, join, samePlace, under } from './liveText.ts'
import type { Splice } from './liveText.ts'
import { markdownText, parseMarkdown } from './markdown.ts'
import { clockAtWord, makeReadingTempo, wordAtClock } from './pacing.ts'
import type { ReadingTempo } from './pacing.ts'

/** Producer keeps the script and where it is being read. Every screen that joins gets both,
 * hears each change in the same order, and works out the present place by itself. */
export type Role = 'reader' | 'editor' | 'host'
export type Play = { seq: number; pos: number; at: number; playing: boolean; speed: number; natural: boolean; loop: boolean }
export type Person = { id: number; role: Role; name: string }
export type LiveState = {
  /** `off`: Producer turned it off, or cannot be reached. `ended`: this link does not work any more. */
  status: 'joining' | 'on' | 'off' | 'ended'
  role: Role | null; id: number; script: string; title: string; text: string; epoch: number
  play: Play; delay: number; extraDelay: number; people: Person[]
}
type Doc = { epoch: number; rev: number; script: string; title: string; text: string }
/** `out`: the server may have it, so it must stay as it is. */
type Pending = Splice & { n: number; out?: boolean }
type News = { t: string; now: number } & Record<string, unknown>
type Socket = Pick<WebSocket, 'send' | 'close' | 'readyState'> & { onmessage: unknown; onclose: unknown }
export type Outside = {
  open(url: string): Socket
  works(key: string): Promise<boolean | null>
  clock(): number
}
type Change = { pos?: number; playing?: boolean; speed?: number; natural?: boolean; loop?: boolean; countdown?: number }

const words = (text: string) => markdownText(text).split(/\s+/u).filter(Boolean)
const browser: Outside = {
  open: url => new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}${url}`),
  works: async key => {
    try {
      const answer = await fetch(`/api/session?k=${key}`, { cache: 'no-store', signal: AbortSignal.timeout(6000) })
      // Only Producer may end a link. When it is off, something else can answer at its address.
      const { role } = await answer.json()
      return role === null ? false : role ? true : null
    } catch { return null }
  },
  clock: () => performance.now(),
}

export class LiveSession {
  state: LiveState = {
    status: 'joining', role: null, id: 0, script: '', title: '', text: '', epoch: 0,
    play: { seq: 0, pos: 0, at: 0, playing: false, speed: 140, natural: true, loop: false }, delay: 0, extraDelay: 0, people: [],
  }
  private listeners = new Set<() => void>()
  private readers = new Set<(changes: Splice[]) => void>()
  private notices = new Set<(message: string) => void>()
  private socket: Socket | null = null
  private client = Array.from({ length: 20 }, () => 'abcdefghjkmnpqrstuvwxyz23456789'[Math.floor(Math.random() * 31)]).join('')
  private offset = 0
  private bestTrip = Infinity
  private heard = 0
  private tries = 0
  private base = ''
  private rev = 0
  private pending: Pending[] = []
  private sent = false
  private count = 0
  private plays = 0
  private late: News[] = []
  private tempoOf: { text: string; natural: boolean; tempo: ReadingTempo } | null = null
  private timers: Record<string, ReturnType<typeof setTimeout> | undefined> = {}
  private lastPlay = 0
  private closed = false
  private name = ''
  readonly key: string
  private outside: Outside

  constructor(key: string, outside: Outside = browser) {
    this.key = key
    this.outside = outside
    this.connect()
    this.beat()
  }

  subscribe = (listener: () => void) => { this.listeners.add(listener); return () => { this.listeners.delete(listener) } }
  snapshot = () => this.state
  /** Changes that did not come from this screen, for a caret to move along. */
  onText = (listener: (changes: Splice[]) => void) => { this.readers.add(listener); return () => { this.readers.delete(listener) } }
  onNotice = (listener: (message: string) => void) => { this.notices.add(listener); return () => { this.notices.delete(listener) } }
  get canEdit() { return this.state.role === 'editor' || this.state.role === 'host' }

  /** The time of this screen on the clock of Producer. A reader may be behind on purpose. */
  time() { return this.server() - (this.state.role === 'reader' ? (this.state.delay + this.state.extraDelay) * 1000 : 0) }
  private server() { return this.outside.clock() + this.offset }

  tempo() {
    const { text, play: { natural } } = this.state
    if (this.tempoOf?.text !== text || this.tempoOf.natural !== natural) this.tempoOf = { text, natural, tempo: makeReadingTempo(parseMarkdown(text), natural) }
    return this.tempoOf.tempo
  }
  /** Where reading is now, as a word. */
  position() {
    const { play } = this.state, tempo = this.tempo()
    if (!play.playing) return Math.min(play.pos, tempo.total)
    const clock = clockAtWord(play.pos, tempo) + Math.max(0, this.time() - play.at) / 60_000 * play.speed
    return wordAtClock(play.loop && tempo.total ? clock % tempo.total : clock, tempo)
  }
  /** Seconds until reading starts, or 0. */
  countdown() { return this.state.play.playing ? Math.max(0, (this.state.play.at - this.time()) / 1000) : 0 }

  control(change: Change) {
    if (!this.canEdit) return
    const { play } = this.state, now = this.server()
    const restart = change.playing !== undefined || change.pos !== undefined || change.countdown !== undefined
    const next: Play = {
      seq: play.seq, pos: Math.max(0, change.pos ?? this.position()),
      at: restart ? now + (change.countdown || 0) * 1000 : Math.max(play.at, now),
      playing: change.playing ?? play.playing, speed: change.speed ?? play.speed,
      natural: change.natural ?? play.natural, loop: change.loop ?? play.loop,
    }
    this.set({ play: next })
    this.arm()
    this.plays++
    const send = () => { this.timers.play = undefined; this.lastPlay = this.outside.clock(); this.send({ t: 'play', n: this.plays, ...this.state.play }) }
    // A finger on the timeline makes a lot of places. The last one always goes out.
    if (change.playing !== undefined || this.outside.clock() - this.lastPlay > 70) { clearTimeout(this.timers.play); send() }
    else this.timers.play ??= setTimeout(send, 70)
  }
  edit(text: string) {
    const change = difference(this.state.text, text)
    if (change) this.change(change)
  }
  change(change: Splice) {
    if (!this.canEdit || (!change.del && !change.ins)) return
    const last = this.pending.at(-1), joined = last && !last.out && join(last, change)
    if (joined) this.pending[this.pending.length - 1] = { ...joined, n: last.n }
    else this.pending.push({ ...change, n: ++this.count })
    this.rewrite(apply(this.state.text, change))
    this.flush()
  }
  rename(title: string) { if (this.canEdit) { this.set({ title }); this.send({ t: 'title', title }) } }
  load(script: { id: string; title: string; text: string }, pos = 0) {
    this.send({ t: 'load', script: script.id, title: script.title, text: script.text, pos })
  }
  introduce(name: string) { this.name = name; this.send({ t: 'name', name }) }
  waitLonger(extraDelay: number) { this.set({ extraDelay }); this.arm(); this.catchUp() }
  retry = () => { if (!this.socket && this.state.status !== 'ended') { clearTimeout(this.timers.again); this.connect() } }
  close() {
    this.closed = true
    Object.values(this.timers).forEach(clearTimeout)
    this.socket?.close()
  }

  private set(change: Partial<LiveState>) {
    this.state = { ...this.state, ...change }
    this.listeners.forEach(listener => listener())
  }
  private send(message: Record<string, unknown>) {
    if (this.socket?.readyState === 1 && this.state.status === 'on') this.socket.send(JSON.stringify(message))
  }
  private flush() {
    if (this.sent || !this.pending.length || this.state.status !== 'on') return
    const { n, at, del, ins } = this.pending[0]
    this.sent = this.pending[0].out = true
    this.send({ t: 'op', n, epoch: this.state.epoch, base: this.rev, at, del, ins })
  }

  private connect() {
    if (this.closed) return
    const socket = this.outside.open(`/live?k=${this.key}&c=${this.client}`)
    this.socket = socket
    this.heard = this.outside.clock()
    socket.onmessage = (event: { data: string }) => { if (this.socket === socket) this.hear(JSON.parse(event.data)) }
    socket.onclose = () => { if (this.socket === socket) void this.lost() }
  }
  private async lost() {
    this.socket = null
    this.sent = false
    if (this.state.status === 'on') this.set({ status: 'joining', people: [] })
    const works = await this.outside.works(this.key)
    if (this.closed || this.socket) return
    if (works === false) { this.set({ status: 'ended', play: { ...this.state.play, playing: false, pos: this.position() } }); return }
    if (works === null) this.set({ status: 'off' })
    this.timers.again = setTimeout(() => this.connect(), Math.min(5000, 400 * 2 ** this.tries++))
  }
  private beat() {
    this.timers.beat = setTimeout(() => {
      this.beat()
      if (!this.socket) return
      if (this.outside.clock() - this.heard > 13_000) { const old = this.socket; old.onclose = null; old.close(); void this.lost(); return }
      this.send({ t: 'ping', c: this.outside.clock() })
    }, 4000)
  }

  private hear(news: News) {
    this.heard = this.outside.clock()
    if (news.t === 'hello') { this.welcome(news); return }
    if (news.t === 'pong') {
      // The shortest trip tells the time best. An old one slowly stops counting.
      const trip = this.heard - Number(news.c)
      if (trip <= this.bestTrip * 1.1 + 1) { this.bestTrip = trip; this.offset = news.now + trip / 2 - this.heard }
      else this.bestTrip *= 1.15
      return
    }
    if (news.t === 'people') { this.set({ people: news.people as Person[] }); return }
    if (news.t === 'delay') { this.set({ delay: Number(news.delay) }); this.arm(); this.catchUp(); return }
    if (news.t === 'bye') {
      if (news.why === 'links') this.set({ status: 'ended', people: [] })
      return
    }
    if (this.state.role === 'reader') { this.late.push(news); this.catchUp() }
    else this.take(news)
  }
  /** A delayed screen hears of everything as late as it shows it. */
  private catchUp() {
    clearTimeout(this.timers.late)
    while (this.late.length && this.late[0].now <= this.time() + 1) this.take(this.late.shift()!)
    if (this.late.length) this.timers.late = setTimeout(() => this.catchUp(), Math.max(4, this.late[0].now - this.time()))
  }
  private welcome(news: News) {
    const doc = news.doc as Doc, same = doc.epoch === this.state.epoch && this.state.role !== null
    this.late = []
    this.tries = 0
    this.bestTrip = Infinity
    this.offset = news.now - this.heard
    this.sent = false
    if (same && this.pending.length && Number(news.seen) >= this.pending[0].n) this.base = apply(this.base, this.pending.shift()!)
    this.set({ status: 'on', role: news.role as Role, id: Number(news.id), delay: Number(news.delay), people: news.people as Person[] })
    this.adopt(doc, news.play as Play, same)
    if (this.name) this.send({ t: 'name', name: this.name })
    this.send({ t: 'ping', c: this.outside.clock() })
    this.flush()
  }
  /** Take a whole script. What this screen has typed since stays, if it is still that script. */
  private adopt(doc: Doc, play: Play, same: boolean) {
    const missed = same ? difference(this.base, doc.text) : null
    const before = this.state.text
    if (!same) this.pending = []
    else if (missed) this.pending = under(missed, this.pending).pending
    this.base = doc.text
    this.rev = doc.rev
    const text = this.pending.reduce(apply, doc.text)
    this.set({ epoch: doc.epoch, script: doc.script, title: doc.title, text, play })
    const change = difference(before, text)
    if (change) this.readers.forEach(listener => listener([change]))
    this.arm()
  }
  private take(news: News) {
    if (news.t === 'title') { if (news.who !== this.state.id) this.set({ title: String(news.title) }); return }
    if (news.t === 'play') {
      const play = news.play as Play, mine = news.who === this.state.id
      if (mine && Number(news.n) < this.plays) { this.set({ play: { ...this.state.play, seq: play.seq } }); return }
      this.set({ play })
      this.arm()
      return
    }
    if (news.t === 'doc') {
      const doc = news.doc as Doc
      if (news.refused) {
        if (news.n !== this.pending[0]?.n) return
        this.pending.shift()
        this.sent = false
        if (news.refused === 'long') this.notices.forEach(listener => listener('This script is full. Your last change was not added.'))
      } else this.sent = false
      this.adopt(doc, news.refused ? this.state.play : news.play as Play, Boolean(news.refused) && doc.epoch === this.state.epoch)
      this.flush()
      return
    }
    if (news.t !== 'op') return
    const op = { at: Number(news.at), del: Number(news.del), ins: String(news.ins) }
    this.base = apply(this.base, op)
    this.rev = Number(news.rev)
    if (news.who === this.state.id && news.n === this.pending[0]?.n) {
      this.pending.shift()
      this.sent = false
      if (this.pending.length) this.flush()
      else this.anchor()
      return
    }
    const { pending, seen } = under(op, this.pending)
    this.pending = pending
    this.rewrite(seen.reduce(apply, this.state.text))
    this.readers.forEach(listener => listener(seen))
  }
  /** Other words, the same place in them. */
  private rewrite(text: string) {
    const position = this.position(), { play } = this.state
    const ended = play.playing && !play.loop && position >= this.tempo().total && position > 0
    const pos = samePlace(position, words(this.state.text), words(text))
    this.set({ text, play: { ...play, pos, at: Math.max(play.at, this.time()), playing: play.playing && !ended } })
    this.arm()
  }
  private anchor() {
    const { epoch, play } = this.state
    this.send({ t: 'anchor', epoch, rev: this.rev, seq: play.seq, pos: this.position(), at: Math.max(play.at, this.time()), playing: play.playing })
  }
  /** Notice the end of the script, also on a page that nobody looks at. */
  private arm() {
    clearTimeout(this.timers.end)
    const { play } = this.state, tempo = this.tempo()
    if (!play.playing || play.loop) return
    const left = (tempo.total - clockAtWord(play.pos, tempo)) / play.speed * 60_000 + play.at - this.time()
    this.timers.end = setTimeout(() => {
      const { play: current } = this.state
      if (!current.playing || current.loop) return
      if (this.position() < this.tempo().total) { this.arm(); return }
      this.set({ play: { ...current, playing: false, pos: this.tempo().total } })
      if (this.canEdit && !this.pending.length) this.anchor()
    }, Math.min(2 ** 30, Math.max(0, left) + 5))
  }
}

/** The key follows # in the link, so it is not in the address that a server or a log sees. */
export const liveKey = () => location.hash.match(/^#([a-z0-9]{32})$/i)?.[1] || ''
