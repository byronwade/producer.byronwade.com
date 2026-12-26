// A stand-in for the engines. Results in demo/recorded.json came from the real engines running on
// demo/ridge-walk.mp4 and on files made for the purpose. Library rows and word times are made up.
// ?rows=50000, ?theme=light, ?slow=1, ?fail=1, ?empty=1, ?marks=4000 help with checking.
import { mountMedia } from './media.js';

const ask = new URLSearchParams(location.search), here = path => new URL('demo/' + path, import.meta.url).href;
const recorded = await fetch(here('recorded.json')).then(r => r.json());
const MAIN = 'D:\\Footage\\Ridge walk\\A001_0611_ridge-walk.mp4';
const STARTS = [0, 9.6, 18, 27.6, 37, 49.4, 63.2, 73.1, 83], LENGTHS = [9.6, 8.4, 8.4, 9.4, 9, 8.6, 8.8, 9.96, 9];
const PLACES = [['Ridge walk', ['north-gate', 'pines', 'switchback', 'lookout', 'last-light', 'camp']], ['Harbor morning', ['ferries', 'nets', 'pier', 'gulls', 'cafe-window']],
  ['Workshop', ['bench', 'chisels', 'glue-up', 'sanding', 'finish-coat']], ['City at night', ['crossing', 'neon', 'rooftop', 'tram']]];

const part = new Map(), rows = [];
function row(path, more) {
  const n = rows.length;
  const clip = { id: n + 1, path, name: path.split('\\').pop(), kind: 'video', size: 41e6 + (n * 7919 % 97) * 2.3e6, recorded_at: '2026-05-31T17:20:00Z', width: 3840, height: 2160, fps: 25, video: 'h264', audio: 'aac', channels: 2, sample_rate: 48000, rating: 0, note: '', missing: false, changed: false, problem: null, tags: [], fields: {}, ...more };
  rows.push(clip); return clip;
}
if (!ask.has('empty')) {
  row(MAIN, { seconds: 92, width: 960, height: 540, size: 5029159, rating: 4, tags: ['hero', 'narration'], note: 'Full walk with narration' });
  row('E:\\Card backup\\Ridge walk\\A001_0619_pines.mp4', { seconds: 9.4, size: recorded.missing_size, width: 640, height: 360, missing: true });
  for (const [name, seconds] of [['A001_0701_wide.mov', 84.6], ['B001_0701_close.mov', 67.15], ['C001_0701_hands.mov', 40], ['D001_0701_phone.mov', 11]]) row('D:\\Footage\\Interview\\' + name, { seconds, tags: ['interview'], width: name[0] === 'D' ? 1920 : 3840, height: name[0] === 'D' ? 1080 : 2160 });
  row('D:\\Footage\\Interview\\ZOOM0012_recorder.wav', { seconds: 92, kind: 'audio', width: null, height: null, fps: null, video: null, audio: 'pcm_s24le', channels: 1, size: 13.2e6, tags: ['interview'] });
  row('D:\\Footage\\Music\\evening-theme.m4a', { seconds: 46, kind: 'audio', width: null, height: null, fps: null, video: null, size: 0.33e6, tags: ['music'] });
  row('D:\\Footage\\Ridge walk\\A001_0688_a very long name that a producer typed at two in the morning, final, really final, take 7 (approved).mp4', { seconds: 8.6 });
  const total = Math.max(12, Number(ask.get('rows')) || 214);
  for (let n = 0; rows.length < total; n++) {
    const [folder, shots] = PLACES[n * 5 % 4], p = n % 9, camera = 'ABC'[n * 7 % 3];
    const clip = row(`D:\\Footage\\${folder}\\${camera}${String(2 + n % 14).padStart(3, '0')}_${String(612 + n).padStart(4, '0')}_${shots[n * 3 % shots.length]}.mp4`, { seconds: LENGTHS[p], tags: n % 5 ? [] : ['select'], fps: n % 11 ? 25 : 59.94, changed: n === 60, problem: n === 97 ? 'The file ends too early' : null });
    part.set(clip.path, p);
  }
  part.set(rows[8].path, 5); part.set(rows[1].path, 3);
  rows.sort((a, b) => a.name.toLowerCase() < b.name.toLowerCase() ? -1 : 1);
}
const folderOf = c => c.path.split('\\').at(-2), bins = new Map([['Ridge walk', c => folderOf(c) === 'Ridge walk'], ['Ridge walk/Selects', c => folderOf(c) === 'Ridge walk' && c.tags.includes('select')], ['Interview', c => folderOf(c) === 'Interview'], ['Music', c => folderOf(c) === 'Music']]);

