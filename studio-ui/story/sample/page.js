// The sample page: the real workspace on the stand-in engine. Options in the address:
// ?new, ?shots=300, ?theme=light, ?models=none|kling|both, ?pace=0.2, ?missing, ?view=models, ?noclips,
// ?outcome=s3-d:failed (or lost, silent, busy, slow, offline, bill, host), ?looks=1,2 (the seconds after which it is looked for)
import { mountStory } from '../story.js';
import { draw, portrait, dataUrl } from './art.js';
import { SampleEngine } from './engine.js';
import { PLUGINS, FOUND } from './plugins.js';
import { lanternEngine, longEngine, drawing, plan, SCRIPT } from './film.js';

const ask = new URLSearchParams(location.search), root = document.documentElement, theme = document.getElementById('theme');
root.dataset.theme = theme.value = ask.get('theme') || 'dark';
theme.onchange = () => { root.dataset.theme = theme.value; };

const models = ask.get('models') || 'both', keys = { kling: 'saved', practice: 'saved' }, outcomes = Object.fromEntries((ask.get('outcome') || '').split(',').filter(Boolean).map(o => o.split(':')));
if (models === 'none') delete keys.kling;
if (models !== 'both') delete keys.practice;
const options = { plugins: PLUGINS, found: FOUND, keys, allowed: Object.keys(keys), pace: Number(ask.get('pace') || 1), looks: ask.get('looks')?.split(',').map(Number), outcomes, files: { add: file => { const kept = 'files/' + file.split('\\').pop(); return kept; } } };
const FILM = 'C:\\Films\\The Lantern';
let count = 0;
const { engine, pictures } = ask.has('new') ? { engine: new SampleEngine(options), pictures: new Map() } : Number(ask.get('shots')) ? longEngine(Number(ask.get('shots')), options) : lanternEngine(options);
if (ask.has('missing')) engine.versions.get('s2-b-v1').missing = true;

// What the app does when a clip is finished: file it as a version, then tell the queue.
engine.on(async e => {
  if (e.event !== 'job' || e.change !== 'state' || e.job.state !== 'finished') return;
  const { shot, file, made, inputs, people, subjects, extends: base, id } = e.job;
  // Like the app, this gives up when the shot is gone or the disk is full. The clip stays with its request.
  const { version } = await engine.call('version-add', { folder: FILM, shot, file, made, inputs, people, subjects, ...(base ? { extends: base } : {}), job: id }, 'program').catch(() => ({}));
  if (!version) return;
  pictures.set(version.id, drawing(engine.story, shot, version.number + (made.connection === 'practice' ? 2 : 0)));
  await engine.call('job-filed', { job: id, version: version.id }, 'program');
});
const CLIPS = new Set(ask.has('noclips') ? [] : await fetch(new URL('clips/list.json', import.meta.url)).then(r => r.ok ? r.json() : []).catch(() => []));
const REFERENCES = { rock: { place: 'rock', time: 'dusk' }, stairs: { place: 'stairs', lit: true }, lamp: { place: 'lamp', on: true }, sea: { place: 'sea' } };
const kept = new Map();
function mediaUrl(path) {
  if (kept.has(path)) return kept.get(path);
  const name = path.split(/[\\/]/).pop(), id = /versions\/([^/]+)\//.exec(path)?.[1];
  let url = null;
  if (id && /\.(png)$/.test(name)) url = dataUrl(draw(pictures.get(id) || drawing(engine.story, engine.versions.get(id)?.shot)));
  else if (id) { const base = id.replace(/-r\d+/, ''); url = CLIPS.has(base) ? new URL(`clips/${base}.mp4`, import.meta.url).href : null; }
  else if (/A004_lantern/.test(name)) url = CLIPS.has('s2-b-v1') ? new URL('clips/s2-b-v1.mp4', import.meta.url).href : null;
  else { const what = name.replace(/\.\w+$/, ''), svg = portrait(what) || draw({ ...(REFERENCES[what] || { place: 'rock', time: 'dawn' }), stamp: '' }); url = dataUrl(svg); }
  if (id && !pictures.has(id) && !/\.mp4$/.test(name)) return url;
  kept.set(path, url);
  return url;
}
const host = {
  plan: async (text, { signal }) => { await new Promise((done, no) => { const t = setTimeout(done, 1100 * options.pace); signal.addEventListener('abort', () => { clearTimeout(t); no(signal.reason); }); }); return plan(text); },
  newFolder: async title => 'C:\\Films\\' + title.replace(/[\\/:*?"<>|]/g, ''), example: SCRIPT, mediaUrl,
  choosePicture: async () => `D:\\Pictures\\reference-${++count}.png`, chooseClip: async () => ({ file: 'D:\\Footage\\Lantern\\A004_lantern.mov', seconds: 2.5 }), chooseRender: async () => ({ file: 'C:\\Films\\Animation\\stairs-climb.mp4', library: 'stairs-climb' }), choosePlugin: async () => 'D:\\Downloads\\harbor-video',
  openLink: url => console.info('The app would open ' + url + ' in your browser.'), openAnimation: () => {}, sendToEdit: async cut => { window.lastCut = cut; },
};
const sample = { call: (action, args) => engine.call(action, args), on: listener => engine.on(listener) };
const story = mountStory(document.getElementById('host'), { bridge: sample, host, folder: ask.has('new') ? null : FILM });
await story.loading;
if (ask.get('view') === 'models') story.app.show('models');
window.sample = { engine, story, pictures };
root.dataset.ready = 'true';
