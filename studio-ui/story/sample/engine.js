// A strict stand-in for both engines, built from crates/media-generate/CONTRACT.md. It never opens a connection.
import { flat, chooseMode, madeSeconds } from '../model.js';
import * as money from '../money.js';
import { rows } from './rows.js';

const TAKES = {
  'story-create': 'folder title rate width height shots?', 'story-open': 'folder', 'story-save': 'folder base_revision story', 'reference-add': 'folder file people subjects', 'shot-request': 'folder shot? shots? mode?',
  'version-add': 'folder shot file made inputs people subjects extends? job?', 'extend-request': 'folder shot version seconds text', 'edit-list': 'folder scenes?', 'script-update': 'folder base_revision shots',
  connections: '', 'plugin-inspect': 'folder', 'plugin-install': 'folder digest', 'plugin-allow': 'plugin digest', 'plugin-remove': 'plugin', 'key-save': 'plugin key', 'key-remove': 'plugin', 'key-forget': 'old_key', 'key-test': 'plugin', 'comfy-port': 'port',
  'request-prepare': 'story_folder requests', 'request-start': 'quotes approve', jobs: 'story?', 'job-cancel': 'job', 'job-check': 'job', 'job-bill': 'job amount', 'job-filed': 'job version',
  limits: '', 'limits-set': 'limits', 'price-set': 'plugin model prices currency', 'host-allow': 'plugin host allow',
};
const PERSON = new Set('plugin-inspect plugin-install plugin-allow plugin-remove key-save key-remove key-forget key-test comfy-port request-start job-cancel job-check job-bill limits-set price-set host-allow'.split(' '));
const CAMERA = { wide: 'Wide shot', aerial: 'Aerial shot', full: 'Full shot', group: 'Group shot', two_shot: 'Two shot', medium: 'Medium shot', over_the_shoulder: 'Over the shoulder shot', medium_close_up: 'Medium close-up', close_up: 'Close-up', insert: 'Detail shot', point_of_view: 'Point of view shot',
  static: 'still camera', pan: 'the camera pans', tilt: 'the camera tilts', push_in: 'the camera slowly pushes in', pull_out: 'the camera slowly pulls out', tracking: 'the camera follows', handheld: 'handheld camera', crane: 'the camera rises' };
const WORDS = { hair: 'hair', palette: 'colors', coat: 'coat', face: 'face' };

const copy = value => value === undefined ? undefined : structuredClone(value);
const stop = (code, message, details = {}) => { throw { code, message, details }; };
/** Steady text for hashing: keys in order. */
const steady = v => Array.isArray(v) ? '[' + v.map(steady).join() + ']' : v && typeof v === 'object' ? '{' + Object.keys(v).sort().map(k => k + ':' + steady(v[k])).join() + '}' : JSON.stringify(v);
/** Not SHA-256. Good enough to notice a change in sample data. */
export function hash(value) {
  let a = 0xdeadbeef, b = 0x41c6ce57;
  for (const c of steady(value) || '') { const n = c.codePointAt(0); a = Math.imul(a ^ n, 2654435761); b = Math.imul(b ^ n, 1597334677); }
  a = Math.imul(a ^ a >>> 16, 2246822507) ^ Math.imul(b ^ b >>> 13, 3266489909);
  b = Math.imul(b ^ b >>> 16, 2246822507) ^ Math.imul(a ^ a >>> 13, 3266489909);
  return (b >>> 0).toString(16).padStart(8, '0') + (a >>> 0).toString(16).padStart(8, '0');
}
const reads = p => p.type === 'comfyui' ? [{ host: '127.0.0.1:8188', gets: 'The workflow, the text, the settings and the pictures. This is ComfyUI on this computer. It gets no key' }] : [...p.api_hosts.map((host, i) => ({ host, gets: [!i && 'Your key, the text, the settings and the pictures', (host === testHost(p) || !i) && `Your key, to ${[host === testHost(p) && 'test your key', !i && 'check on a clip'].filter(Boolean).join(' and ')}`].filter(Boolean).join('. ') || 'The request for a finished clip, without your key' })), ...p.file_hosts.map(host => ({ host, gets: 'The request for a finished clip, without your key' }))];
/** What the engine works out from a plugin, beside what its file says. */
const shown = p => ({ finds: false, ...copy(p), key_hosts: p.api_hosts.filter((h, i) => !i || h === testHost(p)), headers: p.calls?.headers || {}, calls: calls(p), bills: p.bills || p.type === 'comfyui' && 'ComfyUI runs on this computer, so no service charges for a clip.' || 'The plugin does not say where the service puts a bill, so your estimate counts. Studio limits what it starts by the prices in Models, and raises its figure for a model when a clip really cost more. The usage page of the service is the real bill.', receives: reads(p) });
const keyLine = p => p.sign_in?.type === 'header' ? { [p.sign_in.name]: '(your key)' } : { Authorization: 'Bearer (your key)' };
/** The values of a request as the engine writes them, with the key left out. */
const written = c => ({ ...c, rows: { query: rows(c.query), headers: Object.entries(c.headers).map(([k, v]) => [[k], v.endsWith('(your key)') ? { blank: 'your key', before: v.slice(0, -10) } : JSON.stringify(v)]), body: c.body ? rows(c.body) : null } });
const LOCAL = 'http://127.0.0.1:8188', JSON_TYPE = { 'Content-Type': 'application/json' }, FLOW = { 1: { class_type: 'LoadModel', inputs: { file: 'example-video-model.safetensors' } }, 6: { class_type: 'Text', inputs: { text: { $: 'prompt' }, steps: 41 } }, 9: { class_type: 'LoadImage', inputs: { image: { $: 'first_frame' } } } };
const local = () => [
  { does: 'Make a clip: Local workflow, Picture to video', method: 'POST', address: LOCAL + '/prompt', query: {}, headers: JSON_TYPE, body: { prompt: FLOW, client_id: 'logiccut', prompt_id: { $: 'job number' } } },
  { does: 'Hand over a picture', method: 'POST', address: LOCAL + '/upload/image', query: {}, headers: { 'Content-Type': 'multipart/form-data' }, body: { overwrite: 'true', image: { $: 'picture' } } },
  { does: 'Check on a clip', method: 'GET', address: LOCAL + '/history/{job number}', query: {}, headers: {}, body: null },
];
const calls = p => (p.type === 'comfyui' ? local() : p.every_call || [
  ...p.models.flatMap(m => m.modes.map(x => ({ does: `Make a clip: ${m.name}, ${x.name}`, method: 'POST', address: `https://${p.api_hosts[0]}/sample/${m.id}`, query: {}, headers: { ...p.calls?.headers, 'Content-Type': 'application/json', ...keyLine(p) }, body: { prompt: { $: 'prompt' }, settings: { resolution: { $: 'size' }, duration: { $: 'seconds' } } } }))),
  { does: 'Check on a clip', method: 'GET', address: `https://${p.api_hosts[0]}/sample/{task_id}`, query: {}, headers: { ...p.calls?.headers, ...keyLine(p) }, body: null },
  { does: 'Download a finished clip, without your key', method: 'GET', address: [...p.file_hosts, ...p.api_hosts].map(h => `https://${h}/`).join(', '), query: {}, headers: {}, body: null, found_at: ['/result', '/url'] },
]).map(written);
const testHost = p => p.calls && !p.calls.test ? null : p.calls?.test?.host || p.api_hosts[0] || null;
const over = j => ['cancelled', 'failed', 'finished'].includes(j.state);
const most = (a, b) => money.compare(a, b) < 0 ? b : a;
/** a × b ÷ c, rounded up. */
const share = (a, b, c) => { const micro = v => BigInt(money.times(v, '1000000').split('.')[0]), all = micro(a) * micro(b), by = micro(c); return money.times(String(all / by + (all % by ? 1n : 0n)), '0.000001'); };

