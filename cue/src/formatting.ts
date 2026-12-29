import type { Splice } from './liveText'

export type Format = 'bold' | 'italic' | 'heading' | 'list' | 'quote'

/** The change that a formatting button makes, and what is selected after it. */
export function format(text: string, start: number, end: number, kind: Format): { change: Splice; from: number; to: number } {
  if (kind === 'bold' || kind === 'italic') {
    const mark = kind === 'bold' ? '**' : '*', content = text.slice(start, end) || 'text'
    return { change: { at: start, del: end - start, ins: mark + content + mark }, from: start + mark.length, to: start + mark.length + content.length }
  }
  const at = start ? text.lastIndexOf('\n', start - 1) + 1 : 0
  const mark = kind === 'heading' ? '## ' : kind === 'list' ? '- ' : '> '
  const ins = text.slice(at, end).split('\n').map(line => mark + line).join('\n')
  return { change: { at, del: end - at, ins }, from: start + mark.length, to: at + ins.length }
}
