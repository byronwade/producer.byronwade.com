'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const root = path.resolve(__dirname, '..');
const ctx = vm.createContext({
  console,
  crypto: require('node:crypto').webcrypto,
  structuredClone,
  Math, Number, String, Array, Object, Map, Set, JSON, Error, RegExp, Date,
  parseInt, parseFloat, isFinite, isNaN,
});
vm.runInContext(fs.readFileSync(path.join(root, 'studio-ui/movie-model.js'), 'utf8'), ctx, { filename: 'movie-model.js' });
vm.runInContext(fs.readFileSync(path.join(root, 'studio-ui/reframe-assist.js'), 'utf8'), ctx, { filename: 'reframe-assist.js' });

const M = vm.runInContext('movieModel', ctx);
const R = vm.runInContext('reframeAssist', ctx).model;
const plain = v => JSON.parse(JSON.stringify(v));

const vidAsset = { id: 'v1', kind: 'video', name: 'Walk.mp4', path: 'C:/tmp/Walk.mp4', duration: 10, width: 1280, height: 720, size: 1234, modified: '2026-12-28T00:00:00Z', grant: 'tok' };
const audAsset = { id: 'a1', kind: 'audio', name: 'Mic.wav', duration: 10 };
const clip = { id: 'c1', kind: 'video', track: 't1', asset: 'v1', at: 30, n: 120, src: 1, speed: 1, x: 0, y: 0, w: 1920, h: 1080, fit: 'contain' };

assert.equal(R.isVideoClip(clip, vidAsset), true);
assert.equal(R.isVideoClip(clip, { ...vidAsset, offline: true }), false);
assert.equal(R.isVideoClip({ ...clip, speed: 0 }, vidAsset), false);
assert.equal(R.isVideoClip({ ...clip, reverse: true }, vidAsset), false);
assert.equal(R.isVideoClip({ ...clip, kind: 'audio' }, audAsset), false);

assert.deepEqual(plain(R.clipRangeSeconds(clip, vidAsset, 30)), { start: 1, end: 5 });
assert.equal(R.clipRangeSeconds({ ...clip, n: 2 }, vidAsset, 30), null);

// Box normalization and validation.
assert.deepEqual(plain(R.normalizeBox([0.1, 0.2, 0.3, 0.4], 1.5)), { x: 0.1, y: 0.2, width: 0.3, height: 0.4, time: 1.5 });
assert.deepEqual(plain(R.normalizeBox({ x: 0.99, y: 0.99, width: 0.2, height: 0.2 })), { x: 0.99, y: 0.99, width: 0.01, height: 0.01 });
assert.throws(() => R.normalizeBox(null), /Draw a box/);
assert.throws(() => R.normalizeBox([NaN, 0, 0.1, 0.1]), /valid box/);

// Track request builder.
const trackReq = R.buildTrackRequest(clip, vidAsset, {
  box: { x: 0.1, y: 0.2, width: 0.2, height: 0.3, time: 1.0 },
  wait: 3,
  corrections: [
    { time: 2.0, x: 0.2, y: 0.2, width: 0.2, height: 0.3 },
    { time: 3.5, hidden: true },
  ],
  rangeOnly: true,
}, 30);
assert.equal(trackReq.tool, 'track-subject');
assert.deepEqual(plain(trackReq.settings), {
  box: { x: 0.1, y: 0.2, width: 0.2, height: 0.3, time: 1 },
  wait: 3,
  corrections: [
    { time: 2, x: 0.2, y: 0.2, width: 0.2, height: 0.3 },
    { time: 3.5, hidden: true },
  ],
  start: 1,
  end: 5,
});
assert.throws(() => R.buildTrackRequest(clip, vidAsset, {}, 30), /Draw a box/);

// Reframe request builder.
const uuid = '11111111-2222-4333-8444-555555555555';
const fillReq = R.buildReframeRequest(clip, vidAsset, {
  aspect: '9:16',
  mode: 'fill',
  track_job_id: uuid,
  zoom: 1.25,
  room: 0.15,
  max_speed: 2.0,
  clear_top: 0.1,
  clear_bottom: 0.2,
  long_side: 1080,
  quality: 18,
  keep: [{ name: 'Caption', x: 0.1, y: 0.8, width: 0.8, height: 0.15 }],
  rangeOnly: true,
  render: false,
}, 30);
assert.equal(fillReq.tool, 'reframe-video');
assert.deepEqual(plain(fillReq.settings), {
  aspect: '9:16',
  mode: 'fill',
  render: false,
  track_job_id: uuid,
  zoom: 1.25,
  room: 0.15,
  max_speed: 2,
  clear: { top: 0.1, bottom: 0.2 },
  long_side: 1080,
  quality: 18,
  keep: [{ name: 'Caption', x: 0.1, y: 0.8, width: 0.8, height: 0.15 }],
  start: 1,
  end: 5,
});

