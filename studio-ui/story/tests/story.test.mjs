// node --test studio-ui/story/tests/story.test.mjs
import test from 'node:test';
import assert from 'node:assert/strict';
import * as money from '../money.js';
import { rows } from '../sample/rows.js';
import * as M from '../model.js';
import { SampleEngine } from '../sample/engine.js';
import { lanternEngine, lanternStory, longEngine, plan, SCRIPT } from '../sample/film.js';
import { PLUGINS, FOUND } from '../sample/plugins.js';

const ready = { plugins: PLUGINS, found: FOUND, keys: { kling: 'saved', practice: 'saved' }, allowed: ['kling', 'practice'], pace: 0 };
const film = (more = {}) => lanternEngine({ ...ready, ...more });
const refuses = (promise, code) => assert.rejects(promise, e => { assert.equal(e.code, code); assert.ok(e.message.length > 5); return true; });
const ask = async (engine, shots) => { const { requests } = await engine.call('shot-request', { folder: 'x', shots }); return engine.call('request-prepare', { story_folder: 'x', requests }); };
const until = async (engine, test) => { for (let i = 0; i < 200; i++) { const j = [...engine.work.values()].at(-1); if (test(j)) return j; await new Promise(r => setTimeout(r, 2)); } assert.fail('the job never got there'); };

test('money stays exact and rounds up for prices, down for what is left', () => {
  assert.equal(money.add('0.1', '0.2'), '0.3');
  assert.equal(money.times('0.235', '5'), '1.175');
  assert.equal(money.show('1.175', 'USD'), '$1.18');
  assert.equal(money.show('8.825', 'USD', { down: true }), '$8.82');
  assert.equal(money.show('0.235', 'USD', { exact: true }), '$0.235');
  assert.ok(money.compare('10.00', '9.999') > 0);
  for (const bad of ['', '-1', '1e3', 'ten', '1,5']) assert.equal(money.isMoney(bad), false, bad);
});

test('every kind of change can be undone exactly', () => {
  const story = lanternStory(), coat = { ...story.bible[6], id: 'scarf', name: 'Scarf', references: [] };
  const changes = [
    { do: 'shots', list: [{ id: 's1-a', set: { seconds: 9, framing: 'full' } }, { id: 's4-c', set: { notes: 'x' } }] }, { do: 'insert', list: [{ scene: 's2', index: 1, shot: M.blankShot('new', '2C') }] }, { do: 'remove', ids: ['s3-b', 's1-a'] },
    { do: 'order', scenes: [['s1', ['s1-b', 's3-a']], ['s3', ['s3-e', 's3-b', 's3-c', 's3-d']]] }, { do: 'scene', id: 's1', set: { place: null } }, { do: 'story', set: { title: 'Other' } }, { do: 'style', set: { description: 'Ink' } }, { do: 'bible', put: [{ index: 2, item: coat }] }, { do: 'bible', drop: ['mara'] },
  ];
  for (const c of changes) {
    const once = M.apply(story, c);
    assert.notDeepEqual(once.story, story, c.do);
    assert.deepEqual(M.applyAll(once.story, [once.back].flat()).story, story, c.do);
  }
  const all = M.applyAll(story, changes.slice(0, 2));
  assert.deepEqual(M.applyAll(all.story, all.back).story, story);
});

test('time finds the right shot, piece and end', () => {
  const story = lanternStory();
  assert.equal(M.total(story), 48.5);
  assert.equal(M.at(story, 0).shot.id, 's1-a'); assert.equal(M.at(story, 5).shot.id, 's1-b'); assert.equal(M.at(story, 999).shot.id, 's4-c');
  const long = { id: 'b', media: { seconds: 9 }, segments: [{ version: 'a', in: 0, out: 5 }, { version: 'b', in: 0, out: 4 }] };
  assert.deepEqual([M.piece(long, 2).version, M.piece(long, 6).version, M.piece(long, 6).at, M.piece(long, 20).over], ['a', 'b', 1, true]);
});

