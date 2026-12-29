export type SpeechWord = { token: string; word: number }
const contractions: Record<string, string[]> = {
  dont: ['do', 'not'], doesnt: ['does', 'not'], didnt: ['did', 'not'], cant: ['can', 'not'], cannot: ['can', 'not'], wont: ['will', 'not'],
  isnt: ['is', 'not'], arent: ['are', 'not'], wasnt: ['was', 'not'], werent: ['were', 'not'], couldnt: ['could', 'not'], wouldnt: ['would', 'not'], shouldnt: ['should', 'not'],
  im: ['i', 'am'], youre: ['you', 'are'], were: ['were'], theyre: ['they', 'are'], its: ['it', 'is'], thats: ['that', 'is'], theres: ['there', 'is'],
  ive: ['i', 'have'], youve: ['you', 'have'], weve: ['we', 'have'], theyve: ['they', 'have'], ill: ['i', 'will'], youll: ['you', 'will'], well: ['well'], theyll: ['they', 'will'],
}
const units = ['zero', 'one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine', 'ten', 'eleven', 'twelve', 'thirteen', 'fourteen', 'fifteen', 'sixteen', 'seventeen', 'eighteen', 'nineteen']
const tens = ['', '', 'twenty', 'thirty', 'forty', 'fifty', 'sixty', 'seventy', 'eighty', 'ninety']
const common = new Set('a an the and or but to of in on at is are was were be i we you it that this with for as not do have will'.split(' '))

function numberWords(number: number): string[] {
  if (number < 20) return [units[number]]
  if (number < 100) return [tens[Math.floor(number / 10)], ...(number % 10 ? [units[number % 10]] : [])]
  return [units[Math.floor(number / 100)], 'hundred', ...(number % 100 ? numberWords(number % 100) : [])]
}

export function normalizeSpeech(text: string): string[] {
  return text.normalize('NFKD').replace(/[\u0300-\u036f]/g, '').toLowerCase().split(/\s+/u).flatMap(raw => {
    if (/^we[’']re[.,!?]?$/i.test(raw)) return ['we', 'are']
    if (/^we[’']ll[.,!?]?$/i.test(raw)) return ['we', 'will']
    return raw.replace(/[’']/g, '').split(/[-–—]/).flatMap(part => {
      const word = part.replace(/[^\p{L}\p{N}]/gu, '')
      if (!word) return []
      if (/^\d{1,3}$/.test(word)) return numberWords(Number(word))
      return contractions[word] || [word]
    })
  })
}

export function speechScript(text: string): SpeechWord[] {
  return text.trim().split(/\s+/u).filter(Boolean).flatMap((word, index) => normalizeSpeech(word).map(token => ({ token, word: index })))
}

function similar(a: string, b: string): boolean {
  if (a === b) return true
  if (Math.min(a.length, b.length) < 6 || Math.abs(a.length - b.length) > 1) return false
  let i = 0, j = 0, differences = 0
  while (i < a.length && j < b.length) {
    if (a[i] === b[j]) { i++; j++; continue }
    if (++differences > 1) return false
    if (a.length >= b.length) i++
    if (b.length >= a.length) j++
  }
  return differences + (i < a.length || j < b.length ? 1 : 0) <= 1
}

type Cell = { score: number; matches: number; content: number; startS: number; startH: number }
const empty = (): Cell => ({ score: 0, matches: 0, content: 0, startS: 0, startH: 0 })

/** Local sequence alignment tolerates missed/extra words without jumping on filler. */
export function alignSpeech(script: SpeechWord[], transcript: string, anchor: number, sessionStart = 0): number | null {
  const heard = normalizeSpeech(transcript).slice(-32)
  const window = script.filter(entry => entry.word >= Math.max(sessionStart, Math.floor(anchor) - 48) && entry.word < anchor + 65)
  if (!heard.length || !window.length) return null
  let previous: Cell[] = Array.from({ length: window.length + 1 }, empty)
  let best: { value: number; position: number } | null = null
  for (let i = 1; i <= heard.length; i++) {
    const current: Cell[] = [empty()]
    for (let j = 1; j <= window.length; j++) {
      const match = similar(heard[i - 1], window[j - 1].token)
      const diagonal = previous[j - 1]
      const start = diagonal.score <= 0
      const options: Cell[] = [
        { ...diagonal, score: diagonal.score + (match ? 3.4 : -2.2), matches: diagonal.matches + Number(match), content: diagonal.content + Number(match && !common.has(heard[i - 1])), startS: start ? j - 1 : diagonal.startS, startH: start ? i - 1 : diagonal.startH },
        { ...previous[j], score: previous[j].score - 1.4 },
        { ...current[j - 1], score: current[j - 1].score - 1.7 },
        empty(),
      ]
      const cell = options.reduce((best, item) => item.score > best.score ? item : best)
      current.push(cell)
      if (!match || i < heard.length - 1) continue
      const matched = options[0]
      const position = window[j - 1].word + 1
      const single = matched.matches === 1 && heard[i - 1].length >= 5 && !common.has(heard[i - 1]) && Math.abs(position - anchor) <= 2
      if (!single && (matched.matches < 2 || !matched.content)) continue
      const span = Math.max(i - matched.startH, j - matched.startS)
      if (matched.matches / span < .5 || position - anchor > matched.matches * 4 + 3) continue
      // Keep the best explanation of what was heard, including the current/past
      // occurrence. Ignoring those candidates makes filler replay a later repeat.
      const value = matched.score - Math.abs(position - anchor) * .12 - (heard.length - i) * 2
      if (!best || value > best.value || (value === best.value && position < best.position)) best = { value, position }
    }
    previous = current
  }
  return best && best.position > anchor ? best.position : null
}
