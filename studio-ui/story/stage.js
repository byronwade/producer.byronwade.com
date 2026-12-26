// The large picture: one shot at rest, the whole film as an animatic, or two versions side by side.
import { el, button, setText, clock, openMenu } from './kit.js';
import * as M from './model.js';
import { UNSAVED, trail, told } from './money.js';

const still = () => matchMedia('(prefers-reduced-motion: reduce)').matches;

/** One picture with its clip on top. Two of these take turns, so the next shot is ready before it is needed. */
class Layer {
  constructor(app) {
    this.app = app;
    this.img = el('img', { alt: '', draggable: false });
    this.video = el('video', { playsInline: true, preload: 'auto', tabIndex: -1 });
    this.slate = el('div.slate', null, el('strong'), el('p'), el('div.busy', { role: 'progressbar' }, el('i')), el('small'));
    this.node = el('div.layer', null, this.img, this.video, this.slate);
    this.video.onloadeddata = () => this.video.classList.add('ready');
    this.video.onerror = () => { this.video.classList.remove('ready'); };
  }
  /** Get a shot ready, stopped at a time inside it. */
  set(entry, version, time = 0) {
    this.entry = entry; this.version = version;
    this.img.hidden = !version; this.slate.hidden = Boolean(version);
    if (version) this.app.picture(this.img, this.app.poster(version)); else { this.img.wanted = null; this.img.removeAttribute('src'); }
    if (!version || version.media.type !== 'video') this.clear();
    this.words();
    this.seek(time);
  }
  words() {
    if (this.version || !this.entry) return;
    const { shot } = this.entry, job = this.app.job(shot.id), [number, text, bar, note] = this.slate.children, live = job && this.app.live(job);
    setText(number, 'Shot ' + shot.number); setText(text, shot.description || 'Nothing written yet');
    bar.hidden = !live; bar.classList.toggle('known', Boolean(live && job.progress !== null));
    if (live) { bar.firstChild.style.transform = job.progress === null ? '' : `scaleX(${job.progress})`; bar.setAttribute('aria-label', job.words); }
    setText(note, job ? job.state === 'finished' ? 'Finished, not in the story yet' : this.app.words(job) : { animated: 'No render chosen yet', filmed: 'No clip chosen yet', still: 'No picture chosen yet' }[shot.kind] || 'Not made yet');
  }
  clear() { this.playing = null; this.video.pause(); if (this.video.hasAttribute('src')) { this.video.removeAttribute('src'); this.video.load(); } this.video.classList.remove('ready'); }
  async load(path) {
    if (this.playing === path) return;
    this.playing = path; this.video.pause(); this.video.classList.remove('ready');
    const url = await this.app.url(path);
    if (this.playing !== path) return;
    if (url) this.video.src = url; else this.video.removeAttribute('src');
  }
  seek(time) {
    const { version, entry, img } = this;
    if (!version) return;
    img.style.transform = version.media.type !== 'video' && entry && !still() ? M.move(entry.shot.source?.move, time / entry.shot.seconds) : '';
    if (version.media.type !== 'video') return;
    const p = M.piece(version, time), from = this.app.version(p.version) || version;
    this.load(from.path || `versions/${from.id}/${from.file}`);
    this.want = p.at + (from.kind === 'filmed' ? entry?.shot.source?.in || 0 : 0); this.over = p.over;
    if (this.video.paused || Math.abs(this.video.currentTime - this.want) > .3) { if (Math.abs(this.video.currentTime - this.want) > .02) this.video.currentTime = this.want; }
  }
  run(on) { if (!on || this.over || !this.playing) { if (!this.video.paused) this.video.pause(); } else if (this.video.paused && this.video.classList.contains('ready')) this.video.play().catch(() => {}); }
}

