import { apply, difference, follow, join, MAX_TEXT, samePlace, under } from './liveText.ts'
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
  play: Play; delay: number; extraDelay: number; people: Person[]; drafts: Draft[]
  /** Whether the drafts are still here when this page is loaded again. */
  draftsKept: boolean
  /** The script as Producer has it, without what is still on its way there. */
  agreed: { title: string; text: string }
}
/** What this screen had when its last changes could not go into the script. */
export type Draft = { id: string; title: string; text: string; unconfirmed?: boolean }
type Doc = { epoch: number; rev: number; script: string; title: string; text: string }
/** `out`: the server may have it, so it must stay as it is. */
type Pending = Splice & { n: number; out?: boolean }
type News = { t: string; now: number } & Record<string, unknown>
type Socket = Pick<WebSocket, 'send' | 'close' | 'readyState'> & { onmessage: unknown; onclose: unknown }
export type Outside = {
  open(url: string): Socket
  works(key: string): Promise<boolean | null>
  keep(drafts: Draft[], writing?: Draft): boolean
  kept(): Draft[]
  clock(): number
}
type Change = { pos?: number; playing?: boolean; speed?: number; natural?: boolean; loop?: boolean; countdown?: number }

const DRAFTS = 'cue-live-drafts'
/** What a delayed screen holds back at most, in characters. */
const MOST_LATE = 8 * MAX_TEXT
const weigh = (news: News) => 200 + (news.t === 'op' ? String(news.ins).length : news.doc ? (news.doc as Doc).text.length : 0)
const placeAt = (play: Play, tempo: ReadingTempo, time: number) => {
  if (!play.playing) return Math.min(play.pos, tempo.total)
  const clock = clockAtWord(play.pos, tempo) + Math.max(0, time - play.at) / 60_000 * play.speed
  return wordAtClock(play.loop && tempo.total ? clock % tempo.total : clock, tempo)
}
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
  keep: (drafts, writing) => {
    try { sessionStorage.setItem(DRAFTS, JSON.stringify(writing ? [...drafts, writing] : drafts)); return true }
    catch { return false }
  },
  kept: () => { try { return JSON.parse(sessionStorage.getItem(DRAFTS) || '[]') } catch { return [] } },
  clock: () => performance.now(),
}

