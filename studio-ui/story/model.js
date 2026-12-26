// The story as data: small changes that can be undone and replayed, time, and the words the page uses.
import * as money from './money.js';

export const FRAMINGS = [['wide', 'Wide'], ['aerial', 'From the air'], ['full', 'Full body'], ['group', 'Group'], ['two_shot', 'Two people'], ['medium', 'Medium'], ['over_the_shoulder', 'Over the shoulder'],
  ['medium_close_up', 'Medium close-up'], ['close_up', 'Close-up'], ['insert', 'Detail'], ['point_of_view', 'Point of view']];
export const MOVEMENTS = [['static', 'Still'], ['pan', 'Pan'], ['tilt', 'Tilt'], ['push_in', 'Push in'], ['pull_out', 'Pull out'], ['tracking', 'Follow'], ['handheld', 'Handheld'], ['crane', 'Crane']];
export const KINDS = [['generated', 'Generated'], ['animated', 'Animated'], ['filmed', 'Filmed'], ['still', 'Still picture']];
export const BIBLE = [['character', 'Characters', 'character'], ['place', 'Places', 'place'], ['prop', 'Props', 'prop'], ['wardrobe', 'Clothes', 'clothes']];
export const nameOf = (pairs, id) => pairs.find(p => p[0] === id)?.[1] || String(id || '');

const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
const pick = (from, set) => Object.fromEntries(Object.keys(set).map(k => [k, from[k]]));

/**
 * Apply one change. Returns the new story and the change that puts it back.
 * Changes name what they touch, so they can be replayed on a story that moved on in the meantime.
 *   {do:'shots', list:[{id, set}]}   {do:'insert', list:[{scene, index, shot}]}   {do:'remove', ids}
 *   {do:'order', scenes:[[scene, ids]]}   {do:'scene', id, set}   {do:'story', set}   {do:'style', set}
 *   {do:'bible', put:[{index, item}], drop:[id]}
 *   {do:'scenes', put:[{index, scene}], drop:[id], order:[id]}   Only a scene without shots can be dropped.
 */
