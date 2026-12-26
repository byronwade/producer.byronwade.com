// The Story workspace. mountStory(node, { bridge, host, folder }) returns { open, sleep, unmount }.
// `bridge` is the engine connection from crates/media-generate/CONTRACT.md: call(action, args) and on(listener).
// `host` holds what only the app can do. Every part is optional, and its button is off or missing without it:
//   plan(text, { signal }) => { shots, scenes }   newFolder(title), chooseStory(), choosePlugin() => folder or null
//   choosePicture() => file   chooseClip(shot) => { file, seconds }   chooseRender(shot) => { file, library }
//   mediaUrl(path, { width }) => address or null   openLink(url)   openAnimation(library, shot)   sendToEdit(cut)   onFolder(folder)   example
// The app files a finished job itself (version-add, then job-filed). Story reads the story again when it hears "filed".
import { el, button, choice, field, setText, Scope, openMenu, openSheet, typing, plural, clamp, kept } from './kit.js';
import * as M from './model.js';
import * as money from './money.js';
import { startView } from './start.js';
import { stageView } from './stage.js';
import { stripView } from './strip.js';
import { sideView } from './side.js';
import { modelsView } from './models.js';
import { costSheet, askAgain } from './cost.js';
import { reviewSheet, sendSheet } from './review.js';

const LIVE = new Set(['queued', 'sending', 'waiting', 'running', 'downloading']);
/** How long the app gets to put a finished clip into the story before Story says that it has not. */
const FILING = 3000;
const KEYS = [['Space', 'Play or pause'], ['← →', 'Shot before or after'], ['Shift ← →', 'Select more shots'], ['Home, End', 'First or last shot'], ['Ctrl A', 'Select every shot'], ['Enter', 'Write what happens'], ['M', 'Check the price and make'], ['C', 'Compare versions'],
  ['V', 'Look at the next version'], ['U', 'Use the version you are looking at'], ['B', 'Characters, places and style'], ['N', 'New shot after this one'], ['Ctrl D', 'Copy this shot'], ['Alt ← →', 'Move selected shots'], ['Delete', 'Remove selected shots'], ['Ctrl Z, Ctrl Y', 'Undo or redo']];

