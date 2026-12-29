import { markdownWordCount } from './markdown'

export type Script = { id: string; title: string; text: string; updated: number; color: string }
export type Settings = {
  speed: number; fontSize: number; spacing: number; countdown: number;
  mirror: boolean; flip: boolean; loop: boolean; guide: boolean; natural: boolean;
  follow: 'timed' | 'voice'; language: string;
  align: 'left' | 'center'; mode: 'lyrics' | 'continuous'; theme: 'forest' | 'dusk' | 'ember' | 'mono';
}
export const STORAGE_KEY = 'cue-studio-v1'
export const defaultSettings: Settings = {
  speed: 140, fontSize: 52, spacing: 1.55, countdown: 3, mirror: false,
  flip: false, loop: false, guide: false, natural: true, follow: 'timed', language: 'en-US', align: 'left', mode: 'continuous', theme: 'forest',
}
export const sampleScripts: Script[] = [
  {
    id: 'a-little-courage', title: 'A little courage', updated: 3, color: 'green',
    text: `Every great idea starts
with a little courage.
The courage to show up.
To say something that matters.
And to make it your own.

You don't need to be perfect.
You don't need all the answers.
You just need to begin.

Take a breath. Find your rhythm.
Let the words come naturally.
This is your space to practice,
to find your voice,
and to get a little better.

Some days, it will feel easy.
Other days, you will start again.
Both are part of the process.

So here's to the first take.
And the next one.
And the one where it all clicks.

Your words. Your pace.
You've got this.`,
  },
  {
    id: 'welcome-to-the-show', title: 'Welcome to the show', updated: 2, color: 'purple',
    text: `Hey everyone, and welcome back.
I'm so glad you're here.

Today, we're trying something new.
Something I've been thinking about
for a little while now.

Before we jump in,
find a comfortable spot,
grab your favorite drink,
and take a moment to settle in.

This isn't about having it all figured out.
It's about being curious.
Asking a better question.
And seeing where it takes us.

So let's get into it.
I think you're going to like this one.`,
  },
  {
    id: 'make-room-for-ideas', title: 'Make room for ideas', updated: 1, color: 'orange',
    text: `The best ideas need a little room.
Room to breathe.
Room to change.
Room to become something unexpected.

Sometimes we fill every quiet moment.
Another notification.
Another meeting.
Another thing on the list.

But what happens when we pause?
When we step away from the noise?
When we let ourselves wonder?

That's where the good stuff starts.
Not with a perfect plan.
But with a little space,
and the willingness to explore.

Make some room today.
Your next idea is waiting.`,
  },
]

const bound = (value: unknown, fallback: number, min: number, max: number) =>
  typeof value === 'number' && Number.isFinite(value) ? Math.min(max, Math.max(min, value)) : fallback

export type Workspace = { scripts: Script[]; activeId: string; settings: Settings; positions: Record<string, number>; storageAvailable: boolean }
export function loadWorkspace(): Workspace {
  try { return readWorkspace(JSON.parse(localStorage.getItem(STORAGE_KEY) || 'null')) }
  catch { return { ...readWorkspace(null), storageAvailable: false } }
}

/** What was saved may be old or damaged. Take what is good in it. */
export function readWorkspace(saved: unknown): Workspace {
  const fallback = { scripts: sampleScripts, activeId: sampleScripts[0].id, settings: defaultSettings, positions: {}, storageAvailable: true }
  try {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const data = saved as any
    if (!data || !Array.isArray(data.scripts)) return fallback
    const scripts: Script[] = data.scripts.filter((s: Script) => s && typeof s.id === 'string' && typeof s.title === 'string' && typeof s.text === 'string')
      .map((s: Script) => ({ ...s, updated: bound(s.updated, 0, 0, Number.MAX_SAFE_INTEGER), color: ['green', 'purple', 'orange'].includes(s.color) ? s.color : 'green' }))
    const s = data.settings || {}
    const settings: Settings = {
      speed: bound(s.speed, 140, 40, 300), fontSize: bound(s.fontSize, 52, 28, 88),
      spacing: [1.3, 1.55, 1.85].includes(s.spacing) ? s.spacing : 1.55,
      countdown: [0, 3, 5, 10].includes(s.countdown) ? s.countdown : 3,
      mirror: s.mirror === true, flip: s.flip === true, loop: s.loop === true, guide: s.guide === true, natural: s.natural !== false,
      follow: s.follow === 'voice' ? 'voice' : 'timed', language: typeof s.language === 'string' && /^[a-z]{2}-[A-Z]{2}$/.test(s.language) ? s.language : 'en-US',
      align: s.align === 'center' ? 'center' : 'left', mode: s.natural === undefined ? 'continuous' : s.mode === 'lyrics' ? 'lyrics' : 'continuous',
      theme: ['forest', 'dusk', 'ember', 'mono'].includes(s.theme) ? s.theme : 'forest',
    }
    const positions: Record<string, number> = {}
    if (data.positions && typeof data.positions === 'object') {
      for (const script of scripts) positions[script.id] = bound(data.positions[script.id], 0, 0, markdownWordCount(script.text))
    }
    return { scripts, settings, positions, activeId: scripts.some(s => s.id === data.activeId) ? data.activeId : scripts[0]?.id || '', storageAvailable: true }
  } catch { return { ...fallback, storageAvailable: false } }
}