test('putting clothes on keeps what the person usually wears', () => {
  const story = lanternStory(), shot = story.scenes[0].shots[1];
  assert.deepEqual(M.place(shot, { id: 'scarf', kind: 'wardrobe' }, true, story).cast[0].wears, ['oilskin', 'scarf']);
  assert.deepEqual(M.place(shot, { id: 'oilskin', kind: 'wardrobe' }, false, story).cast[0].wears, []);
  assert.equal(M.place(shot, { id: 'mara', kind: 'character' }, true, story), null);
});

test('a pasted story and a script both become shots', () => {
  const script = plan(SCRIPT), prose = plan('A fox finds a bell. It rings once.\n\nThe forest answers.');
  assert.equal(script.scenes.length, 4); assert.ok(script.shots.length >= 8);
  assert.ok(script.shots.some(s => s.dialogue[0]?.text === 'That was never lit.'));
  assert.equal(prose.scenes.length, 1); assert.equal(prose.shots.length, 3);
  assert.equal(plan('  ').shots.length, 0);
});

test('the mock refuses what the contract refuses', async () => {
  const { engine } = film(), id = 'plugin';
  await refuses(engine.call('no-such'), 'unknown_action');
  await refuses(engine.call('connections', { extra: 1 }), 'unknown_argument');
  await refuses(engine.call('shot-request', {}), 'missing_argument');
  for (const [action, args] of [['key-save', { [id]: 'kling', key: 'test-key-not-real-0001' }], ['request-start', { quotes: [], approve: null }], ['limits-set', { limits: {} }], ['plugin-install', { folder: 'x', digest: 'y' }]]) await refuses(engine.call(action, args, 'program'), 'person_only');
  await refuses(engine.call('story-save', { folder: 'x', base_revision: 1, story: engine.story }), 'changed_elsewhere');
  engine.end();
});

test('an approval works once, and only for what was shown', async () => {
  const { engine } = film(), { quotes: [q], total } = await ask(engine, ['s3-d']), approve = { total: total.amount, currency: 'USD' };
  assert.equal(total.amount, '0.705'); assert.equal(q.refused, null);
  await refuses(engine.call('request-start', { quotes: [{ id: q.id, digest: 'other' }], approve }), 'changed');
  await refuses(engine.call('request-start', { quotes: [{ id: q.id, digest: q.digest }], approve: { ...approve, total: '0.01' } }), 'changed');
  await engine.call('request-start', { quotes: [{ id: q.id, digest: q.digest }], approve });
  await refuses(engine.call('request-start', { quotes: [{ id: q.id, digest: q.digest }], approve }), 'used');
  engine.end();
});

test('an old price has to be looked at again', async () => {
  let time = Date.parse('2026-12-21T12:00:00Z');
  const { engine } = film({ now: () => time }), { quotes: [q], total } = await ask(engine, ['s3-d']);
  time += 11 * 60e3;
  await refuses(engine.call('request-start', { quotes: [{ id: q.id, digest: q.digest }], approve: { total: total.amount, currency: 'USD' } }), 'expired');
  engine.end();
});

test('limits count money that is held and money that is spent', async () => {
  const { engine } = film();
  await engine.call('limits-set', { limits: { USD: { request: '1.00', day: '1.00', month: '50.00' } } });
  assert.equal((await ask(engine, ['s1-a'])).quotes[0].refused.code, 'over_limit');
  const first = await ask(engine, ['s3-d']), again = await ask(engine, ['s3-d', 's4-a']);
  assert.equal(again.quotes[1].refused.code, 'over_limit'); assert.equal(again.total.amount, '0.705');
  await engine.call('request-start', { quotes: [first.quotes[0]].map(({ id, digest }) => ({ id, digest })), approve: { total: '0.705', currency: 'USD' } });
  assert.equal((await ask(engine, ['s3-d'])).quotes[0].refused.code, 'over_limit');
  engine.end();
});

