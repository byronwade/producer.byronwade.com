// The sample film: an original story, its shots and which drawing stands in for each one.
import { SampleEngine } from './engine.js';
import { flat, blankShot } from '../model.js';

export const SCRIPT = `EXT. LIGHTHOUSE ROCK - DUSK

The old lighthouse has been dark for ten years. Mara climbs the path with a cold lantern.

INT. STAIRS - NIGHT

Mara climbs. The lantern in her hand begins to glow.

INT. LAMP ROOM - NIGHT

Mara lifts the lantern. It burns by itself.

MARA
That was never lit.

Far out on the water, a small light answers.

EXT. OPEN SEA - NIGHT

A boat turns toward the rock. The great lamp wakes.`;

const kling = { connection: 'kling', model: 'kling-4-0', mode: null, size: '1080p', sound: true, seed: null, options: {} };
const practice = { connection: 'practice', model: 'practice-1', mode: null, size: '1080p', sound: true, seed: 4182, options: { detail: 'fine' } };
const mara = [{ character: 'mara', wears: null }], lantern = ['lantern-prop'];
const shot = (id, number, seconds, framing, movement, description, more = {}) => ({ ...blankShot(id, number), seconds, framing, movement, description, target: kling, avoid: 'text, watermark', ...more });

export function lanternStory() {
  return {
    format: 'logiccut.story/1', id: 'lantern', revision: 12, title: 'The Lantern', logline: 'A keeper finds a light that was never lit.', rate: '24', width: 1920, height: 1080, script: null,
    style: { id: 'style', name: 'Painted storybook', realistic: false, description: 'Gouache painting, soft paper texture, warm lamplight', traits: [{ id: 'palette', text: 'amber, slate blue and cream only', locked: true }], references: [] },
    bible: [
      { id: 'mara', kind: 'character', name: 'Mara', description: 'A lighthouse keeper in her sixties', person: { real: false, subject: null }, traits: [{ id: 'hair', text: 'long silver hair', locked: true }], wears: ['oilskin'],
        references: [{ id: 'mara-front', file: 'files/mara.png', people: 'invented', subjects: [], main: true }, { id: 'mara-side', file: 'files/mara-side.png', people: 'invented', subjects: [], main: false }] },
      { id: 'lighthouse-rock', kind: 'place', name: 'Lighthouse rock', description: 'black rock in the sea with a red and cream lighthouse', traits: [], references: [{ id: 'rock-ref', file: 'files/rock.png', people: 'none', subjects: [], main: true }] },
      { id: 'stairs', kind: 'place', name: 'Stairs', description: 'narrow stone stairs with a brass rail', traits: [], references: [{ id: 'stairs-ref', file: 'files/stairs.png', people: 'none', subjects: [], main: true }] },
      { id: 'lamp-room', kind: 'place', name: 'Lamp room', description: 'glass room around a great brass lens', traits: [], references: [{ id: 'lamp-ref', file: 'files/lamp.png', people: 'none', subjects: [], main: true }] },
      { id: 'open-sea', kind: 'place', name: 'Open sea', description: 'dark water under a thin moon', traits: [], references: [{ id: 'sea-ref', file: 'files/sea.png', people: 'none', subjects: [], main: true }] },
      { id: 'lantern-prop', kind: 'prop', name: 'Lantern', description: 'dented copper hand lantern', traits: [], references: [{ id: 'lantern-ref', file: 'files/lantern-prop.png', people: 'none', subjects: [], main: true }] },
      { id: 'oilskin', kind: 'wardrobe', name: 'Oilskin coat', description: 'long yellow oilskin coat, brass clasps', traits: [], references: [{ id: 'oilskin-ref', file: 'files/oilskin.png', people: 'none', subjects: [], main: true }] },
    ],
    scenes: [
      { id: 's1', number: '1', heading: 'Lighthouse rock, dusk', summary: '', place: 'lighthouse-rock', time: 'dusk', shots: [
        shot('s1-a', '1A', 5, 'wide', 'push_in', 'The lighthouse stands dark against the last light.'),
        shot('s1-b', '1B', 4, 'full', 'tracking', 'Mara climbs the path with a cold lantern.', { cast: mara, props: lantern }),
      ] },
      { id: 's2', number: '2', heading: 'Stairs, night', summary: '', place: 'stairs', time: 'night', shots: [
        shot('s2-a', '2A', 3.5, 'medium', 'crane', 'Mara climbs. The lantern in her hand begins to glow.', { kind: 'animated', cast: mara, props: lantern, source: { library: 'stairs-climb' } }),
        shot('s2-b', '2B', 2.5, 'insert', 'static', 'The cold lantern hangs in the stairwell.', { kind: 'filmed', props: lantern, source: { path: 'D:\\Footage\\Lantern\\A004_lantern.mov', in: 2, out: 4.5 } }),
      ] },
      { id: 's3', number: '3', heading: 'Lamp room, night', summary: '', place: 'lamp-room', time: 'night', shots: [
        shot('s3-a', '3A', 4, 'wide', 'pan', 'The great lens stands unlit in the round glass room.'),
        shot('s3-b', '3B', 4.5, 'medium', 'push_in', 'Mara lifts the lantern and it burns by itself.', { cast: mara, props: lantern, dialogue: [{ character: 'mara', text: 'That was never lit.', delivery: 'whispered' }], sound: { effects: 'glass humming', ambience: 'wind and surf', music: '' } }),
        shot('s3-c', '3C', 3, 'insert', 'push_in', 'The lit flame leans toward the sea.', { props: lantern }),
        shot('s3-d', '3D', 3, 'close_up', 'static', 'Mara looks up from the lit lantern.', { cast: mara, start: { from: 'previous' } }),
        shot('s3-e', '3E', 4, 'point_of_view', 'static', 'Far out on the water, a small light answers.', { place: 'open-sea' }),
      ] },
      { id: 's4', number: '4', heading: 'Open sea, night', summary: '', place: 'open-sea', time: 'night', shots: [
        shot('s4-a', '4A', 4, 'aerial', 'tracking', 'A boat turns toward the rock.'),
        shot('s4-b', '4B', 5, 'full', 'pull_out', 'The great lamp wakes behind Mara.', { cast: mara, place: 'lamp-room', start: { from: 'previous' } }),
        shot('s4-c', '4C', 6, 'wide', 'static', 'Dawn. The beam still turns over the lighthouse.', { kind: 'still', place: 'lighthouse-rock', source: { move: 'pull_out' } }),
      ] },
    ],
  };
}
/** Which drawing fits a shot. Works for shots you add yourself too. */
export function drawing(story, id, variant = 0) {
  const entry = flat(story).find(s => s.shot.id === id);
  if (!entry) return { place: 'rock', time: 'night', variant };
  const { shot, scene } = entry, said = shot.description.toLowerCase(), where = (shot.place || scene.place || '') + ' ' + scene.heading.toLowerCase();
  const lit = /\b(glows?|lit|light answers|burns?|flame|wakes)\b/.test(said) && !/cold|unlit/.test(said);
  return {
    place: /stair/.test(where) ? 'stairs' : /lamp|room|int\./.test(where) ? 'lamp' : /sea|boat|water/.test(where) ? 'sea' : 'rock', time: /dawn|morning/.test(said + where) ? 'dawn' : /dusk|day/.test(where) ? 'dusk' : 'night',
    framing: shot.framing, who: shot.cast.length > 0, lit, on: /wakes|beam|great lamp/.test(said), prop: shot.props.length > 0 || /lantern/.test(said) && shot.cast.length > 0, lift: /lift|glow/.test(said), wear: true, variant, shape: story.width / story.height,
  };
}
const MADE = [['s1-a', 1], ['s1-b', 1], ['s2-a', 1], ['s2-b', 1], ['s3-a', 1], ['s3-b', 1, practice], ['s3-b', 2], ['s3-c', 1], ['s3-e', 1], ['s4-c', 1]];