export function apply(story, change) {
  switch (change.do) {
    case 'shots': {
      const wanted = new Map(change.list.map(c => [c.id, c.set])), back = [];
      const scenes = story.scenes.map(scene => scene.shots.some(s => wanted.has(s.id)) ? { ...scene, shots: scene.shots.map(shot => {
        const set = wanted.get(shot.id);
        if (!set) return shot;
        back.push({ id: shot.id, set: pick(shot, set) });
        return { ...shot, ...set };
      }) } : scene);
      return { story: { ...story, scenes }, back: { do: 'shots', list: back } };
    }
    case 'insert': {
      const here = new Set(flat(story).map(s => s.shot.id)), list = change.list.filter(i => !here.has(i.shot.id));
      const scenes = story.scenes.map(scene => {
        const mine = list.filter(i => i.scene === scene.id);
        if (!mine.length) return scene;
        const shots = [...scene.shots];
        for (const i of mine) shots.splice(Math.min(i.index, shots.length), 0, i.shot);
        return { ...scene, shots };
      });
      return { story: { ...story, scenes }, back: { do: 'remove', ids: list.map(i => i.shot.id) } };
    }
    case 'remove': {
      const ids = new Set(change.ids), back = [];
      const scenes = story.scenes.map(scene => {
        scene.shots.forEach((shot, index) => { if (ids.has(shot.id)) back.push({ scene: scene.id, index, shot }); });
        return scene.shots.some(s => ids.has(s.id)) ? { ...scene, shots: scene.shots.filter(s => !ids.has(s.id)) } : scene;
      });
      return { story: { ...story, scenes }, back: { do: 'insert', list: back } };
    }
    case 'order': {
      const all = new Map(flat(story).map(s => [s.shot.id, s.shot])), order = new Map(change.scenes), placed = new Set(change.scenes.flatMap(s => s[1]));
      // A shot this change has never heard of stays at the end of its own scene.
      const scenes = story.scenes.map(scene => ({ ...scene, shots: [...(order.get(scene.id) || []).map(id => all.get(id)).filter(Boolean), ...scene.shots.filter(s => !placed.has(s.id))] }));
      return { story: { ...story, scenes }, back: { do: 'order', scenes: story.scenes.map(s => [s.id, s.shots.map(x => x.id)]) } };
    }
    case 'scene': {
      const old = story.scenes.find(s => s.id === change.id);
      return { story: { ...story, scenes: story.scenes.map(s => s === old ? { ...s, ...change.set } : s) }, back: old ? { ...change, set: pick(old, change.set) } : { do: 'story', set: {} } };
    }
    case 'story': return { story: { ...story, ...change.set }, back: { do: 'story', set: pick(story, change.set) } };
    case 'style': return { story: { ...story, style: { ...story.style, ...change.set } }, back: { do: 'style', set: pick(story.style, change.set) } };
    case 'bible': {
      const put = change.put || [], drop = change.drop || [], gone = new Set([...drop, ...put.map(p => p.item.id)]);
      const before = story.bible.map((item, index) => ({ index, item }));
      const bible = story.bible.map(old => put.find(p => p.item.id === old.id)?.item || old).filter(b => !drop.includes(b.id));
      for (const p of put) if (!bible.some(b => b.id === p.item.id)) bible.splice(p.index ?? bible.length, 0, p.item);
      const back = before.filter(b => gone.has(b.item.id));
      return { story: { ...story, bible }, back: { do: 'bible', put: back, drop: put.map(p => p.item.id).filter(id => !back.some(b => b.item.id === id)) } };
    }
    case 'scenes': {
      const was = story.scenes.map(s => s.id), back = { do: 'scenes' }, dropped = story.scenes.map((scene, index) => ({ index, scene })).filter(s => change.drop?.includes(s.scene.id) && !s.scene.shots.length);
      let scenes = story.scenes.filter(s => !dropped.some(d => d.scene === s));
      const added = (change.put || []).filter(p => !was.includes(p.scene.id));
      for (const p of added) scenes.splice(Math.min(p.index, scenes.length), 0, p.scene);
      if (change.order) {
        // A scene this change has never heard of stays behind the one it follows now.
        const by = new Map(scenes.map(s => [s.id, s])), next = change.order.map(id => by.get(id)).filter(Boolean);
        scenes.forEach((s, i) => { if (!next.includes(s)) next.splice(i ? next.indexOf(scenes[i - 1]) + 1 : 0, 0, s); });
        scenes = next; back.order = was;
      }
      if (dropped.length) back.put = dropped;
      if (added.length) back.drop = added.map(p => p.scene.id);
      return { story: { ...story, scenes }, back };
    }
    default: throw new Error('Unknown change ' + change.do);
  }
}
/** Several changes as one step. The way back runs in reverse. */
export function applyAll(story, changes) {
  const back = [];
  for (const change of changes) { const done = apply(story, change); story = done.story; back.unshift(done.back); }
  return { story, back };
}

const flats = new WeakMap();
/** Every shot in order with its scene, start and end in seconds. Kept until the story changes. */
export function flat(story) {
  let found = flats.get(story);
  if (!found) {
    let at = 0;
    found = story.scenes.flatMap(scene => scene.shots.map((shot, n) => ({ shot, scene, first: n === 0, start: at, end: at += shot.seconds })));
    found.forEach((s, i) => { s.index = i; });
    flats.set(story, found);
  }
  return found;
}
export const total = story => flat(story).at(-1)?.end || 0;
/** The shot playing at a time. */
export function at(story, time) {
  const all = flat(story);
  let low = 0, high = all.length - 1;
  while (low < high) { const mid = (low + high + 1) >> 1; if (all[mid].start <= time + 1e-6) low = mid; else high = mid - 1; }
  return all[low] || null;
}

/** Which file to play at a time inside a version that may be made of several clips. */
export function piece(version, time) {
  const all = version?.segments?.length ? version.segments : version ? [{ version: version.id, in: 0, out: version.media.seconds ?? Infinity }] : [];
  let left = Math.max(0, time);
  for (const s of all) { if (left < s.out - s.in) return { version: s.version, at: s.in + left, over: false }; left -= s.out - s.in; }
  const last = all.at(-1);
  return last ? { version: last.version, at: last.out, over: true } : null;
}

