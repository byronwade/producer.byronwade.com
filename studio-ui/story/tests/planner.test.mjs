// node --test studio-ui/story/tests/planner.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import * as money from '../money.js';
import * as M from '../model.js';
import { lanternStory, plan, SCRIPT } from '../sample/film.js';

const { plans } = JSON.parse(readFileSync(new URL('planned.json', import.meta.url)));
const plugin = id => JSON.parse(readFileSync(new URL(`../../../crates/media-models/plugins/${id}/plugin.json`, import.meta.url)));
const model = (p, id) => plugin(p).models.find(m => m.id === id);
const SPOKEN = ['Voice-over. Choose what the viewer sees.', 'Made in editing, not filmed.'];

test('every sentence of a real plan gets a shot, and nothing else changes', () => {
  assert.equal(plans.prose.shots.length, 3, 'the recorded plan is the one from the review');
  for (const [name, p] of Object.entries(plans)) {
    const whole = M.everyAction(p), ids = whole.shots.map(s => s.id), covered = new Set(whole.shots.flatMap(s => s.covers));
    assert.equal(new Set(ids).size, ids.length); ids.forEach(id => assert.match(id, /^[a-z0-9][a-z0-9-]{0,63}$/));
    const left = p.omitted_beats.filter(b => !covered.has(b.beat)); assert.ok(left.every(b => SPOKEN.includes(b.reason)), `${name}: ${left.map(b => b.text + b.reason)}`);
    for (const s of p.shots) assert.ok(ids.includes(s.id), 'planned shots keep their IDs');
    for (const scene of p.scenes) for (const b of scene.beats) if (!p.shots.some(s => s.reason !== 'Shows where we are' && s.covers.includes(b.beat)) && covered.has(b.beat)) assert.ok(whole.shots.some(s => s.covers.length === 1 && s.covers[0] === b.beat && s.description.includes(b.text)), b.text);
  }
  assert.equal(M.everyAction(plans.prose).shots.length, 10);
  assert.deepEqual(M.everyAction(plan(SCRIPT)).shots, plan(SCRIPT).shots, 'the sample plan needs no help');
});

/** The place of each shot's first sentence in its scene. A shot that covers none is the opening view. */
const played = p => { const whole = M.everyAction(p); return whole.scenes.map(scene => { const order = scene.beats.map(b => b.beat); return whole.shots.filter(s => s.scene === scene.scene).map(s => s.covers.length ? Math.min(...s.covers.map(c => order.indexOf(c))) : null); }); };
const bareOf = p => { const bare = structuredClone(p); bare.scenes.forEach(s => { s.place = null; }); return bare; };

test('sentences play in story order, with and without scene headings', () => {
  assert.ok(plans.street.scenes.every(s => s.heading), 'this one has headings'); assert.ok(plans.prose.scenes.every(s => !s.heading), 'this one has none');
  for (const [name, p] of [...Object.entries(plans), ['script without places', bareOf(plans.script)], ['street without places', bareOf(plans.street)]]) for (const order of played(p)) {
    const said = order.filter(n => n !== null); assert.ok(said.length); assert.deepEqual(said, [...said].sort((a, b) => a - b), `${name}: ${order}`);
    assert.ok(order.lastIndexOf(null) < 1, `${name}: only the first shot may show the place alone`);
  }
});

test('the opening view of a scene never tells what happens later', () => {
  const shots = p => M.everyAction(p).shots, street = shots(plans.street).filter(s => s.scene === plans.street.scenes[1].scene);
  assert.deepEqual(street.map(s => s.description), ['STREET, the whole space', 'Tom runs with the toaster.', 'A dog chases him.', 'The bus pulls away.']);
  assert.deepEqual([street[0].covers, street.map(s => s.number)], [[], ['2A', '2B', '2C', '2D']]);
  assert.ok(shots(plans.script).some(s => s.description === 'Shed. Rain.'), 'it may tell the first sentence');
  // A heading without a place still makes a plan. There is nothing to open on, so the story starts at once.
  assert.deepEqual(shots(bareOf(plans.script)).slice(0, 2).map(s => s.description), ['Ana walks to the end.', 'The sea is flat.']);
});

