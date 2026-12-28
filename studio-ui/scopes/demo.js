import {createScopes} from './scopes.js';

const $ = id => document.getElementById(id);
const canvas = $('canvas'), video = $('video'), ctx = canvas.getContext('2d');
const BARS = [[1, 1, 1], [1, 1, 0], [0, 1, 1], [0, 1, 0], [1, 0, 1], [1, 0, 0], [0, 0, 1], [0, 0, 0]];
const rgb = c => `rgb(${c.map(n => Math.round(n * 255)).join()})`;
const bars = level => (w, h) => BARS.forEach((c, i) => { ctx.fillStyle = rgb(c.map(n => n * level)); ctx.fillRect(i * w / 8, 0, w / 8, h); });

function moving(w, h, t) {
  const g = ctx.createLinearGradient(0, 0, w, 0);
  g.addColorStop(0, '#10141c'); g.addColorStop(.5, '#6b6257'); g.addColorStop(1, '#e8dcc6');
  ctx.fillStyle = g; ctx.fillRect(0, 0, w, h);
  BARS.forEach((c, i) => {
    ctx.fillStyle = rgb(c.map(n => .15 + n * .6));
    ctx.beginPath(); ctx.arc(w * (.5 + .4 * Math.sin(t / 1500 + i)), h * (.5 + .35 * Math.cos(t / 1900 + i * 2)), h * .09, 0, 7); ctx.fill();
  });
}
const PATTERNS = {
  bars75: ['75% color bars', 1920, 1080, bars(.75), 'Every color should land in an inner box.'],
  bars100: ['100% color bars', 1920, 1080, bars(1), 'Every color should land in an outer box.'],
  ramp: ['Gray ramp', 2048, 1080, (w, h) => { for (let i = 0; i < 256; i++) { ctx.fillStyle = `rgb(${i},${i},${i})`; ctx.fillRect(i * w / 256, 0, w / 256, h); } }, 'One straight line from 0 to 100%, and a flat histogram.'],
  clipped: ['Clipped ramp', 2560, 1080, (w, h) => { for (let i = 0; i < 320; i++) { const v = Math.max(0, Math.min(255, i - 32)); ctx.fillStyle = `rgb(${v},${v},${v})`; ctx.fillRect(i * w / 320, 0, w / 320, h); } }, '10.31% of pixels are at 0 and 10.31% are at 255.'],
  gray: ['Solid mid gray', 1920, 1080, (w, h) => { ctx.fillStyle = '#808080'; ctx.fillRect(0, 0, w, h); }, 'Code 128, 50.2%, in the center of the vectorscope.'],
  move1080: ['Moving shapes, 1080p', 1920, 1080, moving, 'Drawn live by this page.', true],
  move4k: ['Moving shapes, 4K', 3840, 2160, moving, 'Drawn live by this page.', true],
};
for (const [id, [name]] of Object.entries(PATTERNS)) $('pattern').append(new Option(name, id));

const query = new URLSearchParams(location.search);
const scopes = createScopes($('scopes'), {source: canvas, mode: query.get('mode')?.split(',') ?? 'all', renderer: query.get('renderer') || 'auto'});
let motion = 0;
function show(id) {
  const [name, w, h, paint, note, moves] = PATTERNS[id];
  cancelAnimationFrame(motion);
  video.pause(); video.hidden = true; canvas.hidden = false;
  canvas.width = w; canvas.height = h; paint(w, h, 0);
  if (moves) { const step = t => { paint(w, h, t); motion = requestAnimationFrame(step); }; motion = requestAnimationFrame(step); }
  $('caption').textContent = `Test pattern: ${name}, ${w} × ${h}. ${note}`;
  scopes.setSource(canvas).start();
}
function theme(name) { document.documentElement.dataset.theme = $('theme').value = name; }
$('pattern').onchange = e => show(e.target.value);
$('theme').onchange = e => theme(e.target.value);
$('file').onchange = e => {
  const [file] = e.target.files;
  if (!file) return;
  cancelAnimationFrame(motion);
  URL.revokeObjectURL(video.src); video.src = URL.createObjectURL(file);
  canvas.hidden = true; video.hidden = false; $('caption').textContent = file.name;
  scopes.setSource(video).start(); video.play();
};
theme(query.get('theme') || 'dark');
$('pattern').value = query.get('pattern') in PATTERNS ? query.get('pattern') : 'bars75';
show($('pattern').value);
window.scopes = scopes;
