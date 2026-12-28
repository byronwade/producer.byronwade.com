import {CHROMA_BINS, CHROMA_GAIN, CODES, RANGES, SKIN_ANGLE, TARGETS, TO_709, percent, readGrade} from './maths.js';
import {createGpu} from './gpu.js';
import {createCpu} from './cpu.js';
import {createWebGpu} from './webgpu.js';

const NAMES = {waveform: 'Waveform', parade: 'RGB parade', vectorscope: 'Vectorscope', histogram: 'Histogram'};
const SCOPES = Object.keys(NAMES);
const ABOUT = 'Scopes read the 8-bit sRGB picture as it is shown on screen, not the original signal. 10-bit steps, HDR range, '
  + 'and anything recorded below black or above white are already gone. When a color grade is measured, the line below the scopes says so. '
  + 'It says “estimated” for HDR video, and for PAL and wide-color video on the processor. Strong grades there can read differently from the screen. '
  + 'Percentages are gamma-encoded BT.709 levels, not linear light. On the vectorscope, inner boxes are 75% color bars, outer boxes '
  + 'are 100%, and the skin line is a guide. Clipped means at least one channel is at or past the limit, so pure colors count too. '
  + 'Choose limited range only for a picture that looks washed out because its 16–235 levels were never expanded.';
const MESSAGES = {
  empty: 'No picture to measure. Choose a video or image.',
  silent: 'This file has no picture to measure.',
  waiting: 'Waiting for the picture…',
  blocked: 'These scopes can’t read this picture. It comes from another address that has not allowed access to its pixels.',
  failed: 'This picture could not be opened.',
  error: 'The scopes stopped because the picture could not be read.',
};
const number = new Intl.NumberFormat('en-US');
const pct = (n, digits = 1) => (Math.abs(n) < .5 * 10 ** -digits ? 0 : n).toFixed(digits).replace('-', '−') + '%';
const share = (n, total) => n && n / total < .0001 ? 'under 0.01%' : pct(100 * n / total, 2);

function el(tag, className, text) {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text !== undefined) e.textContent = text;
  return e;
}
function setText(e, text) { if (e.textContent !== text) e.textContent = text; }
function addStyles() {
  const href = new URL('scopes.css', import.meta.url).href;
  let link = [...document.querySelectorAll('link[rel=stylesheet]')].find(l => l.href === href);
  if (!link) { link = el('link'); link.rel = 'stylesheet'; link.href = href; document.head.append(link); }
  return link;
}

// Each check returns a usable value or throws a plain sentence.
function readMode(mode) {
  const list = mode === 'all' ? [...SCOPES] : [].concat(mode);
  if (![1, 2, 4].includes(list.length) || new Set(list).size !== list.length || list.some(s => !Object.hasOwn(NAMES, s))) {
    throw Error('Choose one, two or all four of: ' + SCOPES.join(', ') + '.');
  }
  return list;
}
function readRange(range) {
  if (!Object.hasOwn(RANGES, range)) throw Error('Choose full or limited range.');
  return range;
}
function readSource(source) {
  if (source && !(source instanceof HTMLVideoElement || source instanceof HTMLImageElement || source instanceof HTMLCanvasElement)) {
    throw Error('Scopes need a video, image or canvas element.');
  }
  return source || null;
}
function readBrightness(n) {
  if (!(n >= .5 && n <= 2)) throw Error('Choose a trace brightness from 0.5 to 2.');
  return Number(n);
}
function checkGrade(grade) {
  if (typeof grade !== 'function') readGrade(grade);
  return grade;
}

// Browsers convert video color for the screen, but not always for pixel reads. A 2D canvas gets every tagged color space
// right except standard definition. WebGL converts none. null means the video has no frame yet, and would read as black.
function colorOf(source) {
  if (!(source instanceof HTMLVideoElement) || !window.VideoFrame) return 'screen';
  let frame;
  try { frame = new VideoFrame(source); } catch (e) { if (e.name === 'SecurityError') throw e; return null; }
  const {primaries, transfer} = frame.colorSpace;
  frame.close();
  if (primaries === 'smpte170m') return primaries;
  if (!['bt709', 'smpte170m', 'iec61966-2-1'].includes(transfer)) return 'other';
  return primaries === 'bt709' ? 'screen' : Object.hasOwn(TO_709, primaries) ? primaries : 'other';
}