test('scenes are added, moved and removed, and each step undoes exactly', () => {
  const story = lanternStory(), ids = story.scenes.map(s => s.id), steps = [{ do: 'scenes', put: [{ index: 1, scene: M.blankScene('new', '9') }] }, { do: 'scenes', order: [...ids].reverse() }, [{ do: 'order', scenes: [['s1', []], ['s2', [...story.scenes[0].shots, ...story.scenes[1].shots].map(s => s.id)]] }, { do: 'scenes', drop: ['s1'] }], M.renumber(M.applyAll(story, [{ do: 'scenes', order: [...ids].reverse() }]).story), M.split(story, 's3-d', 3)];
  for (const step of steps) { const list = [step].flat(), done = M.applyAll(story, list); assert.notDeepEqual(done.story, story); assert.deepEqual(M.applyAll(done.story, done.back).story, story); }
  assert.equal(M.applyAll(story, [{ do: 'scenes', drop: ['s1'] }]).story.scenes.length, ids.length, 'a scene with shots is never dropped');
  assert.deepEqual([0, 25, 26, 27, 52].map(M.letters), ['A', 'Z', 'AA', 'AB', 'BA']);
});

test('splitting keeps the length, says words once and gives the last part the end frame', () => {
  const story = M.applyAll(lanternStory(), [{ do: 'shots', list: [{ id: 's3-d', set: { seconds: 40, dialogue: [{ character: 'mara', text: 'Up.', delivery: '' }], end: { from: 'next' } } }] }]).story;
  const parts = M.applyAll(story, M.split(story, 's3-d', 3)).story.scenes.flatMap(s => s.shots).filter(s => s.id.startsWith('s3-d'));
  assert.deepEqual([parts.length, parts.reduce((n, s) => n + s.seconds, 0), parts.map(s => s.dialogue.length).join(), parts.map(s => s.end.from).join()], [3, 40, '1,0,0', 'none,none,next']);
  for (const [seconds, count] of [[1, 2], [1.2, 2], [1.4, 2], [1.7, 3], [2.5, 2], [31, 3], [600, 40]]) {
    const at = M.applyAll(lanternStory(), [{ do: 'shots', list: [{ id: 's3-d', set: { seconds } }] }]).story, got = M.applyAll(at, M.split(at, 's3-d', count)).story.scenes.flatMap(s => s.shots).filter(s => s.id.startsWith('s3-d')).map(s => s.seconds);
    assert.equal(got.length, count); assert.ok(got.every(s => s >= .5), `${seconds}: ${got}`); assert.ok(Math.abs(got.reduce((a, b) => a + b) - seconds) < .02, `${seconds}: ${got}`);
  }
});

test('sizes and sound follow the way of working that would be used', () => {
  const story = lanternStory(), shot = more => ({ ...M.blankShot('x', '1'), target: { ...M.TARGET, ...more } });
  assert.deepEqual(M.sizesFor(model('runway', 'veo-3-1'), shot(), null), ['720p', '1080p']);
  assert.equal(M.soundFor(model('kling', 'kling-2-6'), shot(), null), 'choice');
  assert.equal(M.fitSize(model('kling', 'kling-4-0'), shot({ size: '480p' })), '720p');
  assert.equal(M.fitSize(model('seedance', plugin('seedance').models.find(m => /2.6/.test(m.name)).id), shot({ size: '1440p' })), '1080p');
  assert.equal(M.likelyMode(null, shot()), null); assert.ok(M.pictures(story, story.scenes[0].shots[0]) >= 0);
  const long = M.tooLong(model('kling', 'kling-4-0'), { ...shot(), seconds: 40 }); assert.equal(long.parts, Math.ceil(40 / long.most));
});

test('the smaller of the day and the month is what is left', () => {
  const state = (day, month) => ({ limits: { USD: { day: '10.00', month: '50.00' } }, spent: { USD: { day, month } }, reserved: { USD: '1.00' } });
  assert.deepEqual(money.left(state('0', '49')), { currency: 'USD', amount: '0', word: 'this month' });
  assert.equal(money.left(state('2', '2')).word, 'today'); assert.equal(money.left({ limits: {} }), null);
});