// The money of a clip, as crates/media-models/src/money.rs decides it. crates/media-generate/cases.json is played against both.
// `own` is what the engine keeps beside a job. It is not listed, so a page never gets it.
const known = j => most(j.cost.charged || '0', j.cost.entered || '0');
const made = j => j.own.made || j.state === 'finished';
const left = j => !j.own.local && j.sends > 0;
const moving = j => !over(j) && !['unknown', 'needs_host'].includes(j.state);
const counted = j => j.own.local || over(j) && !left(j) ? '0' : most(known(j), most(j.cost.counted, j.cost.estimate));
const billed = j => (over(j) || made(j)) && !j.cost.unread && money.compare(j.cost.charged || '0', '0') > 0;
const open = j => left(j) && (j.unchecked || Boolean(j.cost.unread) || j.cost.entered === null && !billed(j));
const daily = j => open(j) || !over(j) && !left(j);
/** What the person can do about it. The page draws its buttons from this. */
function offers(j) {
  if (!left(j) || moving(j) && !j.unchecked) return [];
  const held = j.state === 'needs_host', look = !moving(j) && !held && (j.task_id || j.own.finds) && !['plugin', 'key'].includes(j.error?.code) && (j.state !== 'finished' || open(j));
  return [held && 'host', look && 'look', 'cost'].filter(Boolean);
}
/** When the engine asks for a lost clip, in seconds, and how long a plugin gives a clip. */
const LOOKS = [5, 35, 125, 305, 595], GIVE_UP = 120 * 6e4;
/**
 * What the pretend service does with a clip, in short words for the address of the page. A test gives the same as an object, which can
 * have what a step of cases.json has: answer, says, bill and elsewhere.
 */
const WAYS = { lost: { answer: 'lost', says: 'not there' }, silent: { answer: 'lost', says: 'error' }, busy: { answer: 'busy' }, failed: { says: 'failed', rule: true }, slow: { slow: true }, offline: { offline: true }, bill: { bill: '68.00 CNY' }, host: { elsewhere: true } };
const ELSEWHERE = 'cdn.example.com';
const sentence = text => { const t = text.trim(); return t && !/[.!?]$/.test(t) ? t + '.' : t; };
const say = (...all) => all.filter(Boolean).map(sentence).join(' ');

export class SampleEngine {
  constructor({ story = null, versions = [], plugins = [], keys = {}, allowed = [], found = null, pace = 1, looks = LOOKS, outcomes = {}, files = {}, comfy = 'not_running', checked = Object.keys(keys), now = () => Date.now() } = {}) {
    Object.assign(this, { story: copy(story), plugins: copy(plugins), keys: { ...keys }, allowed: new Set(allowed), found, pace, looks, outcomes, files, comfy, now });
    this.versions = new Map(versions.map(v => [v.id, v])); this.quotes = new Map(); this.work = new Map(); this.listeners = new Set(); this.checked = new Set(checked); this.seen = new Map(); this.timers = new Set();
    this.limit = { USD: { request: '5.00', day: '10.00', month: '50.00' } }; this.hosts = {}; this.fetched = []; this.sent = []; this.log = []; this.count = 0; this.old = []; this.marks = {};
  }
  on(listener) {
    this.listeners.add(listener);
    queueMicrotask(() => { if (this.listeners.has(listener)) listener({ event: 'snapshot', jobs: copy([...this.work.values()]), connections: this.connections().connections }); });
    return () => this.listeners.delete(listener);
  }
  emit(event) { this.listeners.forEach(l => l(copy(event))); }
  async call(action, args = {}, caller = 'person') {
    await null;
    const takes = TAKES[action];
    if (takes === undefined) stop('unknown_action', `Studio does not know the action ${action}.`);
    const names = takes.split(' ').filter(Boolean);
    for (const k of Object.keys(args)) if (!names.includes(k) && !names.includes(k + '?')) stop('unknown_argument', `${action} does not take ${k}.`);
    for (const n of names) if (!n.endsWith('?') && args[n] === undefined) stop('missing_argument', `${action} needs ${n}.`);
    if (PERSON.has(action) && caller !== 'person') stop('person_only', 'Only you can do this, in Studio.');
    this.log.push(action);
    if (takes.startsWith('folder') && !['story-create', 'plugin-inspect', 'plugin-install'].includes(action) && !this.story) stop('not_found', 'There is no story in this folder.');
    return copy(await this[action.replace(/-(\w)/g, (_, c) => c.toUpperCase())](copy(args)));
  }

  // Story
  storyCreate({ title, rate, width, height, shots, folder }) {
    if (this.story) stop('not_empty', 'Choose a new or empty folder for this story.');
    if (width % 2 || height % 2) stop('bad_size', 'Width and height must be even numbers.');
    const names = [...new Set((shots?.shots || []).flatMap(s => s.subject))], id = n => n.toLowerCase().replace(/[^a-z0-9]+/g, '-');
    this.folder = folder; this.versions = new Map();
    this.story = {
      format: 'logiccut.story/1', id: id(title).slice(0, 60) || 'story', revision: 1, title, logline: '', rate, width, height, script: null,
      style: { id: 'style', name: 'Style', realistic: false, description: '', traits: [], references: [] },
      bible: names.map(n => ({ id: id(n), kind: 'character', name: n, description: '', person: { real: false, subject: null }, traits: [], wears: [], references: [] })),
      scenes: (shots?.scenes || [{ scene: 's1', number: '1', heading: 'Scene 1' }]).map(s => ({ id: s.scene, number: s.number, heading: s.heading, summary: '', place: null, time: '', shots: (shots?.shots || []).filter(x => x.scene === s.scene).map(x => {
        const dialogue = x.dialogue || [], words = dialogue.flatMap(d => d.text.split(/\s+/)).length;
        return { id: x.id, number: x.number, kind: 'generated', seconds: Math.ceil(Math.max(3, words ? words / 2.5 + .8 : 0) * 2) / 2, framing: x.framing, movement: x.movement, description: x.description, covers: x.covers, cast: x.subject.map(n => ({ character: id(n), wears: null })), props: [], place: null, dialogue,
          sound: { effects: '', ambience: '', music: '' }, avoid: '', start: { from: 'none' }, end: { from: 'none' }, target: null, edits: {}, use_references: null, source: null, chosen: null, kept: null, notes: 'Length is an estimate' };
      }) })),
    };
    return { story: this.story };
  }
  storyOpen() { return { story: this.story, versions: [...this.versions.values()], status: this.status() }; }
  storySave({ base_revision, story }) {
    if (base_revision !== this.story.revision) stop('changed_elsewhere', 'This story was changed somewhere else.', { revision: this.story.revision });
    if (story.format !== this.story.format) stop('newer_format', 'This story was made by a newer Studio.');
    const ids = [...story.bible, ...story.bible.flatMap(b => b.references), ...story.scenes, ...story.scenes.flatMap(s => s.shots)].map(x => x.id);
    if (new Set(ids).size !== ids.length || ids.some(i => !/^[a-z0-9][a-z0-9-]{0,63}$/.test(i))) stop('bad_id', 'Two parts of this story have the same ID.');
    for (const { shot } of flat(story)) if (shot.target && !(shot.target.connection && shot.target.model)) stop('not_valid', `Shot ${shot.number}: choose its video model again`);
    this.story = { ...story, revision: base_revision + 1 };
    return { revision: this.story.revision, status: this.status() };
  }
  referenceAdd({ file, people, subjects }) {
    if (!['none', 'invented', 'real'].includes(people)) stop('person', 'Say who this picture shows.');
    if (people === 'real' && !subjects.length) stop('person', 'Name the real person in this picture.');
    return { file: this.files.add?.(file) || 'files/' + hash(file) + '.png', sha256: hash(file), width: 1920, height: 1080 };
  }
  scriptUpdate() { stop('not_in_sample', 'The sample cannot read a changed script.'); }

