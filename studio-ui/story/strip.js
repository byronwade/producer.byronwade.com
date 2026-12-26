// The film as a strip of shots. Only what is on screen exists, however long the film is.
import { el, button, setText, clamp, clock, plural, openMenu, dragFrom } from './kit.js';
import * as M from './model.js';

const PER_SECOND = 24, LEAST = 82, MOST = 230, GAP = 3, BREAK = 14;

export function stripView(app) {
  const { scope } = app, tiles = new Map(), spare = [], heads = new Map();
  const space = el('div.space'), playhead = el('div.playhead', { 'aria-hidden': 'true' }), slot = el('div.slot', { hidden: true });
  const track = el('div.track', { role: 'listbox', tabIndex: 0, 'aria-label': 'Shots', 'aria-multiselectable': 'true', 'aria-orientation': 'horizontal' }, space);
  const count = el('span.count'), pick = button('Select', () => openMenu(app, pick, menu(), { label: 'Select shots' }), { after: 'chevron', key: 'pick' });
  const add = button('Add shot', () => app.addShot(), { glyph: 'plus', title: 'New shot after this one, N' });
  const place = button('Scene', () => openMenu(app, place, sceneMenu(app.current?.scene || app.story.scenes.at(-1)), { label: 'Scene' }), { after: 'chevron', key: 'scene', title: 'Add, name, move or split scenes' });
  const node = el('section.strip', { 'aria-label': 'Film' }, el('header', null, count, el('span.gap'), place, pick, add), track);
  space.append(playhead, slot);
  let lefts = [], widths = [], full = 0, width = 0, scroll = 0, of = null;

  function measure() {
    if (of === app.story) return;
    of = app.story;
    const all = app.shots();
    let x = 12; lefts = []; widths = [];
    for (const s of all) { if (s.first && s.index) x += BREAK; const w = Math.round(clamp(s.shot.seconds * PER_SECOND, LEAST, MOST)); lefts.push(x); widths.push(w); x += w + GAP; }
    full = x + 12;
    space.style.width = full + 'px';
    heads.forEach(h => h.remove()); heads.clear();
  }
  const near = x => { let low = 0, high = lefts.length - 1; while (low < high) { const mid = (low + high + 1) >> 1; if (lefts[mid] <= x) low = mid; else high = mid - 1; } return low; };

  const make = () => el('div.tile', { role: 'option' }, el('div.thumb', null, el('img', { alt: '', draggable: false }), el('p'), el('span.fake', { hidden: true }, 'Stand-in')), el('div.under', null, el('strong'), el('span')), el('div.kind'));
  function fill(tile, s) {
    const { shot } = s, version = app.version(shot.chosen), job = app.job(shot.id), m = M.mark(shot, app.status[shot.id], job, version), [thumb, under, kind] = tile.children, [img, text, fake] = thumb.children;
    setText(under.firstChild, shot.number); setText(under.lastChild, shot.seconds + ' s');
    setText(kind, m.word); kind.dataset.tone = m.tone;
    thumb.classList.toggle('empty', !version); setText(text, version ? '' : shot.description || 'No description yet');
    img.hidden = !version; fake.hidden = !version?.made.stand_in;
    if (version) app.picture(img, app.poster(version), 240); else img.wanted = null;
    tile.title = version ? shot.description : '';
    tile.setAttribute('aria-label', `Shot ${shot.number}, ${m.word}${fake.hidden ? '' : ', stand-in, not real footage'}, ${shot.seconds} seconds. ${shot.description}`);
  }
  let stale = true;
  function draw() {
    if (!width || !app.story) return;
    measure();
    const all = app.shots(), from = Math.max(0, near(scroll) - 2), to = Math.min(all.length, near(scroll + width) + 3), active = app.current?.index ?? -1;
    for (const [i, t] of tiles) if (i < from && i !== active || i >= to && i !== active) { tiles.delete(i); spare.push(t); }
    const put = i => {
      let t = tiles.get(i);
      const fresh = !t;
      if (fresh) { t = spare.pop() || space.insertBefore(make(), playhead); t.hidden = false; tiles.set(i, t); }
      if (fresh || stale) {
        t.style.transform = `translateX(${lefts[i]}px)`; t.style.width = widths[i] + 'px';
        t.id = 'story-shot-' + i; t.dataset.i = i;
        t.setAttribute('aria-posinset', i + 1); t.setAttribute('aria-setsize', all.length);
        fill(t, all[i]);
      }
      t.setAttribute('aria-selected', String(app.selection.has(all[i].shot.id)));
      t.classList.toggle('active', i === active);
      if (all[i].first && !heads.has(i)) { const { scene } = all[i], h = el('div.scene-name', { tabIndex: -1, title: scene.heading }, el('strong', null, scene.number), ' ' + scene.heading); h.scene = scene.id; h.style.transform = `translateX(${lefts[i]}px)`; let end = i; while (all[end + 1] && !all[end + 1].first) end++; h.style.width = lefts[end] + widths[end] - lefts[i] + 'px'; space.append(h); heads.set(i, h); }
    };
    for (let i = from; i < to; i++) put(i);
    if (active >= 0) { put(active); track.setAttribute('aria-activedescendant', 'story-shot-' + active); } else track.removeAttribute('aria-activedescendant');
    for (const [i, h] of heads) if (i < from - 40 || i > to) { h.remove(); heads.delete(i); }
    spare.forEach(t => { if (!t.hidden) { t.hidden = true; t.removeAttribute('id'); } });
    stale = false;
  }
  const redraw = again => { stale ||= again; scope.frame('strip', draw); };
  function reveal(i, calm) {
    if (i < 0 || !width) return;
    const l = lefts[i] - 40, r = lefts[i] + widths[i] + 40;
    if (l < scroll || r > scroll + width) track.scrollTo({ left: calm ? l : l < scroll ? l : r - width, behavior: 'instant' });
  }
  function head() {
    const s = app.story && M.at(app.story, app.time);
    if (!s) { playhead.hidden = true; return; }
    measure(); playhead.hidden = false;
    playhead.style.transform = `translateX(${lefts[s.index] + clamp((app.time - s.start) / s.shot.seconds, 0, 1) * widths[s.index]}px)`;
    if (app.playing) reveal(s.index, true);
  }
  function title() {
    if (!app.story) return;
    const n = app.shots().length, picked = app.selection.size;
    setText(count, picked > 1 ? `${picked} of ${plural(n, 'shot')} selected` : `${plural(n, 'shot')}, ${clock(M.total(app.story))}`);
    pick.disabled = !n;
  }
  function sceneMenu(scene) {
    if (!scene) return [{ label: 'New scene', action: () => app.sceneAfter(null) }];
    const full = app.story.scenes.filter(s => s.shots.length), at = full.findIndex(s => s.id === scene.id), here = app.current?.scene.id === scene.id && app.current.shot, bare = app.story.scenes.filter(s => !s.shots.length), numbers = M.renumber(app.story);
    return [{ heading: `Scene ${scene.number}, ${scene.heading}` },
      { label: 'Name, place and time', action: () => app.sceneSettings(scene.id) },
      { label: 'New scene after this', action: () => app.sceneAfter(scene) },
      here && { label: `Start a new scene at ${here.number}`, disabled: scene.shots[0].id === here.id, action: () => app.sceneFrom(here.id) },
      { label: 'Move earlier', disabled: at < 1, action: () => app.sceneMove(scene, -1) }, { label: 'Move later', disabled: at < 0 || at === full.length - 1, action: () => app.sceneMove(scene, 1) },
      { label: 'Join with the scene before', disabled: app.story.scenes[0].id === scene.id || !scene.shots.length, action: () => app.sceneJoin(scene) },
      { label: 'Number scenes and shots in order', disabled: !numbers.length, action: () => app.edit(numbers) },
      ...(bare.length ? [{ heading: 'Without shots' }, ...bare.slice(0, 8).map(s => ({ label: `Add a shot to ${s.number}, ${s.heading}`, action: () => app.addShot(s) }))] : []),
      'rule', { label: `Remove scene and ${scene.shots.length === 1 ? 'its shot' : 'its shots'}`, danger: true, disabled: !scene.shots.length || full.length < 2, action: () => app.sceneRemove(scene) }];
  }
  function menu() {
    const groups = new Map(), all = app.shots();
    for (const { shot } of all) { const w = M.mark(shot, app.status[shot.id], app.job(shot.id), app.version(shot.chosen)).word; if (!groups.has(w)) groups.set(w, []); groups.get(w).push(shot.id); }
    const scene = app.current?.scene;
    return [{ label: 'All shots', hint: String(all.length), action: () => app.selectAll(all.map(s => s.shot.id)) }, scene && { label: 'This scene', hint: String(scene.shots.length), action: () => app.selectAll(scene.shots.map(s => s.id)) }, 'rule',
      ...[...groups].map(([w, ids]) => ({ label: w, hint: String(ids.length), action: () => { app.selectAll(ids); reveal(app.current.index); } })),
      ...(app.story.bible.some(b => b.kind === 'character') ? [{ heading: 'With' }] : []),
      ...app.story.bible.filter(b => b.kind === 'character').slice(0, 8).map(b => ({ b, ids: M.uses(app.story, b.id) })).filter(x => x.ids.length).map(x => ({ label: x.b.name, hint: String(x.ids.length), action: () => app.selectAll(x.ids) }))];
  }

  const tileAt = (x, y) => document.elementFromPoint(x, y)?.closest?.('.tile');
  app.tileAt = tileAt;
  app.markTile = t => { space.querySelector('.drop-here')?.classList.remove('drop-here'); t?.classList.add('drop-here'); };
  dragFrom(scope, track, {
    find: e => e.target.closest('.tile'),
    label: t => { const s = app.shots()[t.dataset.i]; if (!app.selection.has(s.shot.id)) app.select(s.shot.id); return app.selection.size > 1 ? plural(app.selection.size, 'shot') : 'Shot ' + s.shot.number; },
    over: x => {
      const r = track.getBoundingClientRect(), at = x - r.left + scroll, all = app.shots();
      if (x < r.left + 40) track.scrollLeft -= 14; else if (x > r.right - 40) track.scrollLeft += 14;
      const i = near(at), after = at > lefts[i] + widths[i] / 2; slot.hidden = false; slot.at = { i, after, scene: all[i].scene.id };
      slot.style.transform = `translateX(${after ? lefts[i] + widths[i] : lefts[i] - 3}px)`;
    },
    drop: () => {
      const { i, after, scene } = slot.at, all = app.shots(), next = all[after ? i + 1 : i];
      let target = next; while (target && app.selection.has(target.shot.id)) target = all[target.index + 1];
      app.moveShots(target?.scene.id === scene ? target.shot.id : null, scene);
    },
    end: () => { slot.hidden = true; },
  });
  scope.on(track, 'click', e => { const t = e.target.closest('.tile'); if (t) { app.stage.pause(); if (app.side !== 'cast') { app.side = 'shot'; app.item = null; } app.select(app.shots()[t.dataset.i].shot.id, { extend: e.shiftKey, toggle: e.ctrlKey || e.metaKey }); } });
  // A scene's name opens the same menu as the Scene button. The keyboard uses the button.
  const nameAt = e => { const h = e.target.closest('.scene-name'), scene = h && app.story.scenes.find(s => s.id === h.scene); if (scene) openMenu(app, h, sceneMenu(scene), { label: 'Scene' }); return scene; };
  scope.on(track, 'click', nameAt); scope.on(track, 'contextmenu', e => { if (nameAt(e)) e.preventDefault(); });
  scope.on(track, 'dblclick', e => { if (e.target.closest('.tile')) app.panel.write(); });
  scope.on(track, 'scroll', () => { scroll = track.scrollLeft; redraw(false); }, { passive: true });
  scope.on(track, 'wheel', e => { if (!e.deltaX && !e.shiftKey && full > width) { track.scrollLeft += e.deltaY; e.preventDefault(); } }, { passive: false });
  scope.resize(track, entries => { width = entries[0].contentRect.width; redraw(false); scope.frame('head', head); });
  app.on('story', () => { redraw(true); title(); scope.frame('head', head); });
  app.on('status', () => redraw(true)); app.on('jobs', () => redraw(true));
  app.on('select', () => { if (!app.story) return; measure(); title(); reveal(app.current?.index ?? -1); redraw(false); });
  app.on('time', () => scope.frame('head', head));
  return { node };
}