export class LiveSession {
  state: LiveState = {
    status: 'joining', role: null, id: 0, script: '', title: '', text: '', epoch: 0,
    play: { seq: 0, pos: 0, at: 0, playing: false, speed: 140, natural: true, loop: false }, delay: 0, extraDelay: 0, people: [], drafts: [], draftsKept: true, agreed: { title: '', text: '' },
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
  private writing: Draft | undefined
  private sent = false
  /** The script to show next. It waits until the words typed in this one have arrived. */
  private wanted: { script: string; title: string; text: string; pos: number } | null = null
  private asked = false
  private naming: string | null = null
  private names = 0
  private count = 0
  private plays = 0
  private late: News[] = []
  private heavy = 0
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
    this.state.drafts = outside.kept()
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
    return placeAt(this.state.play, this.tempo(), this.time())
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
  rename(title: string) {
    if (!this.canEdit) return
    this.naming = title
    this.set({ title })
    this.keepDrafts()
    this.send({ t: 'title', n: ++this.names, epoch: this.state.epoch, title })
  }
  load(script: { id: string; title: string; text: string }, pos = 0) {
    if (script.text.length > MAX_TEXT) { this.notices.forEach(listener => listener('This script is too long for the teleprompter.')); return }
    // It is here already, with newer words than any copy of it. Another one that was chosen before is not wanted now.
    if (script.id === this.state.script) {
      // Unless that other one is on its way already. Then this one comes back after it, as it was at the end.
      this.wanted = this.wanted && this.asked ? { script: script.id, title: '', text: '', pos } : null
      return
    }
    this.wanted = { script: script.id, title: script.title, text: script.text, pos }
    this.asked = false
    this.flush()
  }
  /** Whether Producer has everything that was done here. */
  get settled() { return !this.pending.length && !this.wanted && this.naming === null }
  /** `mark`: also everything that others did up to there. */
  async settle(patience: number, mark?: { epoch: number; rev: number }) {
    const there = () => this.settled && (!mark || mark.epoch !== this.state.epoch || this.rev >= mark.rev)
    for (const end = this.outside.clock() + patience; !there() && this.outside.clock() < end;) await new Promise(done => setTimeout(done, 30))
    return there()
  }
  dropDraft(id: string) { this.keepDrafts(this.state.drafts.filter(draft => draft.id !== id)) }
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
  // Keep one replaceable copy while waiting for Producer. Only a reloaded page
  // sees it as a draft. Never replay unconfirmed words over someone else's edits.
  private keepDrafts(drafts = this.state.drafts) {
    const title = this.naming ?? this.state.title, text = this.state.text
    const writing = this.pending.length || this.naming !== null
      ? { id: `${this.client}-writing`, title, text, unconfirmed: true } : undefined
    if (drafts === this.state.drafts && writing?.title === this.writing?.title &&
        writing?.text === this.writing?.text && this.state.draftsKept) return
    this.writing = writing
    const draftsKept = this.outside.keep(drafts, writing)
    if (drafts !== this.state.drafts || !draftsKept || !this.state.draftsKept) this.set({ drafts, draftsKept })
  }
  /** These changes have no place in the script any more. Keep the words for whoever wrote them.
   * `over`: the script itself is gone, so a new name for it has no place either. */
  private setAside(over = false) {
    const named = over && this.naming !== null
    if (over) this.naming = null
    if (!this.pending.length && !named) return
    const { title, text, drafts } = this.state
    this.pending = []
    this.sent = false
    this.keepDrafts([...drafts, { id: `${this.client}-${++this.count}`, title, text }])
  }
  /** Another script is here, or the same one again after a lost line. Is it the one that was wanted? */
  private arrived(doc: Doc) {
    if (!this.wanted) return
    if (doc.script === this.wanted.script) this.wanted = null
    else if (this.wanted.script === this.state.script) { this.wanted = { ...this.wanted, ...this.state.agreed }; this.asked = false }
  }
  private flush() {
    if (this.sent || this.state.status !== 'on') return
    if (!this.pending.length) {
      if (this.wanted && !this.asked) { this.asked = true; this.send({ t: 'load', ...this.wanted }) }
      return
    }
    const { n, at, del, ins } = this.pending[0]
    this.sent = this.pending[0].out = true
    this.send({ t: 'op', n, epoch: this.state.epoch, base: this.rev, at, del, ins })
  }

  private connect() {
    if (this.closed) return
    const socket = this.outside.open(`/live?k=${this.key}&c=${this.client}${this.state.role ? `&e=${this.state.epoch}&r=${this.rev}` : ''}`)
    this.socket = socket
    this.heard = this.outside.clock()
    socket.onmessage = (event: { data: string }) => { if (this.socket === socket) this.hear(JSON.parse(event.data)) }
    socket.onclose = () => { if (this.socket === socket) void this.lost() }
  }
  private async lost() {
    this.socket = null
    this.sent = this.asked = false
    if (this.state.status === 'on') this.set({ status: 'joining', people: [] })
    const works = await this.outside.works(this.key)
    if (this.closed || this.socket) return
    if (works === false) { this.setAside(true); this.set({ status: 'ended', play: { ...this.state.play, playing: false, pos: this.position() } }); return }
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
      if (news.why === 'links') { this.setAside(true); this.set({ status: 'ended', people: [] }) }
      return
    }
    if (this.state.role === 'reader') {
      this.late.push(news)
      this.heavy += weigh(news)
      if (this.heavy > MOST_LATE) this.squash()
      this.catchUp()
    }
    else this.take(news)
  }
  /** A delayed screen hears of everything as late as it shows it. */
  private catchUp() {
    clearTimeout(this.timers.late)
    while (this.late.length && this.late[0].now <= this.time() + 1) {
      const news = this.late.shift()!
      this.heavy -= weigh(news)
      this.take(news)
    }
    if (this.late.length) this.timers.late = setTimeout(() => this.catchUp(), Math.max(4, this.late[0].now - this.time()))
  }
  /** Too much to hold back one by one. A few whole steps end the same way, and none comes early. */
  private squash() {
    const { epoch, script, title, play: before } = this.state, size = Math.ceil(this.late.length / 4), steps: News[] = []
    let doc: Doc = { epoch, rev: this.rev, script, title, text: this.base }, play = before
    for (let i = 0; i < this.late.length; i += size) {
      const group = this.late.slice(i, i + size), { now } = group.at(-1)!
      // The words that the place in `play` counts.
      let counted = doc.text, changes: Splice[] = []
      for (const news of group) {
        if (news.t === 'op') {
          const change = { at: Number(news.at), del: Number(news.del), ins: String(news.ins) }
          changes.push(change)
          doc = { ...doc, text: apply(doc.text, change), rev: Number(news.rev) }
        }
        else if (news.t === 'title') doc = { ...doc, title: String(news.title) }
        else {
          if (news.doc) doc = news.doc as Doc
          if (news.play) { play = news.play as Play; counted = doc.text; changes = [] }
        }
      }
      if (counted !== doc.text) {
        const place = placeAt(play, makeReadingTempo(parseMarkdown(counted), play.natural), now)
        play = { ...play, pos: follow(place, counted, changes, doc.text, words), at: Math.max(play.at, now) }
      }
      steps.push({ t: 'step', now, doc, play })
    }
    this.late = steps
    this.heavy = steps.reduce((sum, news) => sum + weigh(news), 0)
  }
  private welcome(news: News) {
    const doc = news.doc as Doc, same = doc.epoch === this.state.epoch && this.state.role !== null
    this.late = []
    this.heavy = 0
    this.tries = 0
    this.bestTrip = Infinity
    this.offset = news.now - this.heard
    this.sent = this.asked = false
    this.arrived(doc)
    if (!same) this.setAside(true)
    else if (this.pending.length) this.replay(news.missed as (Splice & { n: number | null })[] | null, doc)
    this.set({ status: 'on', role: news.role as Role, id: Number(news.id), delay: Number(news.delay), people: news.people as Person[] })
    this.adopt(doc, news.play as Play)
    if (this.naming !== null) this.rename(this.naming)
    if (this.name) this.send({ t: 'name', name: this.name })
    this.send({ t: 'ping', c: this.outside.clock() })
    this.flush()
  }
  /** Hear what happened without this screen, one change after the other, as if it had been there. */
  private replay(missed: (Splice & { n: number | null })[] | null, doc: Doc) {
    // Whether the last change arrived is not known any more. Sending it again could be wrong, or never be answered.
    if (!missed) { this.setAside(); return }
    for (const op of missed) {
      this.base = apply(this.base, op)
      if (op.n !== null && op.n === this.pending[0]?.n) this.pending.shift()
      else this.pending = under(op, this.pending).pending
    }
    if (this.base !== doc.text) this.setAside()
  }
  /** Take a whole script, with what this screen has typed that is not in it yet. */
  private adopt(doc: Doc, play: Play) {
    const before = this.state.text
    this.base = doc.text
    this.rev = doc.rev
    const text = this.pending.reduce(apply, doc.text)
    this.set({ epoch: doc.epoch, script: doc.script, title: doc.title, text, play, agreed: { title: doc.title, text: doc.text } })
    this.keepDrafts()
    const change = difference(before, text)
    if (change) this.readers.forEach(listener => listener([change]))
    this.arm()
  }
  private take(news: News) {
    if (news.t === 'step') { this.adopt(news.doc as Doc, news.play as Play); return }
    if (news.t === 'title') {
      this.set({ agreed: { ...this.state.agreed, title: String(news.title) } })
      // A name given here that is still on its way comes after this one, and stays.
      if (news.who === this.state.id) { if (news.n === this.names) this.naming = null }
      else if (this.naming === null) this.set({ title: String(news.title) })
      this.keepDrafts()
      return
    }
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
        if (news.refused === 'long') this.notices.forEach(listener => listener('This script is full. Your last change was not added.'))
      } else this.arrived(doc)
      this.setAside(!news.refused)
      this.adopt(doc, news.refused ? this.state.play : news.play as Play)
      this.flush()
      return
    }
    if (news.t !== 'op') return
    const op = { at: Number(news.at), del: Number(news.del), ins: String(news.ins) }
    this.base = apply(this.base, op)
    this.rev = Number(news.rev)
    this.set({ agreed: { ...this.state.agreed, text: this.base } })
    if (news.who === this.state.id && news.n === this.pending[0]?.n) {
      this.pending.shift()
      this.sent = false
      this.keepDrafts()
      if (!this.pending.length) this.anchor()
      this.flush()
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
    this.keepDrafts()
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

/** The key follows # in the link, so opening the page does not send it. The connection for the script does. */
export const liveKey = () => location.hash.match(/^#([a-z0-9]{32})$/i)?.[1] || ''