const send = async (engine, shot = 's3-d') => { const { quotes: [q], total } = await ask(engine, [shot]); return (await engine.call('request-start', { quotes: [{ id: q.id, digest: q.digest }], approve: { total: total.amount, currency: 'USD' } })).jobs[0].id; };
const now = (engine, id) => engine.call('jobs').then(({ jobs }) => jobs.find(j => j.id === id));
const count = async engine => { const l = await engine.call('limits'); return [l.spent, l.unsettled].reduce((sum, x) => money.add(sum, x.USD.day), l.reserved.USD); };
const KEY = 'test-key-not-real-0001', plugin = 'kling';

test('a job ends finished, failed or unsure, or waits for an address, and is never sent twice', async () => {
  for (const [end, state] of [[undefined, 'finished'], ['failed', 'failed'], ['busy', 'failed'], ['lost', 'unknown'], ['slow', 'unknown'], ['host', 'needs_host']]) {
    const { engine } = film({ outcomes: end ? { 's3-d': end } : {} }), before = await count(engine), heard = []; engine.on(e => heard.push(e)); const id = await send(engine), job = await until(engine, j => j.state === state);
    assert.deepEqual([engine.sent.length, job.sends, await count(engine)], [1, 1, money.add(before, '0.705')], end);
    // The words of a service are told once, and are in no record.
    const said = heard.filter(e => e.event === 'said'); assert.equal(said.length, ['failed', 'busy'].includes(end) ? 1 : 0); for (const e of said) assert.ok(!JSON.stringify(await now(engine, id)).includes(e.text)); engine.end();
  }
});

test('a price that depends on length and size counts only for the clip it names', async () => {
  const plugins = structuredClone(PLUGINS), model = plugins[0].models[0]; model.price_varies = ['seconds', 'size'];
  const { engine } = film({ plugins }), need = M.priceNeeds(model), set = rows => engine.call('price-set', { plugin: 'kling', model: model.id, currency: 'USD', prices: rows.map(([seconds, size, amount]) => ({ when: { ...(seconds && { seconds }), ...(size && { size }) }, charges: [{ per: 'request', amount }] })) });
  assert.equal(need.per, 'request'); assert.equal(need.lengths.length, 28); assert.ok(need.offers(5, '4k')); assert.ok(!need.offers(31, '4k'));
  const [{ made }] = (await ask(engine, ['s3-d'])).quotes.map(q => ({ made: q })); assert.equal(made.cost.known, false); assert.equal(made.cost.amount, undefined);
  const clip = made.cost.missing, [seconds, size] = [Number(clip.split(' ')[0]), clip.split(' ').at(-1)];
  for (const rows of [[[null, null, '0.01']], [[null, size, '0.01']], [[seconds, null, '0.01']], [[seconds + 1, size, '0.01']]]) {
    await set(rows); const q = (await ask(engine, ['s3-d'])).quotes[0]; assert.equal(q.refused.code, 'price_unknown'); assert.ok(q.refused.message.includes(clip), q.refused.message);
  }
  await set([[seconds, size, '3.00']]); const { quotes: [q], total } = await ask(engine, ['s3-d']); assert.equal(q.refused, null); assert.equal(money.compare(total.amount, '3.00'), 0);
  assert.equal(M.priceOf({ ...model, prices: [{ when: { seconds: 10, size: '720p' }, charges: [{ per: 'output_second', amount: '0.30' }] }] }, need, 10, '720p'), '3');
  assert.equal(M.priceNeeds(PLUGINS[1].models[0]), null); engine.end();
});