const fitReq = R.buildReframeRequest(clip, vidAsset, { aspect: '1:1', mode: 'fit', background: '#18181b', track_job_id: uuid }, 30);
assert.equal(fitReq.settings.background, '#18181b');
assert.equal(fitReq.settings.track_job_id, undefined);
assert.throws(() => R.buildReframeRequest(clip, vidAsset, { aspect: '9:16', mode: 'fit', background: 'red;evil' }, 30), /background/);
assert.throws(() => R.buildReframeRequest(clip, vidAsset, { aspect: '9:16', mode: 'fill', track_job_id: '../bad' }, 30), /valid subject track/);
assert.throws(() => R.buildReframeRequest(clip, vidAsset, { aspect: '9:16', mode: 'fill', clear_top: 0.5, clear_bottom: 0.4 }, 30), /no room/);

// Job matching helpers.
assert.equal(R.sameTrackJob({ tool: 'track-subject', subject: 'v1', source: { size: 1234, modified: vidAsset.modified }, asked: trackReq.settings }, vidAsset, trackReq.settings), true);
assert.equal(R.sameTrackJob({ tool: 'track-subject', subject: 'v1', source: { size: 999, modified: vidAsset.modified }, asked: trackReq.settings }, vidAsset, trackReq.settings), false);
assert.equal(R.sameReframeJob({ tool: 'reframe-video', subject: 'v1', source: { size: 1234, modified: vidAsset.modified }, asked: fillReq.settings }, vidAsset, fillReq.settings), true);

// Apply reframed asset without resizing canvas.
const data = M.fresh('Test', 1920, 1080, '30');
const track = data.tracks[0].id;
data.assets.push({ ...vidAsset });
data.clips.push({ ...clip, track });
const refAsset = { id: 'v2', kind: 'video', name: 'reframed.mp4', path: 'C:/jobs/reframed.mp4', duration: 10, width: 1080, height: 1920, size: 555, modified: '2026-12-28T00:01:00Z' };
const addedId = R.applyReframedToMovie(data, 'c1', refAsset, { aspect: '9:16', label: 'Walk', matchCanvas: false });
assert.equal(addedId, 'v2');
assert.equal(data.width, 1920);
assert.equal(data.height, 1080);
assert.equal(data.clips[0].asset, 'v2');
assert.equal(data.clips[0].src, 1);

// Apply again with matchCanvas: true (deduplicates asset, resizes canvas to 1080x1920).
const addedId2 = R.applyReframedToMovie(data, 'c1', refAsset, { aspect: '9:16', label: 'Walk', matchCanvas: true, rangeOnly: true });
assert.equal(addedId2, 'v2');
assert.equal(data.assets.length, 2);
assert.equal(data.width, 1080);
assert.equal(data.height, 1920);
assert.equal(data.clips[0].src, 0);
assert.equal(data.clips[0].w, 1080);
assert.equal(data.clips[0].h, 1920);

// Review markers.
const trRes = {
  unsure: [
    { start: 1.5, end: 2.5, followed: true },
    { start: 3.0, end: 3.5, followed: false },
    { start: 9.0, end: 9.5, followed: true }, // outside clip range
  ],
  last_seen: 4.0,
};
const markers = R.trackReviewMarkersForClip({ ...clip, src: 1, at: 30, n: 120 }, trRes, 30);
assert.equal(markers.length, 3);
assert.deepEqual(plain(markers.map(m => m.at)), [45, 90, 120]);
data.clips[0].src = 1;
const res1 = R.applyTrackMarkersToMovie(data, 'c1', trRes, { replaceExisting: true });
assert.equal(res1.addedCount, 3);
const res2 = R.applyTrackMarkersToMovie(data, 'c1', trRes, { replaceExisting: true });
assert.equal(res2.removedCount, 3);
assert.equal(res2.addedCount, 3);
assert.equal(data.markers.length, 3);

console.log('verify_reframe_assist: OK');
