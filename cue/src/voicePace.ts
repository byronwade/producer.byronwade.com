const clamp = (value: number, low: number, high: number) => Math.min(high, Math.max(low, value))

/** A small visual lead compensates for decoding latency; confirmed progress stays separate. */
export class VoicePace {
  confirmed: number
  position: number
  private pace = 140 / 60
  private matchedAt: number | null = null

  constructor(word: number, position = word) { this.confirmed = word; this.position = position }

  confirm(word: number, now: number) {
    if (word <= this.confirmed) return
    if (this.matchedAt !== null) {
      const interval = (now - this.matchedAt) / 1000
      if (interval >= .12 && interval <= 1.5) this.pace = this.pace * .55 + clamp((word - this.confirmed) / interval, 1, 6) * .45
    }
    this.confirmed = word
    this.matchedAt = now
    this.position = Math.max(this.position, word)
  }

  sample(now: number, speaking: boolean) {
    const age = this.matchedAt === null ? Infinity : (now - this.matchedAt) / 1000
    // Never infer more than 1.5 words, infer nothing before a match, and stop
    // when the microphone becomes quiet or matching speech goes stale.
    const lead = speaking && age < .9 ? Math.min(1.5, this.pace * (.35 + age)) : 0
    this.position = Math.max(this.position, this.confirmed + lead)
    return this.position
  }
}