export function createScopes(host, options = {}) {
  // Everything is checked before the page is touched.
  const firstMode = readMode(options.mode || 'all'), firstSource = readSource(options.source);
  let range = readRange(options.range || 'full'), brightness = readBrightness(options.brightness ?? 1), grade = checkGrade(options.grade);
  const fps = options.fps > 0 ? Math.min(60, options.fps) : 30;
  const {everyPixel = false, renderer = 'auto', controls = true, timing = false, onchange} = options;
  let live = !!options.live;
  let source = null, order = [...SCOPES], count = 4;
  let running = false, visible = false, destroyed = false, state = 'empty';
  let engine, wgpu, gpu, cpu, wgpuFailed = false, info = null, results = null, age = 0, dueAt = 0, cost = 0, statsDue = false, probing = false, probeAgain = false;
  let frameHandle = 0, videoHandle = 0, videoOn = null, pumpTimer = 0, layoutFrame = 0, textTimer = 0, speakTimer = 0, lateTimer = 0, colorTries = 0;
  const waiting = new Set();   // counts() calls not answered yet
  let inks = [], views = [], ratio = 1, listeners = null;
  const stats = {frames: 0, draws: 0, mainMs: 0, lastMs: 0, gpuMs: 0};

  // Every entry point runs through here, so mainMs is all the script time the scopes use.
  const measured = f => (...a) => {
    const t = performance.now();
    try { return f(...a); } finally { stats.lastMs = performance.now() - t; stats.mainMs += stats.lastMs; }
  };

  // Structure
  const link = addStyles();
  const root = el('section', 'scopes'); root.setAttribute('aria-label', 'Video scopes');
  const bar = el('div', 'scopes-bar'), foot = el('div', 'scopes-foot');
  const layoutGroup = el('div', 'scopes-layout'); layoutGroup.setAttribute('role', 'group'); layoutGroup.setAttribute('aria-label', 'Scopes shown');
  const layoutButtons = [['One', 1], ['Two', 2], ['Four', 4]].map(([label, n]) => {
    const b = el('button', '', label); b.type = 'button';
    b.onclick = () => { count = n; arrange(); changed(); };
    layoutGroup.append(b); return [b, n];
  });
  const rangeSelect = el('select'); rangeSelect.setAttribute('aria-label', 'Signal range');
  rangeSelect.append(new Option('Full range (0–255)', 'full'), new Option('Limited range (16–235)', 'limited'));
  rangeSelect.onchange = () => { setRange(rangeSelect.value); changed(); };
  const glowInput = el('input'); glowInput.type = 'range'; glowInput.min = .5; glowInput.max = 2; glowInput.step = .1;
  glowInput.setAttribute('aria-label', 'Trace brightness');
  glowInput.oninput = () => { setBrightness(glowInput.value); changed(); };
  const glowLabel = el('label', 'scopes-glow', 'Trace'); glowLabel.title = 'Trace brightness'; glowLabel.append(glowInput);
  const aboutButton = el('button', 'scopes-about-button', 'What these read'); aboutButton.type = 'button'; aboutButton.setAttribute('aria-expanded', 'false');
  const about = el('p', 'scopes-about', ABOUT); about.hidden = true;
  aboutButton.onclick = () => { about.hidden = !about.hidden; aboutButton.setAttribute('aria-expanded', String(!about.hidden)); };
  bar.append(layoutGroup, rangeSelect, glowLabel, aboutButton); bar.hidden = !controls;
  const grid = el('div', 'scopes-grid');
  const message = el('div', 'scopes-message'); message.setAttribute('role', 'status');
  const spoken = el('div', 'scopes-spoken'); spoken.setAttribute('aria-live', 'polite');
  const glCanvas = el('canvas', 'scopes-trace'), wgpuCanvas = el('canvas', 'scopes-trace scopes-webgpu'), cpuCanvas = el('canvas', 'scopes-trace');
  wgpuCanvas.hidden = true;

  const panes = [0, 1, 2, 3].map(index => {
    const pane = el('div', 'scope'), head = el('div', 'scope-head'), select = el('select');
    select.setAttribute('aria-label', 'Scope ' + (index + 1));
    for (const s of SCOPES) select.append(new Option(NAMES[s], s));
    const title = el('strong', '', ''), reading = el('span', 'scope-reading'), extra = el('span', 'scope-extra');
    head.append(controls ? select : title, extra, reading);
    const plot = el('div', 'scope-plot'); plot.tabIndex = 0; plot.setAttribute('role', 'application');
    const lines = document.createElementNS('http://www.w3.org/2000/svg', 'svg'); lines.setAttribute('aria-hidden', 'true');
    const chart = el('canvas'), marker = el('div', 'scope-marker');
    const across = el('i'), down = el('i'); marker.append(across, down); marker.hidden = true;
    plot.append(lines, chart, marker); pane.append(head, plot);
    const p = {pane, select, title, reading, extra, plot, lines, chart, marker, across, down, cursor: null, box: null, area: null, probe: null};
    select.onchange = () => {
      const next = select.value, now = order[index], other = order.indexOf(next);
      order[other] = now; order[index] = next; arrange(); changed();
    };
    plot.onpointermove = measured(e => {
      if (!p.box) return;
      const r = plot.getBoundingClientRect(), u = (e.clientX - r.left - p.box.x) / p.box.w, v = 1 - (e.clientY - r.top - p.box.y) / p.box.h;
      move(p, u < 0 || u > 1 || v < 0 || v > 1 ? null : {u, v}, false);
    });
    plot.onpointerleave = () => { if (!p.cursor?.keys) move(p, null); };
    plot.onblur = () => { if (p.cursor?.keys) move(p, null); };
    plot.onkeydown = e => {
      if (e.key === 'Escape' && p.cursor) { move(p, null); e.stopPropagation(); e.preventDefault(); return; }
      const d = {ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, 1], ArrowDown: [0, -1]}[e.key];
      if (!d || e.ctrlKey || e.altKey || e.metaKey) return;
      e.preventDefault();
      const kind = order[index], n = e.shiftKey ? 10 : 1, from = p.cursor || {u: .5, v: .5};
      const steps = kind === 'histogram' || kind === 'vectorscope' ? [CODES, CODES] : [100, CODES];
      const snap = (a, k, size) => (Math.min(size - 1, Math.max(0, Math.floor(a * size) + (p.cursor ? k * n : 0))) + .5) / size;
      move(p, {u: snap(from.u, d[0], steps[0]), v: snap(from.v, d[1], steps[1])}, true);
    };
    return p;
  });
  grid.append(...panes.map(p => p.pane), glCanvas, wgpuCanvas, message);
  // First and never shortened: an estimate must not look like a measurement.
  const gradeNote = el('span', 'scopes-grade'); foot.append(gradeNote);
  const clips = ['Shadows', 'Highlights'].map(label => {
    const box = el('div', 'scopes-clip'), value = el('b', '', '–'), detail = el('span', '', '');
    box.append(el('span', '', label + ' clipped'), value, detail); foot.append(box);
    return {box, value, detail};
  });
  const sampled = el('span', 'scopes-sampled'); foot.append(sampled);
  const swatches = ['luma', 'red', 'green', 'blue'].map(c => { const s = el('i', 'ink-' + c); s.hidden = true; root.append(s); return s; });
  root.append(bar, about, grid, foot, spoken);
  host.append(root);

  // Colors come from the page's own variables, whatever form they are written in.
  const colorCtx = Object.assign(el('canvas'), {width: 1, height: 1}).getContext('2d', {willReadFrequently: true});
  function readColors() {
    inks = swatches.map(s => {
      colorCtx.clearRect(0, 0, 1, 1); colorCtx.fillStyle = getComputedStyle(s).color; colorCtx.fillRect(0, 0, 1, 1);
      const [r, g, b] = colorCtx.getImageData(0, 0, 1, 1).data;
      return [r / 255, g / 255, b / 255, 1];
    });
    if (visible) { draw(); drawHistogram(); }
  }

  // Engines: prefer WebGPU (vgpu) in auto mode, fall back to WebGL2 then CPU.
  const pendingEngine = {
    kind: 'gpu',
    api: 'webgpu',
    clipEveryPixel: true,
    renderer: 'WebGPU (initializing)',
    busy: true,
    waiting: 0,
    fits: () => true,
    analyse() { return null; },
    stats() {},
    column() {},
    around() {},
    grids() {},
    collect() {},
    draw() {},
    clear() {},
    timed(work) { work(); },
    destroy() {},
  };
  function openWebGl() {
    gpu = null;
    if (renderer === 'cpu' || renderer === 'webgpu') return;
    try { gpu = createGpu(glCanvas, timing); } catch (e) { console.warn('Scopes are using the processor instead.', e); }
  }
  function onWebGpuLost() {
    if (destroyed) return;
    const old = wgpu; wgpu = null; wgpuFailed = true;
    old?.destroy();
    if (renderer === 'auto' && !gpu) openWebGl();
    choose(); once();
  }
  function openGpu() {
    if (renderer === 'cpu') { wgpu = null; gpu = null; return; }
    if (renderer === 'webgl2') { wgpu = null; openWebGl(); return; }
    if (navigator.gpu && !wgpuFailed) {
      engine = pendingEngine;
      createWebGpu(wgpuCanvas, timing, onWebGpuLost, () => destroyed).then(inst => {
        if (destroyed) { inst?.destroy(); return; }
        if (inst) {
          wgpu = inst;
        } else {
          wgpuFailed = true;
          if (renderer === 'auto' && !gpu) openWebGl();
        }
        const size = pictureSize();
        choose(Array.isArray(size) ? size : undefined);
        once(); arm();
      }).catch(() => {
        if (destroyed) return;
        wgpuFailed = true;
        if (renderer === 'auto' && !gpu) openWebGl();
        const size = pictureSize();
        choose(Array.isArray(size) ? size : undefined);
        once(); arm();
      });
      return;
    }
    wgpuFailed = true;
    if (renderer === 'auto') openWebGl();
  }
  // The graphics card, unless it is missing or this picture is too large for it.
  function choose(size) {
    if (!wgpu && !wgpuFailed && (renderer === 'auto' || renderer === 'webgpu') && navigator.gpu) {
      engine = pendingEngine;
      wgpuCanvas.hidden = false; glCanvas.hidden = true; if (cpu) cpuCanvas.hidden = true;
      return;
    }
    const activeGpu = wgpu || gpu;
    let next = activeGpu && (!size || activeGpu.fits(...size)) ? activeGpu : cpu;
    if (!next) { next = cpu = createCpu(cpuCanvas); wgpuCanvas.after(cpuCanvas); }
    if (next === engine) return;
    engine = next;
    wgpuCanvas.hidden = engine !== wgpu;
    glCanvas.hidden = engine !== gpu;
    if (cpu) cpuCanvas.hidden = engine !== cpu;
    reset(); layout();
  }
  const reset = () => { probing = probeAgain = statsDue = false; age++; abandon(); };
  function abandon() {
    for (const reject of waiting) reject(Error('The scopes stopped before the counts were ready.'));
    waiting.clear();
  }
  const onLost = e => { e.preventDefault(); const wasGpu = engine === gpu; gpu = null; if (wasGpu) { choose(); once(); } };
  const onRestored = () => { if (renderer === 'webgl2' || (renderer === 'auto' && !wgpu)) { openWebGl(); choose(); once(); } };
  glCanvas.addEventListener('webglcontextlost', onLost);
  glCanvas.addEventListener('webglcontextrestored', onRestored);

  // Layout: the only place that measures the page.
  function arrange() {
    grid.dataset.count = count;
    panes.forEach((p, i) => {
      const kind = order[i];
      p.pane.hidden = i >= count; p.select.value = kind; p.pane.dataset.scope = kind; setText(p.title, NAMES[kind]);
      p.plot.setAttribute('aria-label', NAMES[kind] + '. Use the arrow keys to read values.');
      p.cursor = p.probe = null; p.marker.hidden = true; setText(p.reading, ''); setText(p.extra, '');
    });
    for (const [b, n] of layoutButtons) b.setAttribute('aria-pressed', String(n === count));
    layout(); once();
  }
  const layout = measured(() => {
    if (destroyed) return;
    const outer = grid.getBoundingClientRect();
    if (!outer.width || !outer.height) return;
    ratio = devicePixelRatio || 1;
    const canvas = (engine === wgpu || engine === pendingEngine) ? wgpuCanvas : engine === gpu ? glCanvas : cpuCanvas;
    const width = Math.round(outer.width * ratio), height = Math.round(outer.height * ratio);
    if (canvas.width !== width || canvas.height !== height) { canvas.width = width; canvas.height = height; }
    views = [];
    const rects = panes.slice(0, count).map(p => p.plot.getBoundingClientRect());
    rects.forEach((r, i) => {
      const p = panes[i], kind = order[i], W = r.width, H = r.height;
      p.area = {W, H};
      const top = kind === 'parade' ? 22 : 10, bottom = kind === 'histogram' ? 22 : 10;
      p.box = {x: 44, y: top, w: Math.max(0, W - 56), h: Math.max(0, H - top - bottom)};
      if (kind === 'histogram') { p.box.x = 18; p.box.w = Math.max(0, W - 36); }
      if (kind === 'vectorscope') {
        const s = Math.max(0, Math.min(W, H) - 12); p.box = {x: (W - s) / 2, y: (H - s) / 2, w: s, h: s};
      }
      const put = (x, y, w, h, channel) => {
        const left = Math.round((r.left - outer.left + x) * ratio), up = Math.round((r.top - outer.top + y) * ratio);
        views.push({x: left, y: up, w: Math.max(0, Math.round(w * ratio)), h: Math.max(0, Math.round(h * ratio)), channel});
      };
      const b = p.box;
      if (kind === 'waveform') put(b.x, b.y, b.w, b.h, 0);
      if (kind === 'parade') for (let c = 0; c < 3; c++) put(...section(b, c), c + 1);
      if (kind === 'vectorscope') put(b.x, b.y, b.w, b.h);
      if (kind === 'histogram') { p.chart.width = Math.round(W * ratio); p.chart.height = Math.round(H * ratio); }
      p.chart.hidden = kind !== 'histogram';
      p.lines.setAttribute('viewBox', `0 0 ${W} ${H}`);
      p.lines.innerHTML = graticule(kind, W, H, b, RANGES[range]);
      placeCursor(p);
    });
    draw(); drawHistogram();
  });
  const queueLayout = () => { layoutFrame ||= requestAnimationFrame(() => { layoutFrame = 0; layout(); }); };

  const draw = () => {
    if (!inks.length || destroyed) return;
    stats.draws++;
    engine.draw(views, inks, dotScale(), ratio, brightness);
  };
  const dotScale = () => 255 / (RANGES[range].white - RANGES[range].black);

  function drawHistogram() {
    const p = panes[order.indexOf('histogram')];
    if (order.indexOf('histogram') >= count || !p.box || !inks.length) return;
    const ctx = p.chart.getContext('2d'), {x, y, w, h} = p.box;
    ctx.setTransform(ratio, 0, 0, ratio, 0, 0); ctx.clearRect(0, 0, p.area.W, p.area.H);
    if (!results) return;
    const bins = results.histogram;
    // Scale to the tallest inner bar. Clipped ends may run off the top; their size is in the footer.
    let top = 0; for (const b of bins) for (let i = 1; i < 255; i++) top = Math.max(top, b[i]);
    if (!top) for (const b of bins) top = Math.max(top, b[0], b[255]);
    if (!top) return;
    ctx.lineWidth = 1; ctx.lineJoin = 'round';
    // Where red, green and blue agree they mix to a neutral, light on dark or dark on light.
    const mix = inks[0][0] > .5 ? 'screen' : 'multiply';
    bins.forEach((b, c) => {
      const ink = `rgb(${inks[c].slice(0, 3).map(n => Math.round(n * 255))}`;
      ctx.beginPath(); ctx.moveTo(x, y + h);
      for (let i = 0; i < CODES; i++) {
        const v = y + h - Math.min(1, b[i] / top) * h;
        ctx.lineTo(x + i * w / CODES, v); ctx.lineTo(x + (i + 1) * w / CODES, v);
      }
      ctx.lineTo(x + w, y + h);
      ctx.strokeStyle = ink + ',.9)';
      // Outlined as well as filled, so a one-level spike does not look like a grid line.
      if (c === 0) { ctx.fillStyle = ink + ',.4)'; ctx.fill(); }
      ctx.stroke();
      if (c === 0) ctx.globalCompositeOperation = mix;
    });
    ctx.globalCompositeOperation = 'source-over';
  }

  // Measuring
  function pictureSize() {
    if (!source) return 'empty';
    if (source instanceof HTMLVideoElement) {
      if (source.error) return 'failed';
      if (source.readyState >= 1 && !source.videoWidth) return 'silent';
      if (source.networkState === HTMLMediaElement.NETWORK_EMPTY) return 'empty';
      return source.readyState >= 2 ? [source.videoWidth, source.videoHeight] : 'waiting';
    }
    if (source instanceof HTMLImageElement) {
      if (source.naturalWidth) return [source.naturalWidth, source.naturalHeight];
      return !source.currentSrc && !source.src ? 'empty' : source.complete ? 'failed' : 'waiting';
    }
    return source.width && source.height ? [source.width, source.height] : 'waiting';
  }
  function say(next) {
    if (state === next) return;
    state = next; root.dataset.state = next; message.hidden = next === 'ready';
    setText(message, MESSAGES[next] || '');
    if (next !== 'ready') { info = results = null; engine.clear(); reset(); draw(); drawHistogram(); showNumbers(); panes.forEach(p => { p.probe = null; read(p); }); }
    options.onstate?.(next);
  }
  const analyse = measured(() => {
    clearTimeout(lateTimer); lateTimer = 0;
    if (!running || !visible || destroyed) return;
    const size = pictureSize(), started = performance.now();
    if (typeof size === 'string') return say(size);
    choose(size);
    if (engine.busy) { later(50); return pump(); }
    const shown = order.slice(0, count), channels = shown.includes('histogram') ? [0, 1, 2, 3]
      : [...shown.includes('waveform') ? [0] : [], ...shown.includes('parade') ? [1, 2, 3] : []];
    try {
      const vector = shown.includes('vectorscope'), known = colorOf(source), color = known || 'screen';
      if (known) colorTries = 0;
      else if (colorTries < 40) { colorTries++; later(50); if (!info) say('waiting'); return; }
      const matrix = readGrade(typeof grade === 'function' ? grade() : grade);
      engine.timed(() => {
        info = {...engine.analyse(source, ...size, {channels, vector, everyPixel, range: RANGES[range], color, grade: matrix}),
          width: size[0], height: size[1], channels, vector, graded: !!matrix};
        draw();
      }, ms => { stats.gpuMs = ms; stats.ongpu?.(ms); });
    } catch (e) {
      if (e.name === 'SecurityError') return say('blocked');
      console.error('Scopes could not read the picture.', e);
      return say('error');
    }
    stats.frames++; cost = performance.now() - started;
    say('ready');
    requestStats(); panes.slice(0, count).forEach(p => p.cursor && probe(p));
    pump();
  });
  function requestStats() {
    if (engine.waiting > 2) { statsDue = true; return; }
    statsDue = false;
    const mine = age, about = info;
    engine.stats(r => {
      if (mine !== age) return;
      results = {...r, ...about, total: engine.clipEveryPixel ? about.width * about.height : about.samples};
      drawHistogram();
      textTimer ||= setTimeout(measured(() => { textTimer = 0; showNumbers(); panes.forEach(p => p.cursor && read(p)); }), stats.frames > 1 ? 160 : 0);
    });
  }
  const pump = measured(() => {
    clearTimeout(pumpTimer); pumpTimer = 0;
    if (destroyed || !visible) return;
    engine.collect();
    if (statsDue && info) requestStats();
    if (engine.waiting) pumpTimer = setTimeout(pump, 5);
  });

  function showNumbers() {
    clips.forEach((c, i) => {
      const n = results && (i ? results.high : results.low), total = results?.total;
      // Sampling can miss a small highlight, so a sampled zero is not a promise.
      const none = n && !n[3] && total < results.width * results.height;
      setText(c.value, none ? 'None in the sample' : n ? 'Any ' + share(n[3], total) : '–');
      setText(c.detail, n && !none ? `R ${share(n[0], total)}  G ${share(n[1], total)}  B ${share(n[2], total)}` : '');
      c.box.title = n ? `${number.format(n[3])} of ${number.format(total)} pixels ${engine.clipEveryPixel ? '' : 'sampled '}have a channel at or ${i ? 'above' : 'below'} code ${i ? RANGES[range].white : RANGES[range].black}` : '';
    });
    footNote();
  }
  // In a narrow pane the reading's details use the footer, so they never cover the trace.
  function footNote() {
    setText(gradeNote, results?.estimated ? 'Color grade estimated' : results?.graded ? 'With color grade' : ''); gradeNote.hidden = !results?.graded;
    const p = panes.find(p => p.cursor && p.area?.W < 400);
    foot.classList.toggle('is-reading', !!p);
    if (p) return setText(sampled, p.extra.textContent);
    if (!results) return setText(sampled, '');
    const all = results.samples === results.width * results.height;
    setText(sampled, `${results.width} × ${results.height}, ` + (all ? 'every pixel' : `${number.format(results.samples)} pixels sampled`)
      + (engine.kind === 'cpu' ? ', on the processor' : ''));
  }

  // Reading a value
  function move(p, cursor, keys = false) {
    p.cursor = cursor && {...cursor, keys};
    if (!cursor) p.probe = null;
    placeCursor(p); read(p);
    if (cursor && info) { probe(p); pump(); }
    clearTimeout(speakTimer);
    if (keys) speakTimer = setTimeout(() => setText(spoken, [p.reading.textContent, p.extra.textContent].filter(Boolean).join('. ')), 300);
  }
  function placeCursor(p) {
    p.marker.hidden = !p.cursor || !p.box;
    if (p.marker.hidden) return;
    p.across.style.transform = `translateY(${Math.round(p.box.y + (1 - p.cursor.v) * p.box.h)}px)`;
    p.down.style.transform = `translateX(${Math.round(p.box.x + p.cursor.u * p.box.w)}px)`;
  }
  // Where the cursor is: a section and column for level scopes, bins for the vectorscope.
  function locate(p) {
    const {u, v} = p.cursor, kind = order[panes.indexOf(p)];
    const code = Math.min(255, Math.floor(v * CODES));
    if (kind === 'parade') {
      const c = Math.min(2, Math.floor(u * 3)), [x, , w] = section(p.box, c);
      return {kind, code, channel: c + 1, across: Math.min(1, Math.max(0, (p.box.x + u * p.box.w - x) / w))};
    }
    return {kind, code, channel: 0, across: u};
  }
  function probe(p) {
    if (probing) { probeAgain = true; return; }
    if (!p.cursor || !info) return;
    const at = locate(p), mine = age;
    const done = value => {
      if (mine !== age) return;
      probing = false;
      if (p.cursor) { p.probe = value; read(p); }
      if (probeAgain) { probeAgain = false; panes.forEach(q => q.cursor && probe(q)); }
    };
    if (at.kind === 'histogram') return;
    probing = true;
    if (at.kind === 'vectorscope') {
      const bin = n => Math.min(255, Math.max(0, Math.round((n - .5) * CHROMA_BINS / dotScale() + 128)));
      engine.around(bin(p.cursor.u), bin(p.cursor.v), 3, n => done(n / info.samples));
    } else engine.column(Math.min(info.columns - 1, Math.floor(at.across * info.columns)), levels => {
      const part = levels.subarray(at.channel * CODES, (at.channel + 1) * CODES);
      let low = part.findIndex(n => n > 0), high = 255; while (high > 0 && !part[high]) high--;
      done(low < 0 ? null : [low, high]);
    });
  }
  function read(p) { showReading(p); footNote(); }
  function showReading(p) {
    if (!p.cursor) { setText(p.reading, ''); setText(p.extra, ''); return; }
    const at = locate(p), scale = RANGES[range];
    if (at.kind === 'vectorscope') {
      const k = CHROMA_BINS / CHROMA_GAIN, cb = (p.cursor.u - .5) * k, cr = (p.cursor.v - .5) * k;
      const hue = (Math.atan2(cr, cb) * 180 / Math.PI + 360) % 360;
      let near = '';
      for (const t of TARGETS) for (const s of [.75, 1]) if (Math.hypot(cb - t.at[0] * s, cr - t.at[1] * s) < .025) near = `${t.name} ${s * 100}%`;
      setText(p.reading, `Cb ${pct(cb * 100)}  Cr ${pct(cr * 100)}`);
      setText(p.extra, near || `${hue.toFixed(0)}°, ${p.probe === null ? '–' : share(p.probe, 1)} of picture here`);
      return;
    }
    if (at.kind === 'histogram') {
      const code = Math.min(255, Math.floor(p.cursor.u * CODES));
      setText(p.reading, `${pct(percent(code, scale))}  Code ${code}`);
      const h = results?.histogram;
      setText(p.extra, h ? 'Luma ' + share(h[0][code], results.samples) + `  R ${share(h[1][code], results.samples)}  G ${share(h[2][code], results.samples)}  B ${share(h[3][code], results.samples)}` : '');
      return;
    }
    setText(p.reading, `${pct(percent(at.code, scale))}  Code ${at.code}`);
    const name = ['Luma', 'Red', 'Green', 'Blue'][at.channel];
    setText(p.extra, `${name} at ${(at.across * 100).toFixed(0)}% across` + (p.probe ? `: ${pct(percent(p.probe[0], scale))} to ${pct(percent(p.probe[1], scale))}` : ''));
  }

  // Timing. Nothing is scheduled while hidden, off screen or stopped.
  // The processor engine takes at most about an eighth of the time, so the app stays responsive.
  // Deadlines rather than gaps, so a frame that arrives a little early is not skipped.
  function due() {
    const now = performance.now(), gap = engine.kind === 'cpu' ? Math.max(1000 / Math.min(fps, 15), cost * 8) : 1000 / fps;
    if (now < dueAt - 4) return false;
    dueAt = Math.max(dueAt + gap, now + gap / 2);
    return true;
  }
  const later = ms => { lateTimer ||= setTimeout(soon, ms); };
  // Measures now, or as soon as the limit allows: the picture on screen may stay for a while, so it is never skipped.
  function soon() {
    clearTimeout(lateTimer); lateTimer = 0;
    if (!running || !visible || destroyed) return;
    if (due()) analyse(); else later(dueAt - performance.now() + 4);
  }
  function arm() {
    if (!running || !visible || !source || destroyed) return;
    if (source instanceof HTMLVideoElement && source.requestVideoFrameCallback) {
      if (videoHandle) return;
      videoOn = source;
      videoHandle = source.requestVideoFrameCallback(() => { videoHandle = 0; soon(); arm(); });
    } else if (!(source instanceof HTMLImageElement) || live) {
      frameHandle ||= requestAnimationFrame(() => { frameHandle = 0; if (due()) analyse(); arm(); });
    }
  }
  function disarm() {
    if (videoHandle) videoOn.cancelVideoFrameCallback(videoHandle);
    cancelAnimationFrame(frameHandle); clearTimeout(pumpTimer); clearTimeout(textTimer); clearTimeout(lateTimer);
    videoHandle = frameHandle = pumpTimer = textTimer = lateTimer = 0; abandon();
  }
  const once = () => { if (running && visible && !destroyed) analyse(); };

  let onScreen = false;
  function look() {
    const next = onScreen && !document.hidden;
    if (next === visible) return;
    visible = next;
    if (visible) { layout(); once(); pump(); arm(); } else disarm();
  }
  const seen = new IntersectionObserver(e => { onScreen = e.at(-1).isIntersecting; look(); });
  const sized = new ResizeObserver(queueLayout);
  const themed = new MutationObserver(readColors);
  document.addEventListener('visibilitychange', look);
  window.addEventListener('resize', queueLayout);
  link.addEventListener('load', readColors);

  function changed() { onchange?.({mode: count === 4 ? 'all' : order.slice(0, count), range, brightness}); }
  function setRange(next) {
    range = rangeSelect.value = readRange(next); layout(); once(); panes.forEach(read);
  }
  function setBrightness(next) { brightness = readBrightness(next); glowInput.value = brightness; draw(); }

  const api = {
    element: root,
    stats,
    get state() { return state; },
    get backend() { return engine.kind; },
    get api() { return engine.api ?? (engine === gpu ? 'webgl2' : engine.kind); },
    get renderer() { return engine.renderer; },
    get readings() { return results; },
    start() { if (!destroyed && !running) { running = true; once(); arm(); } return api; },
    stop() { running = false; disarm(); return api; },
    refresh() { soon(); return api; },
    setMode(mode) {
      const list = readMode(mode);
      order = [...list, ...SCOPES.filter(s => !list.includes(s))]; count = list.length; arrange();
      return api;
    },
    setRange(next) { setRange(next); return api; },
    setBrightness(next) { setBrightness(next); return api; },
    // 20 feColorMatrix numbers, their text, null, or a function that returns one of these for each picture.
    setGrade(next) { grade = checkGrade(next); soon(); return api; },
    setSource(next, opts) {
      next = readSource(next);
      if (opts && typeof opts.live === 'boolean') live = opts.live;
      disarm(); listeners?.abort(); listeners = null; source = next; dueAt = colorTries = 0;
      info = results = null; engine.clear(); reset(); draw(); drawHistogram(); showNumbers();
      if (source && !(source instanceof HTMLCanvasElement)) {
        listeners = new AbortController();
        for (const type of ['load', 'loadedmetadata', 'loadeddata', 'resize', 'seeked', 'pause', 'ended', 'emptied', 'error']) {
          source.addEventListener(type, () => { once(); arm(); }, {signal: listeners.signal});
        }
      }
      const size = pictureSize();
      if (typeof size === 'string') say(size); else if (!running || !visible) say('waiting');
      once(); arm();
      return api;
    },
    // Every count behind the picture, for checks and exports.
    counts() {
      if (!info || !visible) return Promise.reject(Error('There is no picture to read yet.'));
      const about = info;
      return new Promise((resolve, reject) => {
        let totals;
        waiting.add(reject);
        engine.stats(r => { totals = r; });
        engine.grids(g => { waiting.delete(reject); resolve({...about, ...totals, ...g}); });
        pump();
      });
    },
    destroy() {
      if (destroyed) return;
      running = false; disarm(); destroyed = true;
      listeners?.abort(); seen.disconnect(); sized.disconnect(); themed.disconnect();
      cancelAnimationFrame(layoutFrame); clearTimeout(speakTimer);
      document.removeEventListener('visibilitychange', look); window.removeEventListener('resize', queueLayout); link.removeEventListener('load', readColors);
      glCanvas.removeEventListener('webglcontextlost', onLost); glCanvas.removeEventListener('webglcontextrestored', onRestored);
      wgpu?.destroy(); gpu?.destroy(); cpu?.destroy(); wgpuCanvas.width = 0; wgpuCanvas.height = 0; root.remove(); source = info = results = null;
    },
  };

  openGpu(); choose(); say('empty'); message.hidden = false; setText(message, MESSAGES.empty); root.dataset.state = state;
  rangeSelect.value = range; glowInput.value = brightness;
  api.setMode(firstMode);
  api.setSource(firstSource);
  readColors();
  seen.observe(grid); sized.observe(grid);
  themed.observe(document.documentElement, {attributes: true, attributeFilter: ['data-theme', 'data-accent', 'class', 'style']});
  return api;
}