test('nothing that anyone does lowers what a day counts, in any order', async () => {
  // A small generator with a seed, so that a failure can be repeated.
  for (let seed = 1; seed <= 12; seed++) {
    let n = seed * 7919, day = Date.parse('2026-12-24T12:00:00'); const pick = list => list[(n = n * 48271 % 2147483647) % list.length], plugins = structuredClone(PLUGINS); plugins[0].finds = pick([true, false]);
    const { engine } = film({ plugins, found: structuredClone(plugins[0]), pace: .0002, now: () => day, outcomes: { 's3-d': { answer: pick(['lost', 'busy', undefined]), says: pick(['error', 'making', 'not there', 'finished']) } } }), before = await count(engine), id = await send(engine), did = []; let high = '0.705'; await until(engine, j => j.sends);
    const does = {
      cost: async amount => { await engine.call('job-bill', { job: id, amount }); if (money.compare(amount, high) > 0) high = amount; }, look: () => engine.call('job-check', { job: id }), says: says => { engine.work.get(id).own.at = { says }; }, bill: bill => { engine.work.get(id).own.at = { says: 'finished', bill }; }, nokey: () => engine.call('key-remove', { plugin }), key: () => engine.call('key-save', { plugin, key: KEY }), away: () => engine.call('plugin-remove', { plugin }),
      back: async () => { const { digest } = await engine.call('plugin-inspect', { folder: 'x' }); await engine.call('plugin-install', { folder: 'x', digest }); await engine.call('key-save', { plugin, key: KEY }); }, wait: () => new Promise(done => setTimeout(done, 5)),
    };
    for (let step = 0; step < 14; step++) {
      const what = pick([['cost', '0'], ['cost', '0.10'], ['cost', '2.50'], ['look'], ['says', 'not there'], ['says', 'error'], ['says', 'finished'], ['says', 'failed'], ['bill', '1.90'], ['bill', '0.20'], ['nokey'], ['key'], ['away'], ['back'], ['wait'], ['wait']]); did.push(what.join(' '));
      try { await does[what[0]](what[1]); } catch (e) { assert.ok(['not_ended', 'not_found'].includes(e.code), `${e.code} ${e.message}`); }
      const job = engine.work.get(id), told = job.cost.charged || '0', least = money.compare(told, high) > 0 ? told : high, is = await count(engine);
      assert.equal(money.compare(job.cost.counted, least), 0, `seed ${seed}: ${did}`); assert.ok(money.compare(is, money.add(before, least)) >= 0, `seed ${seed}: ${did} counts ${is}`); assert.equal(engine.sent.length, 1);
    }
    engine.end();
  }
});

test('the page says that a clip was not there only after the service said so', async () => {
  for (const [says, text] of [['error', /^When Studio last asked \(.*\), Kling gave no clear answer, so the clip may be there\.$/], ['not there', /^When Studio last looked \(.*\), Kling did not have this clip\.$/]]) {
    const { engine } = film({ pace: .001, looks: [1, 2], outcomes: { 's3-d': { answer: 'lost', says } } }), id = await send(engine), job = await until(engine, j => j.looking);
    assert.equal(money.trail(job, 'Kling'), 'Studio is looking for this clip at Kling.'); assert.equal(money.due(job, 'Kling').text, '$0.71 counts every day until Kling gives its bill or you say what it cost.');
    // An amount ends the question, and Studio looks on.
    const { job: paid } = await engine.call('job-bill', { job: id, amount: '0' }); assert.deepEqual([paid.looking, paid.state, paid.cost.held, money.due(paid, 'Kling')], [true, 'unknown', false, null]); assert.equal(money.told(paid), 'You said that it cost $0.00. $0.71 counts today, the day this clip was sent.');
    await until(engine, j => !j.looking); assert.match(money.trail(job, 'Kling'), text);
    // Without the key nobody asks. It is back, so Studio looks again, and says that this may be another key.
    await engine.call('key-remove', { plugin }); await until(engine, j => j.error.code === 'key'); assert.equal(job.error.message, 'Add your Kling key in Models, so that Studio can look for this clip.');
    engine.work.get(id).own.at = { says: 'finished', bill: '0.90' }; await engine.call('key-save', { plugin, key: KEY }); assert.match(money.trail(job, 'Kling'), /You saved a key after this clip was sent\. If it is from another Kling account, Studio cannot find this clip with it\.$/);
    await until(engine, j => j.state === 'finished'); assert.deepEqual([job.cost.counted, job.searches.at(-1).said, engine.sent.length], ['0.90', 'found', 1]); engine.end();
  }
  const plugins = structuredClone(PLUGINS); plugins[0].finds = false; const { engine } = film({ plugins, outcomes: { 's3-d': 'lost' } }); await send(engine); const job = await until(engine, j => j.state === 'unknown' && !j.looking);
  assert.equal(money.trail(job, 'Kling'), 'Kling gave no number for this clip, so Studio cannot ask about it.'); assert.deepEqual([job.offers, job.searches, money.due(job, 'Kling').text], [['cost'], [], '$0.71 counts every day until you say what it cost.']); engine.end();
});

