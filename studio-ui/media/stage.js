// The clip's name and actions, its picture, playback, captions over the picture, and finding a lost file.
import { el, button, icon, clock, clamp, setText, baseName, folderOf, size, openMenu, plural } from './kit.js';
import * as shape from './adapters.js';
import { wrap } from './captions.js';

export function stage(app) {
  const { scope, state, api } = app;

  // Name and actions
  const name = el('h2'), about = el('p');
  const prepare = button('Prepare', () => app.prepare([app.clip]), { title: 'Checks quality, finds shots and writes a transcript. The file is not changed.' });
  const details = button('Details', () => app.open('details', [app.clip]), { title: 'Tags, rating and note' });
  const send = button('Export timeline', () => app.open('export', [app.clip]), { kind: 'commit', title: 'Makes a timeline file for another editor, with your shot marks' });
  const top = el('header.clip-head', null, el('div.title', null, name, about), prepare, details, send);

  // Picture
  const video = el('video', { preload: 'metadata', playsInline: true, tabIndex: -1 });
  const caption = el('div.caption', { 'aria-hidden': 'true' });
  const guide = el('div.guide', { hidden: true, 'aria-hidden': 'true' });
  const frame = el('div.frame', null, video, el('p.only', null, 'Sound only'), guide, caption), layer = el('div.layer', { hidden: true });
  frame.append(layer);
  const instead = el('div.instead', { hidden: true });
  const well = el('div.well', null, frame, instead);

  // Playback
  const play = button('Play', () => toggle(), { kind: 'play', glyph: 'play', hideLabel: true, title: 'Play (Space)' });
  const now = el('output.now', { 'aria-label': 'Current time' }), length = el('span.length');
  const mute = button('Mute', () => { video.muted = !video.muted; sound(); }, { glyph: 'sound', hideLabel: true });
  const safe = button('Safe area', () => { state.safe = !state.safe; safe.setAttribute('aria-pressed', String(state.safe)); guide.hidden = !state.safe; }, { glyph: 'safe', hideLabel: true, pressed: false, title: 'Show the safe area' });
  const quality = button('Original', () => qualityMenu(), { kind: 'choice' });
  quality.setAttribute('aria-haspopup', 'menu'); quality.append(icon('chevron'));
  const transport = el('div.transport', null, play, now, length, el('span.gap'), quality, safe, mute);
  const node = el('section.stage', { 'aria-label': 'Picture' }, well, transport);

  let ticket = 0, waiting = null, cueShown = null, opened = '';
  const place = clip => clip ? clip.path + '|' + clip.missing : '';

  function sound() { mute.replaceChildren(icon(video.muted ? 'muted' : 'sound')); mute.setAttribute('aria-label', video.muted ? 'Unmute' : 'Mute'); mute.title = video.muted ? 'Unmute' : 'Mute'; }

  async function load(keep = 0) {
    const mine = ++ticket, clip = app.clip;
    opened = place(clip);
    video.pause(); video.removeAttribute('poster'); state.playing = false; buttonState();
    cueShown = undefined; time();
    head(); app.root.classList.toggle('lost-clip', !clip || Boolean(clip.missing)); frame.classList.toggle('sound', clip?.video === false);
    if (!clip) { video.removeAttribute('src'); video.load(); show(empty()); return; }
    if (clip.missing) { video.removeAttribute('src'); video.load(); show(lost(clip)); return; }
    if (clip.still) { video.removeAttribute('src'); video.load(); show(null); still(clip, mine); return; }
    show(null);
    const proxied = clip.proxy && !state.original;
    let url = null;
    try { url = await api.mediaUrl(proxied ? clip.proxy.path : clip.path, { kind: 'media' }); } catch { /* handled below */ }
    if (mine !== ticket || scope.ended) return;
    if (!url) { show(cannot(clip)); return; }
    waiting = keep;
    video.src = url;
    if (clip.video) poster(clip, mine);
  }
  /** A still has nothing to play, so its picture takes the place of the player. */
  async function still(clip, mine) {
    let url = null;
    try { url = await api.mediaUrl(clip.path, { kind: 'thumb', time: 0, large: true }); } catch { /* handled below */ }
    if (mine !== ticket || scope.ended) return;
    show(url ? el('img.still', { src: url, alt: clip.name }) : el('div.message', null, el('h3', null, 'No preview for this picture'), el('p', null, 'The file is in its place, but it cannot be shown here.')));
  }
  async function poster(clip, mine) {
    try { const url = await api.mediaUrl(clip.path, { kind: 'thumb', time: clip.thumb ?? 1, large: true }); if (mine === ticket && url) video.poster = url; } catch { /* a picture is optional */ }
  }

  const show = content => { instead.hidden = !content; frame.hidden = Boolean(content); transport.classList.toggle('off', Boolean(content)); instead.replaceChildren(...(content ? [content] : [])); };
  const empty = () => state.loading ? el('div.message', { role: 'status' }, el('p', null, 'Opening the library…'))
    : state.trouble ? el('div.message', { role: 'alert' }, el('h3', null, 'The library did not open'), el('p', null, state.trouble), button('Try again', () => app.load(), { kind: 'solid' }))
    : el('div.message', null, el('h3', null, app.items.length ? 'Select a clip' : 'No footage yet'),
    el('p', null, app.items.length ? 'Choose a clip on the left to see its picture, words and shots.' : 'Copy a card, and every file is compared with its original. Or add a folder that is already on this computer.'),
    !app.items.length && el('div.pair', null, button('Copy from card', () => app.open('copy'), { kind: 'commit' }), button('Add a folder', () => app.addFolder())));
  // A file with no known length was never read, so nothing else is promised for it.
  const cannot = clip => clip.problem || !app.work.duration
    ? el('div.message', null, el('h3', null, 'This file cannot be read'), el('p', null, (clip.problem ? clip.problem.replace(/\.?$/, '. ') : '') + 'It may be empty, damaged or only partly copied. Copy it from the card again if you can.'))
    : el('div.message', null, el('h3', null, clip.video ? 'No preview for this file' : 'This sound cannot be played here'), el('p', null, 'It can still be checked, transcribed and exported.' + (clip.video ? ' A proxy gives it a picture here.' : '')),
    clip.video && button('Make a proxy', () => makeProxy(clip).catch(app.tell), { kind: 'solid' }));

  app.on('items', () => { if (!app.clip) show(empty()); });
  scope.on(video, 'error', () => { if (video.getAttribute('src') && app.clip && !app.clip.missing) show(cannot(app.clip)); });
  scope.on(video, 'loadedmetadata', () => {
    if (video.videoWidth) frame.style.setProperty('--shape', video.videoWidth / video.videoHeight);
    if (app.work && !app.work.duration && Number.isFinite(video.duration)) { app.work.duration = video.duration; app.emit('duration'); head(); }
    // Asking for a moment also replaces the small poster with the real picture.
    video.currentTime = waiting || .001;
    waiting = null; time();
  });
  scope.on(video, 'play', () => { state.playing = true; buttonState(); step(); });
  scope.on(video, 'pause', () => { state.playing = false; buttonState(); app.setTime(video.currentTime < .01 ? 0 : video.currentTime); });
  scope.on(video, 'click', () => toggle());
  const step = () => { if (!state.playing || app.asleep) return; app.setTime(video.currentTime); scope.frame('play', step); };

  function toggle() {
    if (transport.classList.contains('off') || !video.getAttribute('src')) return;
    if (video.paused) { if (video.ended || state.time >= app.work.duration - .05) video.currentTime = 0; video.play().catch(() => api.onNotice('This file cannot be played here.')); }
    else video.pause();
  }
  function buttonState() {
    const label = state.playing ? 'Pause' : 'Play';
    if (play.getAttribute('aria-label') === label) return;
    play.replaceChildren(icon(state.playing ? 'pause' : 'play')); play.setAttribute('aria-label', label); play.title = label + ' (Space)';
  }

  function head() {
    const clip = app.clip;
    top.hidden = !clip;
    if (!clip) { setText(length, ''); return; }
    setText(name, clip.name); name.title = clip.path;
    setText(about, clip.missing ? 'File not found' : [shape.detail(clip), app.work.duration > 0 && clock(app.work.duration), size(clip.bytes)].filter(Boolean).join(', '));
    const w = app.work, ready = w.checks && (w.shots || !clip.video) && (w.transcript || clip.tracks === 0);
    prepare.hidden = clip.missing || clip.still || Boolean(ready && !app.busy(clip.id));
    prepare.disabled = app.busy(clip.id);
    setText(prepare.lastChild, app.busy(clip.id) ? 'Working…' : 'Prepare');
    send.disabled = clip.missing || clip.still;
    quality.hidden = clip.missing || !clip.video || clip.still;
    setText(quality.firstChild, clip.proxy && !state.original ? 'Proxy' : 'Original');
    quality.title = clip.proxy && !state.original ? 'Playing a smaller copy. Exports use the original.' : 'Playing the original file';
    setText(length, '/ ' + clock(w.duration));
  }

  function time() {
    setText(now, clock(state.time, 2));
    const cues = app.work?.captions;
    const cue = cues?.find(c => c.start <= state.time + .001 && c.end > state.time) || null;
    const key = cue ? cue.text : null;
    if (key === cueShown) return;
    cueShown = key;
    caption.replaceChildren(...(cue ? wrap(cue.text).map(line => el('span', null, line)) : []));
  }

  // Proxies
  const makeProxy = clip => app.job({ clip, kind: 'proxy', label: 'Making a proxy', preset: shape.PRESET.proxy, settings: shape.proxySettings(clip.path) }).then(result => {
    clip.proxy = shape.proxy(result);
    if (!clip.proxy) throw new Error('No proxy was made.');
    if (clip.proxy.notes.length) api.onNotice(clip.proxy.notes[0]);
    state.original = false; app.emit('library');
    if (app.clip === clip) load(state.time);
  });
  function qualityMenu() {
    const clip = app.clip, swap = original => { state.original = original; load(state.time); };
    openMenu(app, quality, [
      { label: 'Original', hint: 'Full quality', checked: !clip.proxy || state.original === true, action: () => swap(true) },
      { label: 'Proxy', hint: clip.proxy ? [clip.proxy.height && clip.proxy.height + 'p', size(clip.proxy.bytes)].filter(Boolean).join(', ') + clip.proxy.notes.map(n => '. ' + n).join('').replace(/^\. $/, '') || 'Smoother to play' : 'Not made yet', checked: Boolean(clip.proxy) && !state.original, disabled: !clip.proxy, action: () => swap(false) },
      'rule',
      clip.proxy
        ? { label: 'Discard proxy', hint: 'Deletes the copy made for playback. The original stays.', danger: true, action: () => app.job({ clip, kind: 'proxy', label: 'Discarding the proxy', preset: shape.PRESET.discardProxy, settings: shape.discardSettings(clip) }).then(() => { clip.proxy = null; app.emit('library'); if (app.clip === clip) load(state.time); }).catch(app.tell) }
        : { label: 'Make a proxy', hint: 'A new file that is easier to play. The original is only read.', action: () => makeProxy(clip).catch(app.tell) },
    ], { label: 'Playback quality', align: 'right' });
  }

  // A file that has moved
  function lost(clip) {
    const box = el('div.lost'), old = el('p.path', null, folderOf(clip.path));
    const intro = el('div.message', null, el('h3', null, `“${clip.name}” is not where it was`), old,
      el('p', null, 'Choose a folder to search. Nothing is moved or renamed, and your marks and captions are kept.'),
      button('Find in a folder', () => search(), { kind: 'commit' }));
    box.append(intro);
    const search = async () => {
      const folder = await app.pick({ kind: 'folder', title: 'Search for ' + clip.name });
      if (!folder) return;
      intro.replaceChildren(el('h3', null, 'Searching…'), el('p.path', null, folder));
      try {
        const found = shape.relinked(await app.job({ clip, kind: 'relink', label: 'Searching for the file', preset: shape.PRESET.relink, settings: shape.relinkSettings(clip, folder) }));
        if (app.clip === clip && !scope.ended) compare(found, folder);
      } catch (error) { if (app.clip === clip && !scope.ended) intro.replaceChildren(el('h3', null, 'The search did not finish'), el('p', null, shape.problem(error)), button('Choose another folder', search)); }
    };
    const accept = async path => {
      try { await app.job({ clip, kind: 'relink', label: 'Linking the file', preset: shape.PRESET.editLibrary, settings: shape.linkSettings(clip, path) }); } catch (error) { app.tell(error); return; }
      const old = clip.proxy;
      app.linked++;
      clip.path = path; clip.name = baseName(path); clip.missing = false; clip.proxy = null; clip.found = false;
      // A proxy stays only when it still matches the file that was linked.
      if (old) try { if (shape.proxyFits(await app.job({ clip, kind: 'proxy', label: 'Checking the proxy', preset: shape.PRESET.checkProxy, settings: shape.checkProxySettings(old, path) }))) clip.proxy = old; } catch { /* made again when needed */ }
      app.emit('library'); app.emit('marks'); api.onNotice('Linked to ' + baseName(path) + '.');
      // The library may have joined this clip with another row for the same file.
      await app.load();
    };
    // The same moments from every file, so they can be compared.
    const moments = clip.duration > 3 ? [clip.thumb ?? 1, clip.duration * .5, clip.duration * .9] : [clip.thumb ?? 1];
    const stills = path => el('div.looks', null, moments.map(t => still(path, t)));
    const still = (path, time) => { const thumb = el('div.thumb'); api.mediaUrl(path, { kind: 'thumb', time, large: true }).then(u => u && thumb.append(el('img', { src: u, alt: '' }))).catch(() => {}); return thumb; };
    function compare({ match, message, candidates, total, none, skipped }, folder) {
      if (skipped.length && !match) message = `${message} ${plural(skipped.length, 'folder')} could not be read, such as ${skipped[0]}.`.trim();
      if (match) {
        box.replaceChildren(el('div.message', null, still(match.path, clip.thumb ?? 1), el('h3', null, 'Found it'), el('p.path', null, match.path), el('p', null, message), el('div.pair', null, button('Link this file', () => accept(match.path), { kind: 'commit' }), button('Search elsewhere', search))));
        return;
      }
      if (!candidates.length) {
        box.replaceChildren(intro); intro.replaceChildren(el('h3', null, 'No match in this folder'), el('p.path', null, folder), el('p', null, message), button('Choose another folder', search));
        return;
      }
      const sign = { true: 'Yes', false: 'No', null: '' };
      box.replaceChildren(
        el('div.lost-head', null, el('div', null, el('h3', null, none ? 'No match in this folder' : candidates.length === 1 ? 'Is this the same file?' : `Which of these ${total || candidates.length} is it?`), el('p', null, message + (none ? '' : ' Look before you choose.'))), button('Search elsewhere', search)),
        el('div.matches', { tabIndex: 0, role: 'group', 'aria-label': 'Possible matches' },
          el('section.match', null, stills(clip.path), el('h4', null, clip.name), el('p.path', { title: clip.path }, folderOf(clip.path)),
            el('ul.reasons', null, [clip.duration !== null && `${clip.duration.toFixed(2)} s long`, clip.bytes && size(clip.bytes), shape.detail(clip)].filter(Boolean).map(t => el('li', null, t))), el('p.note', null, 'The missing file')),
          candidates.slice(0, 12).map(c => el('section.match', null, stills(c.path), el('h4', { title: c.path }, baseName(c.path)), el('p.path', { title: c.path }, folderOf(c.path)),
            el('ul.reasons', null, c.reasons.map(r => el('li' + (r.good === false ? '.against' : r.good ? '.for' : ''), null, sign[r.good] && el('span.hidden', null, sign[r.good] + ': '), r.text))),
            button(none ? 'Use it anyway' : 'Use this file', () => accept(c.path), { kind: 'solid' })))));
      if (total > 12) box.append(el('p.note', null, plural(total - Math.min(12, candidates.length), 'more possible match', 'more possible matches') + ' not shown. Search a smaller folder to narrow them.'));
    }
    return box;
  }

  app.on('clip', () => { state.original = false; load(); });
  app.on('job', head); app.on('marks', () => { cueShown = undefined; time(); head(); });
  app.on('library', () => { head(); if (!app.clip) show(empty()); else if (opened !== place(app.clip)) load(state.time); });
  app.on('time', time);
  app.on('sleep', () => { if (app.asleep) video.pause(); });
  scope.onEnd(() => { video.pause(); video.removeAttribute('src'); video.load(); });
  return { top, node, transport, addTools: b => prepare.after(b), overlay: content => { layer.hidden = !content; layer.replaceChildren(...(content ? [content] : [])); }, quality, toggle, video, seek: t => { if (video.readyState) video.currentTime = t; else waiting = t; } };
}
