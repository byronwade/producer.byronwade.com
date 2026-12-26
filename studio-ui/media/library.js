// The footage list: search, bins and thumbnails, however many clips there are.
import { el, button, icon, clock, setText, plural, List, openMenu, folderOf, fold } from './kit.js';
import * as shape from './adapters.js';

const SMART = [
  { id: 'all', name: 'All footage', test: () => true },
  { id: 'attention', name: 'Needs attention', test: c => c.missing || c.changed || Boolean(c.problem) },
  { id: 'sound', name: 'Sound only', test: c => !c.video },
];
const trouble = c => c.missing ? 'Missing' : c.problem ? 'Cannot be read' : c.changed ? 'Changed on disk' : '';

export function library(app) {
  const { scope, state, api } = app;
  const pick = button('All footage', () => binMenu(), { kind: 'bin' });
  pick.setAttribute('aria-haspopup', 'menu');
  const total = el('small'); pick.append(total, icon('chevron'));
  const more = button('Add footage', () => addMenu(), { glyph: 'plus', hideLabel: true });
  more.setAttribute('aria-haspopup', 'menu');
  const field = el('input', { type: 'search', placeholder: 'Search clips', 'aria-label': 'Search clips', autocomplete: 'off', spellcheck: false });
  const search = el('div.field', null, icon('search'), field);
  const message = el('div.message', { hidden: true });
  const status = el('div.hidden', { role: 'status' }), alarms = el('div.alarms', { role: 'alert' });

  let shown = [], bin = SMART[0], members = null, last = '', lastBin = null, order = 0, moving = 0, heard = new Set();
  const known = new Map();

  const list = new List(scope, {
    label: 'Clips', rowHeight: 58, multiple: true,
    make: () => el('div.clip', null, el('div.thumb', null, el('img', { alt: '', decoding: 'async', hidden: true })), el('span.name'), el('span.about'), el('span.state')),
    fill: (row, i) => {
      const clip = shown[i], [thumb, name, about, label] = row.children, image = thumb.firstChild;
      setText(name, clip.name.replace(/\.\w{2,4}$/, '')); row.title = clip.path;
      const word = trouble(clip);
      setText(about, heard.has(clip) ? 'Said in this clip' : [clip.duration !== null && clock(clip.duration), shape.detail(clip)].filter(Boolean).join(', '));
      setText(label, word); row.classList.toggle('lost', clip.missing);
      const picture = clip.video && !clip.missing && (moving ? app.pictures.peek(clip.path, clip.thumb ?? 1) : app.pictures.get(clip.path, clip.thumb ?? 1, refill));
      if (picture) { if (image.src !== picture.src) image.src = picture.src; image.hidden = false; } else image.hidden = true;
      thumb.classList.toggle('sound', !clip.video);
    },
    onPick: (i, chosen) => {
      // A clip found by its words opens with those words marked.
      if (chosen.size === 1 && heard.has(shown[i])) app.workOf(shown[i]).query = field.value;
      app.choose([...chosen].sort((a, b) => a - b).map(n => shown[n]), shown[i]);
    },
    onOpen: () => { if (app.selection.length === 1) app.stage.toggle(); },
  });
  const node = el('section.library', { 'aria-label': 'Library' }, el('header', null, pick, more), search, list.node, message, alarms, status);
  const refill = () => scope.frame('thumbs', () => list.refresh());

  // While the list flies past, only show pictures already in memory.
  scope.on(list.node, 'scroll', () => {
    if (moving) scope.cancel(moving);
    moving = scope.after(90, () => { moving = 0; refill(); });
  }, { passive: true });

  // Each page of clips becomes one long text, so a search is a few scans instead of one per clip.
  let texts = [], indexed = 0;
  function index(items) {
    if (texts.length && (items[0] !== texts[0].clips[0] || items.length < indexed)) { texts = []; indexed = 0; }
    const clips = items.slice(indexed), starts = new Uint32Array(clips.length + 1);
    if (!clips.length) return;
    let at = 0;
    const words = clips.map((c, i) => { const w = fold([c.name, folderOf(c.path), c.note, ...c.tags, ...c.fields].join('\n')) + '\0'; at += w.length; starts[i + 1] = at; return w; });
    texts.push({ clips, starts, text: words.join('') }); indexed = items.length;
  }
  function matches(words) {
    const found = [], [first, ...others] = words.sort((a, b) => b.length - a.length);
    for (const { clips, starts, text } of texts) {
      let i = 0;
      for (let at = text.indexOf(first); at >= 0; at = text.indexOf(first, starts[i])) {
        while (starts[i + 1] <= at) i++;
        if (!others.length || others.every(w => { const n = text.slice(starts[i], starts[i + 1]); return n.includes(w); })) found.push(clips[i]);
        i++;
      }
    }
    return found;
  }
  function filter() {
    const words = fold(field.value).split(/\s+/).filter(Boolean), key = words.join(' ');
    if (key === last && lastBin === bin && order === app.items.length) return;
    let from = words.length ? matches(words) : app.items;
    heard = new Set(key.length > 2 ? app.said(field.value, !from.length) : []);
    if (heard.size) { from.forEach(c => heard.delete(c)); from = [...from, ...heard]; }
    shown = members ? from.filter(c => members.has(c.id)) : bin.id === 'all' ? from : from.filter(bin.test);
    last = key; lastBin = bin; order = app.items.length;
    show();
  }
  function show() {
    setText(total, state.loading || state.trouble ? '' : shown.length.toLocaleString());
    const at = shown.indexOf(app.clip), many = app.selection.length > 1;
    list.set(shown.length, at);
    if (many) { list.chosen = new Set(app.selection.map(c => shown.indexOf(c)).filter(i => i >= 0)); list.refresh(); }
    if (at < 0) list.node.scrollTop = 0;
    list.node.hidden = !shown.length; message.hidden = Boolean(shown.length);
    if (!shown.length) message.replaceChildren(...empty());
    if (field.value) setText(status, plural(shown.length, 'clip') + ' found');
  }
  function empty() {
    if (state.loading || (state.trouble && !app.items.length)) return [];
    if (!app.items.length) return [el('p', null, 'Clips you copy or add appear here.')];
    return [el('p', null, field.value ? `Nothing in ${bin.name} matches “${field.value}”.` : `${bin.name} is empty.`),
      field.value && el('p', null, 'Spoken words are found in clips transcribed since you opened this screen.'), field.value ? button('Clear search', () => { field.value = ''; filter(); field.focus(); }) : ''];
  }
  async function choose(next) {
    bin = next; members = null; setText(pick.firstChild, bin.name);
    if (bin.saved) {
      try {
        if (!known.has(bin.name)) known.set(bin.name, new Set((await app.pages(bin.name)).map(c => c.id)));
      } catch (error) { app.tell(error); choose(SMART[0]); return; }
      if (scope.ended || bin !== next) return;
      members = known.get(bin.name);
    }
    last = ''; lastBin = null; filter();
  }
  function binMenu() {
    openMenu(app, pick, [
      ...SMART.map(b => ({ label: b.name, checked: bin.id === b.id, count: b.id === 'all' ? app.items.length.toLocaleString() : app.items.filter(b.test).length.toLocaleString(), action: () => choose(b) })),
      ...(app.bins.length ? ['rule'] : []),
      ...app.bins.map(b => ({ label: b.name, checked: bin.id === 'bin:' + b.name, count: b.count?.toLocaleString(), action: () => choose({ id: 'bin:' + b.name, name: b.name, saved: true }) })),
    ], { label: 'Bins' });
  }
  function addMenu() {
    openMenu(app, more, [
      { label: 'Copy from card', hint: 'Copies and checks every file', action: () => app.open('copy') },
      { label: 'Add a folder', hint: 'The files stay where they are', action: () => app.addFolder() },
      { label: 'Import timeline', hint: 'From another editor', action: () => app.open('import') },
      'rule',
      { label: 'Look for moved files', hint: 'Checks that every file is still in its place', disabled: !app.items.length, action: () => app.verify(true) },
    ], { label: 'Add footage', align: 'right' });
  }
  app.on('alarms', () => {
    alarms.replaceChildren(...[...app.alarms.values()].map(a => el('div', null, el('p', null, a.text), button(a.action, a.run, { kind: 'solid' }))));
    app.keepFocus();
  });
  scope.on(field, 'input', filter);
  scope.on(field, 'keydown', e => {
    if (e.key === 'ArrowDown' || e.key === 'Enter') { e.preventDefault(); if (shown.length) { list.node.focus(); if (list.active < 0) list.pick(0); } }
    if (e.key === 'Escape' && field.value) { e.preventDefault(); e.stopPropagation(); field.value = ''; filter(); }
  });
  app.on('items', () => { if (!state.loading && indexed === app.items.length) { texts = []; indexed = 0; } index(app.items); known.clear(); order = -1; filter(); });
  app.on('library', () => { if (bin.id === 'attention') { last = ''; lastBin = null; filter(); } else list.refresh(); });
  /** Names, folders, tags or notes changed, so what can be searched did too. */
  app.on('described', () => { texts = []; indexed = 0; index(app.items); order = -1; filter(); });
  app.on('bins', () => { known.clear(); if (bin.saved) choose(bin); });
  return { node, find: () => { field.focus(); field.select(); }, focus: () => list.node.focus(), select: i => { if (shown[i]) list.pick(i); }, list, show };
}
