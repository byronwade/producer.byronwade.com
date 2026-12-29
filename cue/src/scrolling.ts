import type { ReadingLine } from './markdown'
import { lineAtWord } from './engine.mjs'

export function readingOffset(lines: ReadingLine[], word: number, height: number, continuous: boolean): number {
  if (!lines.length) return height * .36
  const index = lineAtWord(lines, word)
  const line = lines[index]
  const next = lines[index + 1]
  const center = line.top + line.lineHeight / 2
  const nextCenter = next ? next.top + next.lineHeight / 2 : center
  const fraction = continuous ? Math.min(1, Math.max(0, (word - line.start) / line.count)) : 0
  return height * .36 - center - (nextCenter - center) * fraction
}

export function followOffset(current: number, target: number, seconds: number): number {
  if (!Number.isFinite(current)) return target
  const next = current + (target - current) * (1 - Math.exp(-Math.min(.05, Math.max(0, seconds)) * 13))
  return Math.abs(next - target) < .02 ? target : next
}

/** Preserve velocity between speech results so a phrase starts no new scroll burst. */
export function followVoiceOffset(current: number, velocity: number, target: number, seconds: number): { position: number; velocity: number } {
  if (!Number.isFinite(current)) return { position: target, velocity: 0 }
  const time = Math.min(.05, Math.max(0, seconds))
  const frequency = 8
  const distance = current - target
  const decay = Math.exp(-frequency * time)
  const change = (velocity + frequency * distance) * time
  const position = target + (distance + change) * decay
  const nextVelocity = (velocity - frequency * change) * decay
  // A correction or manual seek must never carry momentum past its new target.
  if ((target - current) * (target - position) < 0 || (Math.abs(position - target) < .02 && Math.abs(nextVelocity) < .2)) return { position: target, velocity: 0 }
  return { position, velocity: nextVelocity }
}
