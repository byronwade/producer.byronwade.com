'use strict';
const assert = require('node:assert/strict');
const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');

const ctx = vm.createContext({
  console,
  crypto: require('node:crypto').webcrypto,
  structuredClone,
  Math, Number, String, Array, Object, Map, Set, JSON, Error, RegExp, Date,
  parseInt, parseFloat, isFinite, isNaN,
});
vm.runInContext(fs.readFileSync(path.join(__dirname, '../studio-ui/movie-model.js'), 'utf8'), ctx, { filename: 'movie-model.js' });
vm.runInContext(fs.readFileSync(path.join(__dirname, '../studio-ui/sync-assist.js'), 'utf8'), ctx, { filename: 'sync-assist.js' });
const movieModel = vm.runInContext('movieModel', ctx);
const syncAssist = vm.runInContext('syncAssist', ctx);
const M = syncAssist.model;
const plain = v => JSON.parse(JSON.stringify(v));

const assets = new Map([
  ['a1', { id: 'a1', name: 'Cam A.mp4', kind: 'video', duration: 30, width: 640, height: 360, audio: [{ rate: 48000, channels: 1 }], size: 1000, modified: '10', grant: 'g1' }],
  ['a2', { id: 'a2', name: 'Cam B.mp4', kind: 'video', duration: 25, width: 640, height: 360, audio: [{ rate: 48000, channels: 1 }], size: 2000, modified: '20', grant: 'g2' }],
  ['a3', { id: 'a3', name: 'Music.wav', kind: 'audio', duration: 20, audio: [{ rate: 48000, channels: 2 }], size: 3000, modified: '30', grant: 'g3' }],
  ['img', { id: 'img', name: 'Still.png', kind: 'image', duration: 5, width: 640, height: 360, size: 400, modified: '40', grant: 'g4' }],
]);
const movie = movieModel.fresh('Multicam', 640, 360, '30');
const tP1 = movie.tracks.find(t => t.role === 'picture');
const tP2 = movieModel.track('picture', 'Cam B');
const tMus = movie.tracks.find(t => t.role === 'music');
movie.tracks.splice(1, 0, tP2);
movie.assets = [...assets.values()];
movie.clips = [
  { id: 'c1', kind: 'video', track: tP1.id, asset: 'a1', at: 0, n: 600, src: 0, speed: 1, audioTrack: 0, w: 640, h: 360 },
  { id: 'c2', kind: 'video', track: tP2.id, asset: 'a2', at: 0, n: 600, src: 0, speed: 1, audioTrack: 0, w: 640, h: 360 },
  { id: 'c3', kind: 'audio', track: tMus.id, asset: 'a3', at: 30, n: 450, src: 1, speed: 1, audioTrack: 0 },
  { id: 'c4', kind: 'image', track: tP1.id, asset: 'img', at: 650, n: 60, w: 640, h: 360 },
];

const cands = M.syncCandidates(movie, assets, 30);
assert.equal(cands.length, 3);
assert.equal(M.audioCandidates(movie, assets, 30).length, 3);

// buildSyncRequest & sameSyncJob.
const sReq = M.buildSyncRequest(cands[0], [cands[1]], assets, { method: 'auto', render: true }, 'Day 1');
assert.equal(sReq.tool, 'sync-cameras');
assert.equal(sReq.sources.length, 2);
assert.equal(sReq.settings.reference.asset_id, 'a1');
assert.equal(sReq.settings.cameras[0].asset_id, 'a2');
assert.equal(sReq.settings.render, true);
assert.throws(() => M.buildSyncRequest(cands[0], [], assets, {}));
assert.equal(M.sameSyncJob({
  tool: 'sync-cameras',
  sources: [{ id: 'a1', size: 1000, modified: '10' }, { id: 'a2', size: 2000, modified: '20' }],
  asked: sReq.settings,
}, assets, sReq), true);

// buildBeatsRequest & sameBeatsJob.
const bReq = M.buildBeatsRequest(movie.clips[2], assets.get('a3'), { min_bpm: '70', max_bpm: '160', tempo: '120', known_beats: [0.5, 1.0] });
assert.deepEqual(plain(bReq.settings), { audio_track: 0, min_bpm: 70, max_bpm: 160, tempo: 120, known_beats: [0.5, 1] });
assert.throws(() => M.buildBeatsRequest(movie.clips[2], assets.get('a3'), { min_bpm: 100, max_bpm: 140 }));
assert.throws(() => M.buildBeatsRequest(movie.clips[2], assets.get('a3'), { known_beats: [2, 1] }));
assert.throws(() => M.buildBeatsRequest(movie.clips[3], assets.get('img'), {}));
assert.equal(M.sameBeatsJob({ tool: 'beat-detect', subject: 'a3', source: { size: 3000, modified: '30' }, asked: bReq.settings }, assets.get('a3'), bReq.settings), true);

