// Faults with their times, and loudness before and after.
import { el, button, clock, setText, plural, List, baseName } from './kit.js';
import * as shape from './adapters.js';

const TARGETS = [[-14, 'YouTube, streaming, −14'], [-16, 'Podcasts, −16'], [-23, 'European TV, −23'], [-24, 'US TV, −24']];
const db = (value, unit) => value === null ? 'Not measured' : `${value < 0 ? '−' : ''}${Math.abs(value).toFixed(1)} ${unit}`;

export function checkView(app) {
  const { scope, state } = app;
  const heading = el('h3'), again = button('Check again', () => app.check(app.clip));
  const list = new List(scope, {
    label: 'Faults', rowHeight: 44,
    make: () => el('div.fault', null, el('span.what'), el('span.time'), el('small')),
    fill: (row, i) => {
      const f = app.work.checks.flags[i], [what, time, note] = row.children;
      setText(what, f.name);
      setText(time, f.whole ? 'Whole file' : clock(f.start, 1) + (f.end - f.start >= .1 ? ' to ' + clock(f.end, 1) : ''));
      setText(note, f.note + (f.track ? ` Audio track ${f.track + 1}.` : ''));
      note.title = f.detail;
    },
    onPick: i => { const f = app.work.checks.flags[i]; state.flag = f; if (!f.whole) app.seek(f.start); app.emit('picked'); },
  });
  const holder = el('div.holder'), clean = el('p.clean', { hidden: true }, 'No black, frozen, silent, clipped or damaged parts were found.');
  const top = el('div.section-head', null, heading, again);

  const target = el('select', { 'aria-label': 'Loudness target' }, TARGETS.map(([v, name]) => el('option', { value: v }, name)));
  const track = el('select', { 'aria-label': 'Audio track' });
  const match = button('Match', () => loudness(), { kind: 'solid' });
  const meter = el('div.meter', { hidden: true }), said = el('p.said-sound'), short = el('span.brief');
  const sound = el('div.loudness', null, el('div.section-head', null, el('h3', null, 'Loudness'), short), meter, said, el('div.match-row', null, target, track, match));
  const node = el('div.view', { hidden: true }, holder, top, clean, list.node, sound);
  let shownFlags = null;

  function build() {
    const w = app.work, result = w?.checks, clip = app.clip;
    top.hidden = !result; list.node.hidden = !result?.flags.length; clean.hidden = !result || result.flags.length > 0;
    holder.hidden = Boolean(result);
    sound.hidden = !clip || clip.missing || clip.tracks === 0;
    if (!result) {
      shownFlags = null;
      holder.replaceChildren(app.blank({ title: 'Not checked yet', text: 'Looks for black, frozen, silent, clipped or damaged parts.', action: 'Check quality', kind: 'checks', working: app.busy(clip?.id, 'checks'), run: () => app.check(clip) }));
    } else if (shownFlags !== result) {
      shownFlags = result;
      setText(heading, result.flags.length ? plural(result.flags.length, 'fault') : 'No faults found');
      list.set(result.flags.length, result.flags.indexOf(state.flag));
    }
    again.disabled = app.busy(clip?.id, 'checks');
    level();
  }

  function level() {
    const w = app.work, clip = app.clip;
    if (!clip) return;
    const r = w.loudness, working = app.busy(clip.id, 'loudness'), many = (clip.tracks || 1) > 1;
    if (track.options.length !== (clip.tracks || 1)) track.replaceChildren(...Array.from({ length: clip.tracks || 1 }, (_, i) => el('option', { value: i }, 'Track ' + (i + 1))));
    track.hidden = !many;
    match.disabled = working; setText(match.firstChild, working ? 'Working…' : 'Match');
    meter.hidden = !r;
    if (!r) {
      const failed = app.failure(clip.id, 'loudness');
      setText(said, failed || 'Makes a new file at one steady level. The original is not changed.' + (many ? ' The new file keeps only the track you choose.' : clip.tracks === null ? ' It uses the first sound track. If there are more, you can choose another afterwards.' : ''));
      said.classList.toggle('wrong', Boolean(failed)); setText(short, '');
      return;
    }
    said.classList.remove('wrong');
    setText(short, `${db(r.before.lufs, '').trim()} to ${db(r.after.lufs, 'LUFS')}`);
    const place = v => Math.max(0, Math.min(100, (v + 40) / 34 * 100));
    const line = (name, l) => el('div.level', null, el('span', null, name), el('div.bar', null, l.lufs !== null && el('i', { style: `width:${place(l.lufs)}%` })), el('b', null, db(l.lufs, 'LUFS')));
    const goal = r.target === null ? null : el('div.goal', { 'aria-hidden': 'true' }, el('i', { style: `left:${place(r.target)}%` }));
    meter.replaceChildren(line('Before', r.before), line('After', r.after), goal || '');
    meter.classList.toggle('after', true);
    const turned = r.gain === null ? 'The level was changed.' : `Turned ${r.gain < 0 ? 'down' : 'up'} ${Math.abs(r.gain).toFixed(1)} dB.`;
    const how = !r.known ? '' : r.limited ? ` A limiter held the peaks under ${db(r.ceiling, 'dBTP')}.` : ' Nothing else was changed.';
    const kept = r.tracks > 1 ? ` The new file keeps only track ${(r.track ?? 0) + 1} of ${r.tracks}.` : '';
    said.replaceChildren(`${turned}${how}${kept}`, r.after.peak !== null ? ` Highest peak ${db(r.after.peak, 'dBTP')}.` : '', el('br'), r.output && el('span.path', { title: r.output }, 'Saved as ' + baseName(r.output)));
    said.title = said.textContent;
  }
  const loudness = () => {
    const clip = app.clip, work = app.work;
    return app.job({ clip, kind: 'loudness', label: 'Matching loudness', preset: shape.PRESET.loudness, settings: shape.loudnessSettings(clip.path, Number(target.value), -1.5, Number(track.value || 0)) })
      .then(result => {
        work.loudness = shape.loudness(result);
        // This is the first place that says how many sound tracks the file has.
        if (work.loudness.tracks) { clip.tracks = work.loudness.tracks; clip.found = true; }
        app.emit('marks');
      }).catch(() => app.emit('marks'));
  };
  app.on('clip', () => { state.flag = null; track.value = '0'; build(); }); app.on('marks', build); app.on('job', build);
  app.on('pick-flag', () => { const i = app.work.checks?.flags.indexOf(state.flag); if (i >= 0) list.pick(i, { quiet: true }); });
  return { node, focus: () => (list.node.hidden ? node.querySelector('.holder button,.section-head button') : list.node)?.focus() };
}