/** How a still picture moves during its shot. `part` is 0 to 1. */
export function move(name, part) {
  const p = Math.max(0, Math.min(1, part)), n = v => +v.toFixed(4);
  switch (name) {
    case 'push_in': return `scale(${n(1 + .12 * p)})`;
    case 'pull_out': return `scale(${n(1.12 - .12 * p)})`;
    case 'pan': case 'tracking': case 'pan_right': return `scale(1.1) translateX(${n(4 - 8 * p)}%)`;
    case 'pan_left': return `scale(1.1) translateX(${n(8 * p - 4)}%)`;
    case 'tilt': case 'crane': case 'tilt_up': return `scale(1.1) translateY(${n(8 * p - 4)}%)`;
    default: return 'none';
  }
}

/** A shot number after another one: 3B gives 3C, or 3BA when 3C is taken. */
export function nextNumber(after, taken) {
  const m = /^(.*?)([A-Z]?)$/.exec(after || '1'), used = new Set(taken);
  for (let c = (m[2] || '@').charCodeAt(0) + 1; c <= 90; c++) { const n = m[1] + String.fromCharCode(c); if (!used.has(n)) return n; }
  for (let i = 1; ; i++) if (!used.has(after + '-' + i)) return after + '-' + i;
}
/** A, B … Z, AA, AB. */
export const letters = n => (n > 25 ? letters(Math.floor(n / 26) - 1) : '') + String.fromCharCode(65 + n % 26);
export const nextScene = story => String(Math.max(0, ...story.scenes.map(s => parseInt(s.number, 10) || 0)) + 1);
/** Scene 1, 2, 3 and shots 1A, 1B, in the order they play. */
export const renumber = story => {
  const full = story.scenes.filter(s => s.shots.length), numbers = new Map([...full, ...story.scenes.filter(s => !s.shots.length)].map((s, i) => [s.id, String(i + 1)]));
  return [...story.scenes.filter(s => s.number !== numbers.get(s.id)).map(s => ({ do: 'scene', id: s.id, set: { number: numbers.get(s.id) } })),
    { do: 'shots', list: full.flatMap(s => s.shots.map((x, i) => ({ id: x.id, set: { number: numbers.get(s.id) + letters(i) } })).filter((c, i) => s.shots[i].number !== c.set.number)) }].filter(c => c.do !== 'shots' || c.list.length);
};
export const blankScene = (id, number, like) => ({ id, number, heading: `Scene ${number}`, summary: '', place: like?.place ?? null, time: like?.time ?? '', shots: [] });
/** Changes that turn one shot into `count` shots of the same length together, none shorter than half a second. Words are said once, in the first. */
export function split(story, id, count = 2) {
  const entry = flat(story).find(s => s.shot.id === id), { shot, scene } = entry, half = Math.ceil(shot.seconds / count * 2 - 1e-9) / 2, one = shot.seconds - half * (count - 1) >= .5 ? half : Math.floor(shot.seconds / count * 100) / 100, taken = allIds(story), numbers = flat(story).map(s => s.shot.number), list = [];
  for (let n = 1, number = shot.number; n < count; n++) {
    number = nextNumber(number, numbers); numbers.push(number);
    const next = freeId(`${id.slice(0, 50)}-part`, taken); taken.push(next);
    list.push({ scene: scene.id, index: scene.shots.indexOf(shot) + n, shot: { ...shot, id: next, number, seconds: n < count - 1 ? one : Math.round((shot.seconds - one * (count - 1)) * 100) / 100, dialogue: [], covers: [], edits: {}, start: { from: 'none' }, end: n < count - 1 ? { from: 'none' } : shot.end, chosen: null, kept: null } });
  }
  return [{ do: 'shots', list: [{ id, set: { seconds: one, end: { from: 'none' } } }] }, { do: 'insert', list }];
}

/**
 * A script plan can fold most of a story into one wide shot, or leave sentences out when a scene is long.
 * This gives each such sentence a shot of its own. Speech, voice-over and titles stay as the plan has them.
 */