  frame(at, index, end) {
    if (!at || at.from === 'none') return { frame: null };
    if (at.from === 'file') return { frame: { path: at.file, sha256: hash(at.file), people: at.people, subjects: at.subjects }, input: hash(at) };
    const all = flat(this.story), from = at.from === 'previous' ? all[index - 1]?.shot : all.find(s => s.shot.id === at.shot)?.shot;
    const version = at.from === 'previous' ? from?.chosen && this.versions.get(from.chosen) : this.versions.get(at.version);
    if (!version) return { frame: null, waiting: { for_shot: from?.id || null, message: from ? `This needs the last frame of shot ${from.number}. Make or choose that one first.` : 'There is no shot before this one.' } };
    return { frame: { path: `versions/${version.id}/${at.frame || (end ? 'first' : 'last')}.png`, sha256: hash(version.id), people: version.people, subjects: version.subjects }, input: version.id };
  }
  build(entry, mode = undefined) {
    const { story } = this, { shot, scene, index } = entry, by = new Map(story.bible.map(b => [b.id, b])), parts = [], inputs = {}, refs = [], people = [];
    const note = (id, value) => { inputs[id] = hash(value); this.seen.set(inputs[id], copy(value)); };
    const part = (id, source, label, auto, traits = []) => {
      if (!auto) return;
      const auto_sha256 = hash(auto), edit = shot.edits[id];
      parts.push({ id, source, label, auto, auto_sha256, text: edit?.text ?? auto, edited: Boolean(edit), source_changed: Boolean(edit) && edit.auto_sha256 !== auto_sha256, missing_traits: edit ? traits.filter(t => t.locked && !edit.text.includes(t.text)).map(t => t.text) : [] });
    };
    const tags = item => item.references.map(r => ` [[${r.id}]]`).join('');
    const add = (item, role) => item.references.forEach(r => refs.push({ id: r.id, path: r.file, sha256: hash(r.file), role, name: item.name, people: r.people, subjects: r.subjects, main: r.main === true }));
    part('style', 'style', 'Style', say(story.style.description, ...story.style.traits.map(t => t.text)), story.style.traits); note('style', story.style);
    const cast = shot.cast.map(c => ({ item: by.get(c.character), wears: c.wears })).filter(c => c.item);
    for (const { item } of cast) { add(item, 'character'); note(item.id, item); if (item.person?.real) people.push({ subject: item.person.subject, uses: ['likeness'], speaks: shot.dialogue.some(d => d.character === item.id) }); }
    const place = by.get(shot.place || scene.place);
    if (place) { part('place', place.id, place.name, `${place.name}${tags(place)}: ${say(place.description, ...place.traits.map(t => t.text))}`, place.traits); add(place, 'place'); note(place.id, place); }
    for (const { item, wears } of cast) {
      const clothes = (wears || item.wears || []).map(id => by.get(id)).filter(Boolean);
      part('character-' + item.id, item.id, item.name, `${item.name}${tags(item)}: ${say(item.description, ...item.traits.map(t => t.text), clothes.length && 'Wearing ' + clothes.map(c => c.description || c.name).join(' and '))}`, item.traits);
      for (const c of clothes) { add(c, 'clothes'); note(c.id, c); }
    }
    for (const id of shot.props) { const prop = by.get(id); if (prop) { part('prop-' + id, id, prop.name, `${prop.name}${tags(prop)}: ${say(prop.description, ...prop.traits.map(t => t.text))}`, prop.traits); add(prop, 'prop'); note(id, prop); } }
    add({ ...story.style }, 'style');
    part('camera', 'shot', 'Camera', `${CAMERA[shot.framing]}, ${CAMERA[shot.movement]}.`);
    part('action', 'shot', 'What happens', sentence(shot.description));
    part('dialogue', 'shot', 'Dialogue', shot.dialogue.filter(d => d.text).map(d => `${by.get(d.character)?.name || 'A voice'} says${d.delivery ? ', ' + d.delivery : ''}: “${d.text}”`).join(' '));
    part('sound', 'shot', 'Sound', say(shot.sound.effects && 'Sound effects: ' + shot.sound.effects, shot.sound.ambience && 'Background: ' + shot.sound.ambience, shot.sound.music && 'Music: ' + shot.sound.music));
    note('shot', { framing: shot.framing, movement: shot.movement, description: shot.description, dialogue: shot.dialogue, sound: shot.sound, avoid: shot.avoid, edits: shot.edits });
    const first = this.frame(shot.start, index), last = this.frame(shot.end, index, true);
    if (first.input) inputs.first_frame = first.input;
    if (last.input) inputs.last_frame = last.input;
    refs.sort((a, b) => b.main - a.main);
    const picked = shot.use_references ? shot.use_references.map(id => refs.find(r => r.id === id)).filter(Boolean) : refs;
    const g = (a, b) => b ? g(b, a % b) : a, d = g(story.width, story.height);
    return {
      format: 'logiccut.request/1', story: story.id, shot: shot.id, revision: story.revision, makes: 'video', target: shot.target && { ...shot.target, ...(mode !== undefined ? { mode } : {}) }, parts, avoid: shot.avoid, seconds: shot.seconds, aspect: `${story.width / d}:${story.height / d}`,
      first_frame: first.frame, last_frame: last.frame, extends: null, references: picked.map(({ main, ...r }) => r), realistic: story.style.realistic, people, inputs, waiting: first.waiting || last.waiting || null,
    };
  }
  shotRequest({ shot, shots, mode }) {
    const ids = shots || [shot], all = new Map(flat(this.story).map(s => [s.shot.id, s]));
    for (const id of ids) { const s = all.get(id)?.shot; if (s && ['filmed', 'animated'].includes(s.kind)) stop('wrong_kind', `Shot ${s.number} is ${s.kind}, so there is nothing to generate.`); }
    return { requests: ids.map(id => all.has(id) ? this.build(all.get(id), mode) : stop('not_found', 'That shot is not in this story.')) };
  }
  extendRequest({ shot, version, seconds, text }) {
    const entry = flat(this.story).find(s => s.shot.id === shot), base = this.versions.get(version);
    if (!entry || !base) stop('not_found', 'That version is not in this story.');
    const r = this.build(entry);
    return { requests: [{ ...r, seconds, extends: version, waiting: null, first_frame: { path: `versions/${version}/last.png`, sha256: hash(version), people: base.people, subjects: base.subjects }, inputs: base.inputs, parts: r.parts.map(p => p.id === 'action' ? { ...p, text, edited: true } : p) }] };
  }
  why(id, was, is) {
    const item = id === 'style' ? { name: 'The style' } : this.story.bible.find(b => b.id === id), before = this.seen.get(was), now = this.seen.get(is);
    if (id === 'first_frame' || id === 'last_frame') return `The ${id === 'first_frame' ? 'first' : 'last'} frame changed after this was made.`;
    if (id === 'shot') return 'What this shot asks for changed after this was made.';
    if (!was) return `${item?.name || 'Something'} was added after this was made.`;
    if (!is) return `${this.seen.get(was)?.name || 'Something'} was removed after this was made.`;
    const trait = now?.traits?.find(t => before?.traits?.find(b => b.id === t.id)?.text !== t.text);
    return trait && before ? `${item.name}'s ${WORDS[trait.id] || trait.id} changed after this was made.` : `${item.name} changed after this was made.`;
  }
  status() {
    return Object.fromEntries(flat(this.story).map(entry => {
      const { shot } = entry, r = this.build(entry), version = shot.chosen && this.versions.get(shot.chosen);
      if (!version) return [shot.id, { state: r.waiting ? 'waiting' : 'empty', reasons: r.waiting ? [r.waiting.message] : [], too_short: false }];
      if (version.missing) return [shot.id, { state: 'missing_file', reasons: ['The original file moved or changed.'], too_short: false }];
      const was = shot.kept?.version === version.id ? shot.kept.inputs : version.inputs;
      const reasons = !Object.keys(was).length ? [] : [...new Set([...Object.keys(was), ...Object.keys(r.inputs)])].filter(k => was[k] !== r.inputs[k]).map(k => this.why(k, was[k], r.inputs[k]));
      return [shot.id, { state: reasons.length ? 'stale' : 'ready', reasons, too_short: (version.media.seconds ?? Infinity) < shot.seconds - .02 && version.kind !== 'still' }];
    }));
  }
  versionAdd({ shot, file, made, inputs, people, subjects, extends: base, job }) {
    const old = job && [...this.versions.values()].find(v => v.made.job === job);
    if (old) return { version: old };
    const entry = flat(this.story).find(s => s.shot.id === shot);
    if (!entry) stop('no_shot', `There is no shot "${shot}" in this story.`);
    const number = Math.max(0, ...[...this.versions.values()].filter(v => v.shot === shot).map(v => v.number)) + 1, id = `${shot}-v${number}`, kind = { connection: 'generated', animation: 'animated', file: 'filmed', still: 'still' }[made.by];
    const still = /\.(png|jpe?g|webp)$/i.test(file), seconds = still ? null : made.settings?.seconds || entry.shot.source?.out - entry.shot.source?.in || entry.shot.seconds, from = base && this.versions.get(base);
    const version = {
      format: 'logiccut.version/1', id, story: this.story.id, shot, number, created: new Date(this.now()).toISOString(), kind, file: kind === 'filmed' ? null : still ? 'picture.png' : 'clip.mp4', path: kind === 'filmed' ? file : null, sha256: hash([id, file]),
      media: { type: still ? 'picture' : 'video', seconds: still ? null : (from ? from.media.seconds : 0) + seconds, rate: still ? null : '24', width: 1920, height: 1080, sound: made.sound !== false }, people, subjects, extends: base || null,
      segments: still ? [] : [...(from ? from.segments : []), { version: id, in: 0, out: seconds }], made: { ...Object.fromEntries('connection plugin_version plugin_digest model mode seed settings prompt parts references first_frame last_frame permissions task_id seconds_taken cost'.split(' ').map(k => [k, null])), stand_in: true, ...made, job: job || null }, inputs: from ? from.inputs : inputs,
    };
    this.versions.set(id, version);
    if (!entry.shot.chosen) { entry.shot.chosen = id; this.story = { ...this.story, revision: this.story.revision + 1 }; }
    return { version };
  }
  editList() {
    const [n, d = 1] = this.story.rate.split('/').map(Number), rate = n / d, clips = [], gaps = [], record = [], problems = [], status = this.status();
    let at = 0;
    for (const { shot } of flat(this.story)) {
      const v = shot.chosen && this.versions.get(shot.chosen), frames = Math.round(shot.seconds * rate), label = `${shot.number} ${shot.description.slice(0, 40)}`;
      if (!v || v.missing) { gaps.push({ shot: shot.id, at, n: frames, label: `${shot.number} ${v ? 'File missing' : 'Not made yet'}` }); at += frames; continue; }
      let left = frames;
      for (const s of v.segments.length ? v.segments : [{ version: v.id, in: 0, out: null }]) { const has = Math.min(left, s.out === null ? left : Math.floor((s.out - s.in) * rate + 1e-6)); if (has > 0) clips.push({ shot: shot.id, version: s.version, label, kind: v.media.type, path: v.path || `${this.folder || ''}/versions/${s.version}/${v.file}`, at, n: has, src: s.in + (v.kind === 'filmed' ? shot.source?.in || 0 : 0), audio: v.media.sound, stale: status[shot.id].state === 'stale' }); at += has; left -= has; }
      if (left > 0) problems.push({ shot: shot.id, message: `Shot ${shot.number} is ${(left / rate).toFixed(1)} seconds shorter than planned.` });
      record.push({ shot: shot.id, version: v.id, kind: v.kind, model: v.made.model || null, cost: v.made.cost ? `${v.made.cost.estimate} ${v.made.cost.currency} (estimate)` : null, stand_in: v.made.stand_in });
    }
    return { format: 'logiccut.cut/1', story: this.story.id, revision: this.story.revision, title: this.story.title, rate: this.story.rate, width: this.story.width, height: this.story.height, clips, gaps, record, problems };
  }

