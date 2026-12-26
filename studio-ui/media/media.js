// The media workspace. mountMedia(host, {run, openFile, mediaUrl, onNotice, edits, onEdit, tools}) returns
// {unmount, edits, tool}. More tools for a clip are added through `tools`; see tools.js.
import { el, button, clamp, clock, setText, Scope, Pictures } from './kit.js';
import * as shape from './adapters.js';
import { library } from './library.js';
import { stage } from './stage.js';
import { ruler } from './ruler.js';
import { transcriptView } from './transcript.js';
import { captionView, ordered } from './captions.js';
import { checkView } from './checks.js';
import { shotView } from './shots.js';
import { flows } from './flows.js';
import { toolbox } from './tools.js';

const VIEWS = [['transcript', 'Transcript', transcriptView], ['captions', 'Captions', captionView], ['checks', 'Checks', checkView], ['shots', 'Shots', shotView]];

export function mountMedia(host, { run, openFile, mediaUrl, onNotice = () => {}, edits: saved = {}, onEdit = () => {}, tools = [] } = {}) {
  const scope = new Scope(), topics = new Map(), jobs = new Map(), failures = new Map(), works = new Map(), undoButtons = [], alarms = new Map();
  const state = { time: 0, playing: false, mark: null, cue: null, flag: null, original: false, safe: false, extra: null, view: 'transcript', loading: true, trouble: '' };
  const root = el('div.media', { role: 'region', 'aria-label': 'Media' });

  const app = {
    root, scope, state, items: [], bins: [], selection: [], clip: null, work: null, asleep: false, short: false, linked: 0, alarms,
    api: { mediaUrl: async (path, options) => mediaUrl ? mediaUrl(path, options) : null, onNotice },
    on: (topic, action) => { if (!topics.has(topic)) topics.set(topic, []); topics.get(topic).push(action); return () => { const all = topics.get(topic); if (all) all.splice(all.indexOf(action), 1); }; },
    emit: topic => { if (!scope.ended) topics.get(topic)?.slice().forEach(action => action()); },
    child: () => { const part = new Scope(); part.onEnd(scope.onEnd(() => part.end())); return part; },

    // Clips
    workOf(clip) {
      let w = works.get(clip.id);
      if (!w) {
        const old = saved[clip.id];
        works.set(clip.id, w = { item: clip, duration: clip.duration || 0, past: [], future: [], fixes: { add: [...(old?.add || [])], remove: [...(old?.remove || [])] }, captions: old?.captions ? ordered(old.captions) : null, tools: { ...old?.tools } });
      }
      return w;
    },
    /** What is known about a clip, without starting anything. */
    known: clip => works.get(clip.id),
    choose(clips, active) {
      app.selection = clips;
      if (clips.length > 1) { app.stage.video.pause(); app.open('many', clips); return; }
      if (mode) app.open(null, null, null, true);
      if (app.clip === active) return;
      app.clip = active; app.work = active ? app.workOf(active) : null;
      state.time = 0;
      app.emit('clip');
    },

    // Time and marks
    setTime(time) { state.time = time; app.emit('time'); },
    seek(time) {
      if (!app.work) return;
      const t = clamp(time, 0, app.work.duration || 0);
      app.stage.seek(t); app.setTime(t);
    },
    select(kind, value) {
      if (kind === 'mark') { state.mark = value; app.view('shots'); app.seek(value.time); }
      if (kind === 'cue') { state.cue = value; app.view('captions'); app.seek(value.start); }
      if (kind === 'flag') { state.flag = value; app.view('checks'); app.seek(value.start); }
      app.emit('pick-' + kind); app.emit('picked');
    },

    // Hand edits, all of them undoable
    record(what, label, from, to, w = app.work) {
      w.past.push({ what, label, from, to }); w.future = w.future.filter(s => s.what !== what);
      if (w.past.length > 200) w.past.shift();
      app.changed(w);
    },
    apply(what, value) {
      if (what.startsWith('tool:')) { app.work.tools[what.slice(5)] = value; app.emit('saved'); app.changed(); return; }
      if (what === 'captions') app.work.captions = value;
      else { app.work.shots = value; app.work.fixes = value.edits; }
      app.emit('marks'); app.changed();
    },
    // Each kind of edit keeps its own whole values, so Undo only ever changes what is on screen.
    step: (from, own = app.tools?.id ? 'tool:' + app.tools.id : state.view) => from?.findLast(s => s.what === own),
    undo(forward = false) {
      const w = app.work, from = forward ? w?.future : w?.past, step = app.step(from);
      if (!step) return;
      from.splice(from.lastIndexOf(step), 1);
      (forward ? w.past : w.future).push(step);
      app.apply(step.what, forward ? step.to : step.from);
      setText(spoken, (forward ? 'Redid: ' : 'Undid: ') + step.label);
    },
    showCaptions(cues) { app.work.captions = cues; app.emit('marks'); },
    setCaptions(cues, label) {
      const from = app.work.captions, to = ordered(cues);
      app.work.captions = to; app.record('captions', label, from, to); app.emit('marks');
    },
    setShots(next, label) { const from = app.work.shots; app.work.shots = next; app.work.fixes = next.edits; app.record('shots', label, from, next); app.emit('marks'); },
    addShot() {
      const s = app.work?.shots, time = Math.round(state.time * 1000) / 1000;
      if (!s) { onNotice('Find shots first, then add your own.'); return; }
      if (time < .1 || time > app.work.duration - .1 || s.marks.some(m => time >= m.start - .1 && time <= m.end + .1)) { onNotice(s.marks.length ? 'There is already a boundary here.' : 'Move away from the start or end first.'); return; }
      const mark = { time, start: time, end: time, kind: 'cut', person: true };
      state.mark = mark;
      app.setShots({ ...s, marks: [...s.marks, mark].sort((a, b) => a.time - b.time), edits: { add: [...s.edits.add, time], remove: s.edits.remove.filter(t => Math.abs(t - time) > .1) } }, 'add a boundary');
      app.view('shots'); app.emit('pick-mark');
    },
    removeShot() {
      const s = app.work?.shots, m = state.mark;
      if (!s?.marks.includes(m)) return;
      const marks = s.marks.filter(x => x !== m);
      state.mark = marks[Math.min(s.marks.indexOf(m), marks.length - 1)] || null;
      app.setShots({ ...s, marks, edits: m.person ? { ...s.edits, add: s.edits.add.filter(t => Math.abs(t - m.time) > .0005) } : { ...s.edits, remove: [...s.edits.remove, m.time] } }, 'remove a boundary');
    },
    undoButton() {
      const node = el('span.undo', null, button('Undo', () => app.undo(), { glyph: 'undo', hideLabel: true, disabled: true }), button('Redo', () => app.undo(true), { glyph: 'redo', hideLabel: true, disabled: true }));
      undoButtons.push(node); return node;
    },
    dropUndo(node) { undoButtons.splice(undoButtons.indexOf(node), 1); },
    changed(w = app.work) { if (w) onEdit(w.item.id, app.editsOf(w)); refreshUndo(); },
    editsOf: w => ({ add: w.fixes.add.slice(), remove: w.fixes.remove.slice(), captions: w.captions?.map(({ start, end, text }) => ({ start, end, text })) || null, tools: structuredClone(w.tools) }),

    // Engines
    busy: (id, kind) => [...jobs.values()].some(j => j.clip && j.clip.id === id && (!kind || j.kind === kind)),
    failure: (id, kind) => failures.get(id + kind) || '',
    async job({ clip, kind, label, preset, settings, control = new AbortController(), progress, shown }) {
      const id = Symbol(), entry = { clip, kind, label, control, shown, part: null };
      const stop = () => control.abort();
      scope.signal.addEventListener('abort', stop, { once: true });
      jobs.set(id, entry); failures.delete(clip?.id + kind);
      app.emit('job');
      try {
        const cancelled = new Promise((_, no) => control.signal.addEventListener('abort', () => no(new DOMException('Stopped.', 'AbortError')), { once: true }));
        const work = run(preset, settings, { signal: control.signal, onProgress: value => {
          if (scope.ended || !jobs.has(id)) return;
          const n = typeof value === 'number' ? value : value?.progress ?? (value?.total ? value.done / value.total : null);
          entry.part = Number.isFinite(n) ? clamp(n, 0, 1) : null;
          const text = typeof value?.text === 'string' ? value.text : entry.part === null ? '' : Math.round(entry.part * 100) + '%';
          progress?.({ part: entry.part, text }); scope.frame('strip', strip);
        } });
        const result = await Promise.race([work, cancelled]);
        if (!result || typeof result !== 'object' || result.error) throw new Error(shape.problem(result || 'The engine gave no result.'));
        return result;
      } catch (error) {
        if (clip && error?.name !== 'AbortError') failures.set(clip.id + kind, shape.problem(error));
        throw error;
      } finally {
        scope.signal.removeEventListener('abort', stop);
        jobs.delete(id); app.emit('job');
      }
    },
    tell(error) { if (!scope.ended && error?.name !== 'AbortError') onNotice(shape.problem(error)); },
    /** True unless someone stopped it. A result that cannot be read is a failure like any other. */
    async analyse(clip, kind, label, preset, settings, read) {
      if (app.busy(clip.id, kind)) return true;
      const w = app.workOf(clip);
      let stopped = false;
      try { read(w, await app.job({ clip, kind, label, preset, settings })); }
      catch (error) {
        stopped = scope.ended || error?.name === 'AbortError';
        if (!stopped) failures.set(clip.id + kind, shape.problem(error));
        // With an earlier result still on screen, the view has no place to say this.
        if (!stopped && w[kind]) onNotice(`${label} did not finish. ${shape.problem(error)}`);
      }
      app.emit('marks');
      return !stopped;
    },
    check: clip => app.analyse(clip, 'checks', 'Checking quality', shape.PRESET.checks, shape.checkSettings(clip), (w, r) => {
      w.checks = shape.checks(r); w.timed = w.checks.flags.filter(f => !f.whole);
      const last = Math.max(...w.checks.flags.map(f => f.track ?? 0));
      if (last > 0 && last >= (clip.tracks || 1)) { clip.tracks = last + 1; clip.found = true; } grow(w, w.checks.duration);
    }),
    findShots: clip => app.analyse(clip, 'shots', 'Finding shots', shape.PRESET.shots, shape.shotSettings(clip.path, app.workOf(clip).fixes), (w, r) => {
      const found = shape.shots(r), now = w.fixes;
      // Marks edited while the engine was working still count.
      const near = (list, m) => list.some(t => t >= m.start - .1 && t <= m.end + .1);
      const own = now.add.map(t => ({ time: t, start: t, end: t, kind: 'cut', person: true }));
      found.marks = [...found.marks.filter(m => !m.person && !near(now.remove, m) && !near(now.add, m)), ...own].sort((a, b) => a.time - b.time);
      found.edits = now; w.shots = found; grow(w, found.duration);
      // Steps back to an older pass would bring its marks back, so only caption steps stay.
      w.past = w.past.filter(s => s.what !== 'shots'); w.future = w.future.filter(s => s.what !== 'shots');
    }),
    transcribe: clip => app.analyse(clip, 'transcript', 'Transcribing', shape.PRESET.transcript, shape.transcriptSettings(clip.path), (w, r) => { w.transcript = shape.transcript(r); }),
    findBeats: clip => app.analyse(clip, 'beats', 'Finding beats', shape.PRESET.beats, shape.beatSettings(clip.path), (w, r) => { w.beats = shape.beats(r); }),
    makeCaptions(clip) {
      const w = app.workOf(clip), had = w.captions?.length;
      return app.analyse(clip, 'captions', 'Making captions', shape.PRESET.makeCaptions, shape.fitSettings(clip, w.transcript.words, w.duration), (_, r) => {
        const to = ordered(shape.captions(r));
        // Another clip may be open by now. Its chosen caption and its typing are not touched.
        if (w === app.work) { views.captions.settle(); state.cue = null; }
        const from = w.captions;
        w.captions = to; app.record('captions', had ? 'remake captions' : 'make captions', from, to, w);
        if (had) onNotice('Captions were made again. Undo brings the earlier ones back.');
      });
    },
    async prepare(clips) {
      const troubled = [];
      for (const clip of clips) {
        const w = app.workOf(clip), steps = [['checks', app.check], ['shots', clip.video && app.findShots], ['transcript', clip.tracks !== 0 && app.transcribe]];
        for (const [kind, start] of steps) if (start && !w[kind] && !await start(clip)) return;
        if (steps.some(([kind]) => app.failure(clip.id, kind))) troubled.push(clip);
      }
      if (clips.length > 1 && troubled.length) onNotice(`${troubled.length} of ${clips.length} clips were not fully prepared, starting with ${troubled[0].name}. Open a clip to see why.`);
    },

    // The library
    async pages(bin) {
      const items = [], first = !app.items.length;
      for (let offset = 0; ; offset += shape.PAGE) {
        const page = shape.library(await call(shape.PRESET.library, shape.librarySettings(offset, bin)));
        items.push(...page.items);
        if (!bin && !offset) app.bins = page.bins;
        const done = items.length >= page.total || page.items.length < shape.PAGE || scope.ended;
        // The first time, clips appear as they arrive. Later the old list stays until the new one is whole.
        if (!bin && (first || done)) { app.items = items.slice(); state.loading = false; app.emit('items'); }
        if (done) return items;
      }
    },
    async load() {
      // What this screen learned about a file is not in the library.
      const learned = new Map(app.items.filter(c => c.proxy || c.found).map(c => [c.path, c]));
      state.loading = !app.items.length; state.trouble = ''; app.alarm('library'); app.emit('items');
      try { await app.pages(); } catch (error) {
        if (scope.ended) return;
        state.trouble = shape.problem(error);
        if (app.items.length) app.alarm('library', { text: 'Some clips are missing from this list. ' + state.trouble, action: 'Try again', run: () => app.load() });
      }
      state.loading = false;
      if (scope.ended) return;
      for (const c of app.items) { const old = learned.get(c.path); if (old) { c.proxy ||= old.proxy; if (old.found) { c.tracks = old.tracks; c.found = true; } } }
      // The open clip keeps its identity across a reload, so nothing on screen is lost.
      const at = app.clip ? app.items.findIndex(c => c.id === app.clip.id) : -1;
      if (at >= 0) app.items[at] = Object.assign(app.clip, app.items[at]);
      app.emit('items');
      if (app.clip) { if (at >= 0) { app.selection = [app.clip]; lib.show(); app.emit('library'); } }
      else if (app.items.length && !mode) lib.select(0);
      else app.emit('library');
    },
    /** The library only knows a file has moved after it has looked. This changes no file. */
    async verify(aloud) {
      app.alarm('check');
      const edits = app.linked;
      let found;
      try { found = shape.verified(await call(shape.PRESET.verify, {})); }
      catch (error) { if (!scope.ended) app.alarm('check', { text: 'Moved and changed files were not looked for. ' + shape.problem(error), action: 'Try again', run: () => app.verify(aloud) }); return; }
      if (scope.ended) return;
      if (edits !== app.linked) { await app.verify(aloud); return; }
      if (found.whole) { for (const c of app.items) { c.missing = found.missing.has(c.id); c.changed = found.changed.has(c.id); } app.emit('library'); app.emit('marks'); }
      else await app.load();
      if (aloud) onNotice(found.lost ? `${found.lost.toLocaleString()} ${found.lost === 1 ? 'file is' : 'files are'} missing. They are listed under Needs attention.` : 'Every file is where the library expects it.');
    },
    /** Something that must stay in view until it is dealt with. No value takes it away. */
    alarm(id, value) { if (value) alarms.set(id, value); else if (!alarms.delete(id)) return; app.emit('alarms'); },
    async refreshBins() { app.bins = shape.library(await call(shape.PRESET.library, { ...shape.librarySettings(0), limit: 0 })).bins; app.emit('bins'); },
    async addFolder() {
      const folder = await app.pick({ kind: 'folder', title: 'Choose a folder of footage' });
      if (folder) await app.scan([folder].flat());
    },
    async scan(folders) {
      try { await app.job({ kind: 'scan', label: 'Adding to the library', preset: shape.PRESET.scan, settings: { folders } }); await app.load(); app.open(null); } catch (error) { app.tell(error); }
    },
    async pick(request) { try { return await openFile?.(request) || null; } catch (error) { app.tell(error); return null; } },

    // Screens
    open(next, clips, extra, quiet) {
      mode = next; root.classList.toggle('flowing', Boolean(next));
      screen.open(next, clips, extra); strip();
      if (next) app.stage.video.pause();
      else if (!quiet) { if (app.selection.length > 1) { app.selection = [app.clip].filter(Boolean); lib.show(); } if (root.contains(document.activeElement) || document.activeElement === document.body) lib.focus(); }
    },
    view(id) {
      app.tools?.close(false);
      state.view = id;
      for (const [name] of VIEWS) { views[name].node.hidden = name !== id; tabs[name].setAttribute('aria-selected', String(name === id)); tabs[name].tabIndex = name === id ? 0 : -1; }
      refreshUndo();
      side.setAttribute('aria-labelledby', 'media-tab-' + id);
      app.setTime(state.time); line.redraw();
    },
    /** What a view shows before its engine has run. */
    blank({ title, text, action, kind, working, run: go }) {
      const failed = kind && app.clip ? app.failure(app.clip.id, kind) : '';
      if (app.clip?.missing) return el('div.message', null, el('h3', null, 'The file is missing'), el('p', null, 'Find it first. Your earlier marks are kept.'));
      if (!app.clip) return el('div.message', null, el('p', null, 'Select a clip.'));
      if (app.clip.still) return el('div.message', null, el('h3', null, 'This is a still picture'), el('p', null, 'Checks, shots and words come from recordings.'));
      if (working) return el('div.message', { role: 'status' }, el('div.busy', null, el('i')), el('p', null, 'You can keep working while this runs.'));
      return el('div.message', failed ? { role: 'alert' } : null, el('h3', null, failed ? 'This did not finish' : title), el('p', null, failed || text), action && button(failed ? 'Try again' : action, go, { kind: 'solid' }));
    },
  };
  const call = async (preset, settings) => { const r = await run(preset, settings, { signal: scope.signal, onProgress() {} }); if (!r || r.error) throw new Error(shape.problem(r || 'The engine gave no result.')); return r; };
  const grow = (w, duration) => { if (!w.duration && duration) { w.duration = duration; if (w === app.work) app.emit('duration'); } };

  let mode = null, held = null;
  app.pictures = new Pictures(scope, app.api.mediaUrl);
  const lib = library(app);
  app.stage = stage(app);
  app.tools = toolbox(app, tools);
  app.stage.addTools(app.tools.open);
  const line = ruler(app), screen = flows(app);
  const views = {}, tabs = {};
  const tabList = el('div.tabs', { role: 'tablist', 'aria-label': 'About this clip' });
  const side = el('section.side-panel', { role: 'tabpanel' });
  for (const [id, name, make] of VIEWS) {
    views[id] = make(app);
    tabs[id] = el('button', { role: 'tab', id: 'media-tab-' + id }, name, el('small'));
    tabs[id].onclick = () => app.view(id);
    tabList.append(tabs[id]); side.append(views[id].node);
  }
  const spoken = el('div.hidden', { 'aria-live': 'polite' });
  const work = el('div.strip-jobs', { hidden: true }, el('span.busy', null, el('i')), el('span.label', null, el('b'), el('small')), button('Stop', () => [...jobs.values()].findLast(j => !j.shown?.())?.control.abort()));
  const right = el('div.right', null, tabList, side, app.tools.node);
  app.stage.quality.before(line.zoom);
  root.append(lib.node, app.stage.top, app.stage.node, right, line.node, screen.node, work, spoken);
  host.append(root);

  /** One quiet line says what is running, wherever it was started. */
  function strip() {
    // A screen that shows its own progress and Stop is not repeated here.
    const list = [...jobs.values()].filter(j => !j.shown?.()), now = list.at(-1);
    work.hidden = !now;
    if (!now) return;
    const [bar, label] = work.children;
    setText(label.firstChild, now.label + (list.length > 1 ? `, and ${list.length - 1} more` : ''));
    setText(label.lastChild, now.clip?.name || '');
    label.title = [label.firstChild.textContent, now.clip?.name].filter(Boolean).join(', ');
    bar.classList.toggle('known', now.part !== null);
    bar.firstChild.style.transform = now.part === null ? '' : `scaleX(${now.part})`;
  }
  function refreshUndo() {
    const back = app.step(app.work?.past), again = app.step(app.work?.future);
    for (const { children: [undo, redo] } of undoButtons) {
      undo.disabled = !back; undo.title = back ? `Undo ${back.label} (Ctrl+Z)` : 'Nothing to undo';
      redo.disabled = !again; redo.title = again ? `Redo ${again.label} (Ctrl+Y)` : 'Nothing to redo';
    }
  }
  function counts() {
    const w = app.work;
    const n = { captions: w?.captions?.filter(c => c.warnings.length).length, checks: w?.checks?.flags.length };
    for (const id in tabs) setText(tabs[id].lastChild, n[id] ? String(n[id]) : '');
    tabs.captions.title = n.captions ? n.captions + ' captions to look at' : ''; tabs.checks.title = n.checks ? n.checks + ' faults' : '';
  }
  app.on('job', strip); app.on('marks', () => { counts(); refreshUndo(); }); app.on('clip', () => { counts(); refreshUndo(); });
  app.on('extra', refreshUndo); app.on('picked', line.redraw); app.on('extra', line.redraw); app.on('hits', line.redraw);

  // A button that starts work is often replaced by its progress. Focus then moves somewhere near, so the keyboard still works.
  scope.on(document, 'focusin', e => { held = root.contains(e.target) ? e.target : null; });
  app.keepFocus = () => scope.frame('focus', () => {
    const now = document.activeElement;
    if (!held || (now !== document.body && now !== held) || (held.isConnected && !held.disabled && held.checkVisibility())) return;
    if (mode) screen.focus(); else if (app.clip && !app.clip.missing && !app.tools.id) tabs[state.view].focus({ preventScroll: true }); else lib.focus();
  });
  app.on('job', app.keepFocus); app.on('library', app.keepFocus);

  scope.on(tabList, 'keydown', e => {
    const ids = VIEWS.map(v => v[0]), at = ids.indexOf(state.view), to = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: -1 }[e.key];
    if (to === undefined) return;
    e.preventDefault(); const id = ids.at(to % ids.length); app.view(id); tabs[id].focus();
  });
  scope.on(root, 'keydown', e => {
    if (e.defaultPrevented || e.isComposing) return;
    const typing = e.target.matches('input:not([type=radio]),textarea,select'), key = e.key.toLowerCase(), command = e.ctrlKey || e.metaKey;
    if (command && key === 'f') { (views.transcript.node.contains(e.target) || (state.view === 'transcript' && (right.contains(e.target) || line.node.contains(e.target)))) ? views.transcript.find() : lib.find(); }
    else if (typing) return;
    else if (command && key === 'z') app.undo(e.shiftKey);
    else if (command && key === 'y') app.undo(true);
    else if (command || e.altKey) return;
    else if (key === ' ' && !e.target.matches('button')) app.stage.toggle();
    else if (key === 'm' && !mode) app.addShot();
    else if (key === '/') lib.find();
    else if (e.key === 'Escape' && mode) app.open(null);
    else if (e.key === 'Escape' && app.tools.close()) { /* closed */ }
    else return;
    e.preventDefault(); e.stopPropagation();
  });

  // Stop all work while nobody can see it.
  let seen = true;
  const rest = () => { const asleep = document.hidden || !seen; if (asleep !== app.asleep) { app.asleep = asleep; root.classList.toggle('asleep', asleep); app.emit('sleep'); } };
  const watcher = new IntersectionObserver(entries => { seen = entries.at(-1).isIntersecting; rest(); });
  watcher.observe(root); scope.onEnd(() => watcher.disconnect());
  scope.on(document, 'visibilitychange', rest);
  scope.on(window, 'pagehide', () => views.captions.settle());
  scope.resize(root, entries => {
    const { width, height } = entries.at(-1).contentRect, short = height < 620;
    root.classList.toggle('compact', width < 1100); root.classList.toggle('narrow', width < 760); root.classList.toggle('short', short);
    if (short !== app.short) { app.short = short; line.redraw(); }
  });

  line.theme();
  app.view('transcript'); app.emit('clip');
  app.load().then(() => { if (!scope.ended && app.items.length) app.verify(); });
  const some = w => w.captions || Object.keys(w.tools).length || w.fixes.add.length || w.fixes.remove.length;
  // Clips that were not opened keep what they were given.
  const edits = () => ({ ...Object.fromEntries(Object.entries(saved).filter(([id]) => !works.has(id))), ...Object.fromEntries([...works].filter(([, w]) => some(w)).map(([id, w]) => [id, app.editsOf(w)])) });
  let final = null;
  return {
    tool: id => app.tools.show(id),
    unmount() { if (scope.ended) return; app.closeMenu?.(false); views.captions.settle(); final = edits(); scope.end(); jobs.clear(); topics.clear(); works.clear(); root.remove(); },
    edits: () => final || edits(),
  };
}
