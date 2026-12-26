// Where a clip's other tools live. A tool is one object passed to mountMedia({tools: [...]}):
//   {id, name, hint, group, fits(clip), view(ctx), many: {hint, action, run(clips)}}
// `view` opens beside the picture, in place of the tabs, so the picture, playback and ruler stay in reach.
// It returns its element, or {node, footer}. Everything it starts through ctx ends when it closes.
import { el, button, icon, openMenu } from './kit.js';

const GROUPS = ['Edit', 'Picture', 'Sound', 'Send'];

export function toolbox(app, tools) {
  const { scope, state, api } = app;
  const kinds = [...GROUPS, ...new Set(tools.map(t => t.group).filter(g => g && !GROUPS.includes(g)))];
  const open = button('Tools', () => menu(), { title: 'More to do with this clip' });
  open.append(icon('chevron')); open.classList.add('choice'); open.setAttribute('aria-haspopup', 'menu');
  const back = button('Back', () => close(), { glyph: 'back', hideLabel: true, title: 'Back to the clip (Esc)' }), title = el('h3', { tabIndex: -1 });
  const body = el('div.tool-body'), node = el('section.tool', { hidden: true }, el('div.tool-head', null, back, title), body);
  let now = null, part = null;

  const fits = (tool, clip) => Boolean(clip) && !clip.missing && (!tool.fits || tool.fits(clip));
  const head = () => { open.hidden = !tools.length || !app.clip || app.clip.missing; if (now && !fits(now, app.clip)) close(false); };
  function menu() {
    const items = [];
    for (const group of kinds) {
      const mine = tools.filter(t => (t.group || 'Edit') === group);
      if (!mine.length) continue;
      items.push({ heading: group }, ...mine.map(t => ({ label: t.name, hint: t.hint, disabled: !fits(t, app.clip), action: () => show(t) })));
    }
    openMenu(app, open, items, { label: 'Tools', align: 'right' });
  }

  function end() { part?.end(); part = null; state.extra = null; app.stage.overlay(null); body.replaceChildren(); }
  function show(tool) {
    end();
    now = tool; part = app.child();
    const mine = part, clip = app.clip, w = app.work;
    const context = {
      clip, scope: mine, notice: api.onNotice, pick: app.pick, mediaUrl: api.mediaUrl,
      get time() { return state.time; }, get duration() { return w.duration; }, get transcript() { return w.transcript; }, get shots() { return w.shots; }, get captions() { return w.captions; },
      seek: app.seek,
      /** What this tool keeps for this clip. save() is one step of Undo and is handed to the app to store.
          Listen for 'saved' to redraw after Undo. The value must be plain data. */
      get saved() { return w.tools[tool.id]; },
      save(value, label = tool.name) { const old = w.tools[tool.id]; w.tools[tool.id] = value; app.record('tool:' + tool.id, label, old, value, w); if (!mine.ended) app.emit('saved'); },
      undoButton: () => { const b = app.undoButton(); mine.onEnd(() => app.dropUndo(b)); return b; },
      on: (topic, action) => mine.onEnd(app.on(topic, action)),
      /** Same job strip, Stop button and progress as everything else. */
      run: (preset, settings, { label = tool.name, progress } = {}) => app.job({ clip, kind: 'tool-' + tool.id, label, preset, settings, progress }),
      /** An element laid exactly over the picture, for a crop, a split or a mask. */
      overlay: content => { if (!mine.ended) app.stage.overlay(content); },
      /** One extra lane on the ruler: marks are {start, end, yours, wrong}. */
      lane: (name, marks) => { if (mine.ended) return; state.extra = marks && { name, marks: marks.slice().sort((a, b) => a.start - b.start) }; app.emit('extra'); },
    };
    title.textContent = tool.name; node.hidden = false; app.root.classList.add('tooling');
    try {
      const made = tool.view(context), content = made?.node || made;
      body.replaceChildren(...[content, made?.footer && el('footer', null, made.footer)].filter(Boolean));
    } catch (error) { body.replaceChildren(el('div.message', { role: 'alert' }, el('h3', null, 'This tool did not open'), el('p', null, error.message))); }
    title.focus({ preventScroll: true }); app.emit('extra');
  }
  function close(focus = true) {
    if (!now) return false;
    now = null; end(); node.hidden = true; app.root.classList.remove('tooling'); app.emit('extra');
    if (focus) open.focus({ preventScroll: true });
    return true;
  }
  /** Moving to another clip keeps the tool open when it still fits. */
  app.on('clip', () => { head(); if (now) { if (fits(now, app.clip)) { const had = document.activeElement; show(now); if (had?.isConnected) had.focus({ preventScroll: true }); } else close(false); } });
  app.on('library', head);
  return { open, node, get id() { return now?.id; }, show: id => { const t = tools.find(x => x.id === id); if (t && fits(t, app.clip)) show(t); }, close, many: tools.filter(t => t.many) };
}
