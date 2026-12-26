// Holds the page's choices against the real programs: which way of working a request uses, how many it may send, and the new scene changes.
//   node studio-ui/story/tests/modes.mjs <path to media-generate> <path to media-models>
// It writes only in a new temporary folder, saves no key and sends nothing online. The pictures are drawn stand-ins.
import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { mkdirSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import * as M from '../model.js';
import { MOST } from '../review.js';
import { plan, SCRIPT } from '../sample/film.js';
import { SampleEngine } from '../sample/engine.js';
import { PLUGINS } from '../sample/plugins.js';

const root = mkdtempSync(join(tmpdir(), 'story-')), folder = join(root, 'film'), clip = resolve(import.meta.dirname, '../sample/clips/s1-a-v1.mp4');
for (const d of ['data', 'tools']) mkdirSync(join(root, d));
function program(file, ...args) {
  const p = spawn(resolve(file), args, { stdio: ['pipe', 'pipe', 'inherit'] }), waiting = new Map(); let n = 0;
  createInterface({ input: p.stdout }).on('line', line => { const r = JSON.parse(line), w = waiting.get(r.id); if (!w) return; waiting.delete(r.id); r.error ? w.no(r.error) : w.yes(r.result); });
  return { ask: (action, args = {}) => new Promise((yes, no) => { waiting.set(++n, { yes, no }); p.stdin.write(JSON.stringify({ id: n, action, args }) + '\n'); }), end: () => new Promise(done => { p.on('exit', done); p.stdin.end(); }) };
}
const stories = program(process.argv[2]), models = program(process.argv[3], join(root, 'data'), join(root, 'people.json'), join(root, 'tools'));
let failed = 0;
const check = (good, words) => { if (!good) failed++; console.log((good ? 'pass ' : 'FAIL ') + words); };
try {
  await stories.ask('story-create', { folder, title: 'The Lantern', rate: '24', width: 1920, height: 1080, shots: plan(SCRIPT) });
  const { story } = await stories.ask('story-open', { folder }), shot = story.scenes[0].shots[0].id, first = (await stories.ask('shot-request', { folder, shot })).requests[0];
  await stories.ask('version-add', { folder, shot, file: clip, made: { by: 'file' }, inputs: {}, people: 'none', subjects: [] });
  const picture = await stories.ask('reference-add', { folder, file: join(folder, 'versions', `${shot}-v1`, 'first.png'), people: 'none', subjects: [] });
  const at = { path: join(folder, picture.file), sha256: picture.sha256, people: 'none', subjects: [] }, refs = n => Array.from({ length: n }, (_, i) => ({ id: 'ref-' + i, role: 'place', name: 'Rock', ...at }));
  const { connections } = await models.ask('connections'), asked = [];
  for (const c of connections) for (const m of c.models) for (const size of [null, ...new Set(m.modes.flatMap(x => x.sizes))]) for (const sound of [null, true, false]) for (const references of [0, 1, 4, 12]) for (const [a, b] of [[0, 0], [1, 0], [0, 1], [1, 1]]) {
    const target = { connection: c.id, model: m.id, mode: null, size, sound, seed: null, options: {} };
    asked.push({ m, want: { size, sound, references, first: a, last: b }, request: { ...first, target, seconds: 4, references: refs(references), first_frame: a ? at : null, last_frame: b ? at : null } });
  }
  let odd = 0, none = 0;
  for (let i = 0; i < asked.length; i += MOST) {
    const part = asked.slice(i, i + MOST), { quotes } = await models.ask('request-prepare', { story_folder: folder, requests: part.map(x => x.request) });
    quotes.forEach((q, n) => {
      const { m, want } = part[n], page = M.chooseMode(m, want);
      // No way of working fits these pictures: the program names none either.
      if (!page && !q.mode) none++;
      if ((page?.id ?? null) !== q.mode) { if (odd++ < 5) console.log(`  ${m.id} ${JSON.stringify(want)}: page ${page?.id}, program ${q.mode} ${q.refused?.message || ''}`); }
    });
  }
  check(!odd, `${asked.length} requests over ${connections.length} plugins use the way of working the page expects, ${odd} do not. ${none} fit no way of working, and the program names none either`);
  const many = n => models.ask('request-prepare', { story_folder: folder, requests: Array(n).fill(asked[0].request) }).then(() => 'taken', e => e.message);
  check(await many(MOST) === 'taken' && await many(MOST + 1) !== 'taken', `${MOST} requests are taken and ${MOST + 1} are not: ${await many(MOST + 1)}`);

  // The page counts the pictures a shot brings the way the program does.
  const base = (await stories.ask('story-open', { folder })).story, pic = (id, main = false) => ({ id, file: picture.file, people: 'none', subjects: [], main });
  const thing = (id, kind, n, more = {}) => ({ id, kind, name: id, description: id, traits: [], references: Array.from({ length: n }, (_, i) => pic(`${id}-${i}`, !i)), ...(kind === 'character' ? { person: base.bible.find(b => b.kind === 'character')?.person ?? null, wears: [] } : {}), ...more });
  const bible = [thing('hero', 'character', 2, { wears: ['coat'] }), thing('friend', 'character', 1), thing('coat', 'wardrobe', 2), thing('hat', 'wardrobe', 1), thing('yard', 'place', 3), thing('barn', 'place', 1), thing('bell', 'prop', 2)];
  const plain = { cast: [], props: [], place: null, use_references: null }, cases = { nothing: {}, 'usual clothes': { cast: [{ character: 'hero', wears: null }] }, 'other clothes': { cast: [{ character: 'hero', wears: ['hat'] }] }, 'no clothes': { cast: [{ character: 'hero', wears: [] }] }, 'two people, one coat': { cast: [{ character: 'hero', wears: null }, { character: 'friend', wears: ['coat'] }] }, 'own place and a prop': { place: 'barn', props: ['bell'] }, 'chosen by hand, one of them not in the shot': { cast: [{ character: 'hero', wears: null }], use_references: ['hero-1', 'bell-0'] }, 'none by hand': { cast: [{ character: 'hero', wears: null }], use_references: [] } };
  let count = { ...base, bible: [...base.bible, ...bible], style: { ...base.style, references: [pic('look')] }, scenes: base.scenes.map((s, i) => i ? s : { ...s, place: 'yard' }) }, wrong = [];
  for (const [name, set] of Object.entries(cases)) {
    count = M.applyAll(count, [{ do: 'shots', list: [{ id: shot, set: { ...plain, ...set } }] }]).story; count = { ...count, revision: (await stories.ask('story-save', { folder, base_revision: count.revision, story: count })).revision };
    const real = (await stories.ask('shot-request', { folder, shot })).requests[0].references.length, page = M.pictures(count, count.scenes[0].shots[0]); if (real !== page) wrong.push(`${name}: page ${page}, program ${real}`);
  }
  check(!wrong.length, `the page counts pictures like the program in ${Object.keys(cases).length} cases ${wrong.join('; ')}`);

  // Every field that the sample gives the page, the real program gives too.
  const sample = new SampleEngine({ plugins: PLUGINS, pace: 0 }), lack = (what, real, mock) => { const no = Object.keys(mock).filter(k => !(k in real)); check(!no.length, `${what} has every field that the sample has ${no}`); };
  const bare = (await models.ask('connections')).connections.filter(c => c.type === 'online'); check(bare.every(c => c.key_hosts.length && c.key_hosts.every(h => c.api_hosts.includes(h))) && bare.some(c => c.finds) && bare.some(c => c.finds === false), 'every plugin says which hosts get the key, and whether a lost clip can be found');
  const mocked = (await sample.call('connections', {})).connections.find(c => c.id === 'kling');
  lack('a plugin', connections.find(c => c.id === 'kling'), mocked); lack('a call', connections.find(c => c.id === 'kling').calls[0], mocked.calls[0]); lack('the rows of a call', connections.find(c => c.id === 'kling').calls[0].rows, mocked.calls[0].rows);

  // New scenes, a new order, a split and new numbers, kept by the real program. None of them marks a finished clip out of date.
  let now = (await stories.ask('story-open', { folder })).story;
  const before = (await stories.ask('story-open', { folder })).status[shot].state;
  const save = async list => { now = M.applyAll(now, list).story; now = { ...now, revision: (await stories.ask('story-save', { folder, base_revision: now.revision, story: now })).revision }; const back = (await stories.ask('story-open', { folder })); return back; };
  let got = await save([{ do: 'scenes', put: [{ index: 1, scene: M.blankScene('scene-new', '9') }] }, { do: 'insert', list: [{ scene: 'scene-new', index: 0, shot: { ...M.blankShot('new-a', '9A'), seconds: 12 } }] }]);
  check(got.story.scenes[1].id === 'scene-new' && got.story.scenes[1].shots.length === 1, 'a new scene is kept where it was put');
  got = await save(M.split(now, 'new-a', 3)); check(got.story.scenes[1].shots.map(s => s.seconds).join() === '4,4,4', 'a 12 second shot becomes three of 4 seconds');
  got = await save([{ do: 'scenes', order: ['scene-new', ...now.scenes.map(s => s.id).filter(id => id !== 'scene-new')] }]); got = await save(M.renumber(now));
  check(got.story.scenes[0].id === 'scene-new' && got.story.scenes.map(s => s.number).join() === got.story.scenes.map((_, i) => i + 1).join(), 'scenes move and get new numbers');
  check(got.status[shot].state === before, `a finished clip stays ${before} when its scene moves and its number changes`);

  // A plan from the script program, opened up by the page, is a story the program takes.
  const { plans } = JSON.parse(readFileSync(new URL('planned.json', import.meta.url)));
  for (const [name, p] of Object.entries(plans)) {
    const at = join(root, name), whole = M.everyAction(p); await stories.ask('story-create', { folder: at, title: name, rate: '24', width: 1920, height: 1080, shots: whole });
    const made = M.flat((await stories.ask('story-open', { folder: at })).story).map(s => s.shot.number + s.shot.description); check(made.join() === whole.shots.map(s => s.number + s.description).join(), `${name}: ${p.shots.length} planned shots become ${made.length}, in the same order in the story program`);
  }
} finally { await Promise.all([stories.end(), models.end()]); rmSync(root, { recursive: true, force: true }); }
process.exitCode = failed ? 1 : 0;
