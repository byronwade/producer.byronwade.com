import { marked } from 'marked'
import { countWords } from './engine.mjs'

export type Run = { text: string; bold?: boolean; italic?: boolean; strike?: boolean; code?: boolean; link?: boolean }
export type Block = { runs: Run[]; kind: 'paragraph' | 'heading' | 'quote' | 'list' | 'code'; level: number; indent: number; marker?: string; gapAfter: boolean }
export type ReadingLine = Block & { text: string; start: number; count: number; top: number; height: number; lineHeight: number; fontSize: number; inset: number }

/** Preserve a word's inline formatting even when it crosses Markdown runs. */
export function readingWords(runs: Run[]): Run[][] {
  const words: Run[][] = []
  let current: Run[] = []
  for (const run of runs) {
    for (const fragment of run.text.split(/(\s+)/u)) {
      if (!fragment) continue
      if (/^\s+$/u.test(fragment)) {
        if (current.length) { words.push(current); current = [] }
      } else current.push({ ...run, text: fragment })
    }
  }
  if (current.length) words.push(current)
  return words
}
type Token = { type: string; text?: string; raw?: string; tokens?: Token[]; items?: Token[]; depth?: number; ordered?: boolean; start?: number; task?: boolean; checked?: boolean; header?: { tokens: Token[] }[]; rows?: { tokens: Token[] }[][] }
const entities: Record<string, string> = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ' }
function decode(text: string): string {
  return text.replace(/&(#x[\da-f]+|#\d+|amp|lt|gt|quot|apos|nbsp);/gi, (raw, code: string) => {
    if (code[0] !== '#') return entities[code.toLowerCase()] || raw
    const value = code[1].toLowerCase() === 'x' ? parseInt(code.slice(2), 16) : parseInt(code.slice(1), 10)
    return value > 0 && value <= 0x10ffff ? String.fromCodePoint(value) : raw
  })
}

function inline(tokens: Token[], style: Omit<Run, 'text'> = {}, depth = 0): Run[] {
  if (depth > 32) return []
  return tokens.flatMap(token => {
    if (token.type === 'html') return []
    if (token.type === 'br') return [{ ...style, text: '\n' }]
    const next = { ...style }
    if (token.type === 'strong') next.bold = true
    if (token.type === 'em') next.italic = true
    if (token.type === 'del') next.strike = true
    if (token.type === 'link') next.link = true
    if (token.type === 'codespan') next.code = true
    if (token.tokens) return inline(token.tokens, next, depth + 1)
    return [{ ...next, text: decode(token.text || '') }]
  })
}

function splitLines(runs: Run[]): Run[][] {
  const lines: Run[][] = [[]]
  for (const run of runs) {
    const parts = run.text.split('\n')
    parts.forEach((text, i) => {
      if (i) lines.push([])
      if (text) lines.at(-1)!.push({ ...run, text })
    })
  }
  return lines.filter(line => line.some(run => run.text.trim()))
}

export function parseMarkdown(source: string): Block[] {
  const blocks: Block[] = []
  const append = (runs: Run[], kind: Block['kind'], level: number, indent: number, marker?: string) => {
    const lines = splitLines(runs)
    lines.forEach((line, i) => blocks.push({ runs: line, kind, level, indent, marker: i === 0 ? marker : undefined, gapAfter: i === lines.length - 1 }))
  }
  const visit = (tokens: Token[], context: Partial<Pick<Block, 'kind' | 'indent' | 'marker'>> = {}, depth = 0) => {
    if (depth > 24) return
    let marker = context.marker
    for (const token of tokens) {
      if (token.type === 'space' || token.type === 'html') continue
      if (token.type === 'hr') { if (blocks.length) blocks.at(-1)!.gapAfter = true; continue }
      if (token.type === 'blockquote') { visit(token.tokens || [], { kind: 'quote', indent: context.indent || 0 }, depth + 1); continue }
      if (token.type === 'list') {
        token.items?.forEach((item, index) => {
          const mark = item.task ? item.checked ? '☑' : '☐' : token.ordered ? `${(Number(token.start) || 1) + index}.` : '•'
          visit(item.tokens || [], { kind: 'list', indent: context.kind === 'list' ? (context.indent || 0) + 1 : context.indent || 0, marker: mark }, depth + 1)
        })
        continue
      }
      if (token.type === 'table') {
        const rowRuns = (row: { tokens: Token[] }[], bold = false) => row.flatMap((cell, i) => [...(i ? [{ text: ', ' }] : []), ...inline(cell.tokens, { bold })])
        append(rowRuns(token.header || [], true), 'paragraph', 0, 0)
        token.rows?.forEach(row => append(rowRuns(row), 'paragraph', 0, 0))
        continue
      }
      if (token.type === 'code') append([{ text: token.text || '', code: true }], 'code', 0, context.indent || 0, marker)
      else if (token.type === 'heading') append(inline(token.tokens || [{ type: 'text', text: token.text }]), 'heading', token.depth || 1, context.indent || 0, marker)
      else if (token.tokens || token.text) append(inline(token.tokens || [{ type: 'text', text: token.text }]), context.kind || 'paragraph', 0, context.indent || 0, marker)
      marker = undefined
    }
  }
  visit(marked.lexer(source, { gfm: true, breaks: true }) as unknown as Token[])
  return blocks
}

