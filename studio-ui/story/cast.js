// Characters, places, props, clothes and style. Drag one onto a shot, or use the button beside it.
import { el, button, choice, field, plural, dragFrom, openMenu } from './kit.js';
import * as M from './model.js';

const HINT = { character: 'Age, build, face', place: 'What it looks like and the light', prop: 'Material, color, wear', wardrobe: 'Cut, color, details', style: 'Medium, light, mood' };

export function castView(app) {
  const tools = {}, view = { draw, tools };
  const find = id => id === 'style' ? { ...app.story.style, id: 'style', kind: 'style' } : app.story.bible.find(b => b.id === id);
  const main = item => (item.references.find(r => r.main) || item.references[0])?.file;
  const thumb = item => { const t = el('div.face', null, el('img', { alt: '', draggable: false })), file = main(item); if (file) app.picture(t.firstChild, file, 160); else t.replaceChildren(item.name.slice(0, 1)); return t; };

  function draw() { const item = app.item && find(app.item); return item ? editor(item) : everything(); }

  function everything() {
    const ids = app.chosen.map(s => s.shot.id), where = ids.length > 1 ? plural(ids.length, 'shot') : 'shot ' + (app.current?.shot.number || '');
    const row = item => {
      const shots = app.chosen.map(s => s.shot), can = item.kind !== 'style' && shots.length && (item.kind !== 'wardrobe' || shots.some(s => s.cast.length)), has = can && shots.every(s => !app.place(s, item));
      const scenes = item.kind === 'place' && app.chosen.every(s => !s.shot.place && s.scene.place === item.id);
      return el('div.entry', { 'data-id': item.id }, button(item.name, () => app.open('cast', item.id), { kind: 'open', key: 'open-' + item.id }), thumb(item), el('div', null, el('strong', null, item.name), el('small', null, item.description || 'No description yet')),
        can && button(has || scenes ? `${item.name} is in ${where}` : `Add ${item.name} to ${where}`, () => app.shot(s => app.place(s, item, !has), { ids }), { glyph: has || scenes ? 'check' : 'plus', hideLabel: true, disabled: scenes, pressed: Boolean(has || scenes), key: 'put-' + item.id }));
    };
    const box = el('div.bible', null, el('p.muted', null, `Drag one onto a shot, or add it to ${where}.`),
      el('section', null, el('h3', null, 'Style'), row(find('style'))),
      M.BIBLE.map(([kind, title, one]) => { const all = app.story.bible.filter(b => b.kind === kind); return el('section', null, el('div.row', null, el('h3', null, title), el('span.gap'), button('New ' + one, () => create(kind, one), { glyph: 'plus', hideLabel: true, key: 'new-' + kind })), all.map(row)); }));
    return [[box], []];
  }
  view.dragging = node => {
    dragFrom(app.scope, node, {
      find: e => { const id = e.target.closest('.entry')?.dataset.id; return id && id !== 'style' && find(id); }, label: item => item.name,
      over: (x, y) => app.markTile(app.tileAt(x, y)),
      drop: (x, y, item) => {
        const tile = app.tileAt(x, y), entry = tile ? app.shots()[tile.dataset.i] : app.stage.node.contains(document.elementFromPoint(x, y)) ? app.current : null;
        if (!entry) return;
        const many = app.selection.has(entry.shot.id) ? app.chosen.map(s => s.shot.id) : [entry.shot.id];
        if (!many.some(id => app.place(app.entry(id).shot, item))) return app.say(item.kind === 'wardrobe' ? 'Add a character to this shot first.' : `${item.name} is already in this shot.`);
        app.shot(s => app.place(s, item), { ids: many }); app.announce(`${item.name} added to ${many.length > 1 ? plural(many.length, 'shot') : 'shot ' + entry.shot.number}.`);
      },
      end: () => app.markTile(null),
    });
  };
  function create(kind, one) {
    const name = `New ${one}`, id = M.freeId(name, M.allIds(app.story));
    const item = { id, kind, name, description: '', traits: [], references: [], ...(kind === 'character' ? { person: { real: false, subject: null }, wears: [] } : {}) };
    app.edit({ do: 'bible', put: [{ index: app.story.bible.length, item }] }); app.open('cast', id);
    app.scope.later('name', 40, () => { const n = app.panel.node.querySelector('[data-k=name]'); n?.focus(); n?.select(); });
  }

  function editor(item) {
    const { textBox, line, more, withPeople } = tools, style = item.kind === 'style', { id } = item, used = style ? app.shots().map(s => s.shot.id) : M.uses(app.story, id);
    // A field may still be open after an undo, so each change starts from the entry as it is now.
    const set = (change, merge) => { const now = find(id); if (!now) return; app.edit(style ? { do: 'style', set: change } : { do: 'bible', put: [{ item: { ...now, ...change } }] }, { merge: merge && merge + id }); };
    const trait = (n, change, merge) => set({ traits: find(id).traits.map((t, i) => i === n ? { ...t, ...change } : t) }, merge);
    const made = used.filter(s => app.version(app.entry(s).shot.chosen)).length, asking = app.picked?.item === id ? app.picked : null;
    const pictures = el('div.pictures', null, item.references.map(r => { const i = el('img', { alt: '' }); app.picture(i, r.file, 240); return el('div', null, i, button(r.main ? 'Main picture' : 'Picture', e => openMenu(app, e.currentTarget, [{ label: 'Make this the main picture', disabled: r.main, action: () => set({ references: find(id).references.map(x => ({ ...x, main: x.id === r.id })) }) }, { label: 'Remove', danger: true, action: () => { const rest = find(id).references.filter(x => x.id !== r.id); if (rest.length && !rest.some(x => x.main)) rest[0] = { ...rest[0], main: true }; set({ references: rest }); } }]), { after: 'chevron' })); }));
    const add = button('Add a picture', () => app.attempt(async () => { const file = await app.host.choosePicture?.(); if (file) { app.picked = { item: id, file }; app.panel.draw(); } }), { glyph: 'plus', disabled: !app.host.choosePicture, key: 'add-picture' });
    const done = (people, subjects) => { app.picked = null; app.attempt(async () => { const got = await app.engine('reference-add', { file: asking.file, people, subjects }), now = find(id); set({ references: [...now.references, { id: M.freeId(id + '-picture', M.allIds(app.story)), file: got.file, people, subjects, main: !now.references.length }] }); }); };
    const parts = [
      el('div.shot-head', null, button('All', () => app.open('cast'), { glyph: 'back', key: 'back' }), el('span.gap'), !style && button(`Remove ${item.name}`, remove, { kind: 'quiet', disabled: false, key: 'remove' })),
      line('Name', item.name, 'name', name => name.trim() && set({ name }, 'name'), { maxLength: 80 }),
      textBox('Description', item.description, 'about', description => set({ description }, 'about'), { rows: 3, hint: HINT[item.kind] }),
      el('p.muted', null, used.length ? `In ${plural(used.length, 'shot')}.` + (made ? ` A change marks ${plural(made, 'finished shot')} as out of date. Nothing is made again by itself.` : '') : 'Not in any shot yet.'),
      el('h3', null, 'Pictures'), el('p.muted', null, style ? 'Pictures of the look you want.' : 'Sent with each shot, to keep the look the same.'), pictures, asking ? withPeople('ref', asking.file, done) : add,
      el('h3', null, 'Details to keep'), el('p.muted', null, 'A locked detail is always in the text that is sent.'),
      item.traits.map((t, n) => el('div.row', null, line('Detail ' + (n + 1), t.text, 'trait' + n, text => trait(n, { text }, 'trait' + n), { hint: 'short silver hair' }), button(t.locked ? 'Locked' : 'Lock', () => trait(n, { locked: !find(id).traits[n].locked }), { pressed: t.locked, key: 'lock' + n }), button('Remove this detail', () => set({ traits: find(id).traits.filter((_, i) => i !== n) }), { glyph: 'close', hideLabel: true }))),
      button('Add a detail', () => { const { traits } = find(id); set({ traits: [...traits, { id: M.freeId('detail', traits.map(t => t.id)), text: '', locked: true }] }); app.scope.later('trait', 60, () => app.panel.node.querySelector(`[data-k=trait${traits.length}]`)?.focus()); }, { glyph: 'plus', key: 'add-trait' }),
    ];
    if (item.kind === 'character') {
      const clothes = app.story.bible.filter(b => b.kind === 'wardrobe');
      if (clothes.length) parts.push(el('h3', null, 'Usually wears'), el('div.in-shot', null, clothes.map(c => button(c.name, () => { const now = find(id).wears; set({ wears: now.includes(c.id) ? now.filter(w => w !== c.id) : [...now, c.id] }); }, { kind: 'solid', pressed: item.wears.includes(c.id), key: 'wears-' + c.id }))));
      const who = el('input', { value: item.person.subject || '', placeholder: 'Their name, as in Permissions', 'aria-label': 'Name of the real person', 'data-k': 'subject' });
      who.oninput = () => set({ person: { real: true, subject: who.value.trim() || null } }, 'subject');
      parts.push(field('This is', choice('This is', String(item.person.real), [['false', 'Someone made up'], ['true', 'A real person']], v => set({ person: { real: v === 'true', subject: null } }), { key: 'real' })), item.person.real && who, item.person.real && el('p.muted', null, 'Studio needs their recorded permission before anything is sent.'));
    }
    if (style) parts.push(field('Look', choice('Look', String(item.realistic), [['false', 'Drawn or painted'], ['true', 'Realistic']], v => set({ realistic: v === 'true' }), { key: 'realistic' })));
    return [parts, []];

    function remove() {
      const { name } = find(id), changes = [{ do: 'bible', drop: [id] }], touched = app.shots().map(s => s.shot).map(s => ({ id: s.id, set: { ...(s.cast.some(c => c.character === id || c.wears?.includes(id)) ? { cast: s.cast.filter(c => c.character !== id).map(c => c.wears ? { ...c, wears: c.wears.filter(w => w !== id) } : c) } : {}), ...(s.props.includes(id) ? { props: s.props.filter(p => p !== id) } : {}), ...(s.place === id ? { place: null } : {}), ...(s.dialogue.some(d => d.character === id) ? { dialogue: s.dialogue.filter(d => d.character !== id) } : {}) } })).filter(c => Object.keys(c.set).length);
      if (touched.length) changes.unshift({ do: 'shots', list: touched });
      for (const s of app.story.scenes) if (s.place === id) changes.unshift({ do: 'scene', id: s.id, set: { place: null } });
      for (const b of app.story.bible) if (b.wears?.includes(id)) changes.unshift({ do: 'bible', put: [{ item: { ...b, wears: b.wears.filter(w => w !== id) } }] });
      const step = app.edit(changes);
      app.open('cast'); app.notice(`${name} was removed from the story.`, 'Undo', () => app.takeBack(step));
    }
  }
  return view;
}