export function everyAction(plan) {
  const left = new Map((plan.omitted_beats || []).map(b => [b.beat, b])), known = [...new Set(plan.shots.flatMap(s => s.subject || []))], shots = [];
  const named = text => known.filter(n => new RegExp(`(^|[^\\p{L}])${n.replace(/[^\p{L}\p{N} ]/gu, '.')}(?![\\p{L}])`, 'iu').test(text));
  for (const scene of plan.scenes) {
    const mine = plan.shots.filter(s => s.scene === scene.scene), beats = scene.beats || [], order = new Map(beats.map((b, i) => [b.beat, i])), text = new Map(beats.map(b => [b.beat, b.text]));
    const wide = mine.find(s => s.reason === 'Shows where we are'), loose = beats.filter(b => wide?.covers.includes(b.beat) && !mine.some(s => s !== wide && s.covers.includes(b.beat)) || !b.covered && left.get(b.beat)?.reason === 'No shot covers this.');
    if (!loose.length || !mine.length) { shots.push(...mine); continue; }
    // A scene with a place opens on that place. Its opening shot takes only the scene's first sentence, because a later one would play too early.
    const opens = Boolean(wide && scene.setting && scene.place && scene.heading !== 'Scene 1'), first = wide && (!opens || order.get(loose[0].beat) === 0) ? loose[0] : null, rest = first ? loose.slice(1) : loose, made = [];
    if (first) made.push({ ...wide, description: opens ? `${scene.place[0] + scene.place.slice(1).toLowerCase()}. ${text.get(first.beat)}` : text.get(first.beat), covers: [first.beat], subject: named(text.get(first.beat)), at: order.get(first.beat) });
    else if (wide) made.push({ ...wide, covers: [], at: -1 });
    made.push(...mine.filter(s => s !== wide).map(s => ({ ...s, at: Math.min(...s.covers.map(c => order.get(c) ?? Infinity)) })));
    rest.forEach((b, i) => { const who = named(b.text); made.push({ ...mine[0], id: ('p' + b.beat).toLowerCase().replace(/[^a-z0-9]+/g, '-').slice(0, 64), framing: who.length ? 'medium' : i % 2 ? 'medium' : 'full', movement: 'static', description: b.text, covers: [b.beat], subject: who, lines: [b.line], reason: 'Shows this part of the story', at: order.get(b.beat) }); });
    made.sort((a, b) => a.at - b.at);
    const base = /^\d*/.exec(mine[0].number)[0] || String(plan.scenes.indexOf(scene) + 1);
    shots.push(...made.map(({ at, ...s }, i) => ({ ...s, number: base + letters(i) })));
  }
  return { ...plan, shots };
}
export const freeId = (base, taken) => {
  const clean = (base.toLowerCase().normalize('NFKD').replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '') || 'item').slice(0, 56), used = new Set(taken);
  if (!used.has(clean)) return clean;
  for (let i = 2; ; i++) if (!used.has(clean + '-' + i)) return clean + '-' + i;
};
export const allIds = story => ['style', ...story.bible.flatMap(b => [b.id, ...b.references.map(r => r.id)]), ...story.style.references.map(r => r.id), ...story.scenes.flatMap(s => [s.id, ...s.shots.map(x => x.id)])];

export const blankShot = (id, number, like) => ({
  id, number, kind: 'generated', seconds: 3, framing: like?.framing || 'medium', movement: 'static', description: '', covers: [], cast: [], props: [], place: null, dialogue: [],
  sound: { effects: '', ambience: '', music: '' }, avoid: '', start: { from: 'none' }, end: { from: 'none' }, target: like?.target ? { ...like.target, seed: null } : null,
  edits: {}, use_references: null, source: null, chosen: null, kept: null, notes: '',
});

/** Put a bible entry into a shot, or take it out. Returns the fields to set, or null when nothing changes. */
export function place(shot, item, on = true, story = null) {
  if (item.kind === 'character') {
    const has = shot.cast.some(c => c.character === item.id);
    return has === on ? null : { cast: on ? [...shot.cast, { character: item.id, wears: null }] : shot.cast.filter(c => c.character !== item.id) };
  }
  if (item.kind === 'prop') return shot.props.includes(item.id) === on ? null : { props: on ? [...shot.props, item.id] : shot.props.filter(p => p !== item.id) };
  if (item.kind === 'place') { const set = on ? item.id : null; return shot.place === set ? null : { place: set }; }
  if (item.kind === 'wardrobe') {
    if (!shot.cast.length) return null;
    // Clothes go on the first person in the shot. The shot's own list can change that.
    const [first, ...rest] = shot.cast, wears = first.wears || story?.bible.find(b => b.id === first.character)?.wears || [];
    if (wears.includes(item.id) === on) return null;
    return { cast: [{ ...first, wears: on ? [...wears, item.id] : wears.filter(w => w !== item.id) }, ...rest] };
  }
  return null;
}
export const uses = (story, id) => flat(story).filter(({ shot, scene }) => shot.cast.some(c => c.character === id || (c.wears || story.bible.find(b => b.id === c.character)?.wears || []).includes(id))
  || shot.props.includes(id) || (shot.place || scene.place) === id).map(s => s.shot.id);

