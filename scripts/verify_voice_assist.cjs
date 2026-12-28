'use strict';
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');

// Load movie-model.js and voice-assist.js together so applyCleanupToMovie / applyMixToMovie
// exercise the real movieModel validator and timeline mutations.
const ctx = vm.createContext({
  console,
  crypto: require('node:crypto').webcrypto,
  structuredClone,
  Math, Number, String, Array, Object, Map, Set, JSON, Error, RegExp, Date,
  parseInt, parseFloat, isFinite, isNaN,
});
vm.runInContext(fs.readFileSync(path.join(__dirname, '../studio-ui/movie-model.js'), 'utf8'), ctx, { filename: 'movie-model.js' });
vm.runInContext(fs.readFileSync(path.join(__dirname, '../studio-ui/voice-assist.js'), 'utf8'), ctx, { filename: 'voice-assist.js' });
const movieModel = vm.runInContext('movieModel', ctx);
const voiceAssist = vm.runInContext('voiceAssist', ctx);
const M = voiceAssist.model;

// balanceDbToPan maps dB offsets accurately to Studio's linear pan law.
assert.equal(M.balanceDbToPan(0), 0);
assert.equal(M.balanceDbToPan(0.02), 0);
assert.ok(M.balanceDbToPan(6) > 0.49 && M.balanceDbToPan(6) < 0.51);
assert.ok(M.balanceDbToPan(-6) < -0.49 && M.balanceDbToPan(-6) > -0.51);
assert.equal(M.balanceDbToPan(60), 1);
assert.equal(M.balanceDbToPan(-60), -1);

// Mix candidate discovery & role mapping (respects mute, solo, detached, offline, reverse, speed=0).
const assets = new Map([
  ['v1', { id: 'v1', name: 'Host.mp4', kind: 'video', duration: 15, audio: [{ rate: 48000, channels: 1 }], size: 1000, modified: '10', grant: 'gv1' }],
  ['a1', { id: 'a1', name: 'Music.wav', kind: 'audio', duration: 20, audio: [{ rate: 48000, channels: 2 }], size: 2000, modified: '20', grant: 'ga1' }],
  ['a2', { id: 'a2', name: 'SFX.wav', kind: 'audio', duration: 5, audio: [{ rate: 48000, channels: 1 }], size: 300, modified: '30', grant: 'ga2' }],
  ['img', { id: 'img', name: 'Card.png', kind: 'image', duration: 5, size: 400, modified: '40', grant: 'gi' }],
  ['off', { id: 'off', name: 'Lost.wav', kind: 'audio', offline: true, duration: 5, audio: [{ rate: 48000, channels: 1 }], size: 500, modified: '50', grant: 'go' }],
]);
const movie = movieModel.fresh('Podcast', 1280, 720, '30');
const tPic = movie.tracks.find(t => t.role === 'picture');
const tDia = movie.tracks.find(t => t.role === 'dialogue');
const tMus = movie.tracks.find(t => t.role === 'music');
const tSfx = movieModel.track('sound', 'SFX');
movie.tracks.push(tSfx);
movie.assets = [...assets.values()];
movie.clips = [
  { id: 'c1', kind: 'video', track: tPic.id, asset: 'v1', at: 0, n: 300, src: 0, speed: 1, audioTrack: 0 },
  { id: 'c2', kind: 'audio', track: tMus.id, asset: 'a1', at: 60, n: 300, src: 1, speed: 1, audioTrack: 0 },
  { id: 'c3', kind: 'audio', track: tSfx.id, asset: 'a2', at: 90, n: 60, src: 0, speed: 1, mute: true, audioTrack: 0 },
  { id: 'c4', kind: 'image', track: tPic.id, asset: 'img', at: 0, n: 60 },
  { id: 'c5', kind: 'audio', track: tDia.id, asset: 'off', at: 0, n: 60, src: 0, speed: 1, audioTrack: 0 },
];
const plain = v => JSON.parse(JSON.stringify(v));
const found = M.mixCandidates(movie, assets, 30);
assert.equal(found.candidates.length, 2);
assert.equal(found.hasTrimOrRetime, true);
assert.deepEqual(plain(found.candidates.map(c => [c.clipId, c.role, c.start])), [['c1', 'voice', 0], ['c2', 'music', 2]]);

// Room tone helpers.
assert.deepEqual(plain(M.roomToneFromRange(movie.clips[0], assets.get('v1'), [30, 90], 30)), { start: 1, end: 3 });
assert.equal(M.roomToneFromRange(movie.clips[0], assets.get('v1'), [30, 33], 30), null);
assert.deepEqual(plain(M.roomToneAroundPlayhead(movie.clips[0], assets.get('v1'), 90, 30, 0.6)), { start: 2.7, end: 3.3 });
assert.deepEqual(plain(M.roomToneAroundPlayhead(movie.clips[0], assets.get('v1'), 0, 30, 0.6)), { start: 0, end: 0.6 });

// buildCleanupRequest validates bounds and omits auto stages.
const cleanReq = M.buildCleanupRequest(movie.clips[0], assets.get('v1'), {
  amount: 0.7, noise: 'auto', hum: '0.5', echo: 'auto', echo_decay: '', room_tone: { start: 1, end: 1.5 }, removed: true,
});
assert.deepEqual(plain(cleanReq), {
  tool: 'voice-cleanup',
  media: { id: 'v1', grant: 'gv1', size: 1000, modified: '10' },
  settings: { audio_track: 0, amount: 0.7, removed: true, hum: 0.5, room_tone: { start: 1, end: 1.5 } },
});
assert.throws(() => M.buildCleanupRequest(movie.clips[3], assets.get('img'), {}));
assert.throws(() => M.buildCleanupRequest(movie.clips[0], assets.get('v1'), { room_tone: { start: 1, end: 1.1 } }));

