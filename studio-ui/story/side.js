// The panel beside the picture: the selected shot, several shots, two versions, the bible, or work in progress.
import { el, button, choice, field, setText, plural, typing, clock, openMenu, list } from './kit.js';
import * as M from './model.js';
import * as money from './money.js';
import { modelName } from './stage.js';
import { castView } from './cast.js';

export function sideView(app) {
  const { scope, host } = app, body = el('div.side-body'), foot = el('footer'), tabs = el('div.tabs', { role: 'group', 'aria-label': 'Panel' });
  const node = el('aside.side', { 'aria-label': 'Selected shot' }, tabs, body, foot), cast = castView(app);
  let drawn = '';
  cast.dragging(body);

  /** Rebuild, but keep the scroll position and the field in use. */
  function draw() {
    if (!app.story) return;
    const on = document.activeElement, key = body.contains(on) || foot.contains(on) ? on.dataset.k : null, caret = key && typing(on) ? [on.selectionStart, on.selectionEnd] : null;
    const place = [app.side, app.item, app.compare && 'c', app.active].join(), top = place === drawn ? body.scrollTop : 0;
    drawn = place;
    const many = app.selection.size, tab = (name, side) => button(name, () => app.open(side), { pressed: app.side === side, key: 'tab-' + side });
    tabs.replaceChildren(tab(many > 1 ? plural(many, 'shot') : 'Shot', 'shot'), tab('Cast and style', 'cast'));
    if (app.side === 'work') tabs.append(tab('Making', 'work'));
    let parts = [], end = [];
    if (app.side === 'cast') [parts, end] = cast.draw();
    else if (app.side === 'work') parts = workList();
    else if (!app.current) parts = [el('p.muted', null, 'Select a shot to change it.')];
    else if (app.compare) parts = comparison();
    else if (many > 1) [parts, end] = batch();
    else [parts, end] = single(app.current);
    body.replaceChildren(...parts.flat(2).filter(Boolean)); foot.replaceChildren(...end.filter(Boolean)); foot.hidden = !foot.firstChild;
    body.querySelectorAll('textarea').forEach(grow);
    body.scrollTop = top;
    if (key) { const back = node.querySelector(`[data-k="${CSS.escape(key)}"]`); if (back) { back.focus({ preventScroll: true }); if (caret && typing(back)) try { back.setSelectionRange(...caret); } catch { /* Number fields have no caret. */ } } }
  }
  const grow = t => { t.style.height = 'auto'; t.style.height = t.scrollHeight + 2 + 'px'; };
  const textBox = (label, value, key, save, { rows = 2, hint } = {}) => { const t = el('textarea', { value, rows, placeholder: hint, 'aria-label': label, 'data-k': key, spellcheck: true }); t.oninput = () => { grow(t); save(t.value); }; return t; };
  const line = (label, value, key, save, { hint, maxLength } = {}) => { const t = el('input', { value, placeholder: hint, 'aria-label': label, 'data-k': key, maxLength }); t.oninput = () => save(t.value); return t; };
  const seconds = (value, save) => { const t = el('input', { type: 'number', min: .5, max: 600, step: .5, value: value ?? '', placeholder: value === null ? 'Mixed' : '', 'aria-label': 'Length in seconds', 'data-k': 'seconds' }); t.onchange = () => { const n = Math.round(Number(t.value) * 100) / 100; if (n >= .5 && n <= 600) { value = n; save(n); } else { t.value = value ?? ''; app.say('A shot is 0.5 to 600 seconds long.'); } }; return t; };
  /** A section that remembers whether it is open. */
  function more(title, key, said, ...inside) {
    const d = el('details', { open: app.opened.has(key) }, el('summary', { 'data-k': 'more-' + key }, el('span', null, title), said && el('small', null, said)), el('div.inside', null, inside));
    d.ontoggle = () => { d.open ? app.opened.add(key) : app.opened.delete(key); if (d.open) d.querySelectorAll('textarea').forEach(grow); };
    return d;
  }
  Object.assign(cast.tools, { textBox, line, more });

  function single({ shot, scene, index }) {
    const set = (s, merge) => app.shot(s, { ids: [shot.id], merge: merge && merge + shot.id }), generated = shot.kind === 'generated';
    const all = [
      el('div.shot-head', null, el('h2', null, 'Shot ' + shot.number), choice('How this shot is made', shot.kind, M.KINDS, kind => set(s => ({ kind, source: kind === s.kind ? s.source : kind === 'still' ? { move: 'push_in' } : null })), { key: 'kind' }),
        button('More for this shot', e => openMenu(app, e.currentTarget, [{ label: 'New shot after this', hint: 'N', action: app.addShot }, { label: 'Copy', hint: 'Ctrl D', action: app.copyShots }, { label: 'Move earlier', hint: 'Alt ←', disabled: !index, action: () => app.nudge(-1) }, { label: 'Move later', hint: 'Alt →', disabled: index === app.shots().length - 1, action: () => app.nudge(1) }, generated && { label: 'Split into two', disabled: shot.seconds < 1, action: () => app.splitShot(shot.id) }, { label: 'Start a new scene here', disabled: scene.shots[0].id === shot.id, action: () => app.sceneFrom(shot.id) }, 'rule', { label: 'Remove', hint: 'Delete', danger: true, action: () => app.removeShots() }], { align: 'right' }), { glyph: 'more', hideLabel: true, key: 'more' })),
      textBox('What happens', shot.description, 'description', v => set({ description: v }, 'description'), { rows: 2, hint: 'What does the viewer see?' }),
      el('div.trio', null, field('Framing', choice('Framing', shot.framing, M.FRAMINGS, framing => set({ framing }))), field('Camera', choice('Camera', shot.movement, M.MOVEMENTS, movement => set({ movement }))), field('Seconds', seconds(shot.seconds, n => set({ seconds: n })))),
      inShot(shot, scene, set),
      ...(generated ? [] : source(shot, set)),
      more('Dialogue and sound', 'sound', [plural(shot.dialogue.length, 'line'), Object.values(shot.sound).some(Boolean) && 'sound'].filter((x, i) => i || shot.dialogue.length).filter(Boolean).join(', '),
        shot.dialogue.map((d, i) => el('div.speech', null, el('div.row', null, choice('Who speaks, line ' + (i + 1), d.character, app.story.bible.filter(b => b.kind === 'character').map(b => [b.id, b.name]), character => say(shot, set, i, { character })), line('How it is said', d.delivery, 'delivery' + i, delivery => say(shot, set, i, { delivery }, 'delivery'), { hint: 'whispered' }), button('Remove this line', () => set(s => ({ dialogue: s.dialogue.filter((_, n) => n !== i) })), { glyph: 'close', hideLabel: true })), textBox('Line ' + (i + 1), d.text, 'line' + i, text => say(shot, set, i, { text }, 'line'), { rows: 1 }))),
        app.story.bible.some(b => b.kind === 'character') && button('Add a line', () => { app.opened.add('sound'); set(s => ({ dialogue: [...s.dialogue, { character: s.cast[0]?.character || app.story.bible.find(b => b.kind === 'character').id, text: '', delivery: '' }] })); }, { glyph: 'plus', key: 'add-line' }),
        [['effects', 'Sounds'], ['ambience', 'Background'], ['music', 'Music']].map(([k, n]) => field(n, line(n, shot.sound[k], 'sound-' + k, v => set(s => ({ sound: { ...s.sound, [k]: v } }), 'sound-' + k), { hint: { effects: 'glass humming', ambience: 'wind and surf', music: 'none' }[k] })))),
      ...(generated ? [frames(shot, index, set), exact(shot, set)] : []),
      more('Notes', 'notes', shot.notes ? 'written' : '', textBox('Notes', shot.notes, 'notes', notes => set({ notes }, 'notes'), { hint: 'Only for you. Never sent.' })),
    ];
    return [all, generated ? maker(shot, set) : []];
  }
  const say = (shot, set, i, change, merge) => set(s => ({ dialogue: s.dialogue.map((d, n) => n === i ? { ...d, ...change } : d) }), merge && merge + i);

  /** Who and what is in the shot. Chips open the entry; the cross takes it out of this shot only. */
  function inShot(shot, scene, set) {
    const by = new Map(app.story.bible.map(b => [b.id, b])), chips = [], chip = (item, note, off) => chips.push(el('span.chip', null, button(item.name, () => app.open('cast', item.id), { title: item.description, key: 'chip-' + item.id }), note && el('small', null, note), off && button('Take ' + item.name + ' out of this shot', off, { glyph: 'close', hideLabel: true })));
    for (const c of shot.cast) { const item = by.get(c.character); if (item) chip(item, c.wears?.map(w => by.get(w)?.name).filter(Boolean).join(', '), () => set(s => app.place(s, item, false))); }
    for (const id of shot.props) { const item = by.get(id); if (item) chip(item, '', () => set(s => app.place(s, item, false))); }
    const place = by.get(shot.place || scene.place);
    if (place) chip(place, shot.place ? '' : 'from the scene', shot.place && (() => set({ place: null })));
    const free = app.story.bible.filter(b => app.place(shot, b) && b.id !== scene.place);
    const add = button('Add', () => openMenu(app, add, free.length ? M.BIBLE.flatMap(([kind, title]) => { const mine = free.filter(b => b.kind === kind); return mine.length ? [{ heading: title }, ...mine.map(b => ({ label: b.name, action: () => set(s => app.place(s, b)) }))] : []; }) : [{ label: 'Add someone to the story', action: () => app.open('cast') }], { label: 'Add to this shot' }), { glyph: 'plus', key: 'add-in' });
    return el('div.in-shot', { role: 'group', 'aria-label': 'In this shot' }, chips, add);
  }

  const PEOPLE = [['', 'Who is shown?'], ['none', 'No one'], ['invented', 'Someone made up'], ['real', 'A real person']];
  /** A picture or clip and the answer to who it shows. The answer is required before it can be used. */
  function withPeople(key, file, done, { ask = true } = {}) {
    const names = el('input', { placeholder: 'Their name, as in Permissions', 'aria-label': 'Name of the real person', hidden: true, 'data-k': key + '-name' }), use = button('Use it', () => done(who.value, who.value === 'real' ? [names.value.trim()] : []), { kind: 'solid', disabled: true });
    const check = () => { names.hidden = who.value !== 'real'; use.disabled = !who.value || who.value === 'real' && !names.value.trim(); }, who = choice('Who is shown?', '', PEOPLE, check, { key: key + '-who' });
    names.oninput = check;
    return el('div.asking', null, el('p', null, file.split(/[\\/]/).pop()), el('div.row', null, who, names, use), ask && el('p.muted', null, 'Studio cannot recognize faces. It relies on your answer.'));
  }
  cast.tools.withPeople = withPeople;

  function source(shot, set) {
    const waiting = app.picked?.shot === shot.id ? app.picked : null, v = app.version(shot.chosen), mine = v?.kind === shot.kind;
    const [name, choose, by] = { animated: ['Choose a render', host.chooseRender, 'animation'], filmed: ['Choose a clip', host.chooseClip, 'file'], still: ['Choose a picture', host.choosePicture, 'still'] }[shot.kind];
    const pick = button(mine ? { animated: 'Choose another render', filmed: 'Choose another clip', still: 'Choose another picture' }[shot.kind] : name, () => app.attempt(async () => { const got = await choose(shot.id); if (got) { app.picked = { shot: shot.id, ...(typeof got === 'string' ? { file: got } : got) }; draw(); } }), { kind: 'solid', disabled: !choose, key: 'choose' });
    async function done(people, subjects) {
      app.picked = null;
      await app.attempt(async () => {
        const now = app.entry(shot.id).shot, src = shot.kind === 'filmed' ? { path: waiting.file, in: 0, out: waiting.seconds || now.seconds } : shot.kind === 'animated' ? { library: waiting.library } : now.source || { move: 'push_in' };
        app.shot({ source: src }, { ids: [shot.id] }); await app.flush();
        const { version } = await app.engine('version-add', { shot: shot.id, file: waiting.file, made: { by }, inputs: await app.inputs(shot.id), people, subjects });
        await app.reload(); app.shot({ chosen: version.id }, { ids: [shot.id] });
      });
    }
    // The two times belong together. One that does not fit yet stays in its field, and both are used once they fit.
    const src = shot.source || {}, typed = times.of === shot.id ? times : src, order = el('p.warn', { role: 'alert', hidden: times.of !== shot.id }, 'The first second has to come before the last. Nothing has changed yet.');
    const [from, to] = [['in', 'From second'], ['out', 'To second']].map(([k, label]) => { const t = el('input', { type: 'number', min: 0, step: .1, value: typed[k] ?? 0, 'aria-label': label, 'data-k': 'src-' + k }); t.onchange = check; return t; });
    function check() {
      const a = Number(from.value), b = Number(to.value), good = from.value !== '' && to.value !== '' && a >= 0 && b > a;
      Object.assign(times, good ? { of: null } : { of: shot.id, in: from.value, out: to.value });
      order.hidden = good;
      if (good) set(s => ({ source: { ...s.source, in: a, out: b }, seconds: Math.round((b - a) * 100) / 100 }));
    }
    return [el('div.source', null,
      v && !mine ? el('p.warn', null, `The picture is still the ${{ connection: 'generated clip', animation: 'render', file: 'filmed clip', still: 'still picture' }[v.made.by]}. ${{ animated: 'Choose a render', filmed: 'Choose your own clip', still: 'Choose a picture' }[shot.kind]} to replace it.`) : el('p.muted', null, { animated: 'This shot is made in Animation. Choose a finished render to use it here.', filmed: 'Your own footage. Studio links to the original and never changes it.', still: 'One picture, with a slow move if you like.' }[shot.kind]),
      shot.kind === 'filmed' && src.path && el('p.path', { title: src.path }, src.path.split(/[\\/]/).pop()),
      shot.kind === 'filmed' && src.path && el('div.pair', null, field('From second', from), field('To second', to)), shot.kind === 'filmed' && src.path && order,
      shot.kind === 'still' && field('Move', choice('Move', src.move || 'none', [['none', 'None'], ['push_in', 'Push in'], ['pull_out', 'Pull out'], ['pan_left', 'Pan left'], ['pan_right', 'Pan right'], ['tilt_up', 'Tilt up']], move => set(s => ({ source: { ...s.source, move } })))),
      waiting ? withPeople('src', waiting.file, done) : pick, shot.kind === 'animated' && host.openAnimation && button('Open in Animation', () => host.openAnimation(shot.source?.library || null, shot.id)))];
  }

  const times = { of: null };

  function frames(shot, index, set) {
    const one = (key, title) => {
      const f = shot[key], now = f.from, asking = app.picked?.shot === shot.id && app.picked.frame === key ? app.picked : null;
      const options = [['none', 'Not set'], ...(key === 'start' && index ? [['previous', 'End of the shot before']] : []), ...(now === 'version' ? [['version', 'From another version']] : []), ['file', now === 'file' ? f.file.split('/').pop() : 'A picture…']];
      const pick = choice(title, now, options, v => {
        if (v !== 'file') return set({ [key]: { from: v } });
        pick.value = now;
        return app.attempt(async () => { const file = await host.choosePicture?.(); if (file) { app.picked = { shot: shot.id, frame: key, file }; draw(); } });
      }, { key });
      return [field(title, pick), asking && withPeople(key, asking.file, (people, subjects) => { app.picked = null; app.attempt(async () => { const got = await app.engine('reference-add', { file: asking.file, people, subjects }); set({ [key]: { from: 'file', file: got.file, people, subjects } }); }); })];
    };
    const said = [shot.start.from !== 'none' && 'first', shot.end.from !== 'none' && 'last'].filter(Boolean).join(' and ');
    return more('First and last frame', 'frames', said && said + ' set', el('p.muted', null, 'Continue from the shot before, or give the model a picture to start or end on.'), one('start', 'First frame'), one('end', 'Last frame'));
  }

  function exact(shot, set) {
    const { model } = app.modelOf(shot.target), mode = M.likelyMode(model, shot, app.story), t = shot.target || M.TARGET, target = v => set(s => ({ target: { ...s.target, ...(typeof v === 'function' ? v(s.target) : v) } })), inside = [];
    if (model) {
      if (model.modes.length > 1) inside.push(field('Way of working', choice('Way of working', t.mode || '', [['', 'Choose for me'], ...model.modes.map(m => [m.id, m.name])], v => target({ mode: v || null }))));
      const sound = M.soundFor(model, shot, app.story), ever = model.modes.some(m => m.sound !== 'never');
      if (sound === 'choice') inside.push(field('Sound', choice('Sound', String(t.sound), [['true', 'On'], ['false', 'Off']], v => target({ sound: v === 'true' })), model.prices.some(p => 'sound' in p.when || 'mode' in p.when) && 'The price can be different with sound.'));
      else inside.push(el('p.muted', null, sound === 'always' ? `${model.name} always makes sound with the picture.` : ever ? `${model.name} makes no sound for this shot at ${t.size}. Another size or way of working can.` : `${model.name} makes no sound. Add it in Edit.`));
      if (mode.seed) { const s = el('input', { type: 'number', min: 0, step: 1, value: t.seed ?? '', placeholder: 'Random', 'data-k': 'seed' }); s.onchange = () => target({ seed: s.value === '' ? null : Math.max(0, Math.round(Number(s.value))) }); inside.push(field('Seed', s, 'Leave empty for a new one each time.')); }
      else inside.push(el('p.muted', null, `${model.name} has no seed, so two clips from the same request will differ.`));
      for (const o of mode.options) {
        const v = t.options[o.id] ?? o.default, save = x => target(now => ({ options: { ...now.options, [o.id]: x } }));
        let control;
        if (o.type === 'choice') control = choice(o.label, v, o.choices.map(c => [c, c]), save);
        else if (o.type === 'switch') control = choice(o.label, String(v), [['true', 'On'], ['false', 'Off']], x => save(x === 'true'));
        else { control = el('input', { type: 'number', min: o.min, max: o.max, value: v, 'data-k': 'option-' + o.id }); control.onchange = () => save(Number(control.value)); }
        inside.push(field(o.label, control));
      }
    }
    inside.push(field('Leave out', line('Leave out', shot.avoid, 'avoid', avoid => set({ avoid }, 'avoid'), { hint: 'text, watermark' })));
    const parts = el('div.parts'); inside.push(el('h3', null, 'Exact text'), parts);
    parts.shot = shot.id; text.node = parts; fillText();
    return more('Exact settings', 'exact', t.seed !== null && mode?.seed ? 'seed ' + t.seed : '', inside);
  }
  const text = { node: null };
  /** The words that will be sent, part by part. They come from the engine, so this waits for its answer. */
  function fillText() {
    const box = text.node, q = app.quote;
    if (!box || box.contains(document.activeElement)) return;
    if (!q?.parts) { if (!box.firstChild) box.append(el('p.muted', null, app.current?.shot.target ? 'Reading the text' : 'Choose a model to see the text.')); return; }
    const id = box.shot, set = (part, edit) => app.shot(s => { const edits = { ...s.edits }; if (edit) edits[part.id] = edit; else delete edits[part.id]; return { edits }; }, { ids: [id], merge: edit && 'part' + id + part.id });
    box.replaceChildren(...q.parts.map(p => el('div.part', null,
      el('div.row', null, el('span', null, p.label), el('span.gap'), p.edited && button('Use automatic', () => { set(p); }, { title: p.auto })),
      textBox(p.label + ', exact text', p.text, 'part-' + p.id, v => set(p, v === p.auto ? null : { text: v, auto_sha256: p.auto_sha256 }), { rows: 1 }),
      p.missing_traits.length > 0 && el('p.bad', null, `This no longer says “${p.missing_traits[0]}”, which is locked.`), p.source_changed && el('p.warn', null, `The story changed since. It would now say: ${p.auto}`))));
    box.querySelectorAll('textarea').forEach(grow);
  }

  const modelOptions = () => app.connections.map(c => ({ group: c.name + (c.state === 'ready' && c.key !== 'refused' ? '' : ', not connected'), options: c.models.map(m => [c.id + '/' + m.id, m.name, c.state !== 'ready' || c.key === 'refused']) }));
  function modelPick(value, ids) {
    return choice('Model', value, [...(value === '' ? [['', 'Mixed']] : []), ...modelOptions(), ['+', 'Connect a model…']], v => {
      if (v === '+') return app.showModels();
      const [connection, id] = v.split('/'), c = app.connection(connection);
      return app.useModel(c, c.models.find(m => m.id === id), ids);
    }, { key: 'model' });
  }
  function noModel() {
    return [el('div.no-model', null, el('strong', null, 'No video model is connected'), el('p.muted', null, 'Use your own key for a service such as Kling, or a model on this computer. You can keep planning without one.'), button('Connect a model', () => app.showModels('kling'), { kind: 'commit' }))];
  }
  function maker(shot) {
    if (!app.ready().length) return noModel();
    const { connection, model } = app.modelOf(shot.target), sizes = model ? M.sizesFor(model, shot, app.story) : [], long = model && M.tooLong(model, shot, app.story);
    const price = el('p.price'), cut = button(`Split into ${long?.parts} shots`, () => app.splitShot(shot.id, long.parts), { kind: 'solid', key: 'split' }), go = button('', () => app.review([shot.id]), { kind: 'commit', key: 'make', title: 'Check the price and make, M' });
    const draws = () => {
      const q = app.quote, job = app.job(shot.id), again = app.versionsOf(shot.id).length > 0, verb = again ? 'Review another version' : 'Review clip';
      go.disabled = false; price.className = 'price'; cut.hidden = true;
      if (job && app.unfiled(job)) { setText(go.firstChild, 'Not added yet'); go.disabled = true; setText(price, 'A finished clip is waiting. Add it to the story first, so you do not pay twice.'); price.className = 'price warn'; }
      else if (job && app.live(job)) { setText(go.firstChild, 'Making'); go.disabled = true; setText(price, job.words); }
      else if (app.offline && connection?.type === 'online') { setText(go.firstChild, verb); go.disabled = true; setText(price, 'You are offline. This model needs the internet.'); }
      else if (!model) { setText(go.firstChild, 'Review clip'); go.disabled = true; setText(price, 'Choose a model for this shot.'); }
      else if (long) { setText(go.firstChild, verb); go.disabled = true; cut.hidden = false; setText(price, `${model.name} makes up to ${long.most} seconds for this shot, and it is ${shot.seconds} long.`); price.className = 'price warn'; }
      else if (!q) { setText(go.firstChild, verb); setText(price, 'Checking the price'); }
      else if (q.refused) { setText(go.firstChild, verb); setText(price, q.refused.message); price.className = 'price warn'; go.disabled = q.refused.code === 'waiting'; }
      else { const free = money.compare(q.cost.amount, '0') === 0; setText(go.firstChild, verb + (free ? '' : `, about ${money.show(q.cost.amount, q.cost.currency)}`)); const twice = !free && q.earlier.some(e => e.why !== 'billed'); setText(price, free ? 'Runs on this computer. Nothing is sent.' : `${q.cost.how}. You pay ${connection.name} directly.${twice ? ' An earlier clip of this shot may be charged too. The review names it.' : ''}`); if (twice) price.className = 'price warn'; }
    };
    maker.draw = draws; draws();
    return [el('div.pair.wide-first', null, modelPick(model ? connection.id + '/' + model.id : null, [shot.id]), choice('Size', shot.target?.size ?? null, sizes.map(s => [s, s]), size => app.shot(s => ({ target: { ...s.target, size } }), { ids: [shot.id] }), { disabled: !model })), price, cut, go];
  }

  /** The same change to many shots. A field that differs says so, and only changes when you pick something. */
  function batch() {
    const all = app.chosen.map(s => s.shot), ids = all.map(s => s.id), same = get => { const v = get(all[0]); return all.every(s => get(s) === v) ? v : null; };
    const mixed = (label, get, options, set) => { const v = same(get); return field(label, choice(label, v ?? '', v === null ? [['', 'Mixed'], ...options] : options, x => x && app.shot(set(x), { ids }), { key: 'many-' + label })); };
    const generated = all.filter(s => s.kind === 'generated').map(s => s.id), stale = ids.filter(id => app.status[id]?.state === 'stale'), missing = generated.filter(id => app.status[id]?.state === 'empty' && !app.pending(id)), length = all.reduce((n, s) => n + s.seconds, 0);
    const parts = [el('div.shot-head', null, el('h2', null, plural(all.length, 'shot')), el('span.muted', null, clock(length)), el('span.gap')), el('p.muted', null, 'What you change here changes in all of them.'),
      mixed('Made as', s => s.kind, M.KINDS, kind => s => s.kind === kind ? null : { kind, source: kind === 'still' ? { move: 'push_in' } : null }),
      el('div.trio', null, mixed('Framing', s => s.framing, M.FRAMINGS, framing => ({ framing })), mixed('Camera', s => s.movement, M.MOVEMENTS, movement => ({ movement })), field('Seconds', seconds(same(s => s.seconds), n => app.shot({ seconds: n }, { ids })))),
      el('div.in-shot', { role: 'group', 'aria-label': 'In these shots' }, app.story.bible.filter(b => ['character', 'prop'].includes(b.kind)).map(b => { const has = all.filter(s => !app.place(s, b)).length; return { b, has }; }).filter(x => x.has).map(({ b, has }) => el('span.chip', null, button(b.name, () => app.open('cast', b.id)), has < all.length && el('small', null, `${has} of ${all.length}`), button(`Take ${b.name} out of these shots`, () => app.shot(s => app.place(s, b, false), { ids }), { glyph: 'close', hideLabel: true }))),
        button('Add', e => openMenu(app, e.currentTarget, app.story.bible.filter(b => b.kind !== 'wardrobe').map(b => ({ label: b.name, action: () => app.shot(s => app.place(s, b), { ids }) }))), { glyph: 'plus', key: 'many-add' }))];
    if (stale.length) parts.push(el('div.row', null, el('span.warn', null, `${stale.length} out of date`), el('span.gap'), button('Keep them all', async () => { for (const id of stale) await app.keep(id); })));
    if (!generated.length) return [parts, []];
    if (!app.ready().length) return [parts, noModel()];
    const target = same(s => s.kind === 'generated' && s.target ? s.target.connection + '/' + s.target.model : null), { model } = target ? app.modelOf(all.find(s => s.kind === 'generated').target) : {}, sizes = model ? [...new Set(all.filter(s => s.kind === 'generated').flatMap(s => M.sizesFor(model, s, app.story)))] : ['720p', '1080p'], size = same(s => s.target?.size ?? null);
    const some = missing.length && missing.length < generated.length ? missing : null;
    return [parts, [el('div.pair.wide-first', null, modelPick(target || '', generated), choice('Size', size ?? '', [...(size === null ? [['', 'Mixed']] : []), ...sizes.map(s => [s, s])], v => v && app.shot(s => s.target && { target: { ...s.target, size: v } }, { ids: generated }))), app.offline && el('p.price', null, 'You are offline. Online models have to wait.'),
      some && button(`Review ${plural(some.length, 'missing clip')}`, () => app.review(some), { kind: 'commit', key: 'make', disabled: app.offline }), button(`Review ${some ? 'all ' : ''}${plural(generated.length, 'clip')}`, () => app.review(generated), { kind: some ? 'solid' : 'commit', key: 'make-all', disabled: app.offline })]];
  }

  function comparison() {
    const a = app.version(app.compare.a), b = app.version(app.compare.b), name = id => app.story.bible.flatMap(x => x.references.map(r => [r.id, x.name])).find(r => r[0] === id)?.[1] || id;
    const facts = v => { const m = v.made, s = m.settings; return { Note: m.stand_in ? 'Stand-in, not real footage' : '', Model: modelName(app, v) || { animation: 'Animation', file: 'Filmed', still: 'Picture' }[m.by], Mode: app.connection(m.connection)?.models.find(x => x.id === m.model)?.modes.find(x => x.id === m.mode)?.name || '', Seed: m.by === 'connection' ? m.seed === null ? 'None reported' : String(m.seed) : '', Length: v.media.seconds ? v.media.seconds + ' s' : '', Size: s?.size || `${v.media.width} × ${v.media.height}`, Pictures: list([...new Set(m.references.map(r => name(r.id)))]) || 'None', Settings: s ? Object.entries(s.options || {}).map(([k, x]) => `${k} ${x}`).join(', ') : '', Took: m.seconds_taken ? Math.round(m.seconds_taken) + ' s' : '', Cost: m.cost ? (m.cost.charged ? money.show(m.cost.charged, m.cost.currency) : money.show(m.cost.estimate, m.cost.currency) + ' estimate') : '', 'Cost note': m.cost?.told || m.cost?.unread ? m.cost.note : '' }; };
    const safe = v => ({ ...v, made: { ...v.made, references: v.made.references || [] } }), A = facts(safe(a)), B = facts(safe(b)), rows = Object.keys(A).filter(k => A[k] || B[k]);
    // Each service gets its own picture tags, so the story's own parts are what can be compared.
    const words = v => v.made.parts?.map(p => p.text.replace(/ ?\[\[[^\]]+\]\]/g, '')).join('\n') || v.made.prompt || '', same = words(a) === words(b);
    return [el('div.shot-head', null, el('h2', null, 'Compare'), el('span.gap'), button('Done', () => app.toCompare(), { kind: 'solid' })),
      el('table.compare', null, el('thead', null, el('tr', null, el('th'), el('th', { scope: 'col' }, 'Version ' + a.number), el('th', { scope: 'col' }, 'Version ' + b.number))), el('tbody', null, rows.map(k => el('tr' + (A[k] !== B[k] ? '.differs' : ''), null, el('th', { scope: 'row' }, k), el('td', null, A[k] || 'None'), el('td', null, B[k] || 'None'))))),
      words(a) && words(b) && (same ? el('p.muted', null, 'Both used the same text.') : more('Text', 'texts', 'different', el('h3', null, 'Version ' + a.number), el('p.sent', null, words(a)), el('h3', null, 'Version ' + b.number), el('p.sent', null, words(b))))];
  }

  function workList() {
    const all = app.jobsHere().filter(j => !app.closed.has(j.id) || app.loose(j) && app.entry(j.shot)).sort((a, b) => a.started < b.started ? 1 : -1);
    if (!all.length) return [el('p.muted', null, 'Nothing is being made.')];
    return all.slice(0, 200).map(j => el('div.job', null, button('Shot ' + (app.entry(j.shot)?.shot.number || 'removed'), () => { app.select(j.shot); }, { disabled: !app.entry(j.shot) }), el('span.muted', null, app.modelOf({ connection: j.connection, model: j.model }).model?.name || j.model), el('span.gap'), el('span' + (j.state === 'failed' || app.lost(j) || app.loose(j) ? '.warn' : ''), null, app.loose(j) ? app.entry(j.shot) ? 'Not in the story yet' : 'Finished, but its shot was removed. Undo brings the shot back.' : app.words(j)), app.unfiled(j) && !app.entry(j.shot) && button('Hide', () => app.closeJob(j)), app.loose(j) && app.entry(j.shot) && j.made && button('Add it to the story', () => app.fileJob(j), { kind: 'solid' }), j.can_cancel && app.live(j) && button('Cancel', () => app.cancelJob(j))));
  }

  const busy = () => typing(document.activeElement) && node.contains(document.activeElement);
  const soon = force => scope.frame('side', () => { if (force || soon.force || !busy()) draw(); soon.force = false; });
  app.on('select', () => { soon.force = true; soon(); });
  app.on('story', () => soon()); app.on('models', () => soon()); app.on('network', () => soon());
  app.on('jobs', () => { if (app.side === 'work') soon(); else maker.draw?.(); });
  app.on('quote', () => { maker.draw?.(); fillText(); });
  scope.on(node, 'focusout', () => scope.later('settle', 80, () => { if (!busy() && !app.sheet && app.story && !node.contains(document.activeElement)) soon(); }));
  return { node, draw: () => { soon.force = true; soon(); }, write: () => scope.later('write', 30, () => { const t = body.querySelector('[data-k=description]'); t?.focus(); t?.setSelectionRange(t.value.length, t.value.length); }) };
}