const MADE_BY = { connection: 'Generated', animation: 'Animated', file: 'Filmed', still: 'Still' };
/** One word for what a viewer sees in this shot right now, and whether it needs attention. It follows the clip on screen, not the plan. */
export function mark(shot, status, job, version = null) {
  const state = status?.state || 'empty';
  if (job?.state === 'finished') return { word: 'Not added', tone: 'bad' };
  if (job) return { word: { unknown: 'Not sure', needs_host: 'Needs you', failed: 'Failed' }[job.state] || 'Making', tone: { unknown: 'bad', needs_host: 'warn', failed: 'bad' }[job.state] || 'busy' };
  if (state === 'missing_file') return { word: 'File missing', tone: 'bad' };
  if (state === 'stale') return { word: 'Out of date', tone: 'warn' };
  if (state === 'waiting') return { word: 'Waiting', tone: 'none' };
  if (state === 'empty') return { word: 'Placeholder', tone: 'none' };
  return { word: MADE_BY[version?.made.by] || nameOf(KINDS, shot.kind).replace(' picture', ''), tone: status.too_short ? 'warn' : 'done' };
}

/** What a model can do, read from its modes. Nothing here is an opinion about quality. */
export function abilities(model) {
  const modes = model.modes || [], refs = Math.max(0, ...modes.map(m => m.accepts?.references || 0)), out = [];
  const lengths = modes.map(m => m.seconds).filter(Boolean), sizes = [...new Set(modes.flatMap(m => m.sizes || []))];
  if (refs) out.push(['Keeps characters and places', `Up to ${refs} reference pictures in one request`]);
  if (modes.some(m => m.accepts?.first_frame !== 'no')) out.push(['Starts from a picture', modes.some(m => m.accepts?.last_frame !== 'no') ? 'First frame, and last frame if you set one' : 'First frame only']);
  if (modes.some(m => m.accepts?.first_frame !== 'required')) out.push(['Starts from text alone', 'No picture needed']);
  if (lengths.length) out.push(['Length', lengthWords(lengths)]);
  if (sizes.length) out.push(['Size', sizes.join(', ')]);
  const sounds = new Set(modes.map(m => m.sound)), sound = sounds.size > 1 ? 'choice' : [...sounds][0];
  out.push(['Sound', { always: 'Always made with the picture', choice: 'On or off for each shot', never: 'None. Add it in Edit' }[sound] || 'Not stated']);
  out.push(['Seed', modes.some(m => m.seed) ? 'Yes. The same seed gives a similar result' : 'None. Two clips from one request will differ']);
  return out;
}
const lengthWords = all => {
  if (all.every(Array.isArray)) {
    const each = [...new Set(all.flat())].sort((a, b) => a - b);
    if (each.length > 1 && each.some((n, i) => i && n - each[i - 1] !== 1)) return `${each.slice(0, -1).join(', ')} or ${each.at(-1)} seconds`;
  }
  const ends = all.flatMap(s => Array.isArray(s) ? [Math.min(...s), Math.max(...s)] : [s.min, s.max]), low = Math.min(...ends), high = Math.max(...ends);
  return low === high ? `${low} seconds` : `${low} to ${high} seconds`;
};
/** What a target holds before anything is chosen. A shot without a model has the target null. */
export const TARGET = { mode: null, size: '1080p', sound: true, seed: null, options: {} };
/**
 * The mode a request uses, or null. The same rule as `choose` in crates/media-models/src/plan.rs: first the ways that fit the frames,
 * then the most reference pictures, then the size, then the sound, then the first in the list. tests/modes.mjs holds the two together.
 */