// buildMixRequest & buildEditedMixRequest.
const mixReq = M.buildMixRequest(found.candidates, assets, { target_lufs: -14, stems: true }, 'Ep 1');
assert.equal(mixReq.tool, 'voice-mix');
assert.equal(mixReq.sources.length, 2);
assert.equal(mixReq.settings.target_lufs, -14);
assert.equal(mixReq.settings.stems, true);
assert.equal(mixReq.settings.tracks[0].asset_id, 'v1');
assert.equal(mixReq.settings.tracks[1].role, 'music');

const editedReq = M.buildEditedMixRequest({
  version: 1,
  tracks: [
    { name: 'Host', role: 'voice', audio_track: 0, start: 0, mute: false, gain_db: 0, balance_db: 0, channels: 'both', eq: [], duck: null },
    { name: 'Music', role: 'music', audio_track: 0, start: 2, mute: false, gain_db: -10, balance_db: 0, channels: 'both', eq: [], duck: { depth_db: 6 } },
  ],
  speech: [[0.5, 4]],
  master: { target_lufs: -16, true_peak: -1.5, gain_db: null },
}, [{ assetId: 'v1', name: 'Host' }, { assetId: 'a1', name: 'Music' }], assets, { stems: false }, 'Ep 1');
assert.equal(editedReq.settings.settings.tracks[1].gain_db, -10);
assert.equal(editedReq.settings.settings.tracks[1].asset_id, 'a1');
assert.throws(() => M.buildEditedMixRequest({
  version: 1,
  tracks: [{ name: 'Host', role: 'voice', mute: true, gain_db: 0 }],
  speech: [],
  master: { target_lufs: -16, true_peak: -1.5, gain_db: null },
}, [{ assetId: 'v1', name: 'Host' }], assets));

// sameCleanupJob & sameMixJob check stamps and key-order-independent settings.
const cleanJob = {
  tool: 'voice-cleanup', subject: 'v1', source: { size: 1000, modified: '10' },
  asked: { room_tone: { end: 1.5, start: 1 }, hum: 0.5, removed: true, amount: 0.7, audio_track: 0 },
};
assert.equal(M.sameCleanupJob(cleanJob, assets.get('v1'), cleanReq.settings), true);
assert.equal(M.sameCleanupJob(cleanJob, assets.get('v1'), { ...cleanReq.settings, amount: 0.4 }), false);
const mixJob = {
  tool: 'voice-mix',
  sources: [{ id: 'v1', size: 1000, modified: '10' }, { id: 'a1', size: 2000, modified: '20' }],
  asked: mixReq.settings,
};
assert.equal(M.sameMixJob(mixJob, assets, mixReq), true);
assert.equal(M.sameMixJob(mixJob, assets, { ...mixReq, settings: { ...mixReq.settings, target_lufs: -23 } }), false);

// applyCleanupToMovie on a video clip detaches its sound to a linked dialogue track.
const cleanedAsset = { id: 'clean-1', name: 'cleaned.wav', kind: 'audio', path: 'C:/jobs/clean.wav', duration: 15, audio: [{ rate: 48000, channels: 1 }], size: 999, modified: '99', grant: 'gc1' };
const copy1 = structuredClone(movie);
const newAudioId = M.applyCleanupToMovie(copy1, 'c1', cleanedAsset, 'Host');
const vAfter = copy1.clips.find(c => c.id === 'c1');
const aAfter = copy1.clips.find(c => c.id === newAudioId);
assert.equal(vAfter.mute, true);
assert.equal(vAfter.detached, newAudioId);
assert.equal(aAfter.kind, 'audio');
assert.equal(aAfter.group, vAfter.group);
assert.equal(aAfter.at, vAfter.at);
assert.equal(aAfter.n, vAfter.n);
assert.equal(aAfter.speech, false);
assert.equal(aAfter.asset, 'clean-1');

// applyCleanupToMovie on an audio clip replaces its asset directly.
const copy2 = structuredClone(movie);
const musicCleaned = { ...cleanedAsset, id: 'clean-2', path: 'C:/jobs/music-clean.wav' };
assert.equal(M.applyCleanupToMovie(copy2, 'c2', musicCleaned, 'Music'), 'c2');
assert.equal(copy2.clips.find(c => c.id === 'c2').asset, 'clean-2');

// applyMixToMovie applies gains, pan, ducking, limiter, and skips locked tracks honestly.
const copy3 = structuredClone(movie);
tMus.locked = true;
copy3.tracks = copy3.tracks.map(t => t.id === tMus.id ? { ...t, locked: true } : t);
const mixRes = M.applyMixToMovie(copy3, [{ clipId: 'c1' }, { clipId: 'c2' }], {
  settings: {
    tracks: [
      { gain_db: 2.4, balance_db: -6, mute: false, eq: [{ type: 'high_pass', hz: 75 }], channels: 'left', duck: null },
      { gain_db: -11.5, balance_db: 0, mute: false, eq: [], channels: 'both', duck: { depth_db: 6 } },
    ],
    master: { target_lufs: -16 },
  },
});
assert.equal(mixRes.appliedCount, 1);
assert.equal(mixRes.skippedLocked, 1);
assert.equal(mixRes.hasEqOrCentering, true);
assert.equal(copy3.duck, true);
assert.equal(copy3.limiter, true);
assert.equal(copy3.clips.find(c => c.id === 'c1').gain, 2.5);
assert.ok(copy3.clips.find(c => c.id === 'c1').pan < -0.49);

console.log('voice-assist model checks passed');
