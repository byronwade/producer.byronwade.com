import { useLayoutEffect, useRef } from 'react'
import { followOffset, followVoiceOffset } from './scrolling'

export function useSmoothScroll(target: number, resetKey: string, voice = false) {
  const element = useRef<HTMLDivElement>(null)
  const targetRef = useRef(target)
  const value = useRef(Number.NaN)
  const frame = useRef(0)
  const lastTime = useRef(0)
  const velocity = useRef(0)
  const voiceRef = useRef(voice)
  const key = useRef(resetKey)
  useLayoutEffect(() => {
    targetRef.current = target
    voiceRef.current = voice
    if (!element.current) return
    const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches
    if (!Number.isFinite(value.current) || key.current !== resetKey || reduced) {
      key.current = resetKey; value.current = target
      element.current.style.transform = `translateY(${target}px)`
      if (frame.current) cancelAnimationFrame(frame.current)
      frame.current = 0; lastTime.current = 0; velocity.current = 0
      return
    }
    if (frame.current) return
    lastTime.current = performance.now()
    const tick = (time: number) => {
      const elapsed = (time - lastTime.current) / 1000
      lastTime.current = time
      if (voiceRef.current) {
        const next = followVoiceOffset(value.current, velocity.current, targetRef.current, elapsed)
        value.current = next.position; velocity.current = next.velocity
      } else {
        value.current = followOffset(value.current, targetRef.current, elapsed); velocity.current = 0
      }
      if (element.current) element.current.style.transform = `translateY(${value.current}px)`
      if (value.current !== targetRef.current) frame.current = requestAnimationFrame(tick)
      else { frame.current = 0; lastTime.current = 0 }
    }
    frame.current = requestAnimationFrame(tick)
  }, [target, resetKey, voice])
  useLayoutEffect(() => () => { if (frame.current) cancelAnimationFrame(frame.current); frame.current = 0 }, [])
  return element
}