export function chooseMode(model, { mode = null, size = null, sound = null, first = false, last = false, references = 0, makes = 'video' } = {}) {
  const fits = (rule, has) => rule === 'optional' || (rule === 'required') === Boolean(has);
  let best = null, score = null;
  for (const m of model.modes) {
    if (mode && m.id !== mode || (m.makes || 'video') !== makes || !fits(m.accepts.first_frame, first) || !fits(m.accepts.last_frame, last)) continue;
    const room = Math.max(0, (m.pictures?.max_total ?? 0) - Boolean(first) - Boolean(last));
    const now = [Math.min(m.accepts.references, room, references), +(!size || m.sizes.includes(size)), +(sound === null || m.sound === 'choice' || (m.sound === 'always') === sound)];
    const i = score ? now.findIndex((n, x) => n !== score[x]) : 0;
    if (!score || i >= 0 && now[i] > score[i]) { best = m; score = now; }
  }
  return best;
}
/** How many reference pictures a shot brings: its people, their clothes, place, props and the style. */
export function pictures(story, shot) {
  if (!story) return 0;
  // A list by hand may name any picture in the story, also of someone the shot does not list.
  if (shot.use_references) { const all = new Set([...story.bible, story.style].flatMap(b => b.references.map(r => r.id))); return shot.use_references.filter(id => all.has(id)).length; }
  const entry = flat(story).find(s => s.shot.id === shot.id), by = new Map(story.bible.map(b => [b.id, b])), ids = new Set();
  for (const c of shot.cast) { ids.add(c.character); for (const w of c.wears || by.get(c.character)?.wears || []) ids.add(w); }
  ids.add(shot.place || entry?.scene.place); shot.props.forEach(p => ids.add(p));
  return [...ids].flatMap(id => by.get(id)?.references || []).length + story.style.references.length;
}
const asks = (shot, story) => ({ mode: shot.target?.mode, size: shot.target?.size, sound: shot.target?.sound ?? null, first: (shot.start?.from || 'none') !== 'none', last: (shot.end?.from || 'none') !== 'none', references: pictures(story, shot) });
export const likelyMode = (model, shot, story = null) => model ? chooseMode(model, asks(shot, story)) || model.modes.find(m => m.id === shot.target?.mode) || model.modes[0] : null;
const pixels = size => /^\d+k$/i.test(size) ? parseInt(size, 10) * 540 : parseInt(size, 10) || 0;
/** The sizes that lead to a clip of that size, small to large. */
export function sizesFor(model, shot, story = null) {
  const all = [...new Set(model.modes.flatMap(m => m.sizes))].sort((a, b) => pixels(a) - pixels(b)), can = all.filter(size => chooseMode(model, { ...asks(shot, story), size })?.sizes.includes(size));
  return can.length ? can : all;
}
/** The same size, or the largest one below it. Only when there is none below does it go up, and then by as little as it can. */
export function fitSize(model, shot, story = null, size = shot.target?.size || TARGET.size) {
  const all = sizesFor(model, shot, story);
  return all.includes(size) ? size : all.findLast(s => pixels(s) <= pixels(size)) || all[0];
}
/** What sound can be with everything else as it is: 'choice', 'always' or 'never'. */
export function soundFor(model, shot, story = null) {
  const now = sound => chooseMode(model, { ...asks(shot, story), sound })?.sound, on = now(true), off = now(false);
  if (!on) return likelyMode(model, shot, story).sound;
  return on !== 'never' && off !== 'always' ? 'choice' : on === 'never' ? 'never' : 'always';
}
export const longest = mode => Array.isArray(mode?.seconds) ? Math.max(...mode.seconds) : mode?.seconds?.max || Infinity;
/** The clip a mode really makes when asked for a length, or null when it is too long. */
export function madeSeconds(mode, seconds) {
  const s = mode.seconds;
  if (Array.isArray(s)) return [...s].sort((a, b) => a - b).find(x => x >= seconds - 1e-9) ?? null;
  const step = s.step || 1, n = Math.max(s.min, s.min + Math.ceil((seconds - s.min) / step - 1e-9) * step);
  return n <= s.max + 1e-9 ? n : null;
}
/** Null when the shot fits, or how many shots it has to become. */
export function tooLong(model, shot, story = null) {
  const most = longest(likelyMode(model, shot, story));
  return shot.seconds > most + 1e-9 ? { most, parts: Math.ceil(shot.seconds / most - 1e-9) } : null;
}
const lengthsOf = mode => Array.isArray(mode.seconds) ? mode.seconds : Array.from({ length: Math.floor((mode.seconds.max - mode.seconds.min) / (mode.seconds.step || 1) + 1e-9) + 1 }, (_, i) => +(mode.seconds.min + i * (mode.seconds.step || 1)).toFixed(3));
/**
 * The clips a model needs its own prices for, because its rate changes with length or size. Null when one rate is enough.
 * `offers` says whether some way of working makes that length at that size.
 */
