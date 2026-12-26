// The first screen: write or paste a story and get shots.
import { el, button, plural } from './kit.js';
import * as M from './model.js';
import { SHAPES } from './story.js';

export function startView(app, open) {
  const { host } = app;
  const text = el('textarea', { id: 'story-text', placeholder: 'Mara climbs the lighthouse stairs with a cold lantern. Halfway up, it begins to glow.', spellcheck: true }), about = el('p.muted');
  const shape = el('select', { 'aria-label': 'Shape' }, SHAPES.map(([w, h, n]) => el('option', { value: `${w}x${h}` }, n)));
  const go = button('Plan shots', plan, { kind: 'commit' }), stop = button('Stop', () => control?.abort());
  const wait = el('div.working', { hidden: true }, el('h2'), el('div.busy', { role: 'progressbar' }, el('i')), el('p.muted'), stop);
  const form = el('div.write', null, el('label', { htmlFor: 'story-text' }, 'Write or paste your story'), text,
    el('div.row', null, shape, host.example && button('Use an example', example), host.chooseStory && button('Open a story', () => app.attempt(async () => { const f = await host.chooseStory(); if (f) await open(f); })), el('span.gap'), go), about);
  const node = el('section.start', null, form, wait);
  let control = null;
  const count = () => { const n = text.value.trim().split(/\s+/).filter(Boolean).length; go.disabled = !n; about.textContent = n ? `${plural(n, 'word')}. Planning happens on this computer and costs nothing.` : 'A few lines are enough. A script with scene headings works too.'; };
  text.oninput = count;
  text.onkeydown = e => { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey) && !go.disabled) plan(); };
  /** Put in as typing, so Ctrl Z brings back what was there. */
  function example() {
    text.focus(); text.select();
    if (!document.execCommand('insertText', false, host.example)) text.value = host.example;
    text.setSelectionRange(0, 0); text.scrollTop = 0; count();
  }
  function busy(words, note = '') { form.hidden = Boolean(words); wait.hidden = !words; stop.hidden = !control; wait.firstChild.textContent = words || ''; wait.querySelector('p').textContent = note; wait.querySelector('.busy').setAttribute('aria-label', words || ''); }
  async function plan() {
    control = new AbortController();
    busy('Planning your shots', 'Finding the scenes, who is in them and what the camera should see.');
    try {
      const { signal } = control, shots = M.everyAction(await host.plan(text.value, { signal }));
      signal.throwIfAborted();
      if (!shots.shots.length) throw { message: 'No shots were found in this text. Add a sentence that says what happens.' };
      const title = shots.title || text.value.trim().split(/\n/).find(l => l && !/^(int|ext)/i.test(l))?.split(/\s+/).slice(0, 5).join(' ').replace(/[.,;:!?]+$/, '') || 'Untitled story';
      const folder = await host.newFolder(title);
      if (!folder) throw new DOMException('', 'AbortError');
      control = null; stop.hidden = true;
      const [width, height] = shape.value.split('x').map(Number);
      await app.call('story-create', { folder, title, rate: '24', width, height, shots });
      await open(folder);
      // A new film uses the model you have, so the first shot already shows its price.
      const c = app.ready()[0], model = c?.models[0];
      if (model) app.useModel(c, model, app.shots().map(s => s.shot.id));
      app.announce(`${plural(app.shots().length, 'shot')} planned.`);
      const covered = new Set(shots.shots.flatMap(s => s.covers)), out = (shots.omitted_beats || []).filter(b => !covered.has(b.beat));
      if (out.length) app.notice(`${out.length === 1 ? 'One line has' : out.length + ' lines have'} no shot: “${out[0].text.slice(0, 60)}”. ${out[0].reason}`);
    } catch (e) { if (e?.name !== 'AbortError') app.say(e); }
    finally { control = null; busy(null); }
  }
  if (!host.plan || !host.newFolder) go.hidden = true;
  count();
  return { node, busy: words => busy(words), focus: () => { text.value = ''; count(); text.focus(); } };
}