// tapsToGuide.
assert.equal(M.tapsToGuide([0, 0.5, 1.0, 1.5]).tempo, 120);
assert.throws(() => M.tapsToGuide([0]));
assert.throws(() => M.tapsToGuide([0, 5.0]));

// applySyncToMovie positive offset + grouping + enableAngles.
const copyPos = structuredClone(movie);
const resPos = M.applySyncToMovie(copyPos, 'c1', [{ clipId: 'c2', name: 'Cam B' }], {
  cameras: [{ synced: true, offset_seconds: 2.0, drift_ppm: 0, speed: 1.0 }],
}, { groupSynced: true, enableAngles: true, compensateDrift: false });
assert.equal(resPos.syncedCount, 1);
assert.equal(resPos.shiftedFrames, 0);
assert.equal(resPos.anglesEnabled, true);
assert.equal(copyPos.clips.find(c => c.id === 'c2').at, 60);
assert.equal(copyPos.clips.find(c => c.id === 'c1').group, copyPos.clips.find(c => c.id === 'c2').group);
assert.equal(copyPos.angles.tracks.length, 2);

// applySyncToMovie negative offset shifts reference forward so frame 0 is never violated.
const copyNeg = structuredClone(movie);
const resNeg = M.applySyncToMovie(copyNeg, 'c1', [{ clipId: 'c2', name: 'Cam B' }], {
  cameras: [{ synced: true, offset_seconds: -3.0, drift_ppm: 25, speed: 1.000025 }],
}, { groupSynced: false, enableAngles: false, compensateDrift: true });
assert.equal(resNeg.shiftedFrames, 90);
assert.equal(copyNeg.clips.find(c => c.id === 'c1').at, 90);
assert.equal(copyNeg.clips.find(c => c.id === 'c2').at, 0);
assert.equal(copyNeg.clips.find(c => c.id === 'c2').speed, 1.000025);

// applySyncToMovie separates overlapping clips on the same track.
const copyOverlap = structuredClone(movie);
copyOverlap.clips.find(c => c.id === 'c2').track = tP1.id;
copyOverlap.clips.find(c => c.id === 'c2').at = 700;
const resOv = M.applySyncToMovie(copyOverlap, 'c1', [{ clipId: 'c2', name: 'Cam B' }], {
  cameras: [{ synced: true, offset_seconds: 2.0, drift_ppm: 0, speed: 1.0 }],
}, { groupSynced: false, enableAngles: false });
assert.equal(resOv.movedTracks, 1);
assert.notEqual(copyOverlap.clips.find(c => c.id === 'c2').track, tP1.id);

// applySyncToMovie skips locked camera tracks.
const copyLocked = structuredClone(movie);
copyLocked.tracks.find(t => t.id === tP2.id).locked = true;
assert.throws(() => M.applySyncToMovie(copyLocked, 'c1', [{ clipId: 'c2' }], { cameras: [{ synced: true, offset_seconds: 2.0, speed: 1.0 }] }, {}));

// applyBeatsToMovie & clearBeatMarkers keep custom markers untouched.
const copyBeats = structuredClone(movie);
copyBeats.markers = [{ id: 'm-user', at: 45, name: 'Intro cue' }, { id: 'm-old', at: 60, name: 'Bar 99' }];
const beatsData = {
  steady_beat: true,
  beats: [0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5, 4.0, 4.5, 5.0],
  downbeats: [1.0, 3.0, 5.0],
};
const bApplied = M.applyBeatsToMovie(copyBeats, 'c3', beatsData, { density: 'bars', replaceExisting: true });
assert.equal(bApplied.removedCount, 1);
assert.equal(bApplied.addedCount, 3);
assert.ok(copyBeats.markers.some(m => m.name === 'Intro cue'));
assert.ok(!copyBeats.markers.some(m => m.name === 'Bar 99'));
// Clip c3 starts at frame 30 with src=1.0 s -> downbeat 1.0 s lands on frame 30, 3.0 s on frame 90, 5.0 s on frame 150.
assert.deepEqual(plain(copyBeats.markers.filter(m => /^Bar /.test(m.name)).map(m => m.at)), [30, 90, 150]);
const removed = M.clearBeatMarkers(copyBeats, 'c3');
assert.equal(removed, 3);
assert.equal(copyBeats.markers.length, 1);
assert.equal(copyBeats.markers[0].name, 'Intro cue');

console.log('sync-assist model checks passed');
