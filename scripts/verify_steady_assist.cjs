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
vm.runInContext(fs.readFileSync(path.join(__dirname, '../studio-ui/steady-assist.js'), 'utf8'), ctx, { filename: 'steady-assist.js' });
const movieModel = vm.runInContext('movieModel', ctx);
const steadyAssist = vm.runInContext('steadyAssist', ctx);
const M = steadyAssist.model;
const plain = v => JSON.parse(JSON.stringify(v));

const assets = new Map([
  ['v1', { id: 'v1', name: 'Run.mp4', kind: 'video', duration: 10, width: 640, height: 360, audio: [{ rate: 48000, channels: 1 }], size: 1000, modified: '10', grant: 'g1' }],
  ['a1', { id: 'a1', name: 'Voice.wav', kind: 'audio', duration: 10, audio: [{ rate: 48000, channels: 1 }], size: 500, modified: '20', grant: 'g2' }],
]);
const movie = movieModel.fresh('Steady', 640, 360, '30');
const tPic = movie.tracks.find(t => t.role === 'picture');
movie.assets = [...assets.values()];
movie.clips = [
  { id: 'c1', kind: 'video', track: tPic.id, asset: 'v1', at: 0, n: 150, src: 2, speed: 1, audioTrack: 0, w: 640, h: 360 },
  { id: 'c2', kind: 'audio', track: movie.tracks.find(t => t.role === 'dialogue').id, asset: 'a1', at: 0, n: 150, src: 0, speed: 1, audioTrack: 0 },
];

assert.equal(M.isVideoClip(movie.clips[0], assets.get('v1')), true);
assert.equal(M.isVideoClip(movie.clips[1], assets.get('a1')), false);
assert.deepEqual(plain(M.clipRangeSeconds(movie.clips[0], assets.get('v1'), 30)), { start: 2, end: 7 });

// buildStabilizeRequest omits smoothing_seconds for locked_off and supports rangeOnly.
const reqLocked = M.buildStabilizeRequest(movie.clips[0], assets.get('v1'), {
  strength: 'locked_off', smoothing_seconds: 1.5, rolling_shutter: 'auto', codec: 'h264', rangeOnly: true,
}, 30);
assert.equal(reqLocked.tool, 'stabilize-video');
assert.equal(reqLocked.settings.strength, 'locked_off');
assert.equal('smoothing_seconds' in reqLocked.settings, false);
assert.equal(reqLocked.settings.start, 2);
assert.equal(reqLocked.settings.end, 7);
assert.throws(() => M.buildStabilizeRequest(movie.clips[1], assets.get('a1'), {}));

// buildCheckRequest enforces picture || sound and clamps thresholds.
const reqChk = M.buildCheckRequest(movie.clips[0], assets.get('v1'), { picture: true, sound: false, blur_px: 3.5, rangeOnly: true }, 30);
assert.deepEqual(plain(reqChk.settings), { picture: true, sound: false, blur_px: 3.5, start: 2, end: 7 });
assert.throws(() => M.buildCheckRequest(movie.clips[0], assets.get('v1'), { picture: false, sound: false }));

// sameStabilizeJob & sameCheckJob.
assert.equal(M.sameStabilizeJob({ tool: 'stabilize-video', subject: 'v1', source: { size: 1000, modified: '10' }, asked: reqLocked.settings }, assets.get('v1'), reqLocked.settings), true);
assert.equal(M.sameCheckJob({ tool: 'take-check', subject: 'v1', source: { size: 1000, modified: '10' }, asked: reqChk.settings }, assets.get('v1'), reqChk.settings), true);

// applyStabilizedToMovie: full file keeps src, rangeOnly resets src to 0.
const copyFull = structuredClone(movie);
const stabFull = { id: 'stab-1', name: 'stab.mp4', kind: 'video', path: 'C:/jobs/s.mp4', duration: 10, width: 640, height: 360, audio: [{ rate: 48000, channels: 1 }], size: 900, modified: '90', grant: 'gs1' };
M.applyStabilizedToMovie(copyFull, 'c1', stabFull, { rangeOnly: false, label: 'Run' });
assert.equal(copyFull.clips[0].asset, 'stab-1');
assert.equal(copyFull.clips[0].src, 2);

const copyRange = structuredClone(movie);
const stabRange = { ...stabFull, id: 'stab-2', path: 'C:/jobs/sr.mp4', duration: 5 };
M.applyStabilizedToMovie(copyRange, 'c1', stabRange, { rangeOnly: true, label: 'Run' });
assert.equal(copyRange.clips[0].asset, 'stab-2');
assert.equal(copyRange.clips[0].src, 0);

// applyFaultMarkersToMovie preserves custom markers and replaces old Fault/Check markers.
const copyMark = structuredClone(movie);
copyMark.markers = [{ id: 'u1', at: 15, name: 'Keep me' }, { id: 'old1', at: 30, name: 'Fault: Shaky' }];
const chkRes = {
  flags: [{ type: 'shaky', start: 2.5, end: 5.0 }, { type: 'out_of_focus', start: 0.5, end: 1.5 }],
  unsure: [{ type: 'overexposed', start: 4.0, end: 5.0 }],
};
const mOut = M.applyFaultMarkersToMovie(copyMark, 'c1', chkRes, { replaceExisting: true });
assert.equal(mOut.removedCount, 1);
assert.equal(mOut.addedCount, 2);
assert.ok(copyMark.markers.some(m => m.name === 'Keep me'));
assert.ok(copyMark.markers.some(m => m.name === 'Fault: Shaky' && m.at === 15));
assert.ok(copyMark.markers.some(m => m.name === 'Check: Overexposed' && m.at === 60));

console.log('steady-assist model checks passed');