  // Models
  plugin(id) { return this.plugins.find(p => p.id === id) || stop('not_found', 'That plugin is not installed.'); }
  stateOf(p) { return p.changed ? 'changed' : !this.allowed.has(p.id) && p.type !== 'comfyui' ? 'needs_permission' : p.type === 'comfyui' ? this.comfy : (this.keys[p.id] || 'none') === 'none' ? 'needs_key' : 'ready'; }
  connections(only) {
    const theirs = p => this.hosts[p.id] || [], list = this.plugins.map(p => ({ ...shown(p), allowed_hosts: theirs(p), receives: [...reads(p), ...theirs(p).map(host => ({ host, gets: 'The request for a finished clip, without your key. You allowed this host' }))], digest: hash(p), key: p.sign_in ? this.keys[p.id] || 'none' : 'none', saved: this.keys[p.id] ? '2026-12-21T18:00:00Z' : null, state: this.stateOf(p), test_host: p.sign_in ? testHost(p) : null, key_checked: p.type !== 'online' || this.checked.has(p.id) }));
    return typeof only === 'string' ? { connection: list.find(p => p.id === only) } : { connections: list, old_keys: this.oldKeys() };
  }
  pluginInspect({ folder }) {
    if (!this.found || /broken/.test(folder)) stop('bad_plugin', 'This folder is not a model plugin. It needs a file named plugin.json.');
    const old = this.plugins.find(p => p.id === this.found.id);
    return { digest: hash(this.found), plugin: shown(this.found), changes: old ? [{ what: 'Version', old: old.version, new: this.found.version }] : [], warnings: [] };
  }
  pluginInstall({ folder, digest }) {
    if (digest !== this.pluginInspect({ folder }).digest) stop('changed', 'This folder changed after you looked at it. Look again.');
    this.plugins = [...this.plugins.filter(p => p.id !== this.found.id), copy(this.found)]; this.allowed.add(this.found.id);
    return this.changed(this.found.id);
  }
  /** A plugin or its key came, went or changed, or the person allowed a host. Every clip of it that has not ended is looked at again. */
  changed(plugin) {
    this.emit({ event: 'connections' });
    for (const j of this.work.values()) if (j.connection === plugin && left(j) && !over(j) && j.state !== 'sending') this.go(j);
    return this.connections(plugin);
  }
  pluginAllow({ plugin, digest }) { const p = this.plugin(plugin); if (digest !== hash(p)) stop('changed', 'This plugin changed. Look at it again.'); this.allowed.add(plugin); return this.changed(plugin); }
  pluginRemove({ plugin }) { this.plugin(plugin); this.plugins = this.plugins.filter(p => p.id !== plugin); delete this.keys[plugin]; delete this.hosts[plugin]; this.allowed.delete(plugin); this.changed(plugin); return { removed: true }; }
  /** The person allows one exact host for the finished clips of a plugin, because a clip waits there, or takes that back. */
  hostAllow({ plugin, host, allow }) {
    this.plugin(plugin);
    if (typeof allow !== 'boolean') stop('bad_request', '"allow" is true or false');
    if (allow && ![...this.work.values()].some(j => j.connection === plugin && j.state === 'needs_host' && j.host === host)) stop('not_found', 'No finished clip of this plugin waits at that address.');
    this.hosts[plugin] = [...(this.hosts[plugin] || []).filter(h => h !== host), ...(allow ? [host] : [])];
    return this.changed(plugin);
  }
  keySave({ plugin, key }) {
    this.plugin(plugin);
    if (!/^[\x21-\x7e]{8,4096}$/.test(key.trim())) stop('bad_key', 'A key is 8 to 4,096 letters, digits and signs, with no spaces. A shortened key does not work, so copy all of it.');
    // The sample keeps only whether the made-up key is one it accepts.
    const mark = { long: key.trim().length, print: hash(key.trim()) };
    if (this.marks[plugin]?.print !== mark.print) this.retire(plugin);
    this.marks[plugin] = mark;
    this.checked.delete(plugin); this.keys[plugin] = 'saved'; this.good = { ...this.good, [plugin]: key.trim().startsWith('test-key-not-real') };
    // Like Studio, it says only that a key was saved after these clips left.
    for (const j of this.work.values()) if (j.connection === plugin && left(j) && (open(j) || !over(j))) this.change(j, { new_key: true });
    this.changed(plugin);
    return { key: 'saved' };
  }
  /** Like the engine, the sample keeps only the length and a fingerprint of a key. */
  retire(plugin) { const mark = this.marks[plugin]; if (mark && !this.old.some(k => k.mark.print === mark.print)) this.old.push({ id: hash([mark, plugin]), name: this.plugin(plugin).name, replaced: new Date(this.now()).toISOString(), mark }); delete this.marks[plugin]; }
  oldKeys() { return this.old.map(({ mark, ...k }) => k); }
  oldIn(text) { return this.old.find(({ mark }) => [...text].some((_, i) => hash(text.slice(i, i + mark.long)) === mark.print)); }
  keyForget({ old_key }) { if (!this.old.some(k => k.id === old_key)) stop('not_found', 'Studio no longer keeps this old key.'); this.old = this.old.filter(k => k.id !== old_key); this.emit({ event: 'connections' }); return { forgotten: true, old_keys: this.oldKeys() }; }
  keyRemove({ plugin }) { this.plugin(plugin); this.retire(plugin); delete this.keys[plugin]; this.changed(plugin); return { key: 'none' }; }
  async keyTest({ plugin }) {
    const p = this.plugin(plugin), ok = this.good?.[plugin] !== false;
    if (!this.keys[plugin]) stop('needs_key', 'Add your key first.');
    if (!testHost(p)) stop('unsupported', `${p.name} has no free way to test a key. Your first clip will show whether it works.`);
    await new Promise(done => setTimeout(done, 500 * this.pace));
    this.keys[plugin] = ok ? 'saved' : 'refused'; this.changed(plugin);
    return { ok, message: ok ? `${p.name} accepted this key.` : `${p.name} did not accept this key. Check it or make a new one.`, said: ok ? null : 'Invalid access token.', sent_to: testHost(p), hosts: [testHost(p)] };
  }
  comfyPort({ port }) { if (!(port > 0 && port < 65536)) stop('bad_port', 'A port is a number from 1 to 65535.'); return { state: this.comfy, version: null }; }
  priceSet({ plugin, model, prices, currency }) {
    const p = this.plugin(plugin); p.models.find(m => m.id === model).prices = prices; p.pricing = { currency, checked: new Date(this.now()).toISOString().slice(0, 10), source: '', yours: true };
    this.emit({ event: 'connections' });
    return this.connections(plugin);
  }
  /** What the prices in Models say about one clip. */
  listed(model, when) {
    const row = model.prices.find(x => Object.entries(x.when).every(([k, v]) => when[k] === v) && (model.price_varies || []).every(k => k in x.when)), charge = row?.charges[0];
    return charge && { charge, amount: money.times(charge.amount, charge.per === 'output_second' ? String(when.seconds) : '1') };
  }
  /** That price, raised as far as an earlier clip of this model really cost more than its own price there. */
  raised(p, model, amount) {
    return [...this.work.values()].filter(j => j.connection === p.id && j.model === model.id && money.compare(known(j), '0') > 0).reduce((top, j) => { const then = this.listed(model, j.own.when)?.amount || '0'; return most(top, money.compare(then, '0') > 0 ? share(amount, known(j), then) : known(j)); }, amount);
  }
  /** Whether a clip was sent today, and whether it was this month. A time that is still to come counts as now. */
  days(j) {
    const now = new Date(this.now()), at = new Date(Math.min(+now, j.own.day ?? +now));
    return [at.toDateString() === now.toDateString(), at.getMonth() === now.getMonth() && at.getFullYear() === now.getFullYear()];
  }
  /** What counts today, this month, for clips on their way, and for older clips whose cost nobody knows yet, from before today and from before this month. */
  used(but) {
    const sum = ['0', '0', '0', '0', '0'];
    for (const j of [...this.work.values()].filter(j => j !== but)) {
      const [day, month] = this.days(j), wide = daily(j), counts = wide && moving(j) ? [false, false, true, false, false] : [day, month, false, wide && !day, wide && !month];
      counts.forEach((yes, i) => { if (yes) sum[i] = money.add(sum[i], counted(j)); });
    }
    return sum;
  }
  limits() { const [day, month, held, oldDay, oldMonth] = this.used(); return { limits: this.limit, spent: { USD: { day, month } }, reserved: { USD: held }, unsettled: { USD: { day: oldDay, month: oldMonth } } }; }
  limitsSet({ limits }) {
    for (const l of Object.values(limits)) for (const v of Object.values(l)) if (!money.isMoney(v)) stop('bad_limit', 'A limit is an amount such as 10.00.');
    this.limit = limits; this.emit({ event: 'limits' }); return { limits };
  }
  /** Why Studio does not pay for this clip now, after `before` from the same sheet. */
  room(p, amount, currency, before, but) {
    const no = (code, message) => ({ code, message }), limit = this.limit[currency], all = [...this.work.values()].filter(j => j !== but), mine = all.filter(j => j.connection === p.id), lost = all.find(j => j.unchecked), waits = j => !over(j) && !moving(j) && open(j);
    if (!limit) return no('over_limit', `Set a spending limit for ${currency} first.`);
    if (money.compare(amount, limit.request) > 0) return no('over_limit', `This is over your limit of ${money.show(limit.request, currency)} for one request.`);
    if (lost) return no('unchecked', `Studio was closed before it had saved what ${lost.service} says about an earlier clip. It starts no paid clip until you say what that one cost. Look at the usage page of ${lost.service}.`);
    if (mine.some(j => j.cost.unread)) return no('unread_bill', `${p.name} gave a cost that is not money in ${currency}. Enter the amount from its usage page first. Until then Studio starts no paid clip there.`);
    if (!this.checked.has(p.id) && (mine.some(j => moving(j) || waits(j)) || before.some(b => b.plugin === p.id))) return no('first_clip', `This ${p.name} key is new, so Studio makes one clip at a time. ${mine.some(waits) ? 'Get the clip that Studio does not have yet, or say what it cost, first.' : "Compare the charge of the first finished clip with Studio's figure to end that."}`);
    const [day, month, held, oldDay, oldMonth] = this.used(but), more = before.reduce((sum, b) => money.add(sum, b.amount), money.add(held, amount));
    for (const [used, top, word] of [[money.add(day, oldDay), limit.day, 'today'], [money.add(month, oldMonth), limit.month, 'this month']]) if (money.compare(money.add(used, more), top) > 0) return no('over_limit', `This would pass your limit of ${money.show(top, currency)} for ${word}.`);
    return null;
  }
  /** Every paid request that was already sent for this shot, or that is about to be, the oldest first. */
  earlier(r) {
    const why = j => moving(j) ? 'making' : j.state === 'needs_host' ? 'host' : open(j) ? j.state === 'unknown' ? 'lost' : 'no_bill' : billed(j) ? 'billed' : 'typed';
    return [...this.work.values()].filter(j => j.story === r.story && j.shot === r.shot && !j.own.local && (left(j) || !over(j))).map(j => ({ job: j.id, service: j.service, sent: j.sent || j.started, currency: j.cost.currency, amount: counted(j), why: why(j), today: daily(j) || this.days(j)[0] }));
  }
  quote(r, before, sheet) {
    const t = r.target, p = this.plugins.find(x => x.id === t.connection), model = p?.models.find(m => m.id === t.model), id = 'q-' + ++this.count;
    const base = { id, digest: '', expires: new Date(this.now() + 6e5).toISOString(), story: r.story, shot: r.shot, online: p?.type === 'online', included: Boolean(p?.included), stand_in: p?.stand_in || false, connection: t.connection, model: model?.name || null, mode: null, mode_name: null, seconds_wanted: r.seconds, seconds_made: null, size: t.size, aspect: r.aspect, seed: null, cost: { known: false }, leaves: { to: [], text: '', pictures: [], settings: {}, also: '' }, left_out: [], warnings: [], earlier: this.earlier(r), refused: null };
    const no = (code, message) => ({ ...base, refused: { code, message } });
    if (!model) return no('unsupported', 'Choose a model for this shot.');
    const frames = [r.first_frame, r.last_frame].filter(Boolean), mode = chooseMode(model, { mode: t.mode, size: t.size, sound: t.sound, first: r.first_frame, last: r.last_frame, references: r.references.length, makes: r.makes });
    if (!mode) return no('unsupported', r.waiting ? r.waiting.message : `${model.name} cannot make this shot from the pictures it has.`);
    if (!mode.sizes.includes(t.size)) return no('unsupported', `${model.name} does not make ${t.size} here. Choose ${mode.sizes.join(' or ')}.`);
    const seconds = madeSeconds(mode, r.seconds), room = Math.min(mode.accepts.references, Math.max(0, (mode.pictures?.max_total ?? 0) - frames.length)), sound = mode.sound === 'choice' ? t.sound !== false : mode.sound === 'always';
    if (!seconds) return no('unsupported', `This shot is longer than ${model.name} can make. Split it, or extend a clip.`);
    const sends = r.references.slice(0, room), out = r.references.slice(room);
    let prompt = r.parts.map(x => x.text).join('\n');
    prompt = prompt.replace(/ ?\[\[([a-z0-9-]+)\]\]/g, (_, ref) => { const n = sends.findIndex(x => x.id === ref) + 1; return n ? ' ' + (mode.tag?.in_prompt || '').replace('{n}', n) : ''; }) + (r.avoid ? '\nAvoid: ' + r.avoid : '');
    const seed = mode.seed ? t.seed ?? hash([id, this.now()]).slice(0, 6).replace(/\D/g, '7') * 1 : null, varies = model.price_varies || [], when = { size: t.size, seconds, sound, mode: mode.id, ...t.options }, price = this.listed(model, when);
    const clip = [varies.includes('seconds') && `${seconds} seconds`, varies.includes('size') && t.size].filter(Boolean).join(' at ');
    const charge = price?.charge, amount = p.type === 'comfyui' ? '0' : price && this.raised(p, model, price.amount), more = price && money.compare(amount, price.amount) > 0 ? `, raised to ${money.show(amount, p.pricing.currency)} because an earlier clip cost more than its price in Models` : '';
    const picture = (x, role, name) => ({ name, role, path: x.path, bytes: 180000 + parseInt(hash(x.path).slice(0, 5), 16), sha256: x.sha256 });
    const q = { ...base, mode: mode.id, mode_name: mode.name, seconds_made: seconds, seed, aspect: mode.aspects === 'first_frame' || mode.aspects.includes(r.aspect) ? r.aspect : mode.aspects[0], left_out: out.map(x => ({ id: x.id, name: x.name })),
      cost: amount ? { known: true, currency: p.pricing?.currency || 'USD', amount, how: charge?.per === 'request' ? `${money.show(charge.amount, p.pricing.currency)} for the request${more}` : charge ? `${seconds} seconds at ${money.show(charge.amount, p.pricing.currency, { exact: true })}${more}` : 'Runs on this computer', checked: p.pricing?.checked || null, source: p.pricing?.source || '', old: false } : { known: false, ...(clip && { missing: clip }) },
      leaves: { to: p.api_hosts, text: prompt, pictures: [...(r.first_frame ? [picture(r.first_frame, 'first_frame', 'First frame')] : []), ...(r.last_frame ? [picture(r.last_frame, 'last_frame', 'Last frame')] : []), ...sends.map(x => picture(x, x.role, x.name))],
        settings: { resolution: t.size, aspect_ratio: r.aspect, duration: seconds, ...(mode.sound === 'choice' ? { audio: t.sound } : mode.sound === 'always' ? { audio: 'native' } : {}), ...(seed !== null ? { seed } : {}), ...(mode.options.length ? Object.fromEntries(mode.options.map(o => [o.id, t.options[o.id] ?? o.default])) : {}) },
        also: p.type === 'comfyui' ? '' : 'Your key, in the sign-in header. The service also sees your internet address.' } };
    if (base.online) { const { text, settings } = q.leaves, body = { prompt: text, settings, ...(q.leaves.pictures.length && { pictures: q.leaves.pictures.map(x => ({ type: x.role, url: `(${x.name})` })) }) }; q.leaves.request = written({ method: 'POST', address: `https://${p.api_hosts[0]}/sample/${model.id}`, query: {}, headers: { Host: p.api_hosts[0], ...p.calls?.headers, 'Content-Type': 'application/json', 'Content-Length': String(JSON.stringify(body).length), ...keyLine(p) }, body }); }
    q.leaves.before = [];
    if (p.type === 'comfyui') {
      const post = (path, type, body, long) => written({ method: 'POST', address: LOCAL + path, query: {}, headers: { Host: '127.0.0.1:8188', 'User-Agent': 'LogicCut-Studio', 'Content-Type': type, 'Content-Length': String(long || JSON.stringify(body).length) }, body }), named = q.leaves.pictures.map(x => `logiccut-${hash(x.path)}.png`);
      q.leaves.before = q.leaves.pictures.map((x, i) => { const r = post('/upload/image', 'multipart/form-data; boundary=logiccut-7f3a1c5e9b2d4860', { overwrite: 'true', image: '' }, x.bytes + 312); r.rows.body[1][1] = { blank: `${x.name}, ${x.bytes} bytes, named ${named[i]}` }; return r; });
      const flow = structuredClone(FLOW); flow[6].inputs.text = prompt; flow[9].inputs.image = named[0] || ''; q.leaves.request = post('/prompt', 'application/json', { prompt: flow, client_id: 'logiccut', prompt_id: id });
    }
    if (q.aspect !== r.aspect) q.warnings.push(`${model.name} cannot make ${r.aspect}. It will make ${q.aspect}, and Edit will fit it to the frame.`);
    const refuse = (code, message) => { q.refused = { code, message }; return q; };
    const state = this.stateOf(p), real = [...frames, ...sends].some(x => x.people === 'real'), missing = r.parts.flatMap(x => x.missing_traits);
    if (state === 'needs_permission') return refuse('needs_permission', `Allow ${p.name} in Models first.`);
    if (state === 'needs_key' || this.keys[p.id] === 'refused' && p.type === 'online') return refuse('needs_key', this.keys[p.id] === 'refused' ? `${p.name} did not accept your key. Add it again in Models.` : `Add your ${p.name} key in Models first.`);
    if (state === 'not_running') return refuse('unsupported', 'ComfyUI is not running on this computer. Start it, then try again.');
    if (r.waiting) return refuse('waiting', r.waiting.message);
    if (missing.length) return refuse('missing_trait', `The text no longer says “${missing[0]}”. Put it back, or unlock that detail.`);
    if ([...frames, ...sends].some(x => !x.people)) return refuse('person', 'Say who is shown in every picture first.');
    if (r.realistic && frames.some(x => x.people === 'real')) return refuse('person', "A real person's picture cannot be a first or last frame in a realistic style.");
    if (real || r.people.length) return refuse('person', 'Studio has no recorded permission from this person.');
    if (prompt.length > mode.prompt_max) return refuse('unsupported', `The text is ${prompt.length.toLocaleString('en-US')} characters. ${model.name} takes ${mode.prompt_max.toLocaleString('en-US')}.`);
    if (!q.cost.known) return refuse('price_unknown', clip ? `The price of ${model.name} is incomplete. Enter what ${clip} costs in Models.` : `Studio does not know what ${model.name} costs. Enter the price in Models.`);
    const old = this.oldIn(prompt);
    if (old) { refuse('key_in_text', `This shot holds text that was once saved as your ${old.name} key and later replaced or removed. If it was a real key, take it out of the shot. If it is ordinary text that was saved by mistake, let Studio forget it.`); q.refused.old_key = this.oldKeys().find(k => k.id === old.id); return q; }
    if (p.type === 'online') {
      if (!p.file_hosts.length && !this.hosts[p.id]?.length) q.warnings.push(`${p.name} does not say in its documentation where it keeps finished clips. When this clip is ready, Studio shows you its address and downloads it after you allow that.`);
      const no = this.room(p, amount, q.cost.currency, before);
      if (no) return refuse(no.code, no.message);
      before.push({ plugin: p.id, amount });
    }
    q.digest = hash([q.leaves, q.cost, hash(p), r.shot, q.earlier.map(e => [e.job, e.sent, e.amount])]);
    this.quotes.set(id, { quote: q, request: r, model, plugin: hash(p), when, sheet });
    return q;
  }
  requestPrepare({ requests }) {
    if (!(requests.length >= 1 && requests.length <= 200)) stop('bad_request', 'Choose 1 to 200 shots');
    const before = [], sheet = {}, quotes = requests.map(r => this.quote(r, before, sheet)), ok = quotes.filter(q => !q.refused), paid = ok.filter(q => q.online), coins = new Set(ok.map(q => q.cost.currency));
    for (const q of paid) if (paid.some(x => x !== q && x.shot === q.shot && x.story === q.story)) q.warnings.push('This approval makes this shot more than once, and each clip is charged.');
    // Two currencies have no one total.
    return { quotes, total: coins.size === 1 ? { currency: [...coins][0], amount: ok.reduce((sum, q) => money.add(sum, q.cost.amount), '0') } : null, limits: this.limits() };
  }
  requestStart({ quotes, approve }) {
    const found = [], before = [];
    for (const { id, digest } of quotes) {
      const f = this.quotes.get(id);
      if (!f || f.used) stop('used', 'This approval was already used. Look at the price again.');
      if (f.quote.digest !== digest) stop('changed', 'Something changed after you looked. Check the price again.');
      if (Date.parse(f.quote.expires) < this.now()) stop('expired', 'This price is more than 10 minutes old. Look at it again.');
      const { quote: q, request: r } = f, p = this.plugin(q.connection);
      if (hash(p) !== f.plugin) stop('changed', 'The plugin changed. Check the price again.');
      if (steady(this.earlier(r)) !== steady(q.earlier)) stop('changed', 'This shot changed after you looked at it. Look at the price again.');
      // The sheet of a second one could not name the first, unless one sheet shows both.
      if (q.online && found.some(x => x.quote.online && x.sheet !== f.sheet && x.request.shot === r.shot && x.request.story === r.story)) stop('bad_request', 'One shot is made once per approval.');
      const no = q.online && this.room(p, q.cost.amount, q.cost.currency, before);
      if (no) stop(no.code, no.message);
      before.push({ plugin: p.id, amount: q.cost.amount }); found.push(f);
    }
    const coins = new Set(found.map(f => f.quote.cost.currency));
    if (coins.size > 1) stop('bad_request', 'One approval covers one currency.');
    const sum = found.reduce((s, f) => money.add(s, f.quote.cost.amount), '0');
    if (money.compare(sum, '0') > 0 && (!approve || !coins.has(approve.currency) || money.compare(approve.total, sum) !== 0)) stop('changed', 'The total changed. Check the price again.');
    return { jobs: found.map(f => {
      f.used = true;
      const { quote: q, request: r, model } = f, id = hash([q.id, this.now()]).slice(0, 8), { name } = this.plugin(q.connection);
      const job = { id, story: r.story, story_folder: this.folder || '', shot: r.shot, extends: r.extends, connection: q.connection, service: name, model: model.id, mode: q.mode, state: 'queued', words: 'Waiting to be sent', progress: null, started: new Date(this.now()).toISOString(), task_id: null, sent: null, sends: 0, can_cancel: true, stand_in: true, file: null, version: null, cost: { currency: q.cost.currency, estimate: q.cost.amount, charged: null, entered: null, unread: null, counted: q.cost.amount, held: false }, offers: [], host: null, searches: [], looking: false, new_key: false, wait: null, unsaved: false, unchecked: false, error: null };
      const receipt = () => ({ by: 'connection', connection: q.connection, plugin_version: '1.0.0', plugin_digest: 'sample', model: model.id, mode: q.mode, seed: q.seed, settings: { seconds: q.seconds_made, size: q.size, aspect: q.aspect, options: r.target.options }, prompt: q.leaves.text, parts: r.parts, references: r.references.slice(0, q.leaves.pictures.length).map(x => ({ id: x.id, sha256: x.sha256, role: x.role })), first_frame: r.first_frame, last_frame: r.last_frame, permissions: [], task_id: job.task_id, seconds_taken: model.id === 'practice-1' ? 31.4 : 94.2, cost: { ...job.cost, note: 'Estimate. The usage page of the service is the real bill.' }, stand_in: true });
      const at = this.outcomes[r.shot] || {}; delete this.outcomes[r.shot];
      Object.defineProperty(job, 'own', { value: { at: WAYS[at] || at, local: !q.online, when: f.when, settings: q.leaves.settings, to: q.leaves.to, steps: q.connection === 'practice' ? 8 : 1, done: 0, finds: false, made: false, day: null, expected: null, open: 0, file: () => ({ file: 'sample/' + id + '.mp4', made: receipt(), inputs: r.inputs, people: 'invented', subjects: [] }) } });
      this.work.set(id, job); this.emit({ event: 'job', change: 'added', job });
      this.go(job);
      return job;
    }) };
  }
  wait(ms) { return new Promise(done => { const t = setTimeout(() => { this.timers.delete(t); done(); }, ms * this.pace); this.timers.add(t); }); }
  /** Change a clip, write down what counts and what the person can do, and tell the page. */
  change(job, set, change = 'state') {
    const facts = () => JSON.stringify([job.cost, over(job)]), was = facts();
    Object.assign(job, set);
    Object.assign(job.cost, { counted: counted(job), held: open(job) && !moving(job) });
    Object.assign(job, { offers: offers(job), wait: job.state === 'unknown' ? job.own.expected : null });
    this.emit({ event: 'job', change, job });
    if (facts() !== was) this.emit({ event: 'limits' });
  }
  /** It is not followed from here on. */
  stand(job, state, words, code, message, service_code = null) { this.change(job, { state, words, can_cancel: false, looking: false, progress: null, host: null, error: code ? { code, message, service_code } : null }); }
  unsure(job, code, message) { this.stand(job, 'unknown', 'Needs a look', code, message); }
  maybe(job) { this.unsure(job, 'unknown', `${job.service} may have received this, and may have charged for it. Check your ${job.service} account before trying again.`); }
  /** What Studio needs before it can ask about a clip. A key that was refused is tried all the same. */
  missing(job) {
    const p = this.plugins.find(x => x.id === job.connection), there = p && !p.changed && this.allowed.has(p.id);
    if (there) job.own.finds = Boolean(p.finds);
    return !job.task_id && !job.own.finds ? 'no_search' : !there ? 'plugin' : (this.keys[p.id] || 'none') === 'none' ? 'key' : null;
  }
  blocked(job, why) {
    const name = job.service, what = { plugin: `Add ${name} again in Models`, key: `Add your ${name} key in Models`, key_refused: `${name} did not accept your key. Add it again in Models` }[why];
    if (what) this.unsure(job, why, `${what}, so that Studio can ${job.task_id ? 'get' : 'look for'} this clip.`);
    // Nothing that the person could add changes this.
    else this.unblock(job);
  }
  unblock(job) { if (['plugin', 'key', 'key_refused'].includes(job.error?.code)) job.task_id ? this.stand(job, 'unknown', 'Needs a look') : this.maybe(job); }
  /** Follow a clip from where it stands. A new turn takes over from the one before, and what an open question brings still counts. */
  async go(job) {
    const { own } = job, turn = own.turn = {}, mine = () => own.turn === turn && !over(job);
    if (job.state === 'queued') await this.send(job, mine);
    if (mine() && !own.local && !job.task_id) await this.look(job, mine);
    if (own.turn === turn && job.looking) this.change(job, { looking: false });
    if (mine() && job.task_id) await this.follow(job, mine);
  }
  async send(job, mine) {
    const { own, service: name } = job;
    await this.wait(400); if (!mine()) return;
    const p = this.plugins.find(x => x.id === job.connection), no = !p || this.stateOf(p) !== 'ready' ? { code: 'needs_key', message: `Look at ${name} in Models.` } : !own.local && this.room(p, job.cost.estimate, job.cost.currency, [], job);
    if (no) return this.stand(job, 'failed', 'Not made', no.code, no.message + ' It was not sent.');
    Object.assign(own, { day: this.now(), key: this.marks[p.id], finds: Boolean(p.finds), expected: new Date(this.now() + GIVE_UP).toISOString() });
    this.sent.push({ to: own.to, settings: own.settings });
    this.change(job, { state: 'sending', words: `Sending to ${name}`, sent: new Date(own.day).toISOString(), sends: 1, can_cancel: false }); await this.wait(400);
    if (own.at.answer === 'busy') { this.said(job, 'Too many requests. Slow down.'); return this.stand(job, 'failed', 'Not made', 'busy', `${name} is busy, or this account is at its limit. Studio does not send it again by itself. To try again, approve it again.`, '1303'); }
    if (own.at.answer === 'lost') return this.maybe(job);
    this.change(job, { state: 'waiting', words: `Waiting in line at ${name}`, task_id: 't-' + job.id });
  }
  /** Look for a clip whose answer was lost. Nothing is sent again, and an amount that the person entered does not end this. */
  async look(job, mine) {
    let at = 0;
    for (const next of this.looks) {
      const why = this.missing(job);
      if (why) return this.blocked(job, why);
      this.unblock(job); this.change(job, { looking: true });
      await this.wait((next - at) * 1000); at = next; if (!mine()) return;
      const got = await this.ask(job); if (!mine() || job.task_id) return;
      if (got === 'refused') return this.blocked(job, 'key_refused');
    }
  }
  /** One question to the pretend service about a clip, by its number or by Studio's own. What it answers counts at once. */
  async ask(job) {
    const { own, service: name, connection } = job, find = !job.task_id;
    own.open += 1; if (find || over(job)) await this.wait(300);
    while (own.at.says === 'wait') await this.wait(50);
    own.open -= 1;
    const { bill, says = own.done < own.steps ? 'making' : 'finished' } = own.at, refused = this.good?.[connection] === false, got = refused ? 'refused' : ['error', 'silence'].includes(says) ? 'no_answer' : says === 'not there' ? 'not_there' : says, set = {}, there = ['making', 'finished', 'failed'].includes(got);
    if (find) {
      const said = there ? 'found' : got === 'not_there' ? got : 'no_answer', last = job.searches.at(-1), same = last?.said === said;
      set.searches = [...same ? job.searches.slice(0, -1) : job.searches, { said, at: new Date(this.now()).toISOString(), times: same ? last.times + 1 : 1 }];
      if (there) Object.assign(set, { task_id: 't-' + job.id, state: 'waiting', words: `Waiting in line at ${name}`, error: null });
    } else if (got === 'making' && job.state !== 'finished') Object.assign(set, { state: 'running', words: `${name} is making the clip`, progress: own.steps > 1 ? own.done / own.steps : null, error: null });
    if (there && !find && got === 'finished') own.made = true;
    if (there && bill) {
      const [amount, unit = job.cost.currency] = bill.split(' '), { charged } = job.cost;
      if (unit === job.cost.currency) set.cost = { ...job.cost, charged: charged === null ? amount : most(charged, amount) };
      else if (own.answered !== bill) set.cost = { ...job.cost, unread: [{ amount, unit, why: 'other_currency' }] };
    }
    if (Object.keys(set).length) this.change(job, set, set.state === job.state && set.progress ? 'progress' : 'state');
    if (refused && this.keys[connection] === 'saved') { this.keys[connection] = 'refused'; this.emit({ event: 'connections' }); }
    return got;
  }
  /** Follow a clip that has a number, until it ends or waits for the person. */
  async follow(job, mine) {
    const { own, service: name } = job, named = () => this.hosts[job.connection]?.includes(ELSEWHERE);
    while (mine()) {
      const why = this.missing(job), held = job.state === 'needs_host';
      // It waits for the person, who allows its host or not. Until then nothing is asked.
      if (held && why !== 'plugin' && !named()) return;
      if (why) return this.blocked(job, why);
      if (['unknown', 'needs_host'].includes(job.state)) this.change(job, { state: 'running', words: 'Checking again', error: null, host: null });
      if (!own.made) { await this.wait(job.state === 'waiting' ? 1200 : 3200 / own.steps); if (!mine()) return; }
      if (own.at.slow) { own.at = {}; return this.unsure(job, 'slow', `${name} is taking longer than usual. The clip may still be on its way. Check again later.`); }
      if (job.state === 'running' && !own.at.says) own.done += 1;
      const got = await this.ask(job); if (!mine()) return;
      if (got === 'refused') return this.blocked(job, 'key_refused');
      if (got === 'failed') { if (own.at.rule) this.said(job, 'Blocked by policy: smoke.'); return own.at.rule ? this.stand(job, 'failed', 'Not made', 'content', `${name}'s content rules stopped this shot. Change the text or pictures.`, '1301') : this.stand(job, 'failed', 'Not made', 'failed', `${name} could not make this clip.`); }
      if (got !== 'finished') continue;
      if (own.at.offline) { own.at = {}; return this.unsure(job, 'offline', 'The clip is ready, but Studio could not download it: its server could not be reached. Check again when you are online.'); }
      // The link is on a host that the plugin does not name, so the person allows it first.
      if (own.at.elsewhere && !named()) return this.change(job, { state: 'needs_host', words: 'Allow its address', can_cancel: false, progress: null, host: ELSEWHERE });
      this.change(job, { state: 'downloading', words: 'Downloading the clip', progress: null }); await this.wait(400); if (!mine()) return;
      if (!own.local) this.fetched.push(own.at.elsewhere ? ELSEWHERE : 'a host that the plugin names');
      Object.assign(job, own.file()); this.stand(job, 'finished', 'Finished');
    }
  }
  /** The service's own words: once, live, and in no record. */
  said(job, text) { this.emit({ event: 'said', job: job.id, text }); }
  job(id) { return this.work.get(id) || stop('not_found', 'That request is no longer listed.'); }
  jobs() { return { jobs: [...this.work.values()] }; }
  jobCancel({ job }) {
    const j = this.job(job);
    if (j.state !== 'queued') return { job: j, stopped: false, message: 'This service cannot stop a clip that has started, and may still charge for it.' };
    this.stand(j, 'cancelled', 'Cancelled');
    return { job: j, stopped: true, message: 'Cancelled. Nothing was sent.' };
  }
  async jobCheck({ job }) {
    const j = this.job(job), asks = !j.own.local && !moving(j) && j.state !== 'needs_host' && !(over(j) && j.own.made && j.state !== 'finished');
    const message = asks ? await this.askAgain(j) : null;
    // The service made it after all, and Studio does not have it.
    if (over(j) && j.own.made && j.state !== 'finished') this.change(j, { state: 'running', words: 'Checking again', error: null });
    if (!over(j) && j.state !== 'sending') this.go(j);
    return { job: j, message };
  }
  async askAgain(j) {
    const name = j.service, page = `look at the usage page of your ${name} account.`, find = !j.task_id, why = this.missing(j), facts = () => JSON.stringify([j.cost.charged, j.cost.unread]), was = facts();
    if (j.own.open) return `Studio is already asking ${name} about this clip.`;
    if (why === 'no_search') return `${name} gave no number for this clip, so Studio cannot ask about it. To know what it cost, ${page}`;
    if (why) return `Studio could not ask ${name}. Look at this connection in Models.`;
    const got = await this.ask(j);
    if (got === 'refused') return `${name} did not accept your key, so Studio could not ask about this clip. Add the key again in Models.`;
    if (got === 'not_there' && find) return `${name} does not have this clip now. To know what it cost, ${page}`;
    if (got === 'no_answer') return `${name} gave no clear answer about this clip. Try again later, or ${page}`;
    if (got === 'making' && j.state !== 'finished') return `${name} is still making this clip. Studio follows it again.`;
    if (find || got === 'finished' && j.state !== 'finished') return `${name} has this clip. Studio follows it again.`;
    return `${name} says ${facts() === was ? 'nothing' : 'something'} new about the cost of this clip.`;
  }
  /** "What did it cost?" 0 is an answer too. It ends the stop and the carry-over onto later days, and nothing else. */
  jobBill({ job, amount }) {
    const j = this.job(job), name = j.service, { own } = j;
    if (!money.isMoney(amount)) stop('bad_request', 'Enter an amount such as 1.20.');
    if (!j.offers.includes('cost')) stop('not_ended', 'Enter the amount when this clip has ended.');
    if (j.cost.unread) own.answered = own.at.bill;
    this.change(j, { unchecked: false, cost: { ...j.cost, entered: amount, unread: null } });
    const sum = known(j), fits = money.compare(sum, j.cost.estimate) <= 0, first = !this.checked.has(j.connection) && own.key === this.marks[j.connection] && made(j) && fits && money.compare(sum, '0') > 0;
    if (first) { this.checked.add(j.connection); this.emit({ event: 'connections' }); }
    return { job: j, message: first ? `The charge fits Studio's figure. ${name} can now make more than one clip at a time.` : made(j) && !fits ? `${name} charged more than Studio's figure, so Studio raises its figure for the next clips of this model by as much. You can correct the price in Models.` : null };
  }
  jobFiled({ job, version }) { const j = this.job(job); this.change(j, { version }, 'filed'); return { job: j }; }
  end() { this.timers.forEach(clearTimeout); this.listeners.clear(); }
}
