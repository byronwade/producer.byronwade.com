// The only file that knows what an engine's settings and results look like.
import { baseName, size } from './kit.js';

const list = value => Array.isArray(value) ? value.filter(v => v !== null && v !== undefined) : [];
const num = value => typeof value === 'number' && Number.isFinite(value) ? value : null;
const text = value => typeof value === 'string' ? value : '';
const object = value => value && typeof value === 'object' && !Array.isArray(value) ? value : {};
const byStart = (a, b) => a.start - b.start;

/** An engine may reject, or answer {error}. Both become one plain sentence. */
export function problem(value) {
  const said = value instanceof Error ? value.message : typeof value === 'string' ? value : text(object(value).error) || text(object(value).message);
  // Loudness adds its raw measurements after the sentence.
  return said.replace(/\s*Passes: \[.*$/s, '') || 'This did not finish.';
}

// Library (crates/media-library). The host adds the `library` path to these settings.

export const PAGE = 5000;
export const librarySettings = (offset, bin) => ({ query: bin ? { bin } : {}, sort: 'name', limit: PAGE, offset, overview: offset === 0 && !bin });
export const binSettings = (clips, bin) => ({ changes: [{ do: 'add_to_bin', clips: clips.map(c => c.key), bin }] });
/** Tags, rating and note for one or many clips. Only what was changed is sent. */
export const detailSettings = (clips, { add = [], remove = [], ...about }) => {
  const ids = clips.map(c => c.key);
  return { changes: [add.length && { do: 'tag', clips: ids, tags: add }, remove.length && { do: 'untag', clips: ids, tags: remove }, Object.keys(about).length && { do: 'describe', clips: ids, ...about }].filter(Boolean) };
};
export const linkSettings = (clip, path) => ({ changes: [{ do: 'relink', clip: clip.key, path }] });

export function library(result) {
  const r = object(result), over = object(r.overview);
  const items = list(r.clips).map((raw, i) => {
    const c = object(raw), path = text(c.path), video = c.kind ? c.kind !== 'audio' : num(c.width) !== null || !/\.(wav|mp3|m4a|flac|aac|ogg)$/i.test(path);
    return {
      key: c.id ?? path, id: String(c.id ?? (path || i)), path, name: text(c.name) || baseName(path) || 'Unnamed clip', duration: num(c.seconds ?? c.duration),
      width: num(c.width), height: num(c.height), fps: num(c.fps), bytes: num(c.size ?? c.bytes), video, still: c.kind === 'image',
      // The library names the sound codec but not how many tracks there are, so the number is often unknown (null).
      tracks: num(c.audio_tracks) ?? num(c.audio) ?? (c.audio === null ? 0 : null), channels: num(c.channels), rate: num(c.sample_rate),
      tags: list(c.tags).map(String), note: text(c.note), rating: num(c.rating), fields: Object.values(object(c.fields)).map(String),
      missing: c.missing === true, changed: c.changed === true, problem: text(c.problem), proxy: null, thumb: num(c.thumb_time),
    };
  });
  const bins = list(over.bins).map(b => ({ name: text(b.bin), count: num(b.clips) })).filter(b => b.name);
  return { items, bins, total: num(r.total) ?? items.length };
}

/** What library-check found. It lists at most 500 of each, so `whole` says whether the lists are complete. */
export function verified(result) {
  const r = object(result), ids = rows => new Set(list(rows).map(x => String(object(x).id)));
  const missing = ids(r.missing_clips), changed = ids(r.changed_clips);
  return { missing, changed, lost: num(r.missing) ?? missing.size, whole: missing.size === (num(r.missing) ?? missing.size) && changed.size === (num(r.changed) ?? changed.size) };
}

export const detail = item => [
  item.video ? (item.height ? (item.height >= 2160 ? '4K' : item.height + 'p') : '') : 'Sound',
  item.fps ? +item.fps.toFixed(2) + ' fps' : item.rate ? item.rate / 1000 + ' kHz' : '',
].filter(Boolean).join(', ');

// Copy from card

export const copySettings = (sources, destination) => ({ sources, destination });

/** Problems first, then what was copied. A duplicate was still copied. */
export function copy(result) {
  const r = object(result), rows = [];
  for (const f of list(r.failed)) {
    const error = text(f.error) || 'This file was not copied.';
    rows.push({ state: /already has this name/i.test(error) ? 'conflict' : 'failed', source: text(f.source), file: text(f.file) || baseName(f.source), note: error });
  }
  for (const s of list(r.skipped)) rows.push({ state: 'skipped', source: text(s.source), file: baseName(s.source), note: text(s.reason) === 'Link' ? 'This is a link to another place. Links are not followed.' : text(s.reason) });
  for (const f of list(r.files)) {
    const resumed = num(f.resumed_bytes) || 0;
    rows.push({
      state: f.already_there === true ? 'there' : 'copied', source: text(f.source), file: text(f.file) || baseName(f.source),
      bytes: num(f.bytes), hash: text(f.sha256), resumed, twin: text(f.duplicate_of) || null,
    });
  }
  const count = state => rows.filter(x => x.state === state).length;
  return {
    rows, destination: text(r.destination), bytes: num(r.bytes), copied: count('copied'), there: count('there'),
    conflicts: count('conflict'), failed: count('failed'), skipped: count('skipped'), twins: rows.filter(x => x.twin).length,
    resumed: rows.filter(x => x.resumed > 0).length, untouched: r.original_preserved === true,
  };
}

// Loudness

export const loudnessSettings = (file, target, ceiling, track) => ({ file, target_lufs: target, true_peak: ceiling, audio_track: track });

export function loudness(result) {
  const r = object(result), level = v => ({ lufs: num(object(v).lufs), peak: num(object(v).true_peak), range: num(object(v).range) });
  return {
    before: level(r.before), after: level(r.after), target: num(r.target_lufs), ceiling: num(r.true_peak_ceiling), gain: num(r.gain_db),
    limited: /limiter/i.test(text(r.method)), known: Boolean(text(r.method)), output: text(r.output),
    tracks: num(r.source_audio_tracks), track: num(r.audio_track), passes: list(r.passes).length,
  };
}

// Quality check

const FAULTS = {
  black: ['Black picture', 'The picture is fully black here.'],
  frozen: ['Frozen picture', 'The picture does not change here.'],
  silence: ['Silence', 'There is no sound here.'],
  clipping: ['Clipped sound', 'The sound is too loud and its peaks are cut off.'],
  missing_media: ['File is missing', 'The file is not where the library expects it.'],
  unreadable_media: ['File cannot be read', 'The file may be damaged or not be a media file.'],
  damaged_media: ['Damaged data', 'Some of the file could not be decoded.'],
  length_mismatch: ['Sound and picture differ in length', ''],
  missing_video: ['No picture', 'This file has no video.'],
  missing_audio: ['No sound', 'This file has no audio.'],
};

export const checkSettings = item => ({ file: item.path, expect_video: item.video, expect_audio: item.tracks !== 0 });

/** Flags with a time go on the ruler. The others are about the whole file. */
export function checks(result) {
  const file = object(list(object(result).files)[0]), flags = [];
  for (const f of list(file.flags)) {
    const kind = text(f.type) || 'unknown', [name, why] = FAULTS[kind] || [kind.replaceAll('_', ' ').replace(/^./, c => c.toUpperCase()), ''];
    const start = num(f.start), end = num(f.end), track = num(f.audio_track);
    let note = why;
    if (kind === 'length_mismatch' && num(f.video_seconds) !== null && num(f.audio_seconds) !== null) {
      const gap = f.audio_seconds - f.video_seconds;
      note = `The sound is ${Math.abs(gap).toFixed(1)} s ${gap < 0 ? 'shorter' : 'longer'} than the picture.`;
    }
    if (kind === 'damaged_media' && num(f.errors)) note = `${f.errors} errors while decoding.`;
    flags.push({ kind, name, note, track, start, end: end === null ? start : Math.max(end, start ?? end), whole: start === null, detail: text(f.detail) });
  }
  flags.sort((a, b) => (b.whole - a.whole) || a.start - b.start);
  // The engine splits one long fault where the picture shifts slightly. Parts that touch read as one.
  const joined = [], open = new Map();
  for (const f of flags) {
    const key = f.kind + f.track, last = f.whole ? null : open.get(key);
    if (last && f.start - last.end < .05) { last.end = Math.max(last.end, f.end); continue; }
    joined.push(f);
    if (!f.whole) open.set(key, f);
  }
  return { flags: joined, duration: num(file.duration) };
}

// Shots

/** Hand edits are always sent in full. `previous` would bring back edits that were undone. */
export const shotSettings = (file, edits) => ({ file, add: edits.add.slice(), remove: edits.remove.slice() });

export function shots(result) {
  const r = object(result), marks = [];
  for (const b of list(r.boundaries)) {
    const time = num(b.time) ?? num(b.start);
    if (time === null) continue;
    const start = num(b.start) ?? time, end = num(b.end) ?? time;
    marks.push({ time, start: Math.min(start, time), end: Math.max(end, time), kind: ['cut', 'fade', 'dissolve'].includes(b.type) ? b.type : 'cut', person: b.by === 'person' });
  }
  marks.sort(byStart);
  const fixes = object(r.corrections), times = v => list(v).filter(t => num(t) !== null);
  return { marks, duration: num(r.duration), edits: { add: times(fixes.add), remove: times(fixes.remove) } };
}

// Transcript (crates/media-transcript). The engine answers with the path of a transcript file,
// so the host puts that file's contents in `transcript` before it returns the result.

export const transcriptSettings = file => ({ source: file });

export function transcript(result) {
  const r = object(result), data = object(r.transcript), from = data.words ? data : r, words = [];
  const warnings = list(r.warnings).map(text).filter(Boolean);
  if (from.words === 0) return { words: [], paragraphs: [], language: text(from.language), warnings };
  if (!Array.isArray(from.words)) throw new Error('The transcript was made, but only the address of its file reached this screen, not its words.');
  const starts = new Set(list(from.segments).map(s => list(object(s).words)[0]));
  from.words.forEach((raw, i) => {
    const w = object(raw), word = text(w.text).trim(), start = num(w.start);
    if (word && start !== null) words.push({ text: word, start, end: Math.max(num(w.end) ?? start, start), sure: num(w.confidence), speaker: text(w.speaker), phrase: starts.has(i) });
  });
  words.sort(byStart);
  // A new paragraph follows a pause, a new speaker or a long run that has just ended a sentence.
  const paragraphs = [];
  let current = null;
  words.forEach((w, i) => {
    const last = words[i - 1];
    if (!current || w.speaker !== last.speaker || w.start - last.end > 2 || (current.length > 260 && (w.phrase || /[.!?]$/.test(last.text)))) {
      current = { from: i, to: i, length: 0, speaker: w.speaker, start: w.start };
      paragraphs.push(current);
    }
    current.to = i + 1; current.length += w.text.length + 1;
  });
  return { words, paragraphs, language: text(from.language), warnings };
}

// Captions (crates/media-captions). Times are seconds. Styled cues carry `runs` instead of `text`.

const plain = cues => cues.map(({ start, end, text: t }) => ({ start, end, text: t }));
/** A recording without a picture has no frames to fit to, so only its length is given. */
export const fitSettings = (clip, words, duration) => ({
  words: words.map(({ text: t, start, end, speaker }) => ({ text: t, start, end, ...(speaker && { speaker }) })),
  ...(clip.video ? { video: clip.path } : duration > 0 && { duration }), format: 'vtt',
});
export const captionSettings = (cues, format) => ({ cues: plain(cues), format });
export const burnSettings = (file, cues) => ({ video: file, cues: plain(cues) });

export function captions(result) {
  const r = object(result), cues = [];
  for (const raw of list(object(r.track).cues || r.cues)) {
    const c = object(raw), start = num(c.start);
    if (start === null) continue;
    cues.push({ start, end: Math.max(num(c.end) ?? start + 1, start), text: text(c.text) || list(c.runs).map(x => text(object(x).text)).join('') });
  }
  return cues.sort(byStart);
}
export const saved = result => ({ name: baseName(text(object(result).output)), lost: list(object(result).losses).map(x => typeof x === 'string' ? x : text(object(x).detail) || text(object(x).what)).filter(Boolean) });

// Proxies and missing files (crates/media-proxy). The job folder holds receipt.json beside proxy.mp4.
// A proxy starts at the first video frame, and the engines count from the start of the file. When sound starts before
// the picture these differ, and the result does not say by how much, so marks are drawn without a shift.

export const proxySettings = file => ({ source: file });
export const discardSettings = clip => ({ receipt: clip.proxy.receipt, source: clip.path });
export const checkProxySettings = (proxy, source) => ({ receipt: proxy.receipt, source, quick: false });
export const proxyFits = result => text(object(result).status) === 'ready' && Boolean(text(object(result).edit_with));
export function proxy(result) {
  const p = object(object(result).proxy), path = text(p.path);
  return path ? { path, height: num(p.height), bytes: num(p.bytes), receipt: text(object(result).receipt) || path.replace(/[^\\/]+$/, 'receipt.json'), notes: list(object(result).notes).map(String) } : null;
}

export const relinkSettings = (clip, folder) => ({ missing: [{ id: clip.key, path: clip.path, size: clip.bytes, duration: clip.duration }], folders: [folder] });

/** Reasons come as sentences. They are sorted into for, against and unknown so they can be scanned. */
export function relinked(result) {
  const one = object(list(object(result).items)[0]), found = text(one.match);
  const reason = value => {
    const said = text(value), sizes = said.match(/^Different size: (\d+) bytes instead of (\d+)/);
    return { good: /^Same |identical/.test(said) ? true : /^Different|is different/.test(said) ? false : null, text: sizes ? `Different size: ${size(+sizes[1])} instead of ${size(+sizes[2])}` : said };
  };
  return {
    match: found ? { path: found, compared: one.proof === 'content' } : null, message: text(one.message),
    candidates: list(one.candidates).map(raw => ({ path: text(object(raw).path), reasons: list(object(raw).reasons).map(reason).filter(x => x.text) })).filter(c => c.path),
    total: num(one.candidate_count) ?? 0, none: text(one.status) === 'not_found',
    skipped: list(object(result).skipped_folders).map(f => text(object(f).folder)).filter(Boolean),
  };
}

// Sync and beats (crates/media-sync)

export const syncSettings = (reference, files) => ({ reference, cameras: files });
export function sync(result, durations) {
  const r = object(result), rows = [];
  for (const raw of list(r.cameras)) {
    const c = object(raw), file = text(c.file), left = object(c.residual);
    if (!file) continue;
    rows.push({
      file, offset: c.synced === false ? null : num(c.offset_seconds), drift: num(c.drift_ppm), duration: durations.get(file) ?? null, method: text(c.method),
      sure: num(c.confidence), residual: num(left.worst_ms) ?? num(c.accuracy_ms), warnings: list(c.warnings).map(String), error: text(c.reason) || 'No match was found.',
    });
  }
  return { reference: text(r.reference), rows };
}

export const beatSettings = file => ({ file });
export function beats(result) {
  const r = object(result), downs = new Set(list(r.downbeats));
  return { marks: list(r.beats).filter(t => num(t) !== null).map(t => ({ start: t, end: t, down: downs.has(t) })).sort(byStart), tempo: num(r.bpm), why: text(r.reason) };
}

// Timelines (crates/media-interchange). The engine converts timeline files, so an export is a new
// OpenTimelineIO document that the host saves to a file and passes on as `source`.

export const FORMATS = [
  { id: 'fcp7', name: 'Premiere XML', hint: 'Premiere Pro, Resolve and most editors' },
  { id: 'fcpxml', name: 'Final Cut Pro XML', hint: 'Final Cut Pro and Resolve' },
  { id: 'otio', name: 'OpenTimelineIO', hint: 'Keeps the most. Resolve and newer editors' },
  { id: 'edl', name: 'EDL', hint: 'One video track. For older systems' },
];

function document(clips, name) {
  const unknown = clips.find(c => !(c.duration > 0));
  if (unknown || !clips.length) throw new Error(unknown ? `The length of ${unknown.name} is not known, so it cannot be placed on a timeline.` : 'There are no clips to export.');
  const rate = clips.find(c => c.fps)?.fps || 25;
  const time = s => ({ OTIO_SCHEMA: 'RationalTime.1', rate, value: Math.round(s * rate) });
  const range = (start, length) => ({ OTIO_SCHEMA: 'TimeRange.1', start_time: time(start), duration: time(length) });
  const first = Math.min(0, ...clips.map(c => c.at ?? 0)), placed = clips.some(c => c.at !== undefined), tracks = [];
  const track = kind => { const t = { OTIO_SCHEMA: 'Track.1', name: '', kind, children: [], metadata: {} }; tracks.push(t); return t; };
  const shared = placed ? null : { Video: clips.some(c => c.video) && track('Video'), Audio: clips.some(c => c.sound) && track('Audio') };
  for (const c of clips) {
    const length = c.duration, block = marks => ({
      OTIO_SCHEMA: 'Clip.2', name: c.name, source_range: range(0, length), metadata: {}, effects: [], active_media_reference_key: 'DEFAULT_MEDIA',
      markers: marks.map(m => ({ OTIO_SCHEMA: 'Marker.2', name: m.person ? 'Your cut' : m.kind[0].toUpperCase() + m.kind.slice(1), ...(m.person && { color: 'YELLOW' }), marked_range: range(m.time, 0), metadata: {} })),
      media_references: { DEFAULT_MEDIA: { OTIO_SCHEMA: 'ExternalReference.1', target_url: 'file:///' + encodeURI(c.file.replaceAll('\\', '/')).replaceAll('#', '%23').replaceAll('?', '%3F'), available_range: range(0, length), metadata: {} } },
    });
    for (const [kind, has] of [['Video', c.video], ['Audio', c.sound]]) {
      if (!has) { if (shared?.[kind]) shared[kind].children.push({ OTIO_SCHEMA: 'Gap.1', name: '', source_range: range(0, length), metadata: {}, effects: [], markers: [] }); continue; }
      const row = shared?.[kind] || track(kind), wait = placed ? (c.at ?? 0) - first : 0;
      if (wait > .5 / rate) row.children.push({ OTIO_SCHEMA: 'Gap.1', name: '', source_range: range(0, wait), metadata: {}, effects: [], markers: [] });
      row.children.push(block(kind === 'Video' || !c.video ? c.marks : []));
    }
  }
  return { OTIO_SCHEMA: 'Timeline.1', name, global_start_time: null, metadata: {}, tracks: { OTIO_SCHEMA: 'Stack.1', name: 'tracks', children: tracks, metadata: {}, source_range: null, effects: [], markers: [] } };
}
export const exportSettings = (clips, name, format) => ({ document: document(clips, name), name: name + '.otio', format });
export const importSettings = (file, rate) => ({ source: file, ...(rate && { rate }) });

/** For an export, notes about reading our own document say nothing useful. */
export function timeline(result, exported) {
  const r = object(result), line = object(r.timeline), media = list(r.media).map(object);
  const states = { dropped: 'lost', simplified: 'changed', kept: 'kept', note: 'note' }, order = ['lost', 'changed', 'note', 'kept'];
  const rows = list(r.report).filter(x => !(exported && object(x).step === 'read' && object(x).action === 'note')).map(raw => {
    const x = object(raw), count = num(x.count) || 1;
    return { state: states[x.action] || 'note', what: text(x.what) || 'No details were given', clip: text(x.clip), time: text(x.timecode), count };
  }).sort((a, b) => order.indexOf(a.state) - order.indexOf(b.state));
  return { rows, name: text(line.name), file: baseName(text(r.output)), clips: num(line.clips), rate: text(line.rate), length: text(line.end), missing: media.filter(m => ['missing', 'ambiguous'].includes(m.status)).length };
}

export const PRESET = {
  library: 'library-query', editLibrary: 'library-edit', verify: 'library-check', scan: 'library-scan', copy: 'ingest', loudness: 'loudness', checks: 'qc', shots: 'shots', transcript: 'transcribe',
  makeCaptions: 'captions-fit', saveCaptions: 'captions-write', burnCaptions: 'captions-burn', proxy: 'proxy-make', checkProxy: 'proxy-check', discardProxy: 'proxy-discard', relink: 'relink', sync: 'sync', beats: 'beats', timeline: 'interchange',
};
