// Caption text and timing, with warnings a viewer would agree with.
import { el, button, clock, readClock, clamp, setText, plural, List, openMenu } from './kit.js';
import * as shape from './adapters.js';

const LINE = 42, FAST = 20, SHORT = .8, LONG = 7;

/** Break into lines. Typed line breaks win; otherwise two lines of similar length. */
export function wrap(text) {
  if (text.includes('\n')) return text.split('\n').map(l => l.trim()).filter(Boolean);
  const all = text.trim();
  if (all.length <= LINE) return all ? [all] : [];
  if (all.length <= LINE * 2) {
    let best = -1;
    for (let at = all.indexOf(' '); at > 0; at = all.indexOf(' ', at + 1)) {
      if (Math.max(at, all.length - at - 1) <= LINE && (best < 0 || Math.abs(at - all.length / 2) < Math.abs(best - all.length / 2))) best = at;
    }
    if (best > 0) return [all.slice(0, best), all.slice(best + 1)];
  }
  const lines = [];
  for (const word of all.split(/\s+/)) {
    if (lines.length && (lines.at(-1) + ' ' + word).length <= LINE) lines[lines.length - 1] += ' ' + word;
    else lines.push(word);
  }
  return lines;
}

export function warnings(cue, next) {
  const lines = wrap(cue.text), length = cue.end - cue.start, speed = cue.text.replace(/\n/g, '').length / (Math.max(length, 0) + .04), found = [];
  if (next && next.start < cue.end - .001) found.push('It overlaps the next caption.');
  if (!lines.length) found.push('This caption is empty.');
  if (lines.length > 2) found.push(`This takes ${lines.length} lines. Keep it to two.`);
  if (lines.some(l => l.length > LINE)) found.push(`A line is longer than ${LINE} characters.`);
  if (length < SHORT) found.push(`On screen for ${length.toFixed(1)} s. Give it at least ${SHORT} s.`);
  else if (speed > FAST) found.push(`Too fast to read: ${Math.round(speed)} characters a second. Aim for ${FAST}.`);
  if (length > LONG) found.push(`On screen for ${length.toFixed(1)} s. Split it.`);
  return found;
}
export const judge = cues => cues.map((c, i) => { const w = warnings(c, cues[i + 1]); return w.join() === (c.warnings || []).join() && c.warnings ? c : { ...c, warnings: w }; });

/** The ruler and the playhead look captions up by time, so they always stay in time order. */
export const ordered = cues => judge(cues.toSorted((a, b) => a.start - b.start));

