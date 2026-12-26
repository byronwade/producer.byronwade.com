// Holds the sample engine against the real story program, so the two cannot drift apart.
//   node studio-ui/story/tests/engine.mjs <path to media-generate>
// It writes only in a new temporary folder. The clips are the drawn stand-ins in sample/clips. Nothing goes online.
import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import * as M from '../model.js';
import { SampleEngine } from '../sample/engine.js';
import { plan, SCRIPT } from '../sample/film.js';

const root = mkdtempSync(join(tmpdir(), 'story-')), folder = join(root, 'film'), clip = resolve(import.meta.dirname, '../sample/clips', 's1-a-v1.mp4');
const program = spawn(resolve(process.argv[2]), [], { stdio: ['pipe', 'pipe', 'inherit'] }), waiting = new Map(), lines = createInterface({ input: program.stdout });
let n = 0, failed = 0;
lines.on('line', line => { const r = JSON.parse(line), w = waiting.get(r.id); waiting.delete(r.id); r.error ? w.no(r.error) : w.yes(r.result); });
const real = (action, args) => new Promise((yes, no) => { waiting.set(++n, { yes, no }); program.stdin.write(JSON.stringify({ id: n, action, args: { folder, ...args } }) + '\n'); });
const sample = new SampleEngine({ pace: 0 }), mock = (action, args) => sample.call(action, { folder, ...args });
const kind = v => v === null ? 'null' : Array.isArray(v) ? 'list' : typeof v;
// The real program remembers the script, and finds speakers from its beats. The sample planner writes the lines itself.
const known = [/\.story\.script/, /\.dialogue\[\]/, /\.scenes\[\]\.time is null/, /only real: \.story\.script/];
/** Every field and its type, with list items folded together. */
function shape(v, at = '', out = new Map()) {
  const k = kind(v); (out.get(at) || out.set(at, new Set()).get(at)).add(k);
  if (k === 'list') v.forEach(x => shape(x, at + '[]', out));
  else if (k === 'object') for (const [name, x] of Object.entries(v)) shape(x, `${at}.${/\.(status|inputs|kept)$/.test(at) ? '*' : name}`, out);
  return out;
}
function same(what, a, b) {
  const A = shape(a), B = shape(b), odd = [...new Set([...A.keys(), ...B.keys()])].filter(k => !A.has(k) || !B.has(k)).map(k => (A.has(k) ? 'only real: ' : 'only sample: ') + k);
  for (const [k, t] of A) if (B.has(k) && ![...t].some(x => B.get(k).has(x))) odd.push(`${k} is ${[...t]} in the real program and ${[...B.get(k)]} in the sample`);
  for (let i = odd.length; i--;) if (known.some(k => k.test(odd[i]))) odd.splice(i, 1);
  if (odd.length) failed++;
  console.log(odd.length ? `DIFFERENT ${what}\n  ${odd.join('\n  ')}` : `same ${what}`);
}
async function both(what, action, args) {
  const got = await Promise.allSettled([real(action, args), mock(action, args)]);
  const [a, b] = got;
  if (a.status !== b.status) { failed++; console.log(`DIFFERENT ${what}: real ${a.status} ${a.reason?.message || ''}, sample ${b.status} ${b.reason?.message || ''}`); return []; }
  if (a.status === 'rejected') { const ok = a.reason.code === b.reason.code; if (!ok) failed++; console.log(`${ok ? 'same' : 'DIFFERENT'} ${what}: ${a.reason.code} and ${b.reason.code}`); return []; }
  same(what, a.value, b.value);
  return [a.value, b.value];
}
try {
  const shots = plan(SCRIPT);
  await both('story-create', 'story-create', { title: 'The Lantern', rate: '24', width: 1920, height: 1080, shots });
  let [open] = await both('story-open', 'story-open', {});
  // The page's own changes, saved by the real program.
  let story = open.story; const ids = M.flat(story).map(s => s.shot.id), [one, two, three, four] = ids;
  const target = { connection: 'kling', model: 'kling-4-0', mode: null, size: '1080p', sound: true, seed: null, options: {} };
  const person = story.bible[0], changes = [
    { do: 'bible', put: [{ index: 0, item: { ...person, description: 'A keeper', traits: [{ id: 'hair', text: 'short silver hair', locked: true }] } }], drop: [] },
    { do: 'shots', list: ids.map(id => ({ id, set: { target } })) }, { do: 'shots', list: [{ id: one, set: { cast: [{ character: person.id, wears: null }], movement: 'push_in' } }, { id: two, set: { start: { from: 'previous' } } }, { id: three, set: { kind: 'filmed', source: { path: clip, in: 0, out: 2 } } }, { id: four, set: { kind: 'still', source: { move: 'push_in' } } }] },
    { do: 'insert', list: [{ scene: story.scenes[0].id, index: 1, shot: M.blankShot('new-shot', '1Z') }] },
  ];
  const save = async (what, list) => { story = structuredClone(story); story = M.applyAll(story, list)?.story || story; sample.story = { ...structuredClone(story) }; const [r] = await both(what, 'story-save', { base_revision: story.revision, story }); if (r) story = (await real('story-open')).story; sample.story = structuredClone(story); };
  await save('story-save', changes);
  await both('an old revision', 'story-save', { base_revision: 1, story });
  const [asked] = await both('shot-request', 'shot-request', { shots: [one, two] });
  const picture = join(folder, 'versions', `${one}-v1`, 'first.png');
  if (asked) {
    const r = asked.requests[0], made = { by: 'connection', connection: 'kling', plugin_version: '1.0.0', plugin_digest: 'c0de', model: 'kling-4-0', mode: 'omni', seed: null, settings: { seconds: 5, size: '1080p', aspect: '16:9', options: {} }, prompt: 'A stand-in', parts: r.parts, references: [], first_frame: null, last_frame: null, permissions: [], task_id: 't-1', seconds_taken: 2, cost: { currency: 'USD', estimate: '1.175', charged: null, note: 'Estimate' }, stand_in: true };
    await both('version-add, generated', 'version-add', { shot: one, file: clip, made, inputs: r.inputs, people: 'none', subjects: [], job: 'job-1' });
    await both('version-add, the same job again', 'version-add', { shot: one, file: clip, made, inputs: r.inputs, people: 'none', subjects: [], job: 'job-1' });
    for (const [shot, by, file] of [[three, 'file', clip], [four, 'still', picture]]) { const q = by === 'file' ? { inputs: {} } : (await real('shot-request', { shot })).requests[0]; await both(`version-add, ${by}`, 'version-add', { shot, file, made: { by }, inputs: q.inputs, people: 'none', subjects: [] }); }
    await both('reference-add', 'reference-add', { file: picture, people: 'none', subjects: [] });
    await both('reference-add without an answer', 'reference-add', { file: picture, people: null, subjects: [] });
  }
  story = (await real('story-open')).story;
  await save('story-save after a change', [{ do: 'shots', list: [{ id: one, set: { description: 'Something else happens.' } }] }]);
  const [after] = await both('story-open, with versions', 'story-open', {});
  if (after) console.log('real status of the changed shot:', JSON.stringify(after.status[one]), 'filmed:', JSON.stringify(after.status[three]), 'still:', JSON.stringify(after.status[four]));
  await both('edit-list', 'edit-list', {});
} finally { program.stdin.end(); rmSync(root, { recursive: true, force: true }); }
console.log(failed ? `${failed} differences` : 'The sample matches the real story program.');
process.exitCode = failed ? 1 : 0;