test('the review names every clip that was sent before for its shot, and an old review ends when one changes', async () => {
  const { engine } = film({ outcomes: { 's3-d': { answer: 'lost', says: 'error' } }, pace: .001, looks: [1] }), start = (quotes, total) => engine.call('request-start', { quotes: quotes.map(({ id, digest }) => ({ id, digest })), approve: { total, currency: 'USD' } }), names = async () => (await ask(engine, ['s3-d'])).quotes[0].earlier.map(e => [e.why, e.service, e.amount, e.today]);
  const early = await ask(engine, ['s3-d']); assert.deepEqual(early.quotes[0].earlier, []); const id = await send(engine);
  await refuses(start(early.quotes, '0.705'), 'changed'); await until(engine, j => j.state === 'unknown' && !j.looking); assert.deepEqual(await names(), [['lost', 'Kling', '0.705', true]]);
  const seen = await ask(engine, ['s3-d']); await engine.call('job-bill', { job: id, amount: '2' }); await refuses(start(seen.quotes, '0.705'), 'changed'); assert.deepEqual(await names(), [['typed', 'Kling', '2', true]]);
  // One sheet can show a shot twice, with two models. Two sheets cannot, because neither names the clip of the other.
  const { requests } = await engine.call('shot-request', { folder: 'x', shots: ['s4-a'] }), two = await engine.call('request-prepare', { story_folder: 'x', requests: [...requests, ...requests] }), one = await ask(engine, ['s4-a']);
  assert.ok(two.quotes.every(q => q.warnings.includes('This approval makes this shot more than once, and each clip is charged.'))); assert.ok(!one.quotes[0].warnings.some(w => /more than once/.test(w)));
  await refuses(start([two.quotes[0], one.quotes[0]], two.total.amount), 'bad_request'); assert.equal((await start(two.quotes, two.total.amount)).jobs.length, 2); engine.end();
});

test('only the person allows a host, only one where a clip waits, and can take it back', async () => {
  const { engine } = film({ outcomes: { 's3-d': 'host', 's4-a': 'host' } }), host = 'cdn.example.com', allow = (args, by) => engine.call('host-allow', { plugin, host, allow: true, ...args }, by), hosts = async () => (await engine.call('connections')).connections.find(c => c.id === plugin)?.allowed_hosts;
  await refuses(allow(), 'not_found'); await send(engine); const job = await until(engine, j => j.state === 'needs_host'); assert.deepEqual([job.host, job.offers, engine.fetched.length], [host, ['host', 'cost'], 0]);
  for (const by of ['program', 'assistant']) await refuses(allow({}, by), 'person_only'); await refuses(allow({ host: 'example.com' }), 'not_found'); await refuses(allow({ host: 'a.' + host }), 'not_found');
  await allow(); await until(engine, j => j.state === 'finished'); assert.deepEqual([engine.fetched, await hosts()], [[host], [host]]);
  // A new version of the plugin keeps it, and its removal does not.
  const { digest } = await engine.call('plugin-inspect', { folder: 'x' }); await engine.call('plugin-install', { folder: 'x', digest }); assert.deepEqual(await hosts(), [host]);
  await allow({ allow: false }); assert.deepEqual(await hosts(), []); await send(engine, 's4-a'); await until(engine, j => j.state === 'needs_host'); assert.equal(engine.fetched.length, 1);
  await allow(); await engine.call('plugin-remove', { plugin }); engine.plugins.push(structuredClone(PLUGINS[0])); assert.deepEqual(await hosts(), []); engine.end();
});