/** An engine holding the sample film, with some shots made, one out of date and some still to make. */
export function lanternEngine(options) {
  const engine = new SampleEngine({ story: lanternStory(), ...options }), pictures = new Map(), requests = new Map(flat(engine.story).map(s => [s.shot.id, engine.build(s)]));
  for (const [id, number, target = kling] of MADE) {
    const { shot } = flat(engine.story).find(s => s.shot.id === id), r = requests.get(id), v = `${id}-v${number}`, generated = shot.kind === 'generated', seconds = shot.kind === 'still' ? null : generated ? Math.ceil(shot.seconds) : shot.seconds;
    const practiced = target === practice, cost = practiced ? '0.3' : (.235 * (seconds || 0)).toFixed(3).replace(/0+$/, '');
    engine.versions.set(v, {
      format: 'logiccut.version/1', id: v, story: 'lantern', shot: id, number, created: `2026-12-21T2${number}:1${number}:00Z`, kind: shot.kind, file: shot.kind === 'still' ? 'picture.png' : shot.kind === 'filmed' ? null : 'clip.mp4', path: shot.kind === 'filmed' ? shot.source.path : null, sha256: 'sample',
      media: { type: shot.kind === 'still' ? 'picture' : 'video', seconds: practiced ? 6 : seconds, rate: '24', width: 1920, height: 1080, sound: generated }, people: 'invented', subjects: [], extends: null, segments: [{ version: v, in: 0, out: practiced ? 6 : seconds }],
      made: { by: { generated: 'connection', animated: 'animation', filmed: 'file', still: 'still' }[shot.kind], connection: generated ? target.connection : null, plugin_version: generated ? '1.0.0' : null, model: generated ? target.model : null, mode: generated ? (practiced ? 'any' : 'omni') : null, seed: generated ? target.seed : null,
        settings: generated ? { seconds: practiced ? 6 : seconds, size: '1080p', aspect: '16:9', options: target.options } : null, prompt: generated ? r.parts.map(p => p.text.replace(/ ?\[\[[^\]]+\]\]/g, '')).join('\n') : null, parts: r.parts, references: generated ? r.references.map(x => ({ id: x.id, sha256: x.sha256, role: x.role })).slice(0, practiced ? 4 : 10) : [], first_frame: null, last_frame: null, permissions: [], job: null, task_id: null,
        seconds_taken: generated ? (practiced ? 31.4 : 94.2) : null, cost: generated ? { currency: 'USD', estimate: cost, charged: null, note: "Estimate. Studio found no charge in the service's answers." } : null, stand_in: true },
      inputs: r.inputs,
    });
    pictures.set(v, drawing(engine.story, id, number === 1 ? 0 : 1));
    if (!shot.chosen) shot.chosen = v;
  }
  // Mara's hair changed after these were made, except in 3B, where the newer version was checked again.
  engine.story.bible[0].traits[0].text = 'short silver hair';
  const now = engine.build(flat(engine.story).find(s => s.shot.id === 's3-b'));
  engine.versions.get('s3-b-v2').inputs = now.inputs;
  flat(engine.story).find(s => s.shot.id === 's3-b').shot.chosen = 's3-b-v2';
  flat(engine.story).find(s => s.shot.id === 's2-a').shot.kept = { version: 's2-a-v1', inputs: engine.build(flat(engine.story).find(s => s.shot.id === 's2-a')).inputs };
  return { engine, pictures };
}
/** The same film repeated until it has `count` shots. */
export function longEngine(count, options) {
  const { engine, pictures } = lanternEngine(options), scenes = engine.story.scenes, all = [], versions = [...engine.versions.values()];
  for (let n = 0, made = 0; made < count; n++) {
    for (const scene of scenes) {
      if (made >= count) break;
      const tail = n ? '-r' + n : '', shots = scene.shots.slice(0, count - made);
      made += shots.length;
      all.push({ ...scene, id: scene.id + tail, number: String(all.length + 1), shots: shots.map(s => ({ ...s, id: s.id + tail, number: String(all.length + 1) + s.number.slice(1), chosen: s.chosen && s.chosen.replace(s.id, s.id + tail), kept: s.kept && { ...s.kept, version: s.kept.version.replace(s.id, s.id + tail) } })) });
      if (n) for (const v of versions.filter(x => shots.some(s => s.id === x.shot))) {
        const id = v.id.replace(v.shot, v.shot + tail);
        engine.versions.set(id, { ...v, id, shot: v.shot + tail, segments: [{ ...v.segments[0], version: id }] });
        pictures.set(id, { ...pictures.get(v.id), variant: n % 5 });
      }
    }
  }
  engine.story = { ...engine.story, scenes: all };
  return { engine, pictures };
}

