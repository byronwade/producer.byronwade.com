// One canvas shows everything known about the clip on one time axis.
// The playhead is a separate element, so playing never redraws the marks.
import { el, button, clock, clamp, setText } from './kit.js';

const STEPS = [.04, .1, .2, .5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600];
const MOST_PIXELS_PER_SECOND = 400;

/** First index whose mark could still reach `time`. */
function reach(marks, time) {
  let low = 0, high = marks.length;
  while (low < high) { const mid = (low + high) >> 1; if (marks[mid].start < time) low = mid + 1; else high = mid; }
  return low;
}
const longest = new WeakMap();
function visible(marks, from, to) {
  let most = longest.get(marks);
  if (most === undefined) { most = 0; for (const m of marks) most = Math.max(most, m.end - m.start); longest.set(marks, most); }
  return [reach(marks, from - most), reach(marks, to)];
}

/** Overlapping faults sit on separate lines. */
const lined = new WeakMap();
function lines(marks) {
  let result = lined.get(marks);
  if (!result) {
    const ends = [], at = [];
    for (const m of marks) {
      let line = ends.findIndex(end => end <= m.start);
      if (line < 0) line = ends.length < 3 ? ends.length : 2;
      ends[line] = Math.max(m.end, m.start + .01); at.push(line);
    }
    lined.set(marks, result = { at, count: Math.max(1, ends.length) });
  }
  return result;
}

