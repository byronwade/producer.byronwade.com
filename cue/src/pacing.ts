import type { Block } from './markdown'

export type ReadingTempo = { ends: number[]; weights: number[]; scale: number; total: number }

export function makeReadingTempo(blocks: Block[], natural = true): ReadingTempo {
  const weights: number[] = []
  for (const block of blocks) {
    const words = block.runs.map(run => run.text).join('').trim().split(/\s+/u).filter(Boolean)
    for (const word of words) {
      const ending = word.replace(/["'”’\])}]+$/u, '')
      const abbreviation = /^(?:Mr|Mrs|Ms|Dr|Prof|Sr|Jr|St|vs|etc)\.$/i.test(ending) || /^(?:[A-Z]\.){2,}$/.test(ending)
      let pause = 0
      if (natural && !abbreviation) {
        if (/[.!?…]$/u.test(ending)) pause = /(?:\.{3}|…)$/u.test(ending) ? .95 : .7
        else if (/[,;:]$/u.test(ending)) pause = /[,]/.test(ending.at(-1) || '') ? .25 : .4
        else if (/[—–]$/u.test(ending)) pause = .35
      }
      weights.push(1 + pause)
    }
    if (natural && weights.length && block.gapAfter) weights[weights.length - 1] += block.kind === 'heading' ? .8 : .55
  }
  const total = weights.length
  const sum = weights.reduce((a, b) => a + b, 0)
  const scale = sum ? total / sum : 1
  let cumulative = 0
  const ends = weights.map(weight => (cumulative += weight * scale))
  return { weights, ends, scale, total }
}

export function clockAtWord(word: number, tempo: ReadingTempo): number {
  word = Math.max(0, Math.min(tempo.total, word))
  const index = Math.floor(Math.max(0, word))
  if (index >= tempo.total) return tempo.total
  const start = index ? tempo.ends[index - 1] : 0
  return start + (word - index) * tempo.scale
}

export function wordAtClock(clock: number, tempo: ReadingTempo): number {
  if (clock >= tempo.total) return tempo.total
  if (clock <= 0 || !tempo.total) return 0
  let low = 0, high = tempo.ends.length - 1
  while (low < high) {
    const mid = (low + high) >>> 1
    if (tempo.ends[mid] <= clock) low = mid + 1
    else high = mid
  }
  const start = low ? tempo.ends[low - 1] : 0
  return low + Math.min(.999999, (clock - start) / tempo.scale)
}