/**
 * Splits a pasted story or simple script into shots, for the sample page only. The app uses the media-script program, which plans
 * differently: it folds most of a plain story into one wide shot. `everyAction` in model.js opens that up again.
 * tests/planned.json holds real answers from that program, and tests/planner.test.mjs checks what a beginner gets from them.
 */
export function plan(text) {
  const scenes = [], shots = [];
  let scene = null, speaker = null;
  const open = heading => { scene = { scene: 's' + (scenes.length + 1), number: String(scenes.length + 1), heading }; scenes.push(scene); };
  const words = h => h.replace(/^(INT|EXT|INT\/EXT)\.?\s*/i, '').toLowerCase().replace(/\s*-\s*/g, ', ').replace(/^./, c => c.toUpperCase());
  const names = new Set([...text.matchAll(/^([A-Z][A-Z .'-]{1,24})$/gm)].map(m => m[1].trim()).filter(n => !/^(INT|EXT|FADE|CUT)/.test(n)));
  const title = n => n.toLowerCase().replace(/(^|[ '-])./g, c => c.toUpperCase());
  for (const line of text.split(/\n+/).map(l => l.trim()).filter(Boolean)) {
    if (/^(INT|EXT|INT\/EXT)[. ]/i.test(line)) { open(words(line)); speaker = null; continue; }
    if (names.has(line)) { speaker = title(line); continue; }
    if (!scene) open('Scene 1');
    const mine = shots.filter(s => s.scene === scene.scene);
    if (speaker) {
      const last = mine.at(-1), said = { character: speaker.toLowerCase().replace(/[^a-z0-9]+/g, '-'), text: line, delivery: '' };
      if (last) { last.dialogue.push(said); if (!last.subject.includes(speaker)) last.subject.push(speaker); }
      speaker = null; continue;
    }
    for (const sentence of line.match(/[^.!?…]+[.!?…]+["”']?|[^.!?…]+$/g)) {
      const s = sentence.trim(), n = shots.filter(x => x.scene === scene.scene).length;
      if (!s) continue;
      shots.push({ id: `${scene.scene}-${n < 26 ? String.fromCharCode(97 + n) : n}`, scene: scene.scene, number: scene.number + (n < 26 ? String.fromCharCode(65 + n) : '-' + n), framing: n ? (n % 3 === 1 ? 'medium' : 'close_up') : 'wide', movement: n ? 'static' : 'push_in', description: s, covers: [], subject: [...names].map(title).filter(name => s.includes(name)), dialogue: [] });
    }
  }
  return { preset: 'script-shots', shots, scenes };
}
