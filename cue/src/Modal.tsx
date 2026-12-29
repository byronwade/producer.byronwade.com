import { useEffect, useRef } from 'react'
import type { ReactNode } from 'react'
import { X } from 'lucide-react'

export function Modal({ children, title, onClose, className = '', closeLabel = 'Close dialog', eyebrow = 'YOUR WORDS, CENTER STAGE' }: { children: ReactNode; title: string; onClose: () => void; className?: string; closeLabel?: string; eyebrow?: string }) {
  const ref = useRef<HTMLDivElement>(null)
  const closeRef = useRef(onClose)
  closeRef.current = onClose
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null
    const dialog = ref.current!
    const siblings = Array.from(dialog.parentElement!.parentElement!.children).filter(el => !el.contains(dialog)) as HTMLElement[]
    const oldInert = siblings.map(el => el.inert)
    siblings.forEach(el => { el.inert = true })
    const oldOverflow = document.body.style.overflow
    document.body.style.overflow = 'hidden'
    const items = () => Array.from(dialog.querySelectorAll<HTMLElement>('button:not(:disabled), input, textarea, select, summary, [tabindex="0"]')).filter(el => el.offsetParent !== null)
    ;(dialog.querySelector<HTMLElement>('[data-autofocus]') || items()[0] || dialog).focus({ preventScroll: true })
    const keydown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); closeRef.current() }
      if (e.key !== 'Tab') return
      const focusable = items()
      if (e.shiftKey && document.activeElement === focusable[0]) { e.preventDefault(); focusable.at(-1)?.focus() }
      else if (!e.shiftKey && document.activeElement === focusable.at(-1)) { e.preventDefault(); focusable[0]?.focus() }
    }
    document.addEventListener('keydown', keydown, true)
    return () => {
      document.removeEventListener('keydown', keydown, true)
      siblings.forEach((el, i) => { el.inert = oldInert[i] })
      document.body.style.overflow = oldOverflow
      previous?.focus({ preventScroll: true })
    }
  }, [])
  return <div className="modal-backdrop" onMouseDown={e => { if (e.target === e.currentTarget) onClose() }}>
    <div className={`modal ${className}`} role="dialog" aria-modal="true" aria-label={title} ref={ref} tabIndex={-1}>
      <div className="sheet-handle" />
      <div className="modal-heading"><div>{eyebrow && <span className="eyebrow">{eyebrow}</span>}<h2>{title}</h2></div><button type="button" className="icon-button" aria-label={closeLabel} onClick={onClose}><X size={20} /></button></div>
      {children}
    </div>
  </div>
}
