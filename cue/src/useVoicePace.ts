import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { VoicePace } from './voicePace'

export function useVoicePace(word: number, active: boolean, speaking: boolean, total: number, resetKey: string) {
  const model = useRef(new VoicePace(word))
  const previous = useRef({ word, active, resetKey })
  const speech = useRef(speaking)
  speech.current = speaking
  const [position, setPosition] = useState(word)

  useLayoutEffect(() => {
    const before = previous.current
    if (before.resetKey !== resetKey || word < before.word || (!active && word !== before.word)) {
      model.current = new VoicePace(word)
      setPosition(word)
    } else if (active && !before.active) {
      model.current = new VoicePace(word, Math.max(word, model.current.position))
    } else if (word > before.word) model.current.confirm(word, performance.now())
    previous.current = { word, active, resetKey }
  }, [word, active, resetKey])

  useEffect(() => {
    if (!active) return
    let frame = 0
    let lastUpdate = 0
    const tick = (now: number) => {
      const next = Math.min(Math.max(0, total - .01), model.current.sample(now, speech.current))
      if (now - lastUpdate >= 28) {
        setPosition(previous => Math.abs(next - previous) > .01 ? next : previous)
        lastUpdate = now
      }
      frame = requestAnimationFrame(tick)
    }
    frame = requestAnimationFrame(tick)
    return () => cancelAnimationFrame(frame)
  }, [active, total])

  return position
}