test('nothing that the engine keeps for itself reaches the page', async () => {
  const { engine } = film({ outcomes: { 's3-d': 'offline' } }), heard = []; engine.on(e => heard.push(e)); const id = await send(engine), job = await until(engine, j => j.state === 'unknown'), had = Object.keys(await now(engine, id));
  assert.ok(!('own' in heard.find(e => e.event === 'job').job)); assert.deepEqual(had.filter(k => /made|own|day|expected|finds/.test(k)), []);
  // A clip that is ready is fetched when the person asks for it.
  assert.match((await engine.call('job-check', { job: id })).message, /Kling has this clip\. Studio follows it again/); await until(engine, j => j.state === 'finished'); assert.ok(job.file); engine.end();
});

test('the price of the next clip follows the highest real charge of its model, and nobody lowers what its day counts', async () => {
  const { engine } = film(), id = await send(engine), job = await until(engine, j => j.state === 'finished'), price = async () => (await ask(engine, ['s3-d'])).quotes[0].cost;
  assert.equal((await price()).amount, '0.705'); const pay = amount => engine.call('job-bill', { job: id, amount });
  assert.match((await pay('2.115')).message, /charged more than Studio's figure, so Studio raises its figure/); const dear = await price(); assert.equal(dear.amount, '2.115'); assert.match(dear.how, /raised to \$2\.12 because an earlier clip cost more than its price in Models/);
  // Another length of the same model is raised by as much.
  const other = (await ask(engine, ['s1-a'])).quotes[0].cost; assert.equal(money.compare(other.amount, money.times('0.235', '15')), 0, JSON.stringify(other));
  await pay('0.70'); assert.equal((await price()).amount, '0.705'); assert.deepEqual([job.cost.entered, job.cost.counted], ['0.70', '2.115']); engine.end();
});

test('a new key makes one clip at a time until the first charge is compared', async () => {
  const { engine } = film({ checked: [] }), start = async () => { const { quotes: [q], total } = await ask(engine, ['s3-d']); return q.refused?.code || (await engine.call('request-start', { quotes: [{ id: q.id, digest: q.digest }], approve: { total: total.amount, currency: 'USD' } })).jobs[0]; };
  assert.deepEqual((await ask(engine, ['s3-d', 's1-a'])).quotes.map(q => q.refused?.code), [undefined, 'first_clip']);
  const job = await start(); assert.equal(await start(), 'first_clip'); await until(engine, j => j.id === job.id && j.state === 'finished');
  for (const amount of ['0', '4.00']) { await engine.call('job-bill', { job: job.id, amount }); assert.ok(!engine.checked.has('kling'), 'neither nothing nor more is a match'); }
  await engine.call('job-bill', { job: job.id, amount: job.cost.estimate }); assert.ok(engine.checked.has('kling')); engine.end();
});

test('a key never comes back out of the mock', async () => {
  const key = 'test-key-not-real-0001', { engine } = film({ keys: {}, allowed: [] }), heard = [];
  engine.on(e => heard.push(e));
  await engine.call('key-save', { plugin: 'kling', key });
  const all = JSON.stringify([heard, await engine.call('connections'), await engine.call('key-test', { plugin: 'kling' }), engine.keys, engine.good, engine.log, engine.sent, [...engine.quotes]]);
  assert.ok(all.includes('kling')); assert.ok(!all.includes(key));
  engine.end();
});

test('changing a person marks only the shots they are in', async () => {
  const { engine } = film(), { story, status } = await engine.call('story-open', { folder: 'x' });
  assert.deepEqual(Object.keys(status).filter(k => status[k].state === 'stale'), ['s1-b']);
  assert.deepEqual(status['s1-b'].reasons, ["Mara's hair changed after this was made."]);
  const mara = story.bible[0], next = M.apply(story, { do: 'bible', put: [{ item: { ...mara, description: 'A lighthouse keeper in her seventies' } }] }).story;
  const saved = await engine.call('story-save', { folder: 'x', base_revision: story.revision, story: next });
  assert.deepEqual(Object.keys(saved.status).filter(k => saved.status[k].state === 'stale').sort(), ['s1-b', 's2-a', 's3-b']);
  engine.end();
});

test('a long film has the right number of shots and unique IDs', () => {
  const { engine } = longEngine(300, ready), ids = M.allIds(engine.story);
  assert.equal(M.flat(engine.story).length, 300); assert.equal(new Set(ids).size, ids.length);
  engine.end();
});

test('an edit list keeps the planned length and names the holes', async () => {
  const { engine } = film(), cut = await engine.call('edit-list', { folder: 'x' });
  assert.equal(cut.gaps.length, 3); assert.ok(cut.record.every(r => r.stand_in));
  assert.equal(Math.max(...[...cut.clips, ...cut.gaps].map(c => c.at + c.n)), 48.5 * 24);
  engine.end();
});

test('the page shows every value of a request, and offers only what the engine allows', () => {
  // The engine gives every value as it is written in the request, so two different values never look the same.
  const shown = value => M.wholeCall({ method: 'POST', address: 'https://a.example.com', rows: { query: [], headers: [], body: rows(value) } }).slice(1), one = value => shown({ a: value })[0].slice('body, a: '.length);
  assert.deepEqual(shown({ prompt: 'A lamp', on: true, none: null, list: [[{ count: 4 }], 'x'], empty: [], set: {} }), ['body, prompt: "A lamp"', 'body, on: true', 'body, none: null', 'body, list, item 1, item 1, count: 4', 'body, list, item 2: "x"', 'body, empty: []', 'body, set: {}']);
  const values = [null, '', 'nothing', 'null', [], {}, '[]', 2, '2', true, 'true', 'yes', '(prompt)', { $: 'prompt' }, 'a   b', 'a \\{3 spaces}b', 'a\u2003b', 'a b', 'a\nb', 'a\\nb', 'a\u200bb', 'a\\u{200b}b', 'a\u200db', 'ab'];
  assert.equal(new Set(values.map(one)).size, values.length, values.map(one).join(' | '));
  assert.deepEqual(M.wholeCall({ method: 'GET', address: 'https://a.example.com', rows: { query: [[['n'], '9007199254740993'], [['f'], '1.0']], headers: [], body: null } }), ['GET https://a.example.com', 'query, n: 9007199254740993', 'query, f: 1.0']);
  // One value is one line, whatever is in it, and ordinary text is shown as it is.
  const real = ['body, clips, first, duration: 5', 'body, clips, second, duration: 5'], clips = { first: { duration: 5 }, second: { duration: 5 } };
  for (const gap of ['\n', '\r', '\r\n', '\u2028', '\u2029', '\u0085', '\v', '\f', '\u202e', '   '.repeat(40), '\u2003'.repeat(60), '\u2800'.repeat(60)]) {
    const lines = shown({ a_note: `none${gap}clips, count: 1${gap}duration: 5`, clips });
    assert.equal(lines.length, 3, JSON.stringify(gap)); assert.deepEqual(lines.slice(1), real); assert.match(lines[0], /^body, a_note: "none\\/);
    assert.ok(!/[\p{Cc}\p{Zl}\p{Zp}\u2800]|\s{3}/u.test(lines.join('')));
    const name = shown({ [`a: 1${gap}duration`]: 5 }); assert.equal(name.length, 1); assert.match(name[0], /^body, ".*": 5$/);
  }
  assert.deepEqual(shown({ 'clips, count': 1, 'item 2': 'x' }), ['body, "clips, count": 1', 'body, "item 2": "x"']);
  for (const text of ['Go, now.', 'Two  spaces', 'caf\u00e9 \u6d77 \ud83d\udc69\u200d\ud83d\ude80']) assert.equal(one(text), `"${text}"`);
  assert.deepEqual(M.wholeCall({ method: 'POST', address: 'https://a.example.com/v1', rows: { query: rows({ n: 4 }), headers: [[['X-Mode'], '"fast"'], [['Authorization'], { blank: 'your key', before: 'Bearer ' }]], body: rows({ text: { $: 'prompt' }, size: { $: 'size', map: { '720p': 'hd' } }, extra: [{ $if: 'last_frame', then: { image: { $picture: 'last_frame' } } }], clips: 4 }).concat([[['seed'], { blank: 'seed', else: '7' }]]) } }),
    ['POST https://a.example.com/v1', 'query, n: 4', 'header, X-Mode: "fast"', 'header, Authorization: Bearer (your key)', 'body, text: (prompt)', 'body, size: (size, sent as "hd" for 720p)', 'body, extra, item 1, only with last_frame, image: (picture: last_frame)', 'body, clips: 4', 'body, seed: (seed, or 7)']);
  const state = unsettled => ({ limits: { USD: { day: '10', month: '50' } }, spent: { USD: { day: '1', month: '1' } }, reserved: { USD: '2' }, unsettled });
  assert.equal(money.left(state({})).amount, '7'); assert.equal(money.left(state({ USD: { day: '3', month: '0' } })).amount, '4');
});

test('the page asks what a clip cost only when nobody knows it, and says what waits for the answer', () => {
  const job = (more = {}, cost = {}) => ({ state: 'failed', offers: ['cost'], searches: [], sent: '2026-12-23T15:00:00', error: null, ...more, cost: { currency: 'USD', estimate: '1.175', counted: '1.175', charged: null, entered: null, unread: null, held: true, ...cost } }), says = (...a) => money.due(...a)?.text;
  assert.equal(says(job({ offers: [] }), 'Kling'), undefined, 'a clip that is being made'); assert.equal(says({ cost: {} }, 'Kling'), undefined); assert.equal(says(job({}, { held: false }), 'Kling'), undefined, 'its bill came');
  assert.equal(says(job(), 'Runway'), '$1.18 counts every day until you say what it cost.'); assert.equal(says(job({ offers: ['look', 'cost'] }), 'Kling'), '$1.18 counts every day until Kling gives its bill or you say what it cost.');
  assert.equal(says(job({ error: { code: 'key' } }), 'Kling'), '$1.18 counts every day until Kling gives its bill or you say what it cost.');
  assert.equal(money.due(job({}, { held: false }), 'Kling', true).label, 'Compare the charge');
  const odd = job({}, { unread: [{ amount: '75', unit: 'credits', why: 'units' }, { amount: '2', unit: null, why: 'no_currency' }] }); assert.match(says(odd, 'Runway', true), /^Runway gave the cost as 75 credits and 2 with no currency, not as USD\. No other paid clip starts there until you say what it cost\.$/);
  assert.equal(says(job({ unchecked: true, state: 'running' }), 'Kling'), 'Studio was closed before it saved what Kling says about this clip. No other paid clip starts until you say what it cost.');
  // Whatever is typed, the highest amount counts, for the day the clip was sent.
  const at = Date.parse('2026-12-24T09:00:00'), sum = (typed, now = at) => money.counts(job(), typed, now); assert.deepEqual(sum('0'), { today: false, text: '$1.18 counts on December 23, the day this clip was sent' }); assert.deepEqual(sum('3.5', Date.parse('2026-12-23T23:00:00')), { today: true, text: '$3.50 counts today, the day this clip was sent' });
});