export function priceNeeds(model) {
  const by = model.price_varies || [], modes = model.modes.filter(m => m.seconds);
  if (!by.length || !modes.length) return null;
  const long = by.includes('seconds'), big = by.includes('size');
  return {
    lengths: long ? [...new Set(modes.flatMap(lengthsOf))].sort((a, b) => a - b) : [null], sizes: big ? [...new Set(modes.flatMap(m => m.sizes))].sort((a, b) => pixels(a) - pixels(b)) : [null],
    offers: (seconds, size) => modes.some(m => (!long || lengthsOf(m).includes(seconds)) && (!big || m.sizes.includes(size))),
    when: (seconds, size) => ({ ...(long && { seconds }), ...(big && { size }) }), per: long ? 'request' : 'output_second',
  };
}
/** The price of exactly this clip, or null. A price that does not say its length or size is not one. */
export function priceOf(model, need, seconds, size) {
  const row = model.prices.find(p => Object.entries(need.when(seconds, size)).every(([k, v]) => p.when[k] === v));
  return row ? row.charges.reduce((sum, c) => money.add(sum, c.per === 'output_second' && need.per === 'request' ? money.times(c.amount, String(seconds)) : c.amount), '0') : null;
}
export const differs = (a, b) => !same(a, b);

/** Signs that nobody sees, or that look like another one, written as their number. A joined emoji stays as it is. */
const visible = text => text.replace(/(?<=\p{Extended_Pictographic}\ufe0f?)\u200d(?=\p{Extended_Pictographic})|(?<=\p{Extended_Pictographic})\ufe0f| {3,}|((?! )[\p{Cc}\p{Cf}\p{Zl}\p{Zp}\p{Zs}\p{Variation_Selector}\u2800\u3164\u115f\u1160\uffa0])\1*/gu,
  (all, sign) => all[0] === ' ' ? `\\{${all.length} spaces}` : !sign ? all : `\\u{${sign.codePointAt(0).toString(16)}${all.length > sign.length ? ` x${all.length / sign.length}` : ''}}`);
/** Text that stays on its own line, so it cannot look like another line. */
export const oneLine = text => visible(String(text).replace(/\n/g, '\\n').replace(/\r/g, '\\r').replace(/\t/g, '\\t'));

/** Where a value stands, in plain words. A name that could be read as something else is in quotation marks. */
const placed = at => typeof at === 'number' ? `item ${at + 1}` : typeof at === 'object' ? at.when ? `only with ${oneLine(at.when)}` : `once for each of ${oneLine(at.each)}` : /^[\w.$@/-]+$/.test(at) ? at : visible(JSON.stringify(at));
/** A value exactly as the request writes it, or in brackets what Studio fills in. */
const written = v => typeof v === 'string' ? visible(v) : oneLine(v.before || '') + `(${oneLine(v.blank)}${v.map ? ', sent as ' + v.map.map(([k, x]) => `${visible(x)} for ${oneLine(k)}`).join(', ') : ''}${v.else ? `, or ${visible(v.else)}` : ''})`;
/** A complete request, one value on each line: method and address, query, headers, body. The engine writes the values, because a page rounds large numbers. */
export function wholeCall({ method, address, rows, found_at }) {
  const lines = (what, list) => (list || []).map(([at, v]) => `${[what, ...at.map(placed)].join(', ')}: ${written(v)}`);
  return [oneLine(`${method} ${address}`), ...(found_at ? [`address from: ${oneLine(found_at.filter(Boolean).join(', '))}`] : []), ...lines('query', rows.query), ...lines('header', rows.headers), ...lines('body', rows.body)];
}
