// What was said. Words are plain text; highlights are painted by the browser, so an hour of speech stays light.
import { el, button, icon, clock, setText, plural, fold } from './kit.js';
import * as shape from './adapters.js';

const NAMES = ['media-hit', 'media-found', 'media-word'];
const bare = word => fold(word).replaceAll('’', "'").replace(/[^\p{L}\p{N}']+/gu, ' ').trim();

/** Text to search, with the word each character belongs to. */
export function indexWords(words) {
  let text = ' ';
  const starts = new Uint32Array(words.length);
  words.forEach((w, i) => { starts[i] = text.length; text += bare(w.text) + ' '; });
  return { text, starts };
}
export function findWords(index, query) {
  const wanted = bare(query), hits = [];
  if (!wanted) return hits;
  const { text, starts } = index;
  const wordAt = at => { let low = 0, high = starts.length - 1; while (low < high) { const mid = (low + high + 1) >> 1; if (starts[mid] <= at) low = mid; else high = mid - 1; } return low; };
  for (let at = text.indexOf(wanted); at >= 0 && hits.length < 5000; at = text.indexOf(wanted, at + wanted.length)) {
    hits.push({ from: wordAt(at), to: wordAt(at + wanted.length - 1) + 1 });
  }
  return hits;
}

/** The bare form of an English word: walks, walked and walking are all walk. */
function stem(word) {
  const cut = word.replace(/(?<=...)ies$/, 'y').replace(/(?<=...)(ing|ed|es|ly)$|(?<=..[^s])s$/, '');
  return (/[aeiouy]/.test(cut) ? cut : word).replace(/([^aeiouls])\1$/, '$1').replace(/(?<=...)e$/, '');
}
/** Whether two words differ by at most `limit` typing slips: a letter changed, added, lost, or two swapped. */
function slips(a, b, limit) {
  if (Math.abs(a.length - b.length) > limit) return false;
  let older = [], old = Array.from({ length: b.length + 1 }, (_, j) => j);
  for (let i = 1; i <= a.length; i++) {
    const row = [i];
    for (let j = 1; j <= b.length; j++) {
      row[j] = Math.min(old[j - 1] + (a[i - 1] !== b[j - 1]), old[j] + 1, row[j - 1] + 1);
      if (i > 1 && j > 1 && a[i - 1] === b[j - 2] && a[i - 2] === b[j - 1]) row[j] = Math.min(row[j], older[j - 2] + 1);
    }
    if (Math.min(...row) > limit) return false;
    older = old; old = row;
  }
  return old[b.length] <= limit;
}
function near(wanted, word) {
  if (word === wanted || stem(word) === stem(wanted)) return true;
  if (/\p{N}/u.test(wanted) || wanted.length < 4 || word.length < 4 || (wanted.length < 6 && word[0] !== wanted[0])) return false;
  return slips(wanted, word, wanted.length < 8 ? 1 : 2);
}
/** Other forms and near spellings, in the same order as asked for. Only used when the exact words are not there. */
export function findNear(index, query) {
  const wanted = bare(query).split(' ').filter(Boolean), hits = [];
  if (!wanted.length) return hits;
  if (!index.tokens) {
    const tokens = [], owner = [], { text, starts } = index;
    starts.forEach((from, i) => { for (const t of text.slice(from, (starts[i + 1] ?? text.length) - 1).split(' ')) if (t) { tokens.push(t); owner.push(i); } });
    Object.assign(index, { tokens, owner, known: [...new Set(tokens)] });
  }
  const { tokens, owner, known } = index, fits = wanted.map(w => new Set(known.filter(t => near(w, t)))), whole = wanted.join('');
  for (let i = 0; i < tokens.length && hits.length < 5000; i++) {
    // "livestream" and "live stream" are the same words.
    const length = fits.every((set, k) => set.has(tokens[i + k])) ? wanted.length : wanted.length > 1 && tokens[i] === whole ? 1 : wanted.length === 1 && tokens[i] + tokens[i + 1] === whole ? 2 : 0;
    if (!length) continue;
    hits.push({ from: owner[i], to: owner[i + length - 1] + 1, near: true });
    i += length - 1;
  }
  return hits;
}
/** Exact words first. Close ones only when there are none. */
export const findSaid = (index, query) => { const hits = findWords(index, query); return hits.length ? hits : findNear(index, query); };

export function transcriptView(app) {
  const { scope, state } = app, paints = globalThis.CSS?.highlights;
  const field = el('input', { type: 'search', placeholder: 'Search what was said', 'aria-label': 'Search what was said', autocomplete: 'off', spellcheck: false });
  const count = el('span.count', { role: 'status' });
  const search = el('div.field', null, icon('search'), field, count);
  const body = el('div.words', { tabIndex: 0, role: 'group', 'aria-label': 'Transcript. Arrow keys move word by word.' });
  const make = button('Make captions', () => makeCaptions(), { kind: 'solid', title: 'Splits these words into captions you can edit' });
  const foot = el('footer', null, el('span.note'), make);
  const spoken = el('div.hidden', { 'aria-live': 'polite' });
  const holder = el('div.holder'), node = el('div.view', { hidden: true }, holder, search, body, foot, spoken);

  const indexOf = data => data.index ||= indexWords(data.words);
  /** Clips whose transcript is at hand and holds these words. `loose` also takes near spellings. */
  app.said = (query, loose) => {
    const ready = app.items.filter(c => app.known(c)?.transcript?.words.length), found = find => ready.filter(c => find(indexOf(app.known(c).transcript), query).length);
    const exact = found(findWords);
    return exact.length || !loose ? exact : found(findNear);
  };
  let words = null, blocks = [], index = null, at = -1, chosen = -1, touched = 0, drawn = null;

  const nodeOf = i => { let low = 0, high = blocks.length - 1; while (low < high) { const mid = (low + high + 1) >> 1; if (blocks[mid].from <= i) low = mid; else high = mid - 1; } return blocks[low]; };
  function range(from, to) {
    const a = nodeOf(from), b = nodeOf(to - 1), r = new Range();
    r.setStart(a.text, a.offsets[from - a.from]);
    r.setEnd(b.text, b.offsets[to - 1 - b.from] + words[to - 1].text.length);
    return r;
  }
  const paint = (name, ranges) => { if (!paints) return; if (ranges.length) { const h = new Highlight(...ranges); if (name !== NAMES[0]) h.priority = 1; paints.set(name, h); } else paints.delete(name); };

  function build() {
    const work = app.work, data = work?.transcript;
    const ready = Boolean(data?.words.length), working = app.busy(app.clip?.id, 'transcript');
    for (const n of [search, body, foot]) n.hidden = !ready;
    holder.hidden = ready;
    if (!ready) {
      drawn = null; words = null; blocks = []; NAMES.forEach(n => paint(n, []));
      holder.replaceChildren(app.blank({
        title: data ? 'No speech was found' : 'No transcript yet', kind: 'transcript', working,
        text: data ? [...data.warnings.filter(w => !/^no speech was found/i.test(w)), 'The recording may be music, or too quiet to follow.'].join(' ') : 'Turn speech into text you can search and click. It runs on this computer.',
        action: data ? 'Try again' : 'Transcribe', run: () => app.transcribe(app.clip),
      }));
      return;
    }
    make.disabled = false;
    setText(make.firstChild, work.captions?.length ? 'Remake captions' : 'Make captions');
    if (drawn === data) return;
    drawn = data; words = data.words; at = chosen = -1;
    index = indexOf(data);
    blocks = data.paragraphs.map(p => {
      const offsets = []; let text = '';
      for (let i = p.from; i < p.to; i++) { offsets.push(text.length); text += words[i].text + (i + 1 < p.to ? ' ' : ''); }
      const run = document.createTextNode(text);
      const time = el('span.time', { 'aria-hidden': 'true' }, clock(p.start));
      return { from: p.from, to: p.to, offsets, text: run, node: el('p', null, time, p.speaker && el('b', null, p.speaker), el('span.said', null, run)) };
    });
    body.replaceChildren(...blocks.map(b => b.node));
    body.scrollTop = 0;
    setText(foot.firstChild, (app.work.transcript.warnings?.[0] || plural(words.length, 'word')));
    field.value = app.work.query || '';
    look(false);
  }

  function look(jump) {
    const hits = findSaid(index, field.value);
    app.work.query = field.value; app.work.hits = hits; chosen = -1;
    const some = Boolean(field.value.trim());
    setText(count, some ? (hits.length ? (hits[0].near ? hits.length.toLocaleString() + ' close' : plural(hits.length, 'match', 'matches')) : 'No match') : '');
    count.title = hits[0]?.near ? 'These exact words were not said. Showing other forms and near spellings.' : '';
    paint(NAMES[0], hits.slice(0, 1500).map(h => range(h.from, h.to)));
    paint(NAMES[1], []);
    app.emit('hits');
    if (jump && hits.length) go(0);
  }
  function go(to) {
    const { hits } = app.work;
    if (!hits?.length) return;
    chosen = (to + hits.length) % hits.length;
    const hit = hits[chosen];
    setText(count, `${chosen + 1} of ${hits.length.toLocaleString()}`);
    paint(NAMES[1], [range(hit.from, hit.to)]);
    show(hit.from, true); app.seek(words[hit.from].start);
  }
  function show(i, always) {
    const block = nodeOf(i);
    if (!always && performance.now() - touched < 2500) return;
    const r = range(i, i + 1).getBoundingClientRect(), box = body.getBoundingClientRect();
    if (!r.height || r.top < box.top + 24 || r.bottom > box.bottom - 24) {
      block.node.scrollIntoView({ block: 'nearest' });
      const again = range(i, i + 1).getBoundingClientRect();
      if (again.top < box.top + 24 || again.bottom > box.bottom - 24) body.scrollTop += again.top - box.top - box.height / 3;
    }
  }
  function follow() {
    if (!words || node.hidden) return;
    let low = 0, high = words.length;
    while (low < high) { const mid = (low + high) >> 1; if (words[mid].start <= state.time + .02) low = mid + 1; else high = mid; }
    const next = low - 1;
    if (next === at) return;
    at = next;
    paint(NAMES[2], at < 0 ? [] : [range(at, at + 1)]);
    if (at >= 0 && state.playing) show(at, false);
  }
  function makeCaptions() {
    app.view('captions');
    app.makeCaptions(app.clip);
  }

  scope.on(field, 'input', () => look(false));
  scope.on(field, 'keydown', e => {
    if (e.key === 'Enter') { e.preventDefault(); go(chosen < 0 ? 0 : chosen + (e.shiftKey ? -1 : 1)); }
    else if (e.key === 'Escape' && field.value) { e.preventDefault(); e.stopPropagation(); field.value = ''; look(false); }
  });
  scope.on(body, 'click', e => {
    if (String(getSelection())) return;
    const spot = document.caretPositionFromPoint ? document.caretPositionFromPoint(e.clientX, e.clientY) : document.caretRangeFromPoint?.(e.clientX, e.clientY);
    const inside = spot?.offsetNode || spot?.startContainer, offset = spot?.offset ?? spot?.startOffset;
    const block = blocks.find(b => b.text === inside) || blocks.find(b => b.node.contains(e.target));
    if (!block) return;
    let i = 0;
    if (block.text === inside) while (i + 1 < block.offsets.length && block.offsets[i + 1] <= offset) i++;
    app.seek(words[block.from + i].start);
  });
  scope.on(body, 'wheel', () => { touched = performance.now(); }, { passive: true });
  scope.on(body, 'keydown', e => {
    if (e.ctrlKey || e.altKey || e.metaKey) return;
    const here = Math.max(0, at), block = blocks.indexOf(nodeOf(here));
    const to = { ArrowRight: at + 1, ArrowLeft: at - 1, ArrowDown: blocks[block + 1]?.from, ArrowUp: here > blocks[block].from ? blocks[block].from : blocks[block - 1]?.from, Home: 0, End: words.length - 1 }[e.key];
    if (e.key === 'Enter') { app.seek(words[here].start); e.preventDefault(); return; }
    if (to === undefined) return;
    e.preventDefault();
    if (!words[to]) return;
    app.seek(words[to].start); show(to, true); setText(spoken, words[to].text);
  });
  app.on('clip', build); app.on('marks', build); app.on('job', build);
  app.on('time', follow);
  scope.onEnd(() => NAMES.forEach(n => paints?.delete(n)));
  return { node, focus: () => (body.hidden ? holder.querySelector('button') : body)?.focus(), find: () => { if (!search.hidden) { field.focus(); field.select(); } } };
}