export function ruler(app) {
  const { scope, state } = app;
  const canvas = el('canvas', { 'aria-hidden': 'true' }), context = canvas.getContext('2d');
  const head = el('div.playhead'), hover = el('div.hover', { hidden: true }), hoverLine = el('div.hover-line', { hidden: true });
  const track = el('div.track', {
    role: 'slider', tabIndex: 0, 'aria-label': 'Time', 'aria-valuemin': '0',
    title: '',
  }, canvas, hoverLine, head, hover);
  const labels = el('div.lane-names', { 'aria-hidden': 'true' });
  const bar = el('div.scroll', { hidden: true }, el('div'));
  const fitButton = button('Fit', () => fit(), { title: 'Show the whole clip (0)', disabled: true });
  const zoomTools = el('div.zoom', null,
    button('Zoom out', () => zoom(1 / 1.6), { glyph: 'minus', hideLabel: true, title: 'Zoom out (−)' }), fitButton,
    button('Zoom in', () => zoom(1.6), { glyph: 'plus', hideLabel: true, title: 'Zoom in (+)' }));
  const node = el('section.ruler', { 'aria-label': 'Clip timeline' }, labels, track, bar);

  let width = 0, height = 0, scale = 1, from = 0, perSecond = 0, lanes = [], colors = null, drags = false, shown = '';
  const duration = () => app.work?.duration || 0;
  const whole = () => width / (duration() || 1);
  const x = time => (time - from) * perSecond;
  const timeAt = px => clamp(from + px / perSecond, 0, duration());

  function theme() {
    const style = getComputedStyle(node), read = name => style.getPropertyValue(name).trim();
    // Resolve colour formulas once; a canvas cannot read variables.
    const probe = el('i'); node.append(probe);
    colors = Object.fromEntries(['fg', 'muted', 'accent', 'red', 'field', 'rail', 'panel', 'hover'].map(name => {
      probe.style.color = `var(--m-${name})`; return [name, getComputedStyle(probe).color];
    }));
    probe.remove();
    colors.font = `500 11px ${read('font-family') || style.fontFamily}`;
    redraw();
  }

  /** The lanes stay put while results arrive, so the picture above never jumps. Only beats add one. */
  function layout() {
    const w = app.work, tight = app.short;
    lanes = [];
    let y = 22;
    const lane = (id, name, size, gap = 6) => { lanes.push({ id, name, y, size }); y += size + gap; };
    if (w?.item.video !== false && !w?.item.still) lane('shots', 'Shots', tight ? 40 : 54);
    lane('words', 'Speech', 12); lane('captions', 'Captions', 14); lane('checks', 'Checks', 16);
    if (w?.beats?.marks.length) lane('beats', 'Beats', 12);
    if (state.extra) lane('extra', state.extra.name, 14);
    const total = y + 2;
    const key = lanes.map(l => l.name + l.y + l.size).join() + total;
    if (key !== shown) {
      shown = key;
      labels.replaceChildren(...lanes.map(l => { const s = el('span', null, l.name); s.style.top = l.y + l.size / 2 + 'px'; return s; }));
      track.style.height = total + 'px';
    }
    height = total;
  }

  function measure(entry) {
    const fitted = !perSecond || perSecond <= whole() * 1.001;
    width = entry ? entry.contentRect.width : width;
    scale = window.devicePixelRatio || 1;
    if (fitted) perSecond = whole();
    limit(); redraw();
  }
  function limit() {
    if (!width) return;
    perSecond = clamp(perSecond, whole(), Math.max(whole(), MOST_PIXELS_PER_SECOND));
    from = clamp(from, 0, Math.max(0, duration() - width / perSecond));
    const zoomed = perSecond > whole() * 1.001;
    fitButton.disabled = !zoomed;
    bar.hidden = !zoomed;
    if (zoomed) {
      const part = width / perSecond / duration();
      bar.firstChild.style.width = Math.max(4, part * 100) + '%';
      bar.firstChild.style.left = from / duration() * 100 + '%';
    }
  }
  const redraw = () => scope.frame('ruler', draw);

  function draw() {
    if (!width || !colors) return;
    layout();
    const w = app.work, c = context, end = from + width / perSecond;
    if (canvas.width !== Math.round(width * scale) || canvas.height !== Math.round(height * scale)) {
      canvas.width = Math.round(width * scale); canvas.height = Math.round(height * scale);
      canvas.style.width = width + 'px'; canvas.style.height = height + 'px';
    }
    c.setTransform(scale, 0, 0, scale, 0, 0);
    c.clearRect(0, 0, width, height);
    if (!w || !duration()) { place(); return; }
    c.font = colors.font; c.textBaseline = 'middle';
    ticks(c, end);
    const has = { shots: true, words: w.transcript?.words.length, captions: w.captions?.length, checks: w.timed?.length, beats: true, extra: state.extra?.marks.length };
    for (const lane of lanes) {
      if (has[lane.id]) { paint[lane.id](c, lane, w, end); continue; }
      c.fillStyle = colors.fg; c.globalAlpha = .1; c.fillRect(0, lane.y + lane.size / 2, width, 1); c.globalAlpha = 1;
    }
    place();
  }

  function ticks(c, end) {
    const step = STEPS.find(s => s * perSecond >= 66) || 7200, places = step < 1 ? (step < .1 ? 2 : 1) : 0;
    c.fillStyle = colors.muted;
    for (let i = Math.ceil(from / step); i * step <= end; i++) {
      const time = i * step, left = x(time);
      c.globalAlpha = .4; c.fillRect(Math.round(left), 14, 1, 5); c.globalAlpha = 1;
      const label = clock(time, places), size = c.measureText(label).width;
      // Labels stay inside the ruler at both ends.
      if (left + size / 2 <= width + size / 2) c.fillText(label, clamp(left - size / 2, 0, width - size), 7);
    }
  }

  const paint = {
    shots(c, lane, w, end) {
      const { y, size } = lane, marks = w.shots?.marks || [];
      const [a, b] = visible(marks, from, end), tile = size * 16 / 9;
      const pictures = b - a < 160;
      const cell = (start, stop, index) => {
        const left = Math.max(-1, x(start)), right = Math.min(width + 1, x(stop));
        if (right - left < .5) return;
        c.fillStyle = index % 2 ? colors.hover : colors.panel;
        c.fillRect(left, y, right - left, size);
        if (!pictures) return;
        c.save(); c.beginPath(); c.rect(left, y, right - left, size); c.clip();
        for (let k = Math.max(0, Math.floor((left - x(start)) / tile)), px = x(start) + k * tile; px < right; k++, px += tile) {
          // Pictures are asked for on whole seconds, so nearby views share them.
          const time = Math.round(clamp(from + (px + tile * .3) / perSecond, start + .2, Math.max(start + .2, stop - .2)));
          const image = app.pictures.get(w.item.path, time, redraw);
          if (image) c.drawImage(image, px, y, tile, size);
        }
        c.restore();
      };
      let last = a > 0 ? marks[a - 1].time : 0;
      for (let i = a; i < b; i++) { cell(last, marks[i].time, i); last = marks[i].time; }
      cell(last, marks[b]?.time ?? duration(), b);
      if (perSecond * duration() < width - 1) return;
      let used = -9;
      for (let i = a; i < b; i++) {
        const m = marks[i], at = x(m.time), chosen = state.view === 'shots' && state.mark === m;
        if (!m.person && !chosen && at - used < 1.5) continue;
        used = at;
        if (m.end - m.start > .05 && (m.end - m.start) * perSecond > 3) {
          // A gradual change is drawn over the length it takes.
          const left = x(m.start), right = x(m.end);
          c.fillStyle = colors.rail; c.globalAlpha = .78;
          c.beginPath();
          if (m.kind === 'fade') { c.moveTo(left, y); c.lineTo(right, y); c.lineTo(at, y + size); }
          else { c.moveTo(left, y); c.lineTo(right, y + size); c.lineTo(right, y); c.lineTo(left, y + size); }
          c.fill(); c.globalAlpha = 1;
          c.strokeStyle = colors.fg; c.globalAlpha = .5; c.strokeRect(left + .5, y + .5, right - left - 1, size - 1); c.globalAlpha = 1;
        } else if (!m.person) { c.fillStyle = colors.rail; c.fillRect(Math.round(at) - 1, y, 2, size); }
        if (m.person) {
          c.fillStyle = colors.accent;
          c.fillRect(Math.round(at) - 1, y - 2, 2, size + 4);
          c.beginPath(); c.moveTo(at, y - 8); c.lineTo(at + 5, y - 3); c.lineTo(at, y + 2); c.lineTo(at - 5, y - 3); c.fill();
        }
        if (chosen) { c.strokeStyle = colors.fg; c.lineWidth = 1.5; c.strokeRect(Math.min(at - 4, x(m.start)) - .5, y - 1, Math.max(8, x(m.end) - x(m.start)) + 1, size + 2); c.lineWidth = 1; }
      }
    },
    words(c, lane, w, end) {
      const { words } = w.transcript, [a, b] = visible(words, from, end);
      let left = 0, right = -9;
      c.fillStyle = colors.fg; c.globalAlpha = .34;
      const put = () => right > left && c.fillRect(left, lane.y + 4, right - left, 4);
      for (let i = a; i < b; i++) {
        const l = x(words[i].start), r = Math.max(l + 1, x(words[i].end) - 1);
        if (l - right < 1) right = Math.max(right, r); else { put(); left = l; right = r; }
      }
      put(); c.globalAlpha = 1;
      if (!w.hits?.length) return;
      c.fillStyle = colors.accent;
      let used = -9;
      for (const hit of w.hits) {
        const l = x(words[hit.from].start), size = Math.max(2, x(words[hit.to - 1].end) - l);
        if (l + size < 0 || l > width || l + size - used < 1) continue;
        used = l + size;
        c.fillRect(l, lane.y, size, lane.size);
      }
    },
    captions(c, lane, w, end) {
      const cues = w.captions, [a, b] = visible(cues, from, end);
      let used = -9;
      for (let i = a; i < b; i++) {
        const cue = cues[i], l = x(cue.start), r = Math.max(l + 1.5, x(cue.end) - 1), chosen = state.view === 'captions' && state.cue === cue;
        if (!chosen && r - used < 1) continue;
        used = r;
        c.fillStyle = chosen ? colors.accent : colors.fg; c.globalAlpha = chosen ? 1 : .2;
        c.beginPath(); c.roundRect(l, lane.y, r - l, lane.size, 2); c.fill(); c.globalAlpha = 1;
        if (cue.warnings?.length && !chosen) { c.fillStyle = colors.red; c.fillRect(l, lane.y + lane.size - 2, r - l, 2); }
      }
    },
    checks(c, lane, w, end) {
      const marks = w.timed, { at, count } = lines(marks), tall = (lane.size - count + 1) / count, [a, b] = visible(marks, from, end), used = [-9, -9, -9];
      for (let i = a; i < b; i++) {
        const f = marks[i], y = lane.y + at[i] * (tall + 1), l = x(f.start), size = Math.max(4, x(f.end) - l), chosen = state.view === 'checks' && state.flag === f;
        if (!chosen && l + size - used[at[i]] < 1) continue;
        used[at[i]] = l + size;
        c.fillStyle = colors.red; c.globalAlpha = chosen ? 1 : .3;
        c.beginPath(); c.roundRect(l, y, size, tall, 2); c.fill();
        c.globalAlpha = 1;
        if (!chosen) c.fillRect(l, y, Math.min(2, size), tall);
        const word = f.name.split(' ')[0];
        if (tall > 12 && c.measureText(word).width + 12 < size) { c.fillStyle = chosen ? colors.rail : colors.fg; c.fillText(word, Math.max(l, 0) + 7, y + 8.5); }
      }
    },
    extra(c, lane, w, end) {
      const { marks } = state.extra, [a, b] = visible(marks, from, end);
      let used = -9;
      for (let i = a; i < b; i++) {
        const m = marks[i], l = x(m.start), r = Math.max(l + 1.5, x(m.end) - 1);
        if (r - used < 1) continue;
        used = r; c.fillStyle = m.wrong ? colors.red : m.yours ? colors.accent : colors.fg; c.globalAlpha = m.wrong || m.yours ? .9 : .25;
        c.beginPath(); c.roundRect(l, lane.y, r - l, lane.size, 2); c.fill();
      }
      c.globalAlpha = 1;
    },
    beats(c, lane, w, end) {
      const { marks } = w.beats, [a, b] = visible(marks, from, end);
      c.fillStyle = colors.fg;
      let used = -9;
      for (let i = a; i < b; i++) {
        const at = Math.round(x(marks[i].start)), down = marks[i].down;
        if (at - used < 3 && !down) continue;
        used = at; c.globalAlpha = down ? .85 : .35;
        c.fillRect(at, lane.y + (down ? 0 : 5), 1, down ? 12 : 7);
      }
      c.globalAlpha = 1;
    },
  };

  /** Move the playhead only. */
  function place() {
    const at = x(state.time), seen = duration() > 0 && at >= -1 && at <= width + 1;
    head.hidden = !seen;
    if (seen) head.style.transform = `translateX(${at}px)`;
  }
  let said = '';
  function speak() {
    const now = clock(state.time, 2);
    if (now === said) return;
    said = now;
    track.setAttribute('aria-valuenow', state.time.toFixed(2));
    track.setAttribute('aria-valuetext', now + ' of ' + clock(duration()));
  }
  function follow() {
    // Turn the page when playback runs off the edge.
    const at = x(state.time);
    if (perSecond > whole() * 1.001 && !drags && (at < 0 || at > width)) { from = state.time - width / perSecond * .1; limit(); redraw(); }
    else place();
  }

  function zoom(by, at = clamp(x(state.time), 0, width)) {
    const time = timeAt(at);
    perSecond *= by; limit(); from = time - at / perSecond; limit(); redraw();
  }
  function fit() { perSecond = whole(); from = 0; limit(); redraw(); }

  /** The mark under the pointer, if any. */
  function hit(px, py) {
    const w = app.work, lane = lanes.find(l => py >= l.y - 5 && py <= l.y + l.size + 3);
    if (!w || !lane) return null;
    const near = (marks, slack) => { const t = from + px / perSecond, [a, b] = visible(marks, t - slack / perSecond, t + slack / perSecond); let best = null, gap = Infinity; for (let i = a; i < b; i++) { const m = marks[i], d = t < m.start ? m.start - t : t > m.end ? t - m.end : 0; if (d * perSecond <= slack && d < gap) { best = m; gap = d; } } return best; };
    if (lane.id === 'shots') return w.shots && { kind: 'mark', value: near(w.shots.marks, 6) };
    if (lane.id === 'captions') return w.captions?.length && { kind: 'cue', value: near(w.captions, 0) };
    if (lane.id === 'checks') { if (!w.timed?.length) return null; const { at, count } = lines(w.timed), row = clamp(Math.floor((py - lane.y) / lane.size * count), 0, count - 1); return { kind: 'flag', value: near(w.timed.filter((_, i) => at[i] === row), 4) }; }
    return null;
  }

  const place_ = e => { const r = track.getBoundingClientRect(); return [e.clientX - r.left, e.clientY - r.top]; };
  scope.on(track, 'pointerdown', e => {
    if (e.button !== 0 || !duration()) return;
    const [px, py] = place_(e), found = hit(px, py);
    track.focus({ preventScroll: true });
    track.setPointerCapture(e.pointerId);
    drags = true;
    if (found?.value) { app.select(found.kind, found.value); drags = false; }
    else app.seek(timeAt(px));
  });
  scope.on(track, 'pointermove', e => {
    const [px] = place_(e);
    if (drags) app.seek(timeAt(px));
    if (!duration()) return;
    scope.frame('hover', () => {
      hover.hidden = hoverLine.hidden = drags;
      setText(hover, clock(timeAt(px), 2));
      hoverLine.style.transform = `translateX(${px}px)`;
      hover.style.transform = `translateX(${clamp(px - 28, 0, width - 56)}px)`;
    });
  });
  const letGo = () => { drags = false; };
  scope.on(track, 'pointerup', letGo); scope.on(track, 'pointercancel', letGo);
  scope.on(track, 'pointerleave', () => { scope.stopFrame('hover'); hover.hidden = hoverLine.hidden = true; });
  scope.on(track, 'wheel', e => {
    if (!duration()) return;
    if (e.ctrlKey || e.metaKey) { e.preventDefault(); zoom(Math.exp(-e.deltaY * .003), place_(e)[0]); }
    else if (perSecond > whole() * 1.001) { e.preventDefault(); from += (e.deltaX || e.deltaY) / perSecond; limit(); redraw(); }
  }, { passive: false });
  scope.on(bar, 'pointerdown', e => {
    const r = bar.getBoundingClientRect(), part = width / perSecond, move = ev => { from = (ev.clientX - r.left) / r.width * duration() - part / 2; limit(); redraw(); };
    bar.setPointerCapture(e.pointerId); move(e);
    bar.onpointermove = move; bar.onpointerup = bar.onpointercancel = () => { bar.onpointermove = null; };
  });
  scope.on(track, 'keydown', e => {
    if (!duration()) return;
    const frame = 1 / (app.work.item.fps || 25), jump = e.shiftKey ? 1 : frame;
    if ((e.key === 'ArrowLeft' || e.key === 'ArrowRight') && (e.ctrlKey || e.metaKey)) nextMark(e.key === 'ArrowRight' ? 1 : -1);
    else if (e.key === 'ArrowLeft' || e.key === 'ArrowDown') app.seek(state.time - jump);
    else if (e.key === 'ArrowRight' || e.key === 'ArrowUp') app.seek(state.time + jump);
    else if (e.key === 'PageUp') app.seek(state.time + 10);
    else if (e.key === 'PageDown') app.seek(state.time - 10);
    else if (e.key === 'Home') app.seek(0);
    else if (e.key === 'End') app.seek(duration());
    else if (e.key === '+' || e.key === '=') zoom(1.6);
    else if (e.key === '-') zoom(1 / 1.6);
    else if (e.key === '0') fit();
    else return;
    e.preventDefault();
  });
  /** Step through shots and faults from the keyboard. */
  function nextMark(way) {
    const w = app.work, all = [...(w.shots?.marks || []).map(m => ['mark', m, m.time]), ...(w.timed || []).map(f => ['flag', f, f.start])].sort((a, b) => a[2] - b[2]);
    const next = way > 0 ? all.find(m => m[2] > state.time + .02) : all.findLast(m => m[2] < state.time - .02);
    if (next) app.select(next[0], next[1]);
  }

  scope.resize(track, entries => measure(entries[0]));
  const look = new MutationObserver(() => scope.frame('theme', theme));
  look.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme', 'data-accent', 'class', 'style'] });
  scope.onEnd(() => look.disconnect());
  app.on('clip', () => { perSecond = whole(); from = 0;  track.setAttribute('aria-valuemax', String(duration())); limit(); speak(); redraw(); });
  app.on('marks', redraw);
  app.on('duration', () => { fit(); track.setAttribute('aria-valuemax', String(duration())); });
  app.on('time', () => { follow(); if (!state.playing) speak(); });
  return { node, theme, redraw, zoom: zoomTools };
}