export function mountStory(node, { bridge, host = {}, folder = null } = {}) {
  const scope = new Scope(), topics = new Map(), root = el('div.story', { role: 'region', 'aria-label': 'Story' });
  const urls = new Map();
  let pending = [], sending = null, revision = 0, past = [], future = [], asleep = false, priceOwed = false;
  const finished = new Map();

  const app = {
    root, scope, host, folder, story: null, versions: new Map(), status: {}, jobs: new Map(), connections: [], money: null, offline: !navigator.onLine,
    selection: new Set(), active: null, time: 0, playing: false, look: null, compare: null, side: 'shot', item: null, view: 'story', saved: 'saved', opened: new Set(), quote: null,
    on: (topic, action) => { if (!topics.has(topic)) topics.set(topic, []); topics.get(topic).push(action); },
    emit: topic => { if (!scope.ended) topics.get(topic)?.forEach(action => action()); },
    /** Every engine call goes through here. The key field is the only caller that passes a secret, and nothing here keeps arguments. */
    call: (action, args = {}) => bridge.call(action, args),
    engine: (action, args = {}) => bridge.call(action, { folder: app.folder, ...args }),
    say(problem) { notice(typeof problem === 'string' ? problem : problem?.message || 'This did not finish. Try again.'); },
    async attempt(action) { try { return await action(); } catch (e) { app.say(e); return undefined; } },
    /** The address of a picture or clip. The same file is asked for once. */
    url(path, options) {
      if (!path) return Promise.resolve(null);
      const full = /^(?:[a-z]:[\\/]|\/|\\\\)/i.test(path) ? path : app.folder + '/' + path, key = full + (options?.width || '');
      if (!urls.has(key)) {
        if (urls.size > 1500) urls.clear();
        urls.set(key, Promise.resolve(host.mediaUrl?.(full, options)).catch(() => null));
      }
      return urls.get(key);
    },
    async picture(img, path, width) {
      if (img.wanted === path) return;
      img.wanted = path; img.classList.remove('ready');
      const url = await app.url(path, { width });
      if (img.wanted !== path) return;
      if (!url) { img.removeAttribute('src'); return; }
      img.onload = () => img.classList.add('ready');
      img.src = url;
    },

    // Reading
    shots: () => app.story ? M.flat(app.story) : [],
    entry: id => app.shots()[index().get(id)],
    get current() { return app.entry(app.active); },
    get chosen() { return app.shots().filter(s => app.selection.has(s.shot.id)); },
    versionsOf: id => byShot().get(id) || [],
    version: id => app.versions.get(id),
    shown(entry) { return entry && app.version(app.look?.shot === entry.shot.id ? app.look.version : entry.shot.chosen); },
    poster: version => version && (version.media.type !== 'video' && !version.file ? version.path : `versions/${version.id}/first.png`),
    /** Requests for this story, oldest first. Another story can use the same shot IDs. */
    jobsHere: () => app.story ? [...jobsBy().values()].flat() : [],
    /** What to show for a shot: a clip on its way, one that asks something, one that is not in the story, then the last one that Studio does not have and nothing has replaced. */
    job(id) {
      const all = jobsBy().get(id) || [], now = all.findLast(app.live) || all.findLast(j => app.lost(j) && j.cost.held) || all.findLast(app.unfiled);
      if (now) return now;
      const last = all.findLast(j => j.state !== 'cancelled');
      return last && last.state !== 'finished' && !app.closed.has(last.id) && !app.versionsOf(id).some(v => v.made.by === 'connection' && v.created > last.started) ? last : null;
    },
    closed: new Set(kept.read('closed') || []),
    closeJob(job) { app.closed.add(job.id); kept.write('closed', [...app.closed].slice(-300)); app.emit('jobs'); },
    /** A finished clip that is not in the story. It is paid for, so it comes before making another. */
    unfiled: job => app.loose(job) && !app.closed.has(job.id),
    /** The same, also when its message was hidden. */
    loose: job => job.state === 'finished' && Boolean(job.file) && !job.version && !app.versionsOf(job.shot).some(v => v.made.job === job.id),
    /** A clip that is being made or is not in the story yet. The next one of this shot waits for it. */
    blocking: id => jobsBy().get(id)?.findLast(j => app.live(j) || app.unfiled(j)),
    /** The same, or one that was sent and may still come. */
    pending: id => jobsBy().get(id)?.findLast(j => app.live(j) || app.unfiled(j) || app.lost(j) && j.cost.held),

    live: job => LIVE.has(job.state),
    /** A clip that was sent and that Studio does not have. It can still come, also after the person said what it cost. */
    lost: job => ['unknown', 'needs_host'].includes(job.state),
    /** Studio is still looking for this clip itself, so nothing waits for the person yet. */
    searching: job => job.looking && !job.unchecked && !job.cost.unread,
    /** It waits for the person, who allows its address or says what it cost. */
    asks: job => app.lost(job) && job.cost.held && !app.searching(job),
    words: job => app.searching(job) ? 'Looking for the clip' : job.words,
    /** Put a finished clip into the story when the app could not. The engine keeps one version for each job, so asking twice is safe. */
    fileJob: job => app.attempt(async () => {
      await app.flush();
      const { id, shot, file, made, inputs, people, subjects } = job;
      const { version } = await app.engine('version-add', { shot, file, made, inputs, people, subjects, ...(job.extends ? { extends: job.extends } : {}), job: id });
      await app.call('job-filed', { job: id, version: version.id }); await app.reload();
      app.announce(`Shot ${app.entry(shot)?.shot.number || ''} is ready.`);
    }),
    connection: id => app.connections.find(c => c.id === id),
    modelOf(target) { const c = app.connection(target?.connection); return { connection: c, model: c?.models.find(m => m.id === target.model) }; },
    /** Stop looking for a text that was once saved as a key. */
    forget: old => app.attempt(async () => { await app.call('key-forget', { old_key: old.id }); await app.refreshConnections(); return true; }),
    ready: () => app.connections.filter(c => c.state === 'ready' && c.key !== 'refused'),
    get left() { return money.left(app.money); },
    serviceOf: job => job.service || app.connection(job.connection)?.name || 'the service',
    /** The finished clip whose real charge ends "one at a time" for a new key. */
    firstBill(id) { const c = app.connection(id); return c?.key_checked === false ? [...app.jobs.values()].findLast(j => j.connection === id && j.state === 'finished' && j.started > (c.saved || '') && j.offers.includes('cost') && j.cost.entered === null && !j.cost.unread) : undefined; },
    canAsk: job => job.offers.includes('look'),
    /** An ended clip that is probably still at the service. Asking for it costs nothing, and making it again does. */
    canFetch: job => job.state === 'failed' && app.canAsk(job) && ['host', 'bad_file', 'expired'].includes(job.error?.code),
    due: job => money.due(job, app.serviceOf(job), app.firstBill(job.connection)?.id === job.id),
    settleCost: job => costSheet(app, job),
    askAgain: job => askAgain(app, job),
    /** With its plugin and a working key, Studio can ask about a clip again. That is better than to settle it by hand. */
    wayBack: job => money.cut(job) && button('Open Models', () => app.showModels(app.connection(job.connection)?.id)),
    hostText: job => `${app.serviceOf(job)} keeps this video at ${job.host}. Your key is not sent there.`,
    /** One exact host, for this plugin only. The engine asks the service for the clip again, then downloads it. */
    allowHost: (plugin, host, allow = true) => app.attempt(async () => { await app.call('host-allow', { plugin, host, allow }); await app.refreshConnections(); return true; }),
    /** What a service said about a request. It is kept only while this page is open. */
    said: new Map(),

    place: (shot, item, on = true) => M.place(shot, item, on, app.story),

    // Choosing
    select(id, { extend, toggle, seek = true, quiet } = {}) {
      const entry = app.entry(id);
      if (!entry) return;
      if (toggle) { if (!app.selection.delete(id) || !app.selection.size) app.selection.add(id); }
      else if (extend && app.anchor && app.entry(app.anchor)) { const a = app.entry(app.anchor).index, b = entry.index; app.selection = new Set(app.shots().slice(Math.min(a, b), Math.max(a, b) + 1).map(s => s.shot.id)); }
      else app.selection = new Set([id]);
      if (!extend) app.anchor = id;
      if (app.active !== id) { app.look = app.compare = null; }
      app.active = id;
      if (seek && !app.playing) app.time = entry.start;
      if (!quiet) { app.emit('select'); app.emit('time'); quoteSoon(); }
    },
    selectAll(ids) {
      if (!ids.length) return;
      app.selection = new Set(ids);
      if (!app.selection.has(app.active)) { app.active = ids[0]; app.anchor = ids[0]; app.look = app.compare = null; app.time = app.entry(ids[0]).start; }
      app.emit('select'); app.emit('time');
    },
    show(view) { app.view = view; app.stage.pause(); draw(); app.emit('view'); if (view === 'story' && priceOwed) quoteSoon(); },
    open(side, item = null) { app.side = side; app.item = item; app.compare = null; app.emit('select'); },
    showModels(plugin) { app.plugin = plugin || app.plugin; app.sheet?.close(); app.show('models'); },

    // Changing
    edit(changes, { merge } = {}) {
      const list = [changes].flat().filter(Boolean);
      if (!list.length) return undefined;
      const done = M.applyAll(app.story, list), last = past.at(-1), now = performance.now(), step = merge && last?.merge === merge && now - last.when < 1500 ? last : { back: done.back, merge, when: now, active: app.active, step: {} };
      app.story = done.story; pending.push(...list);
      if (step === last) { last.back = [...done.back, ...last.back]; last.when = now; } else past.push(step);
      if (past.length > 300) past.shift();
      future = [];
      changed();
      return step.step;
    },
    /** Take back one step, wherever it is now. What came after it stays. */
    takeBack(step) {
      const found = past.find(p => p.step === step);
      if (!found) return;
      if (found === past.at(-1)) { app.undo(); return; }
      app.edit(found.back);
      if (app.entry(found.active)) app.select(found.active);
    },
    shot(set, { ids = [app.active], merge } = {}) { return app.edit({ do: 'shots', list: ids.map(id => ({ id, set: typeof set === 'function' ? set(app.entry(id).shot) : set })).filter(c => c.set) }, { merge }); },
    undo: () => step(past, future), redo: () => step(future, past),
    get can() { return { undo: past.length > 0, redo: future.length > 0 }; },
    /** Wait until the engine has every change. */
    async flush() { scope.cancel('save'); while (pending.length || sending) await save(); },
    async reload(inside) {
      if (!inside) while (sending) await sending.catch(() => {});
      const got = await app.engine('story-open');
      revision = got.story.revision;
      // Changes the engine has not seen yet go on top of what it just returned.
      app.story = replay(got.story, pending); app.versions = new Map(got.versions.map(v => [v.id, v])); app.status = got.status; grouped = null;
      settle(); app.emit('story');
    },
    addShot(into = null) {
      const e = into ? null : app.current, scene = into || e?.scene || app.story.scenes.at(-1);
      if (!scene) return;
      const number = M.nextNumber(e?.shot.number || scene.number, app.shots().map(s => s.shot.number)), id = M.freeId(`${scene.id}-${number.replace(scene.number, '') || 'a'}`, M.allIds(app.story));
      app.edit({ do: 'insert', list: [{ scene: scene.id, index: e ? scene.shots.indexOf(e.shot) + 1 : 0, shot: M.blankShot(id, number, e?.shot) }] });
      app.side = 'shot'; app.select(id); app.panel.write();
    },
    copyShots() {
      const taken = new Set(M.allIds(app.story)), numbers = app.shots().map(s => s.shot.number), made = [];
      for (const { shot, scene } of app.chosen) {
        const number = M.nextNumber(shot.number, numbers), id = M.freeId(shot.id + '-copy', taken);
        taken.add(id); numbers.push(number);
        made.push({ scene: scene.id, index: scene.shots.indexOf(shot) + 1 + made.filter(m => m.scene === scene.id).length, shot: { ...shot, id, number, chosen: null, kept: null, covers: [] } });
      }
      app.edit({ do: 'insert', list: made }); app.selectAll(made.map(m => m.shot.id)); app.select(made[0].shot.id, { toggle: made.length > 1 && !app.selection.has(made[0].shot.id) });
    },
    /** `scene` is also taken away, once it is empty. A clip that is being made has nowhere to go without its shot, so that asks first. */
    removeShots({ scene = null, sure = false } = {}) {
      const gone = app.chosen, stay = app.shots().filter(s => !app.selection.has(s.shot.id));
      if (!gone.length) return;
      const next = stay.find(s => s.index > gone.at(-1).index) || stay.at(-1), made = gone.filter(s => app.versionsOf(s.shot.id).length).length, paid = gone.filter(s => app.pending(s.shot.id));
      if (paid.length && !sure) {
        const one = paid.length === 1, single = gone.length === 1, sheet = openSheet(app, single ? `Remove shot ${gone[0].shot.number}?` : `Remove ${plural(gone.length, 'shot')}?`), jobs = paid.map(s => app.pending(s.shot.id)), still = jobs.some(j => !app.unfiled(j)), away = one && app.lost(jobs[0]);
        sheet.body.append(el('p', null, one ? still ? away ? `Studio does not have the clip of shot ${paid[0].shot.number} yet. It may have been charged for.` : `A clip is being made for shot ${paid[0].shot.number}. It may still be charged for.` : `A finished clip for shot ${paid[0].shot.number} is not in the story yet.` : `${plural(paid.length, 'clip')} for these shots ${still ? 'are being made or are not in the story yet. They may still be charged for.' : 'are finished but not in the story yet.'}`),
          el('p.muted', null, `Without the shot, Studio cannot add the clip to the story. You can put the shot back with Undo and add it then.`));
        sheet.foot.append(el('span.gap'), button(single ? 'Keep the shot' : 'Keep the shots', sheet.close, { kind: 'solid' }), button('Remove anyway', () => { sheet.close(); app.removeShots({ scene, sure: true }); }, { kind: 'danger' }));
        return;
      }
      const step = app.edit([{ do: 'remove', ids: gone.map(s => s.shot.id) }, scene && { do: 'scenes', drop: [scene] }]);
      app.selection.clear(); app.active = null;
      if (next) app.select(next.shot.id); else app.emit('select');
      app.notice(`${plural(gone.length, 'shot')} removed.` + (made ? ' The clips stay in the story folder.' : ''), 'Undo', () => app.takeBack(step));
    },
    splitShot(id = app.active, count = 2) {
      const { shot } = app.entry(id), step = app.edit(M.split(app.story, id, count));
      app.select(id);
      app.notice(`Shot ${shot.number} is now ${count} shots. Write what happens in each.`, 'Undo', () => app.takeBack(step));
    },

    // Scenes
    sceneAfter(scene) {
      const number = M.nextScene(app.story), id = M.freeId('scene-' + number, M.allIds(app.story)), shot = M.freeId(id + '-a', M.allIds(app.story));
      app.edit([{ do: 'scenes', put: [{ index: scene ? app.story.scenes.findIndex(s => s.id === scene.id) + 1 : app.story.scenes.length, scene: M.blankScene(id, number) }] }, { do: 'insert', list: [{ scene: id, index: 0, shot: M.blankShot(shot, number + 'A', app.current?.shot) }] }]);
      app.side = 'shot'; app.select(shot); app.sceneSettings(id, 'New scene');
    },
    /** This shot and the ones after it in the scene become a scene of their own. */
    sceneFrom(id = app.active) {
      const { scene, shot } = app.entry(id), at = scene.shots.indexOf(shot), number = M.nextScene(app.story), made = M.freeId('scene-' + number, M.allIds(app.story));
      if (!at) return;
      app.edit([{ do: 'scenes', put: [{ index: app.story.scenes.indexOf(scene) + 1, scene: M.blankScene(made, number, scene) }] }, { do: 'order', scenes: [[scene.id, scene.shots.slice(0, at).map(s => s.id)], [made, scene.shots.slice(at).map(s => s.id)]] }]);
      app.sceneSettings(made, 'New scene');
    },
    sceneMove(scene, by) {
      const order = app.story.scenes.map(s => s.id), full = app.story.scenes.filter(s => s.shots.length || s.id === scene.id).map(s => s.id), to = full[full.indexOf(scene.id) + by];
      if (!to) return;
      order.splice(order.indexOf(scene.id), 1); order.splice(order.indexOf(to) + (by > 0), 0, scene.id);
      app.edit({ do: 'scenes', order }); if (app.active) app.select(app.active);
    },
    sceneJoin(scene) {
      const all = app.story.scenes, before = all[all.findIndex(s => s.id === scene.id) - 1];
      // Shots that got their place from the scene keep it.
      if (before) app.edit([scene.place && scene.place !== before.place && { do: 'shots', list: scene.shots.filter(s => !s.place).map(s => ({ id: s.id, set: { place: scene.place } })) }, { do: 'order', scenes: [[before.id, [...before.shots, ...scene.shots].map(s => s.id)], [scene.id, []]] }, { do: 'scenes', drop: [scene.id] }]);
    },
    sceneRemove(scene) { app.selectAll(scene.shots.map(s => s.id)); app.removeShots({ scene: scene.id }); },
    sceneSettings(id, title) {
      const scene = app.story.scenes.find(s => s.id === id), sheet = openSheet(app, title || `Scene ${scene.number}`), made = scene.shots.filter(s => app.versionsOf(s.id).length).length;
      const name = el('input', { value: scene.heading, maxLength: 120, 'data-k': 'scene-name' }), time = el('input', { value: scene.time || '', maxLength: 60, placeholder: 'dusk, morning, night' });
      let place = scene.place || '';
      const where = choice('Place', place, [['', 'Not set'], ...app.story.bible.filter(b => b.kind === 'place').map(b => [b.id, b.name])], v => { place = v; });
      const save = () => { const now = app.story.scenes.find(s => s.id === id), set = Object.fromEntries(Object.entries({ heading: name.value.trim() || now.heading, place: place || null, time: time.value.trim() }).filter(([k, v]) => (now[k] ?? '') !== (v ?? ''))); if (Object.keys(set).length) app.edit({ do: 'scene', id, set }); sheet.close(); };
      sheet.body.append(field('Name', name), el('div.pair', null, field('Place', where), field('Time of day', time)), el('p.muted', null, 'Every shot in the scene uses this place, unless the shot has its own. Add places in Cast and style.'), made ? el('p.muted', null, `A new place or time can mark ${plural(made, 'finished shot')} as out of date. Nothing is made again by itself.`) : '');
      name.onkeydown = time.onkeydown = e => { if (e.key === 'Enter') { e.preventDefault(); save(); } };
      sheet.foot.append(el('span.gap'), button('Cancel', sheet.close), button('Save scene', save, { kind: 'commit' }));
      name.focus(); name.select();
    },
    /** Put the selected shots before another shot, or at the end of a scene. */
    moveShots(before, sceneId) {
      const ids = app.chosen.map(s => s.shot.id), moving = new Set(ids);
      if (!ids.length || moving.has(before)) return;
      const home = sceneId || app.entry(before)?.scene.id;
      const scenes = app.story.scenes.map(s => {
        const rest = s.shots.map(x => x.id).filter(id => !moving.has(id));
        if (s.id === home) rest.splice(before && rest.includes(before) ? rest.indexOf(before) : rest.length, 0, ...ids);
        return [s.id, rest];
      });
      app.edit({ do: 'order', scenes });
      app.select(app.active, { toggle: false, quiet: true }); app.selection = moving; app.emit('select'); app.emit('time');
    },
    nudge(by) {
      const picked = app.chosen, all = app.shots(), at = by < 0 ? picked[0].index - 1 : picked.at(-1).index + 1, next = all[at];
      if (!next) return;
      if (by < 0) app.moveShots(next.shot.id, next.scene.id);
      else { const after = all[at + 1]; app.moveShots(after?.scene.id === next.scene.id ? after.shot.id : null, next.scene.id); }
    },
    use(version) { app.shot({ chosen: version.id }, { ids: [version.shot] }); app.look = null; app.emit('select'); },
    /** What the shot is made from now. The engine only answers for shots it could make, so footage and renders carry none. */
    async inputs(id) { return ['filmed', 'animated'].includes(app.entry(id).shot.kind) ? {} : (await app.engine('shot-request', { shot: id })).requests[0].inputs; },
    async keep(id) {
      await app.attempt(async () => { await app.flush(); app.shot({ kept: { version: app.entry(id).shot.chosen, inputs: await app.inputs(id) } }, { ids: [id] }); });
    },
    toCompare() {
      const e = app.current, all = e ? app.versionsOf(e.shot.id) : [];
      if (app.compare) app.compare = null;
      else if (all.length > 1) { const a = app.shown(e) || all.at(-1), b = all.filter(v => v !== a).at(-1); app.compare = { a: a.number < b.number ? a.id : b.id, b: a.number < b.number ? b.id : a.id }; app.stage.pause(); }
      else return app.say(all.length ? 'This shot has one version. Make another one to compare.' : 'This shot has no versions yet.');
      app.emit('select');
    },
    review: ids => reviewSheet(app, ids || app.chosen.filter(s => s.shot.kind === 'generated').map(s => s.shot.id)),
    notice,
    refreshConnections: async () => {
      const none = !app.ready().length;
      const got = await app.call('connections');
      app.connections = got.connections; app.oldKeys = got.old_keys || []; app.emit('models'); quoteSoon();
      const c = none && app.ready()[0], model = c && c.models[0], waiting = model && app.story ? app.shots().filter(s => s.shot.kind === 'generated' && !s.shot.target).map(s => s.shot.id) : [];
      // A film planned before a model was connected starts using the first one.
      if (waiting.length) { const step = app.useModel(c, model, waiting); app.notice(`${waiting.length === 1 ? 'One shot' : waiting.length + ' shots'} without a model now use${waiting.length === 1 ? 's' : ''} ${model.name}.`, 'Undo', () => app.takeBack(step)); }
    },
    /** The target of a shot on another model. The size stays, or goes down to one the model has. It never goes up without a word. */
    targetFor(c, model, shot) {
      const target = { ...M.TARGET, ...shot.target, connection: c.id, model: model.id, mode: null, seed: null, options: {} };
      return { ...target, size: M.fitSize(model, { ...shot, target }, app.story, target.size || M.TARGET.size) };
    },
    useModel(c, model, ids) {
      const moved = ids.map(id => { const { shot } = app.entry(id); return { was: shot.target?.size, now: app.targetFor(c, model, shot).size }; }).filter(x => x.was && x.was !== x.now), step = app.shot(s => ({ target: app.targetFor(c, model, s) }), { ids });
      if (moved.length) app.notice(ids.length === 1 ? `${model.name} does not make ${moved[0].was} for this shot. It is set to ${moved[0].now}.` : `${model.name} does not make the size of ${plural(moved.length, 'shot')}. ${moved.length === 1 ? 'It is' : 'They are'} set to ${[...new Set(moved.map(x => x.now))].join(' or ')}.`, 'Undo', () => app.takeBack(step));
      return step;
    },
  };

  // Lookups that follow the story
  let indexed = null, indexOf = null, grouped = null, groupedOf = null;
  const index = () => { if (!indexOf || indexed !== app.story) { indexed = app.story; indexOf = new Map(app.shots().map((s, i) => [s.shot.id, i])); } return indexOf; };
  const byShot = () => { if (!grouped || groupedOf !== app.versions) { grouped = new Map(); groupedOf = app.versions; for (const v of app.versions.values()) { if (!grouped.has(v.shot)) grouped.set(v.shot, []); grouped.get(v.shot).push(v); } grouped.forEach(all => all.sort((a, b) => a.number - b.number)); } return grouped; };
  let sorted = null, sortedOf = '';
  /** This story's requests by shot, in the order they started. */
  const arriving = j => j.state === 'finished' && !j.version && !app.closed.has(j.id) && performance.now() - (finished.get(j.id) ?? -Infinity) < FILING ? { ...j, state: 'downloading', words: 'Adding it to the story', can_cancel: false, offers: [] } : j;
  const jobsBy = () => {
    if (!sorted || sortedOf !== app.story?.id) {
      sorted = new Map(); sortedOf = app.story?.id;
      for (const j of [...app.jobs.values()].filter(j => j.story === sortedOf).map(arriving).sort((a, b) => a.started < b.started ? -1 : a.started > b.started ? 1 : 0)) { if (!sorted.has(j.shot)) sorted.set(j.shot, []); sorted.get(j.shot).push(j); }
    }
    return sorted;
  };
  app.on('jobs', () => { sorted = null; app.sheet?.jobs?.(); }); app.on('progress', () => { sorted = null; });
  const replay = (story, changes) => { for (const c of changes) story = M.apply(story, c).story; return story; };

  function settle() {
    const all = app.shots();
    app.selection = new Set([...app.selection].filter(id => app.entry(id)));
    if (!app.entry(app.active)) { app.active = app.selection.values().next().value || all[0]?.shot.id || null; app.look = app.compare = null; }
    if (app.active && !app.selection.size) app.selection.add(app.active);
    app.time = clamp(app.time, 0, M.total(app.story));
  }
  function changed() { settle(); app.saved = 'saving'; app.emit('story'); app.emit('saved'); saveSoon(); quoteSoon(); }
  function step(from, to) {
    const last = from.pop();
    if (!last) return;
    const done = M.applyAll(app.story, last.back);
    app.story = done.story; pending.push(...last.back); to.push({ back: done.back, active: app.active, step: last.step });
    if (app.entry(last.active)) { app.active = last.active; app.selection = new Set([last.active]); }
    changed(); app.emit('select'); app.emit('time');
  }
  const saveSoon = (ms = 350) => scope.later('save', ms, () => save().catch(e => notice(`Your last changes are not saved yet. ${e?.message || ''}`, 'Save again', () => saveSoon(0))));
  /** One save at a time. If the story moved on, take the newer one and put these changes on top. */
  function save() {
    if (sending) return sending;
    if (!pending.length) { app.saved = 'saved'; app.emit('saved'); return Promise.resolve(); }
    sending = (async () => {
      const count = pending.length;
      try {
        const done = await app.engine('story-save', { base_revision: revision, story: { ...app.story, revision } });
        revision = done.revision; app.status = done.status; pending.splice(0, count);
        app.saved = pending.length ? 'saving' : 'saved'; app.emit('status'); app.emit('saved');
      } catch (e) {
        if (e?.code === 'changed_elsewhere') { await app.reload(true); return; }
        app.saved = 'failed'; app.emit('saved');
        throw e;
      }
    })().finally(() => { sending = null; if (pending.length && app.saved !== 'failed') saveSoon(50); });
    return sending;
  }

  /** The price of the selected shot, asked for quietly after typing stops. */
  let ticket = 0;
  function quoteSoon() {
    app.quote = null; priceOwed = false;
    const mine = ++ticket;
    scope.later('quote', 450, async () => {
      const e = app.current;
      priceOwed = app.view !== 'story';
      if (!e || e.shot.kind !== 'generated' || app.selection.size > 1 || app.view !== 'story' || !e.shot.target) { app.emit('quote'); return; }
      try {
        await app.flush();
        const { requests } = await app.engine('shot-request', { shot: e.shot.id }), got = await app.call('request-prepare', { story_folder: app.folder, requests });
        if (mine === ticket) { app.quote = { ...got.quotes[0], parts: requests[0].parts, references: requests[0].references }; app.emit('quote'); }
      } catch (problem) { if (mine === ticket) { app.quote = { refused: { code: problem.code, message: problem.message } }; app.emit('quote'); } }
    });
  }
  app.quoteSoon = quoteSoon;

  // Events from the engine
  const compared = new Set(), shown = new Set();
  const reloadSoon = () => scope.later('reload', 60, () => app.attempt(() => app.reload()));
  function heard(e) {
    if (e.event === 'snapshot') { app.jobs = new Map(e.jobs.map(j => [j.id, j])); e.jobs.forEach(filing); if (e.connections) app.connections = e.connections; app.emit('models'); app.emit('jobs'); }
    if (e.event === 'job') {
      app.jobs.set(e.job.id, e.job); sorted = null; filing(e.job);
      if (e.job.story === app.story?.id && e.change === 'filed') { reloadSoon(); app.announce(`Shot ${app.entry(e.job.shot)?.shot.number || ''} is ready.`); }
      if (e.job.state === 'finished' && !compared.has(e.job.id) && app.firstBill(e.job.connection)?.id === e.job.id) { compared.add(e.job.id); const { text, label } = app.due(e.job); app.notice(text, label, () => app.settleCost(e.job)); }
      if (e.job.state === 'needs_host' && !shown.has(e.job.id)) { shown.add(e.job.id); app.notice(app.hostText(e.job), 'Allow this address', () => app.allowHost(e.job.connection, e.job.host)); }
      app.emit(e.change === 'progress' ? 'progress' : 'jobs');
      if (e.change !== 'progress') scope.later('money', 80, refreshMoney);
    }
    if (e.event === 'said') { app.said.set(e.job, String(e.text)); app.emit('jobs'); }
    if (e.event === 'connections') app.attempt(app.refreshConnections);
    if (e.event === 'limits') refreshMoney();
  }
  /** Say that a finished clip is not in the story only when the app has had time to put it there. */
  function filing(job) {
    if (job.state !== 'finished' || job.version || finished.has(job.id)) return;
    finished.set(job.id, performance.now()); scope.later('filing-' + job.id, FILING + 20, () => app.emit('jobs'));
  }
  const refreshMoney = app.refreshMoney = async () => { try { app.money = await app.call('limits'); app.emit('money'); } catch { /* The next event asks again. */ } };

  // Frame of the page
  const live = el('div.hidden', { role: 'status' }), box = el('div.notice', { hidden: true, role: 'alert' });
  app.announce = text => setText(live, text);
  function notice(text, label, action) {
    const inside = box.contains(document.activeElement);
    box.replaceChildren(el('span', null, text), ...(label ? [button(label, () => { hush(); action(); })] : []), button('Dismiss', hush, { glyph: 'close', hideLabel: true }));
    box.hidden = false;
    if (inside) box.querySelector('button').focus({ preventScroll: true });
    scope.later('notice', 9000, fade);
  }
  /** A message stays while someone is on it, with the keyboard or the pointer. */
  function fade() { if (box.contains(document.activeElement) || box.matches(':hover')) scope.later('notice', 1500, fade); else hush(); }
  function hush() { const inside = box.contains(document.activeElement); box.hidden = true; if (inside) root.focus({ preventScroll: true }); }
  const name = button('', () => openMenu(app, name, [
    { label: 'New story', action: () => app.attempt(async () => { await app.flush(); app.close(); }) },
    host.chooseStory && { label: 'Open a story', action: () => app.attempt(async () => { const f = await host.chooseStory(); if (f) { await app.flush(); await open(f); } }) },
    'rule', { label: 'Story settings', action: settings }, { label: 'Keyboard shortcuts', hint: '?', action: keys },
  ]), { kind: 'name', after: 'chevron', key: 'name' });
  const saved = el('span.saved', { role: 'status' }), again = button('Save again', () => saveSoon(0), { kind: 'again', key: 'save-again', title: 'Your last changes are not saved yet' });
  const tabs = ['story', 'models'].map(v => button(v === 'story' ? 'Story' : 'Models', () => app.show(v), { key: 'tab-' + v }));
  const undo = button('Undo', app.undo, { glyph: 'undo', hideLabel: true, title: 'Undo, Ctrl Z' }), redo = button('Redo', app.redo, { glyph: 'redo', hideLabel: true, title: 'Redo, Ctrl Y' });
  const work = button('', () => { app.show('story'); app.open(app.side === 'work' ? 'shot' : 'work'); }, { kind: 'work' }), left = button('', () => app.showModels('limits'), { kind: 'left', title: 'Open spending limits' });
  const send = button('Send to Edit', () => sendSheet(app), { kind: 'solid' }), offline = el('span.offline', { title: 'Planning, editing, playback and models on this computer still work.' }, 'Offline');
  const top = el('header.top', null, el('div.left-side', null, name, saved, undo, redo), el('nav', { 'aria-label': 'Story views' }, tabs), el('div.right-side', null, offline, work, left, send));
  const desk = el('main.desk'), start = startView(app, open);
  app.panel = sideView(app); app.stage = stageView(app); app.strip = stripView(app);
  const models = modelsView(app);
  desk.append(app.stage.node, app.panel.node, app.strip.node);
  root.append(top, start.node, desk, models.node, box, live);

  function draw() {
    const story = app.view === 'story', has = Boolean(app.story);
    start.node.hidden = !story || has; desk.hidden = !story || !has; models.node.hidden = story;
    name.hidden = saved.hidden = undo.hidden = redo.hidden = send.hidden = !has;
    tabs[0].setAttribute('aria-current', story ? 'page' : 'false'); tabs[1].setAttribute('aria-current', story ? 'false' : 'page');
    if (has) setText(name.firstChild, app.story.title);
    undo.disabled = !past.length; redo.disabled = !future.length; send.disabled = !app.shots().length;
    offline.hidden = !app.offline;
    setText(saved, { saved: 'Saved', saving: 'Saving', failed: 'Not saved' }[app.saved]);
    saved.classList.toggle('bad', app.saved === 'failed'); if (has && app.saved === 'failed') { if (!again.isConnected) saved.after(again); } else if (again.isConnected) { const on = again === document.activeElement; again.remove(); if (on) root.focus({ preventScroll: true }); }
    const here = app.jobsHere(), running = here.filter(app.live).length, searching = here.filter(app.searching).length, asks = here.filter(app.asks).length, loose = here.filter(j => app.entry(j.shot) ? app.loose(j) : app.unfiled(j)).length;
    work.hidden = !running && !asks && !loose && !searching;
    setText(work.firstChild, asks ? `${asks} need${asks === 1 ? 's' : ''} an answer` : loose ? `${loose} not added` : running ? `Making ${running}` : `Looking for ${searching}`);
    left.hidden = !app.left || !app.connections.some(c => c.type === 'online' && c.state === 'ready');
    if (app.left) setText(left.firstChild, `${money.show(app.left.amount, app.left.currency, { down: true })} left ${app.left.word}`);
  }
  for (const t of ['story', 'saved', 'jobs', 'money', 'models', 'network']) app.on(t, () => scope.frame('top', draw));

  function settings() {
    const s = app.story, sheet = openSheet(app, 'Story settings');
    const title = el('input', { value: s.title, maxLength: 120 }), line = el('textarea', { value: s.logline, rows: 2 });
    const rate = el('select', null, ['24000/1001', '24', '25', '30000/1001', '30', '50', '60000/1001', '60'].map(r => el('option', { value: r }, { '24000/1001': '23.976', '30000/1001': '29.97', '60000/1001': '59.94' }[r] || r))); rate.value = s.rate;
    const shape = el('select', null, SHAPES.map(([w, h, n]) => el('option', { value: `${w}x${h}` }, n))); shape.value = `${s.width}x${s.height}`;
    if (shape.selectedIndex < 0) { shape.append(el('option', { value: `${s.width}x${s.height}` }, `${s.width} × ${s.height}`)); shape.value = `${s.width}x${s.height}`; }
    sheet.body.append(el('label.field', null, el('span', null, 'Title'), title), el('label.field', null, el('span', null, 'In one sentence'), line), el('div.pair', null, el('label.field', null, el('span', null, 'Shape'), shape), el('label.field', null, el('span', null, 'Frames a second'), rate)), el('p.muted', null, app.folder));
    sheet.foot.append(button('Cancel', sheet.close), button('Save settings', () => { const [width, height] = shape.value.split('x').map(Number); app.edit({ do: 'story', set: { title: title.value.trim() || s.title, logline: line.value.trim(), rate: rate.value, width, height } }); sheet.close(); }, { kind: 'commit' }));
  }
  function keys() { const sheet = openSheet(app, 'Keyboard shortcuts'); sheet.body.append(el('dl.keys', null, KEYS.map(([k, what]) => [el('dt', null, k.split(/(, )/).map(x => x === ', ' ? ' or ' : el('kbd', null, x))), el('dd', null, what)]))); }

  async function open(path) {
    // What was typed belongs to the story that is open, so it is saved before another one takes its place.
    if (app.story) {
      try { await app.flush(); } catch (e) { notice(`This story stays open, because its last changes are not saved. ${e?.message || ''}`, 'Save again', () => saveSoon(0)); return; }
    }
    app.folder = path; pending = []; past = []; future = []; app.selection.clear(); app.active = null; app.time = 0; app.side = 'shot'; app.look = app.compare = null; urls.clear();
    app.story = null; start.busy('Opening the story');
    try { await app.reload(); app.saved = 'saved'; } finally { start.busy(null); }
    app.view = 'story'; draw();
    if (app.active) app.select(app.active);
    host.onFolder?.(path);
  }
  app.close = () => { app.stage.pause(); app.story = null; app.versions = new Map(); app.selection.clear(); app.active = null; past = []; future = []; app.view = 'story'; draw(); start.focus(); };
  app.openStory = open;

  // Keys work when Story is on screen and nothing outside it is in use.
  scope.on(document, 'keydown', e => {
    if (e.defaultPrevented || asleep || !root.checkVisibility() || e.target !== document.body && !root.contains(e.target)) return;
    const key = e.key.length === 1 ? e.key.toLowerCase() : e.key, ctrl = e.ctrlKey || e.metaKey;
    if (!app.story || app.sheet || app.view !== 'story') return;
    if (typing(e.target)) { if (key === 'Escape') { e.preventDefault(); root.focus(); } return; }
    if (ctrl && key === 'z') e.shiftKey ? app.redo() : app.undo();
    else if (ctrl && key === 'y') app.redo();
    else if (ctrl && key === 'a') app.selectAll(app.shots().map(s => s.shot.id));
    else if (ctrl && key === 'd') app.copyShots();
    else if (ctrl) return;
    else if (key === 'ArrowLeft' || key === 'ArrowRight') {
      if (e.target.tagName === 'SELECT') return;
      const by = key === 'ArrowLeft' ? -1 : 1;
      if (e.altKey) app.nudge(by);
      else { const next = app.shots()[(app.current?.index ?? -1) + by]; if (next) { app.stage.pause(); app.select(next.shot.id, { extend: e.shiftKey }); } }
    } else if (e.altKey) return;
    else if (key === 'Home' || key === 'End') { const next = app.shots().at(key === 'Home' ? 0 : -1); if (next) app.select(next.shot.id, { extend: e.shiftKey }); }
    else if ((key === ' ' || key === 'k') && !(key === ' ' && e.target.closest('button,select,summary'))) app.stage.toggle();
    else if (key === 'Enter' && !e.target.closest('button,select,summary')) { app.open('shot'); app.panel.write(); }
    else if (e.target.tagName === 'SELECT') return;
    else if (key === 'm') app.review();
    else if (key === 'c') app.toCompare();
    else if (key === 'v') app.stage.nextVersion(e.shiftKey ? -1 : 1);
    else if (key === 'u') { const v = app.shown(app.current); if (v) app.use(v); }
    else if (key === 'b') app.open(app.side === 'cast' ? 'shot' : 'cast');
    else if (key === 'n') app.addShot();
    // Only from the film itself. On a button or a heading in a panel these keys mean something else.
    else if (key === 'Delete' || key === 'Backspace') { if (e.target !== document.body && e.target !== root && (!e.target.closest('.track') || e.target.closest('.scene-name'))) return; app.removeShots(); }
    else if (key === '?') keys();
    else if (key === 'Escape') { if (app.compare) app.toCompare(); else if (app.look) { app.look = null; app.emit('select'); } else if (app.selection.size > 1) app.select(app.active); else return; }
    else return;
    e.preventDefault();
  });
  root.tabIndex = -1;
  scope.on(window, 'online', () => { app.offline = false; app.emit('network'); quoteSoon(); });
  scope.on(window, 'offline', () => { app.offline = true; app.emit('network'); });
  scope.on(document, 'visibilitychange', () => { if (document.hidden) app.stage.pause(); });
  // A page that is not on screen does no work.
  scope.resize(root, entries => { const gone = !entries[0].contentRect.height; if (gone !== asleep) sleep(gone); });
  function sleep(on) { asleep = on; if (on) app.stage.pause(); else app.emit('story'); }

  node.replaceChildren(root);
  scope.onEnd(bridge.on(heard));
  draw();
  const loading = (async () => { await Promise.all([app.refreshConnections(), refreshMoney()]); if (folder) await open(folder); })().catch(e => app.say(e));
  return {
    app, loading, open, sleep,
    async unmount() { app.stage.pause(); app.sheet?.close(); await app.flush().catch(() => {}); scope.end(); root.remove(); },
  };
}
export const SHAPES = [[1920, 1080, 'Wide, 16:9'], [1080, 1920, 'Tall, 9:16'], [1080, 1080, 'Square, 1:1'], [2560, 1080, 'Cinema, 21:9']];