const real = file => part.has(file) ? 'PART' + part.get(file) : file;
/** The words heard inside one shot of the main clip, with their times moved to its start. */
function words(p) {
  const from = STARTS[p], to = from + LENGTHS[p], kept = recorded.transcript.words.filter(w => w.start >= from && w.end <= to);
  return { ...recorded.transcript, segments: [], words: kept.map(w => ({ ...w, start: w.start - from, end: w.end - from })) };
}
function many(result) {
  const count = Number(ask.get('marks'));
  if (!count) return result;
  return { ...result, boundaries: Array.from({ length: count }, (_, i) => { const time = +(92 * (i + 1) / (count + 1)).toFixed(3); return { time, start: time, end: time, type: 'cut', by: 'detector' }; }) };
}

/** The same rule as the engine: what a person added stays, what a person removed stays away. */
const corrected = ({ add = [], remove = [] }, r) => ({ ...r, corrections: { add, remove }, boundaries: [
  ...r.boundaries.filter(b => ![...add, ...remove].some(t => t >= b.start - .1 && t <= b.end + .1)), ...add.map(t => ({ time: t, type: 'cut', start: t, end: t, by: 'person' }))].sort((a, b) => a.time - b.time) });
const engines = {
  'library-query': s => {
    const found = s.query?.bin ? rows.filter(bins.get(s.query.bin)) : rows;
    return { total: found.length, offset: s.offset, clips: found.slice(s.offset, s.offset + s.limit), overview: s.overview ? { kinds: {}, tags: [], searches: [], bins: [...bins].map(([bin, test]) => ({ bin, clips: rows.filter(test).length })) } : null };
  },
  'library-edit': s => {
    for (const change of s.changes) {
      if (change.do === 'add_to_bin') { const ids = new Set(change.clips), before = bins.get(change.bin); bins.set(change.bin, c => ids.has(c.id) || Boolean(before?.(c))); }
      const about = rows.filter(c => change.clips?.includes(c.id)), same = (a, b) => a.toLowerCase() === b.toLowerCase();
      if (change.do === 'tag') for (const c of about) c.tags = [...c.tags, ...change.tags.filter(t => !c.tags.some(x => same(x, t)))];
      if (change.do === 'untag') for (const c of about) c.tags = c.tags.filter(t => !change.tags.some(x => same(x, t)));
      if (change.do === 'describe') for (const c of about) { if ('rating' in change) c.rating = change.rating; if ('note' in change) c.note = change.note; }
      if (change.do === 'relink') { const clip = rows.find(c => c.id === change.clip); clip.path = change.path; clip.name = change.path.split('\\').pop(); clip.missing = false; part.set(change.path, 3); }
    }
    return { revision_before: 7, revision: 8, changes: [] };
  },
  'library-check': () => {
    const pick = test => rows.filter(test).slice(0, 500).map(({ id, path }) => ({ id, path }));
    return { clips: rows.length, missing: rows.filter(c => c.missing).length, changed: rows.filter(c => c.changed).length, missing_clips: pick(c => c.missing), changed_clips: pick(c => c.changed) };
  },
  'library-scan': () => ({ added: 0, clips: rows.length }),
  ingest: () => recorded.ingest,
  qc: s => recorded.qc[real(s.file)] || { files: [{ file: s.file, duration: null, flags: [] }] },
  shots: s => corrected(s, many(recorded.shots[real(s.file)] || { boundaries: [], duration: null })),
  loudness: s => (part.has(s.file) ? recorded.loudness.part : recorded.loudness)[s.target_lufs],
  transcribe: s => ({ transcript: part.has(s.source) ? words(part.get(s.source)) : recorded.transcript }),
  'captions-fit': s => s.words.length === recorded.transcript.words.length ? recorded.captions : { track: { cues: s.words.length ? group(s.words) : [] } },
  'captions-write': s => recorded.write[s.format],
  'captions-burn': () => ({ output: 'D:\\Footage\\Producer results\\captioned.mp4' }),
  // The recorded proxy belongs to the first clip. The others are 4K, so their proxies are made-up smaller ones.
  'proxy-make': s => ({ ...recorded.proxy, notes: s.source === MAIN ? recorded.proxy.notes : [], source: { path: s.source }, proxy: { ...recorded.proxy.proxy, path: s.source.replace(/\.\w+$/, '.proxy.mp4'), ...(s.source !== MAIN && { bytes: 4.1e6, width: 960, height: 540 }) } }),
  'proxy-check': s => ({ status: 'ready', edit_with: s.receipt.replace('receipt.json', 'proxy.mp4'), export_with: s.source }),
  'proxy-discard': () => ({ freed_bytes: 4.1e6 }),
  relink: s => /Backup/.test(s.folders[0]) ? recorded.relink_sure : recorded.relink,
  sync: () => recorded.sync,
  beats: s => /music|theme/i.test(s.file) ? recorded.beats.music : recorded.beats.speech,
  interchange: s => s.document ? { ...recorded.export[s.document.tracks.children.length > 2 ? 'many' : 'one'][s.format], output: 'D:\\Footage\\Producer results\\' + s.name.replace(/otio$/, s.format === 'fcp7' ? 'xml' : s.format) } : /edl$/i.test(s.source) ? recorded.import['cut.edl'] : recorded.import['extras.xml'],
};
/** Short clips have no recorded captions, so the sample groups their words by eights. */
const group = list => { const cues = []; for (let i = 0; i < list.length; i += 8) { const w = list.slice(i, i + 8); cues.push({ start: w[0].start, end: w.at(-1).end, text: w.map(x => x.text).join(' ') }); } return cues; };
const TIMES = { 'library-query': 60, 'library-edit': 90, ingest: 2600, transcribe: 1700, qc: 900, shots: 1100, loudness: 1300, sync: 1800, 'proxy-make': 1500 };

