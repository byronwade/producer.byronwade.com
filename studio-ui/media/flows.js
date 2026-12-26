// Work that concerns more than one clip: copying a card, syncing cameras, and timelines.
import { el, button, clock, setText, plural, size, baseName, fold, List } from './kit.js';
import * as shape from './adapters.js';

export function flows(app) {
  const { scope, api } = app;
  const title = el('h2', { tabIndex: -1 }), about = el('p'), actions = el('div.actions');
  const body = el('div.flow-body');
  const node = el('section.flow', { hidden: true }, el('header.clip-head', null, el('div.title', null, title, about), actions), body);
  let ticket = 0, part = null;

  const heading = (name, text, ...buttons) => { setText(title, name); setText(about, text || ''); actions.replaceChildren(...buttons.filter(Boolean)); app.keepFocus(); };
  const close = (label = 'Close') => button(label, () => app.open(null));
  const last = {}, tasks = new Map();

  /** A long result list belongs to one screen and is cleaned up with it. */
  function rows(items, label, make, fill, rowHeight = 46) {
    const list = new List(part, { label, rowHeight, make, fill });
    list.set(items.length, -1);
    return list.node;
  }
  const running = (words, note, stop) => el('div.message.running', null, el('div.busy', { role: 'progressbar', 'aria-label': words }, el('i')), el('h3', null, words), el('p.progress'), el('p', null, note), button('Stop', stop));
  const progress = value => {
    const line = body.querySelector('.progress'), bar = body.querySelector('.busy');
    if (!line || !value) return;
    setText(line, value.text);
    if (value.part !== null) { bar.classList.add('known'); bar.firstChild.style.transform = `scaleX(${value.part})`; bar.setAttribute('aria-valuenow', Math.round(value.part * 100)); }
  };

  /**
   * Run a job on this screen. Leaving the screen does not stop it. `away` is told how it ended when nobody is
   * looking, with either a result or an error, so no ending is ever silent.
   */
  async function run(options, words, note, away) {
    const task = {
      ticket: ++ticket, value: null, control: new AbortController(),
      draw() { actions.replaceChildren(); body.replaceChildren(running(words, note, () => task.control.abort())); progress(task.value); },
    };
    const here = () => task.ticket === ticket && !scope.ended;
    tasks.set(options.kind, task); task.draw();
    try {
      const result = await app.job({ ...options, control: task.control, shown: here, progress: v => { task.value = v; if (here()) progress(v); } });
      if (here()) return result;
      if (!scope.ended) away(result);
    } catch (error) {
      if (here()) throw error;
      if (!scope.ended && error?.name !== 'AbortError') away(null, shape.problem(error));
    } finally { if (tasks.get(options.kind) === task) tasks.delete(options.kind); }
    return undefined;
  }
  const failed = (words, error, again) => body.replaceChildren(el('div.message', { role: 'alert' }, el('h3', null, words), el('p', null, shape.problem(error)), again));

  // Copy from card
  function copy() {
    const task = tasks.get('copy');
    if (task) { heading('Copy from card', last.from.join(', ')); task.ticket = ticket; task.draw(); return; }
    if (last.error) { uncopied(last.error); return; }
    if (last.report) { copied(last.report); return; }
    heading('Copy from card', '', close());
    const from = last.from || [], to = last.to || '';
    const choice = (label, value, hint, pick) => el('div.choose', null, el('span.label', null, label), el('span.path' + (value ? '' : '.unset'), { title: value }, value || hint), button(value ? 'Change' : 'Choose', pick, { kind: 'solid' }));
    const start = button('Copy and check', () => copyNow(), { kind: 'commit', disabled: !(from.length && to) });
    body.replaceChildren(el('div.form', null,
      choice('Card or folder', from.join(', '), 'Where the footage is now', async () => { const p = await app.pick({ kind: 'folder', title: 'Choose a card or folder', multiple: true }); if (p) { last.from = [p].flat(); copy(); } }),
      choice('Copy to', to, 'A folder on a drive with enough room', async () => { const p = await app.pick({ kind: 'folder', title: 'Choose where to copy' }); if (p) { last.to = p; copy(); } }),
      el('ul.promises', null, el('li', null, 'The card is only read. Nothing on it is changed or deleted.'), el('li', null, 'Each copy is read back and compared with its original.'),
        el('li', null, 'A file that already exists is never replaced.'), el('li', null, 'If a copy is interrupted, run it again and it carries on.')),
      start));
  }
  /** Told apart from a screen that is simply closed: files that were not copied stay on record until someone acts. */
  const settled = (report, error) => {
    last.report = report || null; last.error = error || '';
    const bad = error ? 1 : report ? report.conflicts + report.failed : 0;
    app.alarm('copy', bad && { text: error ? 'The card copy did not finish. ' + error : `${plural(bad, 'file was', 'files were')} not copied from the card.`, action: 'See the copy', run: () => app.open('copy') });
  };
  const uncopied = error => { heading('Copy from card', '', close()); failed('The copy did not finish', error, el('div.pair', null, button('Copy again', () => copyNow(), { kind: 'commit' }), button('Change folders', anew))); };
  const anew = () => { settled(); copy(); };
  const tally = r => { const safe = r.copied + r.there, all = safe + r.conflicts + r.failed; return !all ? 'There was nothing to copy' : safe < all ? `${safe} of ${plural(all, 'file')} ${all === 1 ? 'is' : 'are'} copied and checked` : all === 1 ? 'The file is copied and checked' : `All ${all.toLocaleString()} files are copied and checked`; };
  async function copyNow() {
    settled();
    heading('Copy from card', last.from.join(', '));
    try {
      const result = await run({ kind: 'copy', label: 'Copying', preset: shape.PRESET.copy, settings: shape.copySettings(last.from, last.to) }, 'Copying and checking', 'If you stop now, finished files stay and part-copied files carry on next time.', (done, error) => {
        const r = done && shape.copy(done), lost = r?.rows.find(x => x.state === 'failed' || x.state === 'conflict');
        settled(r, error);
        api.onNotice(error ? 'The card copy did not finish. ' + error : tally(r) + '.' + (lost ? ` ${lost.file} was not copied: ${lost.note}` : ''));
      });
      if (result) { const r = shape.copy(result); settled(r); copied(r); }
    } catch (error) { if (error?.name !== 'AbortError') settled(null, shape.problem(error)); uncopied(error); }
  }
  function copied(r) {
    const safe = r.copied + r.there, bad = r.conflicts + r.failed;
    if (!bad) last.report = null;
    heading(tally(r),
      [r.destination, size(r.bytes)].filter(Boolean).join(', '), bad > 0 && button('Try again', () => copyNow(), { title: 'Copies only the files that are not there yet' }), bad > 0 && button('New copy', anew, { title: 'Copy another card' }),
      safe > 0 && button('Show in library', () => app.scan([r.destination]), { kind: 'commit' }), close());
    const facts = [
      r.conflicts && plural(r.conflicts, 'name was', 'names were') + ' already taken by a different file. The existing file was left as it is.',
      r.failed && plural(r.failed, 'file') + ' could not be copied.',
      r.there && plural(r.there, 'file was', 'files were') + ' already there and identical.',
      r.resumed && plural(r.resumed, 'file') + ' carried on from an earlier copy.',
      r.twins && plural(r.twins, 'file has', 'files have') + ' the same contents as another. Both were copied.',
      r.skipped && plural(r.skipped, 'link was', 'links were') + ' skipped.',
    ].filter(Boolean);
    const words = { conflict: 'Not copied', failed: 'Not copied', skipped: 'Skipped', there: 'Already there', copied: 'Checked' };
    body.replaceChildren(el('ul.facts', null, facts.map(f => el('li', null, f))),
      rows(r.rows, 'Files', () => el('div.result', null, el('span.what'), el('span.name'), el('small'), el('span.side')), (row, i) => {
        const f = r.rows[i], [what, name, note, side] = row.children;
        setText(what, words[f.state]); what.classList.toggle('wrong', f.state === 'conflict' || f.state === 'failed');
        setText(name, f.file); row.title = f.source + (f.hash ? '\nSHA-256 ' + f.hash : '');
        setText(note, f.note || (f.twin ? 'Same contents as ' + baseName(f.twin) : f.resumed && f.bytes ? `Carried on from ${Math.round(f.resumed / f.bytes * 100)}%` : ''));
        setText(side, size(f.bytes));
      }));
  }

  // Several clips
  function many(clips) {
    heading(plural(clips.length, 'clip') + ' selected', clock(clips.reduce((t, c) => t + (c.duration || 0), 0)) + ' in total');
    const usable = clips.filter(c => !c.missing && !c.still), films = usable.filter(c => c.video), sound = usable.filter(c => c.tracks !== 0);
    const strip = el('div.strip', { 'aria-hidden': 'true' }, films.slice(0, 5).map(c => {
      const thumb = el('div.thumb'); Promise.resolve(api.mediaUrl(c.path, { kind: 'thumb', time: c.thumb ?? 1 })).then(u => u && thumb.append(el('img', { src: u, alt: '' }))).catch(() => {}); return thumb;
    }));
    const offer = (name, text, label, action, disabled) => el('li', null, el('div', null, el('h3', null, name), el('p', null, text)), button(label, action, { kind: 'solid', disabled }));
    const bin = el('input', { type: 'text', placeholder: 'Bin name', 'aria-label': 'Bin name', maxLength: 80 }), names = el('datalist', { id: 'media-bins' }, app.bins.map(b => el('option', { value: b.name })));
    bin.setAttribute('list', 'media-bins');
    const put = button('Add', async () => {
      const name = bin.value.trim();
      if (!name) { bin.focus(); return; }
      try { await app.job({ kind: 'bin', label: 'Saving the bin', preset: shape.PRESET.editLibrary, settings: shape.binSettings(clips, name) }); await app.refreshBins(); api.onNotice(`${plural(clips.length, 'clip')} added to ${name}.`); bin.value = ''; } catch (error) { app.tell(error); }
    }, { kind: 'solid' });
    body.replaceChildren(strip, el('ul.offers', null,
      offer('Sync cameras', sound.length < 2 ? 'Choose at least two clips with sound.' : 'Lines clips up by their sound. The files are not changed.', 'Sync', () => app.open('sync', sound), sound.length < 2),
      offer('Prepare', 'Checks quality, finds shots and writes a transcript for each clip.', 'Prepare', () => app.prepare(usable), !usable.length),
      offer('Make proxies', 'Copies that play smoothly. Exports still use the originals.', 'Make', () => proxies(films), !films.length),
      offer('Tags, rating and note', 'Added to every selected clip. The files are not changed.', 'Edit', () => app.open('details', clips)),
      el('li', null, el('div', null, el('h3', null, 'Put in a bin'), el('p', null, 'Files stay where they are. A new name makes a new bin.')), bin, names, put),
      ...app.tools.many.map(t => { const fit = usable.filter(c => !t.fits || t.fits(c)); return offer(t.name, t.many.hint || t.hint, t.many.action || 'Start', () => t.many.run(fit), !fit.length); }),
      offer('Export timeline', 'Sends these clips in this order to another editor.', 'Export', () => app.open('export', usable), !usable.length)));
  }
  async function proxies(clips) {
    let made = 0;
    for (const c of clips) {
      try { c.proxy = shape.proxy(await app.job({ clip: c, kind: 'proxy', label: 'Making a proxy', preset: shape.PRESET.proxy, settings: shape.proxySettings(c.path) })); if (c.proxy) made++; } catch (error) { if (error?.name === 'AbortError' || scope.ended) break; }
      app.emit('library');
    }
    if (!scope.ended) api.onNotice(made === clips.length ? plural(made, 'proxy', 'proxies') + ' made.' : `${made} of ${plural(clips.length, 'proxy', 'proxies')} made.`);
  }

  // Tags, rating and note
  function details(clips) {
    const one = clips.length === 1 ? clips[0] : null, id = clips.map(c => c.id).join(), same = get => clips.every(c => get(c) === get(clips[0])) ? get(clips[0]) : null;
    const shared = clips[0].tags.filter(t => clips.every(c => c.tags.some(x => fold(x) === fold(t))));
    // Words that were not saved are still here when the same clips are opened again.
    const draft = last.draft?.id === id ? last.draft : last.draft = { id, tags: shared.slice(), typed: '', rating: null, note: null };
    heading(one ? 'Details' : `Details of ${plural(clips.length, 'clip')}`, one ? one.name : 'What you change here is changed for all of them', one ? close() : button('Back', () => app.open('many', clips)));
    const chips = el('div.tag-chips'), known = [...new Set(app.items.flatMap(c => c.tags))].slice(0, 500);
    const field = el('input', { type: 'text', id: 'media-tag', placeholder: 'Add a tag', 'aria-label': 'Add a tag', maxLength: 200, value: draft.typed });
    field.setAttribute('list', 'media-tags');
    const put = () => { for (const t of field.value.split(',').map(x => x.trim()).filter(Boolean)) if (!draft.tags.some(x => fold(x) === fold(t))) draft.tags.push(t); field.value = draft.typed = ''; };
    const draw = () => chips.replaceChildren(...draft.tags.map(t => button(t, () => { draft.tags = draft.tags.filter(x => x !== t); draw(); field.focus(); }, { glyph: 'close', kind: 'solid', title: `Remove ${t}` })));
    field.oninput = () => { draft.typed = field.value; };
    field.onkeydown = e => { if (e.key === 'Enter' && field.value.trim()) { e.preventDefault(); put(); draw(); } };
    draw();
    const stars = same(c => c.rating ?? 0), now = draft.rating ?? stars;
    const rating = el('select', { 'aria-label': 'Rating' }, now === null && el('option', { value: '', selected: true }, 'Different ratings'), ['Not rated', '1 of 5', '2 of 5', '3 of 5', '4 of 5', '5 of 5'].map((name, i) => el('option', { value: i, selected: i === now }, name)));
    rating.onchange = () => { draft.rating = rating.value === '' ? null : Number(rating.value); };
    const held = same(c => c.note), note = el('textarea', { rows: 4, 'aria-label': 'Note', maxLength: 20000, value: draft.note ?? held ?? '', placeholder: held === null ? 'These clips have different notes. Writing here replaces them.' : 'What to remember about this' });
    note.oninput = () => { draft.note = note.value; };
    const said = el('p', { role: 'status' });
    const save = button('Save', async () => {
      put(); draw();
      const has = (all, t) => all.some(x => fold(x) === fold(t));
      const change = { add: draft.tags.filter(t => !has(shared, t)), remove: shared.filter(t => !has(draft.tags, t)), ...(draft.rating !== null && draft.rating !== stars && { rating: draft.rating }), ...(draft.note !== null && draft.note !== held && { note: draft.note }) };
      const settings = shape.detailSettings(clips, change), mine = ticket;
      if (settings.changes.length) {
        save.disabled = true;
        try { await app.job({ kind: 'details', label: 'Saving details', preset: shape.PRESET.editLibrary, settings }); }
        catch (error) { save.disabled = false; if (error?.name !== 'AbortError') { said.className = 'wrong'; setText(said, 'Not saved. ' + shape.problem(error)); if (mine !== ticket) app.tell(error); } return; }
        for (const c of clips) {
          c.tags = [...c.tags.filter(t => !has(change.remove, t)), ...change.add.filter(t => !has(c.tags, t))];
          if ('rating' in change) c.rating = change.rating;
          if ('note' in change) c.note = change.note;
        }
        app.emit('described');
      }
      if (last.draft === draft) last.draft = null;
      if (scope.ended) return;
      api.onNotice(settings.changes.length ? `Saved for ${plural(clips.length, 'clip')}.` : 'Nothing was changed.');
      if (mine === ticket) app.open(one ? null : 'many', one ? undefined : clips);
    }, { kind: 'commit' });
    const line = (name, ...parts) => el('div.choose', null, el('span.label', null, name), el('div.value', null, ...parts));
    body.replaceChildren(el('div.form.details', null, line(one ? 'Tags' : 'Tags on all', chips, field, el('datalist', { id: 'media-tags' }, known.map(t => el('option', { value: t })))), line('Rating', rating), line('Note', note), el('p', null, 'Saved in the library and found by search. The files are not changed.'), save, said));
  }

  // Sync
  const pair = clips => clips.map(c => c.id).sort().join();
  function sync(clips, again) {
    if (!again && last.sync?.id === pair(clips)) { synced(clips, last.sync.reference, last.sync.report); return; }
    const guess = last.reference && clips.includes(last.reference) ? last.reference : clips.find(c => !c.video) || clips[0];
    last.reference = guess;
    const reference = el('select', { 'aria-label': 'Line up to' }, clips.map((c, i) => el('option', { value: i, selected: c === guess }, c.name)));
    reference.onchange = () => { last.reference = clips[reference.value]; };
    heading('Sync cameras', plural(clips.length, 'clip'), button('Back', () => app.open('many', clips)));
    body.replaceChildren(el('div.form', null, el('label.choose', null, el('span.label', null, 'Line up to'), reference),
      el('p', null, 'Choose the recording with the best sound, usually the separate recorder. The other clips are matched to it. No file is changed.'),
      button('Sync', () => syncNow(clips), { kind: 'commit' })));
  }
  async function syncNow(clips) {
    const reference = last.reference, read = result => { const report = shape.sync(result, new Map(clips.map(c => [c.path, c.duration]))); last.sync = { id: pair(clips), reference, report }; return report; };
    last.sync = null;
    heading('Sync cameras', 'Lining up to ' + reference.name);
    try {
      const result = await run({ kind: 'sync', label: 'Syncing', preset: shape.PRESET.sync, settings: shape.syncSettings(reference.path, clips.filter(c => c !== reference).map(c => c.path)) }, 'Listening for a match', 'Long recordings take longer. No file is changed.', (done, error) => {
        const good = done && read(done).rows.filter(x => x.offset !== null).length;
        api.onNotice(error ? 'The clips could not be lined up. ' + error : `${good} of ${plural(clips.length - 1, 'clip')} lined up to ${reference.name}. Select the same clips and choose Sync to see them.`);
      });
      if (result) synced(clips, reference, read(result));
    } catch (error) { heading('Sync cameras', '', button('Back', () => app.open('many', clips))); failed('The clips could not be lined up', error, button('Try again', () => syncNow(clips), { kind: 'commit' })); }
  }
  function synced(clips, reference, r) {
    const good = r.rows.filter(x => x.offset !== null), unsure = good.filter(x => x.sure !== null && x.sure < .6).length;
    heading(good.length === r.rows.length ? `${plural(good.length, 'clip')} lined up` : `${good.length} of ${r.rows.length} clips lined up`, 'To ' + reference.name + (unsure ? `. Check ${plural(unsure, 'unsure match', 'unsure matches')} before you use them.` : ''),
      button('Change', () => app.open('sync', clips, true)), good.length > 0 && button('Export timeline', () => app.open('export', clips, new Map([[reference.path, 0], ...good.map(x => [x.file, x.offset])])), { kind: 'commit' }), close());
    const long = reference.duration || Math.max(1, ...good.map(x => (x.offset || 0) + (x.duration || 0)));
    const start = Math.min(0, ...good.map(x => x.offset)), end = Math.max(long, ...good.map(x => x.offset + (x.duration || 0))), span = end - start || 1;
    const bar = (at, length, kind) => el('div.span', null, el('i' + kind, { style: `left:${(at - start) / span * 100}%;width:${Math.max(.6, length / span * 100)}%` }));
    const signed = v => (v < 0 ? '−' : '+') + clock(Math.abs(v), 2);
    body.replaceChildren(el('div.lanes', { role: 'list', tabIndex: 0, 'aria-label': 'Clips lined up' },
      el('div.lane', { role: 'listitem' }, el('span.name', { title: reference.path }, reference.name), bar(0, long, '.main'), el('span.side', null, 'Reference')),
      r.rows.map(x => {
        const notes = x.offset === null ? [x.error] : [
          x.sure !== null && x.sure < .6 && 'Not sure about this match. Listen before you use it',
          x.drift && Math.abs(x.drift) >= 1 && `Its clock ${x.drift > 0 ? 'gains' : 'loses'} ${(Math.abs(x.drift) * 3.6).toFixed(0)} ms an hour`,
          x.residual !== null && `Within ${Math.max(.1, x.residual).toFixed(1)} ms`, ...x.warnings.map(w => w.replace(/\.$/, ''))];
        return el('div.lane', { role: 'listitem' }, el('span.name', { title: x.file }, baseName(x.file)), x.offset === null ? el('div.span') : bar(x.offset, x.duration || span * .05, x.sure !== null && x.sure < .6 ? '.unsure' : ''),
          el('span.side', null, x.offset === null ? 'No match' : signed(x.offset)), el('small' + (x.offset === null ? '.wrong' : ''), null, notes.filter(Boolean).join('. ')));
      })));
  }

  // Timelines
  const words = { lost: 'Left out', changed: 'Changed', note: 'Check', kept: 'Kept' };
  function report(r) {
    if (!r.rows.length) return el('p.note', null, 'The engine reported no differences.');
    return rows(r.rows, 'What the file carries', () => el('div.result', null, el('span.what'), el('span.name'), el('small'), el('span.side')), (row, i) => {
      const x = r.rows[i], [what, name, note, side] = row.children;
      setText(what, words[x.state]); what.classList.toggle('wrong', x.state === 'lost');
      setText(name, x.what); row.title = [x.what, x.clip].filter(Boolean).join('\n'); setText(note, [x.clip, x.count > 1 && x.count.toLocaleString() + ' times'].filter(Boolean).join(', ')); setText(side, x.time);
    });
  }
  function verdict(r) {
    const n = state => r.rows.filter(x => x.state === state).reduce((t, x) => t + x.count, 0), lost = n('lost'), changed = n('changed');
    return lost || changed ? [lost && lost.toLocaleString() + ' left out', changed && changed.toLocaleString() + ' changed'].filter(Boolean).join(', ') : 'Nothing was left out or changed';
  }
  /** `offsets` holds the start of each clip that was lined up, by path. The others have no known place and are left out. */
  function exporting(clips, offsets) {
    const length = c => app.workOf(c).duration;
    const left = clips.map(c => ({ name: c.name, why: c.still ? 'A still picture has no length.' : !(length(c) > 0) ? 'Its length is not known. The file may be damaged.' : offsets && !offsets.has(c.path) ? 'It was not lined up, so its place is not known.' : '' })).filter(x => x.why);
    const kept = clips.filter(c => !c.still && length(c) > 0 && (!offsets || offsets.has(c.path)));
    const back = clips.length > 1 ? button('Back', () => app.open('many', clips)) : close(), name = clips.length === 1 ? clips[0].name.replace(/\.[^.]+$/, '') : 'Selected clips';
    heading('Export timeline', clips.length === 1 ? clips[0].name : plural(kept.length, 'clip') + (offsets ? ', lined up' : ', one after another') + (left.length ? `, ${left.length} left out` : ''), back);
    const group = el('fieldset.formats', null, el('legend', null, 'Format'), shape.FORMATS.map(f => el('label', null, el('input', { type: 'radio', name: 'media-format', value: f.id, checked: f.id === (last.format || shape.FORMATS[0].id) }), el('span', null, f.name), el('small', null, f.hint))));
    body.replaceChildren(el('div.form', null, group,
      left.length > 0 && el('div.left-out', null, el('h3', null, 'Left out'), el('ul', null, left.map(x => el('li', null, el('b', null, x.name), ' ' + x.why)))),
      el('p', null, 'Makes a timeline file that points to your originals and carries your shot marks. The originals are not changed. Captions are saved from the Captions tab.'),
      el('p', null, 'This is not a finished video. To make one, for YouTube or anywhere else, use Deliver.'),
      button('Export timeline', async () => {
        last.format = group.querySelector('input:checked').value;
        const list = kept.map(c => { const w = app.workOf(c); return { file: c.path, name: c.name, video: c.video, sound: c.tracks !== 0, duration: w.duration, fps: c.fps, at: offsets ? offsets.get(c.path) : undefined, marks: w.shots?.marks || [] }; });
        heading('Export timeline', '');
        const read = done => { const r = shape.timeline(done, true); r.rows.unshift(...left.map(x => ({ state: 'lost', what: x.name, clip: x.why, time: '', count: 1 }))); return r; };
        try {
          const result = await run({ kind: 'export', label: 'Exporting the timeline', preset: shape.PRESET.timeline, settings: shape.exportSettings(list, name, last.format) }, 'Writing the timeline', 'Your originals are only read.', (done, error) => { if (error) api.onNotice('The timeline was not written. ' + error); else { const r = read(done); api.onNotice(`${r.file || 'The timeline'} is ready. ${verdict(r)}.`); } });
          if (!result) return;
          const r = read(result);
          heading(r.file ? r.file + ' is ready' : 'The timeline is ready', verdict(r), button('Another format', () => exporting(clips, offsets)), close('Done'));
          body.replaceChildren(report(r));
        } catch (error) { heading('Export timeline', '', back); failed('The timeline was not written', error, button('Back to formats', () => exporting(clips, offsets))); }
      }, { kind: 'commit', disabled: !kept.length })));
  }
  async function importing() {
    heading('Import timeline', '', close());
    const again = button('Choose a timeline file', importing, { kind: 'commit' });
    body.replaceChildren(el('div.message', null, el('h3', null, 'Read a timeline from another editor'), el('p', null, 'Shows what the file carries and which media is missing. Reads OpenTimelineIO, Final Cut Pro XML, Premiere XML and EDL. Nothing is changed.'), again));
    const mine = ticket, file = await app.pick({ kind: 'file', title: 'Choose a timeline', types: ['otio', 'fcpxml', 'xml', 'edl'] });
    if (!file || mine !== ticket || scope.ended) return;
    if (/\.edl$/i.test(file)) {
      heading('Import timeline', baseName(file), close());
      const rate = el('select', { 'aria-label': 'Frame rate' }, [23.976, 24, 25, 29.97, 30, 50, 59.94, 60].map(v => el('option', { value: v, selected: v === 25 }, v + ' fps')));
      body.replaceChildren(el('div.form', null, el('label.choose', null, el('span.label', null, 'Frame rate'), rate), el('p', null, 'An EDL does not store its frame rate. Choose the rate it was made at, or every cut will land in the wrong place.'), button('Read timeline', () => reading(file, Number(rate.value)), { kind: 'commit' })));
    } else reading(file);
  }
  async function reading(file, rate) {
    heading('Import timeline', baseName(file));
    try {
      const result = await run({ kind: 'import', label: 'Reading the timeline', preset: shape.PRESET.timeline, settings: shape.importSettings(file, rate) }, 'Reading the timeline', 'The file is only read.', (done, error) => api.onNotice(error ? 'The timeline could not be read. ' + error : `${baseName(file)} was read. Import it again to see what it holds.`));
      if (!result) return;
      const r = shape.timeline(result);
      heading(r.name || baseName(file), [r.clips !== null && plural(r.clips, 'clip'), r.rate && (/fps/.test(r.rate) ? r.rate : r.rate + ' fps'), r.missing && plural(r.missing, 'missing file'), verdict(r)].filter(Boolean).join('. '), button('Choose another', importing), close('Done'));
      body.replaceChildren(report(r));
    } catch (error) { heading('Import timeline', baseName(file), close()); failed('This timeline could not be read', error, button('Choose another file', importing, { kind: 'commit' })); }
  }

  function open(mode, clips, extra) {
    ticket++; part?.end(); part = mode ? app.child() : null;
    node.hidden = !mode;
    if (mode) ({ copy, many, sync, details, export: exporting, import: importing })[mode](clips, extra);
    if (mode && mode !== 'many') title.focus({ preventScroll: true });
  }
  scope.onEnd(() => part?.end());
  return { node, open, focus: () => title.focus({ preventScroll: true }) };
}
