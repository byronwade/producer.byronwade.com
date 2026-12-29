/** One change of the script: at a place, take some characters away and put others in. */
export type Splice = { at: number; del: number; ins: string }

/** UTF-16 units, as in crates/studio-app/src/prompter.rs. */
export const MAX_TEXT = 200_000

export const apply = (text: string, { at, del, ins }: Splice) => text.slice(0, at) + ins + text.slice(at + del)

/** Half of a character is not text. */
const splits = (text: string, at: number) => at > 0 && at < text.length && (text.charCodeAt(at) & 0xfc00) === 0xdc00

export function difference(from: string, to: string): Splice | null {
  if (from === to) return null
  const shortest = Math.min(from.length, to.length)
  let start = 0, end = 0
  while (start < shortest && from.charCodeAt(start) === to.charCodeAt(start)) start++
  while (splits(from, start) || splits(to, start)) start--
  while (end < shortest - start && from.charCodeAt(from.length - 1 - end) === to.charCodeAt(to.length - 1 - end)) end++
  while (end && (splits(from, from.length - end) || splits(to, to.length - end))) end--
  return { at: start, del: from.length - end - start, ins: to.slice(start, to.length - end) }
}

/** `mine` was made without knowing `theirs`. Say the same thing in the text that already
 * has `theirs`. The server has the same rule: `rebase` in crates/studio-app/src/prompter.rs. */
export function rebase(mine: Splice, theirs: Splice): Splice {
  const from = theirs.at, to = theirs.at + theirs.del, added = theirs.ins.length
  const last = mine.at + mine.del
  const start = mine.at < from ? mine.at : mine.at < to ? from + added : mine.at - theirs.del + added
  const end = last <= from ? last : last < to ? (mine.at < from ? from : from + added) : last - theirs.del + added
  return { at: start, del: Math.max(0, end - start), ins: mine.ins }
}

/** The other way around: `theirs` came first, and is now put into a text that has `mine`. */
export function across(theirs: Splice, mine: Splice): Splice[] {
  const { at, del, ins } = theirs
  const end = at + del, mineEnd = mine.at + mine.del
  if (mine.at < at && at < mineEnd) return end <= mineEnd ? [] : [{ at: mine.at + mine.ins.length, del: end - mineEnd, ins }]
  if (at > mine.at) return [{ at: at - mine.del + mine.ins.length, del, ins }]
  if (end <= mine.at) return [theirs]
  const left = { at, del: mine.at - at, ins }
  return end > mineEnd ? [left, { at: at + ins.length + mine.ins.length, del: end - mineEnd, ins: '' }] : [left]
}

/** Put a change of someone else under the changes that the server does not have yet. */
export function under<T extends Splice>(theirs: Splice, pending: T[]): { pending: T[]; seen: Splice[] } {
  let seen = [theirs]
  const moved = pending.map(change => {
    let mine: Splice = change
    const next: Splice[] = []
    for (const one of seen) { next.push(...across(one, mine)); mine = rebase(mine, one) }
    seen = next
    return { ...change, ...mine }
  })
  return { pending: moved, seen }
}

/** Typing goes out as words, not as one message for every key. */
export function join(first: Splice, next: Splice): Splice | null {
  const from = next.at - first.at
  if (from < 0 || from + next.del > first.ins.length) return null
  return { ...first, ins: first.ins.slice(0, from) + next.ins + first.ins.slice(from + next.del) }
}

/** Where a caret stands after a change. */
export const moved = (caret: number, change: Splice) =>
  caret <= change.at ? caret : caret >= change.at + change.del ? caret - change.del + change.ins.length : change.at + change.ins.length

/** The place in the new script where someone reading the old one is now. */
export function samePlace(position: number, from: string[], to: string[]): number {
  const word = Math.floor(position), shortest = Math.min(from.length, to.length)
  let start = 0, end = 0
  while (start < shortest && from[start] === to[start]) start++
  if (word < start) return position
  while (end < shortest - start && from[from.length - 1 - end] === to[to.length - 1 - end]) end++
  if (word < from.length && word >= from.length - end) return position + to.length - from.length
  // At the end of the script, words that are added there come next.
  if (word >= from.length) return start === from.length ? position : to.length
  // This very word changed. Stay at it, and never go past what replaced it.
  return Math.min(position, Math.max(start, to.length - end))
}

const MARK = '\uE000'
/** The same as `samePlace` after many changes in different places, without counting all words after each one.
 * The word being read is found in the script itself, and moves along with every change. */
export function follow(position: number, from: string, changes: Splice[], to: string, words: (text: string) => string[]): number {
  const before = words(from), word = Math.floor(position)
  // At the end of the script, words that are added there come next.
  if (word >= before.length) return words(to.slice(0, changes.reduce(moved, from.length))).length
  const wordAt = (text: string, at: number) => words(text.slice(0, at) + MARK + text.slice(at)).findIndex(one => one.includes(MARK))
  let at = -1, next = 0
  for (let i = 0; i <= word && i < before.length; i++) {
    const found = from.indexOf(before[i], next)
    if (i === word) at = found
    if (found >= 0) next = found + before[i].length
  }
  if (from.includes(MARK) || to.includes(MARK) || at < 0 || wordAt(from, at) !== word) return samePlace(position, before, words(to))
  for (const change of changes) {
    if (at >= change.at + change.del) at += change.ins.length - change.del
    else if (at > change.at) at = change.at + Math.min(at - change.at, change.ins.length)
  }
  // The word is gone, and only the end of what was before it is here. The next one comes now.
  const gone = at > 0 && /\S/u.test(to[at - 1]) && !/\S/u.test(to[at] || ' ')
  if (gone) {
    while (at < to.length && /\s/u.test(to[at])) at++
    if (at === to.length) return words(to).length
  }
  const now = wordAt(to, at)
  if (now < 0) return samePlace(position, before, words(to))
  return gone ? now : now + position - word
}