function run(preset, settings, { signal, onProgress }) {
  const wait = ask.has('fast') ? 0 : (TIMES[preset] ?? 600) * (Number(ask.get('slow')) || 1);
  return new Promise((yes, no) => {
    const stop = () => { clearTimeout(timer); no(new DOMException('Stopped.', 'AbortError')); };
    const timer = setTimeout(() => {
      signal.removeEventListener('abort', stop);
      if (ask.get('fail') && (ask.get('fail') === '1' ? preset !== 'library-query' : ask.get('fail') === preset)) { yes({ error: 'The disk is full. Nothing from this step was saved.' }); return; }
      yes(structuredClone(window.sampleResult?.(preset, settings) ?? engines[preset](settings)));
    }, wait);
    signal.addEventListener('abort', stop, { once: true });
  });
}
const picks = { Search: ['F:\\Archive', 'F:\\Archive\\Backup'], 'Choose a card': 'E:\\DCIM', 'Choose a folder of': 'D:\\Footage\\Ridge walk', 'Choose where': 'D:\\Footage\\Ridge walk', 'Choose a timeline': 'D:\\Footage\\From editor\\extras.xml' };
async function openFile({ title, multiple }) {
  const found = Object.entries(picks).find(([start]) => title.startsWith(start))?.[1], path = window.samplePick || (Array.isArray(found) ? found[0] : found);
  say(`Sample page: chose ${path} for you.`);
  return multiple ? [path] : path;
}
function mediaUrl(path, { kind, time = 0 }) {
  const p = path.startsWith('F:') ? 3 : part.get(path.replace(/\.proxy\.mp4$/, '.mp4')), whole = path === MAIN || /ridge-walk/.test(path);
  if (kind === 'media') return /evening-theme/.test(path) ? here('evening-theme.m4a') : p !== undefined ? here(`part-${p}.mp4`) : whole ? here('ridge-walk.mp4') : null;
  if (/\.(wav|m4a)$/.test(path)) return null;
  const at = p === undefined ? (whole ? time : 50 + path.charCodeAt(12 + path.length % 7) % 9) : STARTS[p] + Math.min(LENGTHS[p] - 1, time);
  return here(`stills/${String(Math.min(92, Math.max(1, Math.floor(at) + 1))).padStart(2, '0')}.webp`);
}

