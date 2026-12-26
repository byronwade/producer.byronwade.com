// node --test studio-ui/story/tests/cases.test.mjs
// ../../../crates/media-generate/cases.json, played against the sample engine. crates/media-models/tests/cases.rs plays the same file
// against the real one, so that the two cannot differ in silence.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { SampleEngine } from '../sample/engine.js';
import { PLUGINS } from '../sample/plugins.js';

const table = JSON.parse(readFileSync(new URL('../../../crates/media-generate/cases.json', import.meta.url))), KEY = 'test-key-not-real-0001', plugin = 'kling', number = v => Math.round(Number(v || 0) * 1e6) / 1e6, nap = ms => new Promise(done => setTimeout(done, ms));
const DAY = 864e5, PATIENCE = 120e3, shotOf = step => step.clip || 'one';

function studio({ service, limit, key }) {
  const mine = structuredClone(PLUGINS[0]), blind = service === 'blind';
  // A service like Replicate: no search, $0.15 a second.
  if (blind) { mine.finds = false; mine.models[0].prices = [{ when: {}, charges: [{ per: 'output_second', amount: '0.15' }] }]; }
  // The tenth of a month at noon, so that a day later is never another month.
  const time = { now: +new Date(2027, 0, 10, 12) }, engine = new SampleEngine({ plugins: [mine], found: mine, keys: { kling: 'saved' }, allowed: ['kling'], checked: key === 'new' ? [] : ['kling'], pace: .001, now: () => time.now });
  const request = shot => ({ story: 'cases', shot, seconds: blind ? 8 : 5, aspect: '16:9', makes: 'video', target: { connection: plugin, model: 'kling-4-0', mode: null, size: '1080p', sound: true, seed: null, options: {} }, parts: [{ id: 'action', text: shot, missing_traits: [] }], avoid: '', first_frame: null, last_frame: null, extends: null, references: [], realistic: false, people: [], inputs: {}, waiting: null });
  const newest = shot => [...engine.work.values()].findLast(j => j.shot === shot), prepare = shot => engine.call('request-prepare', { story_folder: 'x', requests: [request(shot)] }), setLimit = day => engine.call('limits-set', { limits: { USD: { request: '5.00', day, month: '1000.00' } } });
  const facts = async shot => {
    const l = await engine.call('limits'), j = newest(shot), count = k => number(number(l.spent.USD[k]) + number(l.reserved.USD) + number(l.unsettled.USD[k])), [sheet, next] = [await prepare(shot), await prepare('next')].map(p => p.quotes[0]);
    return { sent: engine.sent.length, day: count('day'), month: count('month'), next: next.refused?.code ?? null, elsewhere: engine.fetched.filter(h => h === 'cdn.example.com').length, state: j?.state ?? null, code: j?.error?.code ?? null, offers: j?.offers ?? [], looking: j?.looking ?? false, searches: (j?.searches ?? []).map(s => s.said), new_key: j?.new_key ?? false, earlier: sheet.earlier.map(e => [number(e.amount), e.why, e.today]) };
  };
  const does = {
    order: async (step, price) => { engine.outcomes[shotOf(step)] = step; const { quotes: [q], total } = await prepare(shotOf(step)); assert.equal(number(q.cost.amount), number(price)); assert.equal(q.refused, null); await engine.call('request-start', { quotes: [{ id: q.id, digest: q.digest }], approve: { total: total.amount, currency: 'USD' } }); },
    service: step => { newest(shotOf(step)).own.at = step; }, look: step => engine.call('job-check', { job: newest(shotOf(step)).id }), cost: step => engine.call('job-bill', { job: newest(shotOf(step)).id, amount: step.amount }), limit: step => setLimit(step.amount),
    key: step => step.there ? engine.call('key-save', { plugin, key: KEY }) : engine.call('key-remove', { plugin }), allow: step => engine.call('host-allow', { plugin, host: 'cdn.example.com', allow: step.yes }),
    plugin: async step => { if (!step.there) return engine.call('plugin-remove', { plugin }); await engine.call('plugin-install', { folder: 'x', digest: (await engine.call('plugin-inspect', { folder: 'x' })).digest }); await engine.call('key-save', { plugin, key: KEY }); },
    day: () => { time.now += DAY; }, month: () => { time.now += 31 * DAY; },
  };
  return { engine, facts, does, setLimit, limit };
}

for (const c of table.cases) test(c.name, async t => {
  const { engine, facts, does, setLimit } = studio(c), all = {}; let money = table.first;
  t.after(() => engine.end()); await setLimit(c.limit); engine.on(e => { if (e.job?.state === 'needs_host') assert.ok(e.job.host, 'an event without its host'); });
  for (const [n, step] of c.steps.entries()) {
    const shot = shotOf(step), { sent, day, month, next, elsewhere } = money;
    // What a step does not name is as it was: the money for all clips, and the rest for this clip.
    const want = { ...all[shot] ?? table.first, sent, day, month, next, elsewhere, ...step.then }, should = { ...want, day: number(want.day), month: number(want.month), earlier: want.earlier.map(([amount, ...more]) => [number(amount), ...more]) }, floor = Math.min(number(day), should.day);
    for (const k of Object.keys(step.then)) assert.ok(k in table.first, k);
    assert.ok(does[step.do], step.do); await does[step.do](step, table.price[c.service]);
    // It gets there, never falls on the way, and stays there.
    for (let same = 0, end = Date.now() + PATIENCE; same < 3;) {
      const is = await facts(shot); assert.ok(is.day >= floor, `step ${n}: the day fell to ${is.day}`);
      try { assert.deepEqual(is, should); same += 1; } catch (wrong) { if (same || Date.now() > end) { wrong.message = `step ${n}, ${JSON.stringify(step)}: ${wrong.message}`; throw wrong; } }
      await nap(same ? 15 : 3);
    }
    money = want; all[shot] = want;
  }
});
test('the table is there', () => assert.ok(table.cases.length > 10));