export function captionView(app) {
  const { scope, state } = app;
  const summary = el('span.note'), save = button('Save as', () => saveMenu(), { kind: 'solid' });
  save.setAttribute('aria-haspopup', 'menu');
  const undo = app.undoButton();
  const list = new List(scope, {
    label: 'Captions', rowHeight: 66,
    make: () => { const row = el('div.cue', null, el('span.time'), el('span.warn'), el('span.text')); return row; },
    fill: (row, i) => {
      const cue = app.work.captions[i], [time, warn, text] = row.children;
      setText(time, clock(cue.start, 1)); setText(text, wrap(cue.text).join('\n') || 'Empty');
      setText(warn, cue.warnings[0]?.split(/[.:] /)[0].replace(/\.$/, '') || '');
    },
    onPick: i => { state.cue = app.work.captions[i]; app.seek(state.cue.start); app.emit('picked'); editor(); },
    onOpen: () => text.focus(),
    onKey: e => { if (e.key === 'Delete') { remove(); return true; } },
  });
  const text = el('textarea', { rows: 2, 'aria-label': 'Caption text', spellcheck: true });
  const start = el('input', { type: 'text', inputMode: 'decimal', 'aria-label': 'Start', title: 'Start' }), end = el('input', { type: 'text', inputMode: 'decimal', 'aria-label': 'End', title: 'End' });
  const advice = el('p.advice', { role: 'status' });
  const edit = el('div.editor', null, text,
    el('div.times', null, start, 'to', end, el('span.gap'),
      button('Split', () => split(), { title: 'Split at the playhead' }), button('Delete', () => remove())), advice);
  const foot = el('footer', null, summary, undo, save);
  const holder = el('div.holder'), node = el('div.view', { hidden: true }, holder, list.node, edit, foot);
  let shownCues = null, before = null;

  const at = () => app.work.captions.indexOf(state.cue);
  function build() {
    const cues = app.work?.captions, ready = Boolean(cues?.length);
    for (const n of [list.node, edit, foot]) n.hidden = !ready;
    holder.hidden = ready;
    if (!ready) {
      shownCues = null; state.cue = null;
      const has = app.work?.transcript?.words.length;
      holder.replaceChildren(app.blank({
        title: 'No captions yet', text: has ? 'Start from the transcript, then fix the text and timing.' : 'Captions start from a transcript.', kind: 'captions', working: app.busy(app.clip?.id, 'captions'),
        action: has ? 'Make captions' : 'Go to transcript', run: () => has ? app.makeCaptions(app.clip) : app.view('transcript'),
      }), app.step(app.work?.past, 'captions') || app.step(app.work?.future, 'captions') ? undo : '');
      return;
    }
    if (!foot.contains(undo)) summary.after(undo);
    if (shownCues === cues) return;
    shownCues = cues;
    if (!cues.includes(state.cue)) state.cue = cues.findLast(c => c.start <= state.time + .001) || cues[0];
    setText(summary, plural(cues.length, 'caption'));
    list.set(cues.length, at());
    if (at() >= 0) list.reveal(at());
    editor();
  }
  function editor() {
    const cue = state.cue;
    if (!cue) return;
    // While someone types, the box already holds the caption's text. It only differs when the caption was replaced.
    if (text.value !== cue.text) text.value = cue.text;
    if (document.activeElement !== start) start.value = clock(cue.start, 2);
    if (document.activeElement !== end) end.value = clock(cue.end, 2);
    setText(advice, cue.warnings[0] || `${wrap(cue.text).length} ${wrap(cue.text).length === 1 ? 'line' : 'lines'}, ${Math.round(cue.text.length / (cue.end - cue.start + .04))} characters a second`);
    advice.classList.toggle('wrong', cue.warnings.length > 0);
  }
  /** Replace the chosen caption. Typing is one step in the history, not one per letter. */
  function change(values, { typing } = {}) {
    const i = at();
    if (i < 0) return;
    const cues = app.work.captions.slice(), next = { ...state.cue, ...values, warnings: undefined };
    cues[i] = next;
    if (!typing) cues.sort((a, b) => a.start - b.start);
    const judged = judge(cues);
    state.cue = judged[cues.indexOf(next)];
    if (typing) { before ||= { work: app.work, from: app.work.captions }; app.showCaptions(judged); }
    else app.setCaptions(judged, 'edit caption');
  }
  /** Typing belongs to the clip it was typed in, even when another clip is open by now. */
  const settle = () => { if (before) { const { work, from } = before; before = null; app.record('captions', 'edit caption', from, work.captions, work); } };
  function timing(input, key) {
    const value = readClock(input.value), cue = state.cue;
    if (!cue || (Number.isFinite(value) && Math.abs(value - cue[key]) < .006)) { editor(); return; }
    const wrong = !Number.isFinite(value) ? 'Use minutes and seconds, like 1:02.50.' : key === 'start' && value >= cue.end ? 'The start must come before the end.' : key === 'end' && value <= cue.start ? 'The end must come after the start.' : app.work.duration && value > app.work.duration ? 'This is past the end of the clip.' : '';
    input.setAttribute('aria-invalid', String(Boolean(wrong)));
    if (wrong) { setText(advice, wrong); advice.classList.add('wrong'); return; }
    change({ [key]: value });
  }
  function split() {
    const cue = state.cue, i = at(), t = state.time;
    if (i < 0) return;
    const parts = cue.text.replace(/\s+/g, ' ').split(' ');
    if (t <= cue.start + .1 || t >= cue.end - .1 || parts.length < 2) { app.api.onNotice('Move the playhead inside this caption to split it.'); return; }
    // Use the spoken words when they are known, otherwise share the text by time.
    const spoken = app.work.transcript?.words.filter(w => w.start >= cue.start - .01 && w.start < t).length;
    const cut = clamp(spoken || Math.round(parts.length * (t - cue.start) / (cue.end - cue.start)), 1, parts.length - 1);
    const cues = app.work.captions.slice();
    cues.splice(i, 1, { start: cue.start, end: t, text: parts.slice(0, cut).join(' ') }, { start: t, end: cue.end, text: parts.slice(cut).join(' ') });
    state.cue = null; app.setCaptions(cues, 'split caption');
  }
  function remove() {
    const i = at();
    if (i < 0) return;
    const cues = app.work.captions.toSpliced(i, 1);
    const judged = judge(cues); state.cue = judged[Math.min(i, judged.length - 1)] || null;
    app.setCaptions(judged, 'delete caption');
  }
  function saveMenu() {
    const { path, video } = app.clip, cues = app.work.captions.filter(c => c.text.trim()), empty = app.work.captions.length - cues.length;
    if (!cues.length) { app.api.onNotice('Every caption is empty, so there is nothing to save.'); return; }
    const without = empty ? ` ${plural(empty, 'empty caption was', 'empty captions were')} left out.` : '';
    const go = (preset, settings) => app.job({ clip: app.clip, kind: 'save', label: 'Saving captions', preset, settings }).then(result => {
      const { name, lost } = shape.saved(result);
      app.api.onNotice(`Saved as ${name || 'a new file'}.${without}${lost.length ? ' ' + lost[0] : ''}`);
    }).catch(app.tell);
    const write = format => go(shape.PRESET.saveCaptions, shape.captionSettings(cues, format));
    openMenu(app, save, [
      { label: 'SubRip', hint: '.srt, for YouTube and most players', action: () => write('srt') },
      { label: 'WebVTT', hint: '.vtt, for web pages', action: () => write('vtt') },
      ...(video ? [{ label: 'Onto the picture', hint: 'Makes a new video. The original is not changed.', action: () => go(shape.PRESET.burnCaptions, shape.burnSettings(path, cues)) }] : []),
    ], { label: 'Save captions as', align: 'right' });
  }
  scope.on(text, 'input', () => change({ text: text.value }, { typing: true }));
  scope.on(text, 'blur', settle);
  scope.on(text, 'keydown', e => { if (e.key === 'Escape') { e.stopPropagation(); list.node.focus(); } });
  for (const [input, key] of [[start, 'start'], [end, 'end']]) {
    scope.on(input, 'change', () => timing(input, key));
    scope.on(input, 'keydown', e => {
      const way = { ArrowUp: 1, ArrowDown: -1 }[e.key];
      if (e.key === 'Enter') { e.preventDefault(); timing(input, key); }
      if (!way) return;
      e.preventDefault();
      const v = readClock(input.value), step = e.shiftKey ? .5 : 1 / (app.clip.fps || 25);
      if (Number.isFinite(v)) { input.value = clock(Math.max(0, v + way * step), 2); timing(input, key); }
    });
  }
  app.on('clip', () => { settle(); state.cue = null; build(); }); app.on('marks', build); app.on('job', build);
  app.on('pick-cue', () => { const i = at(); if (i >= 0) { list.pick(i, { quiet: true }); editor(); } });
  return { node, settle, focus: () => (list.node.hidden ? holder.querySelector('button') : list.node)?.focus() };
}