export function markdownText(source: string): string {
  return parseMarkdown(source).map(block => block.runs.map(run => run.text).join('')).join('\n')
}
export function markdownWordCount(source: string): number { return countWords(markdownText(source)) }
export function scriptName(source: string): string {
  const first = markdownText(source).split('\n').find(line => line.trim())?.trim() || 'Untitled script'
  return first.length > 64 ? `${first.slice(0, 61)}…` : first
}

const headingScale = [1, 1.28, 1.16, 1.08, 1.04, 1, 1]
export function layoutMarkdown(blocks: Block[], width: number, fontSize: number, spacing: number, measure: (run: Run, size: number, heading: boolean) => number): ReadingLine[] {
  const lines: ReadingLine[] = []
  let wordPosition = 0
  let top = 0
  for (const block of blocks) {
    const size = fontSize * (block.kind === 'heading' ? headingScale[block.level] || 1 : 1)
    const lineHeight = size * spacing
    const inset = (block.indent + (block.kind === 'quote' ? .65 : 0)) * fontSize * .65 + (block.marker ? fontSize * .8 : 0)
    const limit = Math.max(40, width - inset)
    const words = readingWords(block.runs)
    const spaceWidth = measure({ text: ' ' }, size, block.kind === 'heading')
    const widths = words.map(word => word.reduce((sum, run) => sum + measure(run, size, block.kind === 'heading'), 0))
    const wrapped: number[][] = []
    let row: number[] = [], rowWidth = 0
    for (let index = 0; index < words.length; index++) {
      if (row.length && rowWidth + spaceWidth + widths[index] > limit) { wrapped.push(row); row = []; rowWidth = 0 }
      rowWidth += widths[index] + (row.length ? spaceWidth : 0)
      row.push(index)
    }
    if (row.length) wrapped.push(row)
    // Avoid a lone final word when a short phrase can fit on each of the last
    // two lines. Authored line breaks remain separate blocks and never move.
    const last = wrapped.at(-1), previous = wrapped.at(-2)
    if (last?.length === 1 && previous && previous.length >= 3) {
      const moved = previous.at(-1)!
      if (widths[moved] + spaceWidth + widths[last[0]] <= limit) last.unshift(previous.pop()!)
    }
    wrapped.forEach((indices, rowIndex) => {
      const runs = indices.flatMap((index, position) => [...(position ? [{ text: ' ' }] : []), ...words[index]])
      const width = indices.reduce((sum, index) => sum + widths[index], 0) + (indices.length - 1) * spaceWidth
      const height = lineHeight + (rowIndex === wrapped.length - 1 && block.gapAfter ? fontSize * .22 : 0)
      lines.push({ ...block, marker: rowIndex === 0 ? block.marker : undefined, runs, text: runs.map(run => run.text).join(''), start: wordPosition, count: indices.length, top, height, lineHeight, fontSize: size * Math.min(1, limit / Math.max(1, width)), inset })
      wordPosition += indices.length; top += height
    })
  }
  return lines
}
