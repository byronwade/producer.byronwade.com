// Where the picture changes. Marks made by a person are kept through every new pass.
import { el, button, clock, setText, plural, List } from './kit.js';
import * as shape from './adapters.js';

const NAMES = { cut: 'Cut', fade: 'Fade', dissolve: 'Dissolve' };

export function shotView(app) {
  const { scope, state } = app;
  const summary = el('span.note'), undo = app.undoButton();
  const add = button('Add here', () => app.addShot(), { title: 'Add a boundary at the playhead (M)' });
  const drop = button('Remove', () => app.removeShot(), { title: 'Remove the chosen boundary (Delete)' });
  const again = button('Find again', () => app.findShots(app.clip), { title: 'Looks for shots again and keeps the marks you added or removed' });
  const list = new List(scope, {
    label: 'Shot boundaries', rowHeight: 54,
    make: () => el('div.shot', null, el('canvas', { width: 144, height: 81 }), el('span.what'), el('span.time'), el('small')),
    fill: (row, i) => {
      const { marks } = app.work.shots, m = marks[i], [picture, what, time, note] = row.children;
      setText(what, m.person ? 'Your cut' : NAMES[m.kind]);
      what.classList.toggle('yours', m.person);
      setText(time, clock(m.time, 2));
      const next = marks[i + 1]?.time ?? app.work.duration;
      setText(note, next ? `Shot lasts ${(next - m.time).toFixed(1)} s` : '');
      const c = picture.getContext('2d'), at = Math.round(m.end + .6), image = app.clip.video && app.pictures.get(app.clip.path, at, redraw);
      if (image) c.drawImage(image, 0, 0, 144, 81); else c.clearRect(0, 0, 144, 81);
    },
    onPick: i => { state.mark = app.work.shots.marks[i]; app.seek(state.mark.time); app.emit('picked'); tools(); },
    onKey: e => { if (e.key === 'Delete') { app.removeShot(); return true; } },
  });
  const redraw = () => scope.frame('shot-pictures', () => { if (app.work?.shots) list.refresh(); });
  const editing = el('div.tools', null, add, drop, undo);
  const foot = el('footer', null, summary, again);
  const beatText = el('span.note'), beatButton = button('Find beats', () => app.findBeats(app.clip), { title: 'Marks the beat of the music on the timeline' });
  const beats = el('footer.beats', null, beatText, beatButton);
  const holder = el('div.holder'), node = el('div.view', { hidden: true }, holder, editing, list.node, foot, beats);
  let shownMarks = null;

  function tools() { drop.disabled = !state.mark || !app.work?.shots?.marks.includes(state.mark); }
  function build() {
    const w = app.work, clip = app.clip, result = w?.shots, working = app.busy(clip?.id, 'shots');
    for (const n of [editing, list.node, foot]) n.hidden = !result;
    holder.hidden = Boolean(result);
    beats.hidden = !clip || clip.missing || clip.tracks === 0;
    setText(beatText, app.failure(clip?.id, 'beats') || (w?.beats ? (w.beats.marks.length ? plural(w.beats.marks.length, 'beat') + (w.beats.tempo ? `, ${Math.round(w.beats.tempo)} a minute` : '') : w.beats.why || 'No steady beat was found') : 'Music in this clip?'));
    beatButton.disabled = app.busy(clip?.id, 'beats');
    setText(beatButton.firstChild, beatButton.disabled ? 'Listening…' : w?.beats ? 'Listen again' : 'Find beats');
    again.disabled = working; setText(again.firstChild, working ? 'Looking…' : 'Find again');
    if (!result) {
      shownMarks = null;
      holder.replaceChildren(clip && !clip.video && !clip.missing
        ? app.blank({ title: 'This clip has no picture', text: 'Shots are found from the picture. Beats still work.' })
        : app.blank({ title: 'No shots found yet', text: 'Finds hard cuts, fades and dissolves. You can add or remove any of them.', action: 'Find shots', kind: 'shots', working, run: () => app.findShots(clip) }));
      return;
    }
    if (shownMarks !== result.marks) {
      shownMarks = result.marks;
      const yours = result.marks.filter(m => m.person).length, gone = result.edits.remove.length;
      setText(summary, plural(result.marks.length, 'boundary', 'boundaries') + (yours ? `, ${yours} yours` : '') + (gone ? `, ${gone} removed` : ''));
      list.set(result.marks.length, result.marks.indexOf(state.mark));
      if (list.active >= 0) list.reveal(list.active);
    }
    tools();
  }
  app.on('clip', () => { state.mark = null; build(); }); app.on('marks', build); app.on('job', build);
  app.on('pick-mark', () => { const i = app.work.shots?.marks.indexOf(state.mark); if (i >= 0) list.pick(i, { quiet: true }); tools(); });
  return { node, focus: () => (list.node.hidden ? holder.querySelector('button') : list.node)?.focus() };
}
