import { createElement, Fragment } from 'react'
import type { ReactNode } from 'react'
import { parseMarkdown } from './markdown'
import type { Run } from './markdown'

export function RichText({ runs }: { runs: Run[] }) {
  return runs.map((run, index) => {
    let node: ReactNode = run.text
    if (run.code) node = <code>{node}</code>
    if (run.bold) node = <strong>{node}</strong>
    if (run.italic) node = <em>{node}</em>
    if (run.strike) node = <s>{node}</s>
    if (run.link) node = <span className="markdown-link">{node}</span>
    return <Fragment key={index}>{node}</Fragment>
  })
}

export function MarkdownText({ text }: { text: string }) {
  const blocks = parseMarkdown(text)
  return <div className="markdown-document">{blocks.length ? blocks.map((block, index) => {
    const content = <RichText runs={block.runs} />
    if (block.kind === 'heading') return createElement(`h${block.level}`, { key: index }, content)
    if (block.kind === 'quote') return <blockquote key={index}>{content}</blockquote>
    if (block.kind === 'code') return <pre key={index}>{content}</pre>
    if (block.kind === 'list') return <div className="markdown-list-item" key={index} style={{ paddingLeft: `${block.indent * 20}px` }}><span aria-hidden="true">{block.marker || ''}</span><p>{content}</p></div>
    return <p key={index} className={block.gapAfter ? 'paragraph-end' : ''}>{content}</p>
  }) : <p className="preview-empty">Your formatted script will appear here.</p>}</div>
}