function section(b, c) {
  const gap = 8, w = (b.w - 2 * gap) / 3;
  return [b.x + c * (w + gap), b.y, w, b.h];
}

function graticule(kind, W, H, b, range) {
  const line = (x1, y1, x2, y2, c = '') => `<line class="${c}" x1="${x1}" y1="${y1}" x2="${x2}" y2="${y2}"/>`;
  const text = (x, y, s, c = '', anchor = 'middle') => `<text class="${c}" x="${x}" y="${y}" text-anchor="${anchor}" dominant-baseline="central">${s}</text>`;
  const crisp = n => Math.round(n - .5) + .5;
  const at = p => (range.black + p / 100 * (range.white - range.black) + .5) / CODES;
  if (b.w < 1 || b.h < 1) return '';
  let out = '';
  if (kind === 'waveform' || kind === 'parade') {
    const parts = kind === 'parade' ? [0, 1, 2].map(c => section(b, c)) : [[b.x, b.y, b.w, b.h]];
    for (let p = 0; p <= 100; p += b.h > 170 ? 5 : 25) {
      const labelled = p % 25 === 0;
      if (!labelled && p % 10) continue;
      const y = crisp(b.y + (1 - at(p)) * b.h);
      for (const [x, , w] of parts) out += line(x, y, x + w, y, p % 100 === 0 ? 'limit' : labelled ? 'main' : '');
      if (labelled) out += text(b.x - 6, y, p === 100 ? '100%' : p, '', 'end');
    }
    if (kind === 'parade') parts.forEach(([x, , w], c) => { out += text(x + w / 2, 10, ['Red', 'Green', 'Blue'][c]); });
  } else if (kind === 'histogram') {
    for (let p = 0; p <= 100; p += 25) {
      const x = crisp(b.x + at(p) * b.w);
      out += line(x, b.y, x, b.y + b.h, p % 100 === 0 ? 'limit' : '') + text(Math.min(x, W - 18), b.y + b.h + 12, p === 100 ? '100%' : p);
    }
    out += line(b.x, crisp(b.y + b.h), b.x + b.w, crisp(b.y + b.h), 'main');
  } else {
    const cx = b.x + b.w / 2, cy = b.y + b.h / 2, k = b.w * CHROMA_GAIN / CHROMA_BINS, r = .6 * k, size = Math.max(5, b.w * .026);
    const spot = ([cb, cr], s) => [cx + cb * s * k, cy - cr * s * k];
    out += `<circle class="main" cx="${cx}" cy="${cy}" r="${r}"/>` + line(cx - r, cy, cx + r, cy) + line(cx, cy - r, cx, cy + r);
    for (let a = 0; a < 360; a += 10) {
      const x = Math.cos(a * Math.PI / 180), y = Math.sin(a * Math.PI / 180), inner = a % 30 ? .985 : .965;
      out += line(cx + x * r, cy - y * r, cx + x * r * inner, cy - y * r * inner, 'main');
    }
    const skin = SKIN_ANGLE * Math.PI / 180, sx = Math.cos(skin), sy = Math.sin(skin);
    out += line(cx, cy, cx + sx * r, cy - sy * r, 'skin');
    if (b.w > 170) out += text(cx + sx * r * .84 - 6, cy - sy * r * .84, 'Skin', '', 'end');
    for (const t of TARGETS) {
      for (const s of [.75, 1]) {
        const [x, y] = spot(t.at, s);
        out += `<rect class="${s === 1 ? 'main' : 'target'}" x="${x - size / 2}" y="${y - size / 2}" width="${size}" height="${size}"/>`;
      }
      const [x, y] = spot(t.at, .875);
      const l = Math.hypot(...t.at), away = size / 2 + 7;
      out += text(x + t.at[1] / l * away, y + t.at[0] / l * away, t.label);
    }
  }
  return out;
}