export function stageView(app) {
  const { scope } = app, layers = [new Layer(app), new Layer(app)], caption = el('p.caption', { hidden: true });
  const frame = el('div.frame', null, layers[1].node, layers[0].node, caption), well = el('div.well', null, frame);
  const panes = [0, 1].map(n => ({ layer: new Layer(app), pick: el('select', { 'aria-label': n ? 'Second version' : 'First version' }), use: button('Use this version', () => app.use(app.version(app.compare[n ? 'b' : 'a']))) }));
  const both = el('div.both', { hidden: true }, panes.map(p => el('figure', null, el('div.frame', null, p.layer.node), el('figcaption', null, p.pick, el('span.gap'), p.use))));
  const note = el('div.say', { hidden: true });
  const play = button('Play', toggle, { glyph: 'play', hideLabel: true, title: 'Play, Space', kind: 'play' }), pauseGlyph = button('', null, { glyph: 'pause' }).firstChild, playGlyph = play.firstChild;
  const now = el('span.now'), length = el('span.muted'), about = el('span.about');
  const versions = button('', () => openMenu(app, versions, versionMenu(), { label: 'Versions', align: 'right' }), { after: 'chevron' }), compare = button('Compare', () => app.toCompare(), { pressed: false, title: 'Compare versions, C' });
  const use = button('Use this version', () => app.use(app.shown(app.current)), { kind: 'solid', title: 'Use this version, U' });
  const node = el('section.stage', { 'aria-label': 'Picture' }, well, both, note, el('div.transport', null, play, now, length, about, el('span.gap'), use, versions, compare));
  let front = 0, last = 0;

  const entryNow = () => app.playing ? M.at(app.story, app.time) : app.current;
  function show(entry, time) {
    const version = app.shown(entry), top = layers[front], back = layers[1 - front];
    if (top.entry?.shot.id !== entry.shot.id && back.entry?.shot === entry.shot && back.version === version) { front = 1 - front; top.run(false); layers[front].seek(time); }
    else if (top.entry?.shot !== entry.shot || top.version !== version) top.set(entry, version, time);
    else { top.seek(time); top.words(); }
    layers[front].node.classList.add('front'); layers[1 - front].node.classList.remove('front');
    const line = entry.shot.dialogue.map(d => d.text).filter(Boolean).join(' ');
    caption.hidden = !line || !app.playing; setText(caption, line);
  }
  function draw() {
    if (!app.story) return;
    frame.style.setProperty('--shape', app.story.width / app.story.height); both.style.setProperty('--shape', app.story.width / app.story.height);
    const e = entryNow(), comparing = Boolean(app.compare) && !app.playing;
    well.hidden = comparing; both.hidden = !comparing;
    if (!e) { layers.forEach(l => l.set(null, null)); setText(about, 'No shots. Add one to begin.'); note.hidden = true; use.hidden = versions.hidden = compare.hidden = true; play.disabled = true; clocks(); return; }
    play.disabled = false;
    show(e, app.time - e.start);
    if (comparing) drawCompare(e);
    const all = app.versionsOf(e.shot.id), v = app.shown(e), looking = v && v.id !== e.shot.chosen;
    const words = [v ? { connection: 'Generated', animation: 'Animated', file: 'Filmed', still: 'Still picture' }[v.made.by] : 'Placeholder', v?.extends && 'Extended'].filter(Boolean), fake = v?.made.stand_in;
    // The stand-in label comes first, so a narrow window cuts something else.
    about.replaceChildren(...[el('strong', null, e.shot.number), ' ', fake && el('span.fake', null, 'Stand-in', el('span.long', null, ', not real footage')), (fake ? ' · ' : '') + words.join(' · ')].filter(Boolean)); about.title = [e.shot.number, fake && 'Stand-in, not real footage', ...words].filter(Boolean).join(', ');
    versions.hidden = !all.length; compare.hidden = all.length < 2; use.hidden = !looking || comparing;
    if (v) setText(versions.firstChild, looking ? `Version ${v.number}, not in the film` : `Version ${v.number} of ${all.length}`);
    compare.setAttribute('aria-pressed', String(comparing));
    say(e); clocks();
  }
  function clocks() { setText(now, clock(app.time, 1)); setText(length, '/ ' + clock(M.total(app.story))); }

  /** One line under the picture, only when something needs attention. */
  function say(e) {
    const { shot } = e, job = app.job(shot.id), s = app.status[shot.id] || {}, has = Boolean(app.version(shot.chosen));
    const act = (label, action, kind) => button(label, action, { kind });
    const hide = label => act(label, () => app.closeJob(job)), review = label => act(label, () => { app.closeJob(job); app.review([shot.id]); });
    const due = job && app.due(job), cost = due && act(due.label, () => app.settleCost(job)), back = job && app.wayBack(job);
    let text = '', acts = [], tone = '';
    if (app.playing) text = '';
    else if (job && app.lost(job)) {
      const held = job.state === 'needs_host', { entered } = job.cost;
      text = [held ? app.hostText(job) : !job.unchecked && job.error?.message, trail(job, app.serviceOf(job)), due ? due.text : entered !== null && told(job)].filter(Boolean).join(' ');
      acts = [held ? act('Allow this address', () => app.allowHost(job.connection, job.host)) : app.canAsk(job) && act('Check now', () => app.askAgain(job)), back, cost, ...!job.cost.held ? [review('Make again'), hide('Hide')] : []].filter(Boolean); acts[0]?.classList.add('solid'); tone = 'warn';
    }
    else if (job?.state === 'failed') { text = [job.error.message, due?.text].filter(Boolean).join(' '); acts = [app.canFetch(job) && act('Check again', () => app.askAgain(job)), review('Try again'), cost, hide('Close')].filter(Boolean); acts[0].classList.add('solid'); tone = 'bad'; }
    else if (job?.state === 'finished') { text = ['This clip is finished and may have been charged, but it is not in the story yet.', !job.made && 'Studio tries again when it starts.', due?.text].filter(Boolean).join(' '); acts = [job.made && act('Add it to the story', () => app.fileJob(job), 'solid'), cost, hide('Hide for now')].filter(Boolean); tone = 'warn'; }
    else if (job) { text = has ? job.words + '. You can keep working.' : job.can_cancel ? job.words + '.' : ''; acts = job.can_cancel ? [act('Cancel', () => cancel(job))] : []; if (due) { text = `${job.words}. ${due.text}`; acts.push(cost); tone = 'warn'; } }
    else if (s.state === 'missing_file') { text = s.reasons[0] || 'The file for this shot is missing.'; acts = [act('Find the file', () => app.open('shot'), 'solid')]; tone = 'bad'; }
    else if (s.state === 'stale' && !app.look) { text = s.reasons[0] + (s.reasons.length > 1 ? ` And ${s.reasons.length - 1} more.` : ''); acts = [shot.kind === 'generated' ? act('Make again', () => app.review([shot.id]), 'solid') : null, act('Keep this version', () => app.keep(shot.id))]; tone = 'warn'; }
    else if (s.state === 'waiting') text = s.reasons[0];
    else if (s.too_short) { text = `This clip is shorter than the ${shot.seconds} seconds planned.`; const v = app.version(shot.chosen); acts = [act('Shorten the shot', () => app.shot({ seconds: v.media.seconds }, { ids: [shot.id] }), 'solid')]; tone = 'warn'; }
    if (job?.unsaved && !app.playing) { text = [text, UNSAVED].filter(Boolean).join(' '); tone ||= 'warn'; }
    note.hidden = !text; note.dataset.tone = tone; note.title = s.reasons?.join('\n') || '';
    // The service's own words, as plain text on one line. They are in no record, so they are gone when this page closes.
    const words = text && ['unknown', 'failed'].includes(job?.state) && app.said.get(job.id);
    const said = [text, words, acts.length, shot.id, job?.id].join();
    if (note.said !== said) { note.said = said; note.replaceChildren(el('span', null, text, words && [' ', el('q', null, M.oneLine(words))]), el('div.acts', null, acts)); }
  }
  async function cancel(job) { const got = await app.attempt(() => app.call('job-cancel', { job: job.id })); if (got) app.notice(got.message); }
  app.cancelJob = cancel;

  function versionMenu() {
    const e = app.current, all = app.versionsOf(e.shot.id);
    return all.toReversed().map(v => ({ label: `Version ${v.number}${v.id === e.shot.chosen ? ', in the film' : ''}`, hint: about1(v), checked: v === app.shown(e), action: () => { app.look = v.id === e.shot.chosen ? null : { shot: e.shot.id, version: v.id }; app.compare = null; app.emit('select'); } }));
  }
  const about1 = v => [modelName(app, v), v.media.seconds && v.media.seconds + ' s', v.made.stand_in && 'stand-in'].filter(Boolean).join(', ');
  function drawCompare(e) {
    const all = app.versionsOf(e.shot.id);
    panes.forEach((p, n) => {
      const key = n ? 'b' : 'a', v = app.version(app.compare[key]);
      p.pick.replaceChildren(...all.map(x => el('option', { value: x.id }, `Version ${x.number}, ${modelName(app, x) || 'file'}${x.made.stand_in ? ', stand-in' : ''}`))); p.pick.value = v.id;
      p.pick.onchange = () => { app.compare = { ...app.compare, [key]: p.pick.value }; app.emit('select'); };
      p.use.disabled = v.id === e.shot.chosen; setText(p.use.firstChild, v.id === e.shot.chosen ? 'In the film' : 'Use this version');
      if (p.layer.version !== v) p.layer.set(e, v, 0);
    });
  }

  let comparing = 0;
  const inCompare = () => app.compare && !app.playing;
  function tick(time) {
    const by = Math.min(.1, (time - last) / 1000); last = time;
    if (comparing) {
      const limit = Math.max(...panes.map(p => p.layer.version?.media.seconds || app.current.shot.seconds));
      comparing += by; if (comparing > limit) comparing = .001;
      panes.forEach(p => { p.layer.seek(comparing); p.layer.run(true); });
      scope.frame('play', tick); return;
    }
    if (!app.playing) return;
    const end = M.total(app.story); app.time += by;
    if (app.time >= end - .001) { app.time = end; pause(); return; }
    const s = M.at(app.story, app.time), top = layers[front];
    if (top.entry?.shot !== s.shot) { draw(); const next = app.shots()[s.index + 1]; if (next) layers[1 - front].set(next, app.version(next.shot.chosen), 0); }
    else { top.seek(app.time - s.start); clocks(); }
    layers[front].run(true);
    app.emit('time');
    scope.frame('play', tick);
  }
  function toggle() {
    if (inCompare()) { comparing = comparing ? 0 : .001; if (comparing) { last = performance.now(); scope.frame('play', tick); } else panes.forEach(p => p.layer.run(false)); glyph(); return; }
    if (app.playing) { pause(); return; }
    if (!app.shots().length) return;
    if (app.time >= M.total(app.story) - .05) app.time = 0;
    app.look = null; app.playing = true; last = performance.now(); glyph(); draw(); scope.frame('play', tick);
  }
  function pause() {
    comparing = 0; panes.forEach(p => p.layer.run(false)); layers.forEach(l => l.run(false));
    if (app.playing) { app.playing = false; scope.stopFrame('play'); const s = M.at(app.story, app.time); if (s) app.select(s.shot.id, { seek: false }); }
    glyph();
  }
  function glyph() { const on = app.playing || comparing > 0; play.replaceChildren(on ? pauseGlyph : playGlyph); play.setAttribute('aria-label', on ? 'Pause' : 'Play'); play.title = (on ? 'Pause' : 'Play') + ', Space'; }
  function nextVersion(by) {
    const e = app.current, all = e ? app.versionsOf(e.shot.id) : [];
    if (all.length < 2) return;
    const v = all.at((all.indexOf(app.shown(e)) + by) % all.length);
    app.look = v.id === e.shot.chosen ? null : { shot: e.shot.id, version: v.id }; app.emit('select');
  }
  const soon = () => { if (!app.playing) scope.frame('stage', draw); };
  for (const t of ['story', 'select', 'status', 'jobs', 'models']) app.on(t, soon);
  app.on('progress', () => layers[front].words());
  app.on('select', () => { if (comparing && !app.compare) pause(); });
  scope.onEnd(() => [...layers, ...panes.map(p => p.layer)].forEach(l => l.clear()));
  return { node, toggle, pause, nextVersion, frame: well };
}
export function modelName(app, version) {
  const m = version?.made;
  if (m?.by !== 'connection') return '';
  return app.connection(m.connection)?.models.find(x => x.id === m.model)?.name || m.model;
}
