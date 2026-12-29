/** Why the library was not saved. `final`: the same scripts would be refused again. */
export type Refusal = { error: string; final: boolean }
export type SaveState = { kind: 'saved' | 'saving' | 'failed'; error: string }
type Put = (body: string, last: boolean, stop: AbortSignal | undefined, sequence: number) => Promise<Refusal | null>

/** Keeps the script library in Producer, and knows whether it really is there. */
export class LibrarySave {
  state: SaveState = { kind: 'saved', error: '' }
  private listeners = new Set<() => void>()
  private kept = ''
  private next: string | null = null
  private running: Promise<void> | null = null
  private sequence = 0
  private timer: ReturnType<typeof setTimeout> | undefined
  private put: Put
  private patience: number

  constructor(put: Put, patience = 10_000) { this.put = put; this.patience = patience }

  subscribe = (listener: () => void) => { this.listeners.add(listener); return () => { this.listeners.delete(listener) } }
  snapshot = () => this.state

  save = (workspace: unknown) => {
    const body = JSON.stringify(workspace)
    if (body === (this.next ?? this.kept)) return
    this.next = body
    if (this.state.kind !== 'failed') this.set('saving')
    this.soon(300)
  }
  /** Whether a script is in Producer for certain. */
  holds = (id: string) => this.next === null && this.kept.includes(JSON.stringify(id))
  /** Everything up to now, at once. True when it is all in Producer. */
  sure = async () => {
    clearTimeout(this.timer)
    this.timer = undefined
    if (this.running) await this.running
    // Something can change while it is on its way. A refusal does not get better by asking again.
    for (let turn = 0; turn < 3 && this.next !== null && (!turn || this.state.kind !== 'failed'); turn++) await this.send()
    return this.next === null
  }
  /** The page cannot wait for a pending PUT. Producer compares both sequences under its file lock. */
  leave = () => { if (this.next !== null) void this.put(this.next, true, undefined, ++this.sequence).catch(() => {}) }

  private set(kind: SaveState['kind'], error = '') {
    if (this.state.kind === kind && this.state.error === error) return
    this.state = { kind, error }
    this.listeners.forEach(listener => listener())
  }
  private soon(wait: number) {
    this.timer ??= setTimeout(() => { this.timer = undefined; void this.send() }, wait)
  }
  private send() {
    this.running ??= this.write().finally(() => { this.running = null })
    return this.running
  }
  private async write() {
    const body = this.next
    if (body === null) return
    // Without an end to the waiting, one lost answer would stop every save after it.
    const stop = new AbortController(), timer = setTimeout(() => stop.abort(), this.patience)
    const refusal = await this.put(body, false, stop.signal, ++this.sequence).catch((): Refusal => ({ error: 'Producer did not answer.', final: false }))
    clearTimeout(timer)
    if (refusal) {
      this.set('failed', refusal.error)
      if (!refusal.final || this.next !== body) this.soon(4000)
      return
    }
    this.kept = body
    if (this.next === body) { this.next = null; this.set('saved') }
    else { this.set('saving'); this.soon(300) }
  }
}
