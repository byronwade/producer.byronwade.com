/** @param {number} value @param {number} min @param {number} max */
export function clamp(value, min, max) {
  return Math.min(max, Math.max(min, value))
}

/** @param {string} text */
export function countWords(text) {
  return text.trim() ? text.trim().split(/\s+/u).length : 0
}

/** @param {number} seconds */
export function formatTime(seconds) {
  const rounded = Math.max(0, Math.floor(Number.isFinite(seconds) ? seconds : 0))
  return `${Math.floor(rounded / 60)}:${String(rounded % 60).padStart(2, '0')}`
}

/** @param {number} word @param {number} elapsedSeconds @param {number} wpm @param {number} total */
export function advanceWord(word, elapsedSeconds, wpm, total) {
  return clamp(word + Math.max(0, elapsedSeconds) * wpm / 60, 0, total)
}

/**
 * Keep authored line breaks, but wrap long lines to the actual available width.
 * Every display line maps back to an absolute word position for seeking.
 * @param {string} text
 * @param {number} width
 * @param {(text: string) => number} measure
 * @returns {{ text: string, start: number, count: number, paragraphEnd: boolean }[]}
 */
export function wrapScript(text, width, measure) {
  const lines = []
  let start = 0
  const paragraphs = text.trim().split(/\n/u)
  for (let p = 0; p < paragraphs.length; p++) {
    const words = paragraphs[p].trim().split(/\s+/u).filter(Boolean)
    if (!words.length) {
      if (lines.length) lines[lines.length - 1].paragraphEnd = true
      continue
    }
    let current = []
    for (const word of words) {
      const next = [...current, word]
      if (current.length && measure(next.join(' ')) > Math.max(1, width)) {
        lines.push({ text: current.join(' '), start, count: current.length, paragraphEnd: false })
        start += current.length
        current = [word]
      } else current = next
    }
    if (current.length) {
      lines.push({ text: current.join(' '), start, count: current.length, paragraphEnd: false })
      start += current.length
    }
  }
  return lines
}

/** @param {{start: number, count: number}[]} lines @param {number} word */
export function lineAtWord(lines, word) {
  let low = 0
  let high = lines.length - 1
  while (low <= high) {
    const mid = (low + high) >>> 1
    if (lines[mid].start > word) high = mid - 1
    else low = mid + 1
  }
  return Math.max(0, Math.min(lines.length - 1, high))
}