const notice = document.getElementById('notice'), theme = document.getElementById('theme');
let hide = 0;
function say(words) { notice.textContent = words; clearTimeout(hide); hide = setTimeout(() => { notice.textContent = ''; }, 5000); }
const paint = name => { document.documentElement.dataset.theme = theme.value = name; };
paint(['dark', 'obsidian', 'light'].includes(ask.get('theme')) ? ask.get('theme') : 'dark');
theme.addEventListener('change', () => paint(theme.value));

// ?tools=1 shows how tools that are still to come will fit. They do nothing.
const later = !ask.has('tools') ? [] : [['Edit', 'Edit by text', 'Cut the clip by its words'], ['Edit', 'Script', 'Match what was said to a script'], ['Picture', 'Reframe', 'Follow the subject in another shape', c => c.video], ['Picture', 'Match color', 'Make this clip look like another', c => c.video], ['Picture', 'Steady', 'Take out camera shake', c => c.video], ['Sound', 'Clean voice', 'Less noise, hum and echo', c => c.tracks !== 0], ['Sound', 'Music', 'Fit music to this clip'], ['Send', 'Deliveries', 'Files ready for each place']]
  .map(([group, name, hint, fits]) => ({ id: name.toLowerCase().replaceAll(' ', '-'), group, name, hint, fits, many: name === 'Match color' && { action: 'Match', run: () => say('Sample page: this tool is not made yet.') },
    view(ctx) {
      const words = document.createElement('div'); words.className = 'message';
      const line = document.createElement('p'); line.textContent = 'This is a placeholder. The tool is not made yet.'; words.append(line);
      if (name === 'Reframe') {
        // Shows that a tool can keep its own edits: a shape is saved with the clip and can be undone.
        const shape = document.createElement('select'); shape.setAttribute('aria-label', 'Shape'); shape.append(new Option('9:16'), new Option('1:1'));
        const draw = () => { shape.value = ctx.saved?.shape || '9:16'; }; shape.onchange = () => ctx.save({ shape: shape.value }, 'change shape'); ctx.on('saved', draw); draw(); words.append(shape, ctx.undoButton());
        const crop = document.createElement('div'); crop.style.cssText = 'position:absolute;inset:0 34.2%;box-shadow:0 0 0 999px #0009;outline:1px solid #fff'; ctx.overlay(crop); ctx.lane('Reframe', [{ start: 9.6, end: 18, yours: true }, { start: 27, end: 37 }]); }
      const footer = document.createElement('button'); footer.type = 'button'; footer.className = 'solid'; footer.textContent = 'Not made yet'; footer.disabled = true;
      return { node: words, footer };
    } }));
const start = more => mountMedia(document.getElementById('host'), { run, openFile, mediaUrl, onNotice: say, tools: later, ...more });
window.sample = { start, media: start(), recorded };
