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
vm.runInContext(fs.readFileSync(path.join(root, 'studio-ui/speakers-assist.js'), 'utf8'), ctx, { filename: 'speakers-assist.js' });

const M = vm.runInContext('movieModel', ctx);
const S = vm.runInContext('speakersAssist', ctx).model;
const plain = v => JSON.parse(JSON.stringify(v));

const vidAsset = { id: 'v1', kind: 'video', name: 'Int.mp4', path: 'C:/tmp/Int.mp4', duration: 20, width: 320, height: 180, audio: [{ rate: 16000, channels: 1 }], size: 1234, modified: '2026-12-28T00:00:00Z', grant: 'tok' };
const silentVid = { ...vidAsset, id: 'v2', audio: [] };
const audAsset = { id: 'a1', kind: 'audio', name: 'Mic.wav', duration: 20, size: 500, modified: '2026-12-28T00:00:00Z', grant: 'tok2' };
const vidClip = { id: 'c1', kind: 'video', track: 't1', asset: 'v1', at: 30, n: 300, src: 2, speed: 1, audioTrack: 0 };
const audClip = { id: 'c2', kind: 'audio', track: 't2', asset: 'a1', at: 0, n: 300, src: 0, speed: 1, audioTrack: 0 };

assert.equal(S.isAudioClip(vidClip, vidAsset), true);
assert.equal(S.isAudioClip(vidClip, silentVid), false);
assert.equal(S.isAudioClip({ ...vidClip, detached: true }, vidAsset), false);
assert.equal(S.isAudioClip({ ...vidClip, speed: 0 }, vidAsset), false);
assert.equal(S.isAudioClip({ ...vidClip, reverse: true }, vidAsset), false);
assert.equal(S.isAudioClip(audClip, audAsset), true);
assert.equal(S.isAudioClip(audClip, { ...audAsset, offline: true }), false);

const uuid = '11111111-2222-4333-8444-555555555555';
const req = S.buildDiarizeRequest(vidClip, vidAsset, {
  people: 2,
  overlap: false,
  pause: 0.4,
  join: 1.2,
  previous_job_id: uuid,
  words_job_id: uuid,
});
assert.equal(req.tool, 'find-speakers');
assert.deepEqual(plain(req.settings), {
  track: 0,
  overlap: false,
  people: 2,
  pause: 0.4,
  join: 1.2,
  previous_job_id: uuid,
  words_job_id: uuid,
});
assert.throws(() => S.buildDiarizeRequest(vidClip, vidAsset, { people: 7 }), /1 and 6/);
assert.throws(() => S.buildDiarizeRequest(vidClip, vidAsset, { previous_job_id: '../bad' }), /earlier speakers/);
assert.throws(() => S.buildDiarizeRequest(vidClip, vidAsset, { words_job_id: '../bad' }), /transcript/);

// Edit request helper.
const spResult = {
  analysis: 'abcdef0123456789',
  revision: 1,
  speakers: [
    { id: 'A', name: 'Maya', label: 'Maya', seconds: 8, turns: 2 },
    { id: 'B', name: null, label: 'Speaker B', seconds: 6, turns: 1 },
  ],
  turns: [
    { id: 't0001', speaker: 'A', start: 2.5, end: 5.5, check: false },
    { id: 't0002', speaker: 'B', start: 6.0, end: 11.0, check: true },
    { id: 't0003', speaker: 'A', start: 19.0, end: 20.0, check: false }, // outside clip
  ],
};
assert.deepEqual(
  plain(S.buildEditRequest(uuid, spResult, [{ change: 'confirm', turns: ['t0002'] }])),
  { id: uuid, analysis: 'abcdef0123456789', revision: 1, changes: [{ change: 'confirm', turns: ['t0002'] }] }
);
assert.throws(() => S.buildEditRequest(uuid, spResult, []), /Choose a change/);

// Colors deterministic & distinct.
assert.equal(S.speakerColor('A'), S.speakerColor('A'));
assert.notEqual(S.speakerColor('A'), S.speakerColor('B'));

// Speaker markers.
const markers = S.speakerMarkersForClip(vidClip, spResult, 30);
assert.equal(markers.length, 2);
assert.deepEqual(plain(markers), [
  { at: 45, name: 'Speaker: Maya' },
  { at: 150, name: 'Check speaker: Speaker B' },
]);

const data = M.fresh('Test', 320, 180, '30');
data.assets.push({ ...vidAsset });
data.clips.push({ ...vidClip, track: data.tracks[0].id });
const r1 = S.applySpeakerMarkersToMovie(data, 'c1', spResult, { replaceExisting: true });
assert.equal(r1.addedCount, 2);
const r2 = S.applySpeakerMarkersToMovie(data, 'c1', spResult, { replaceExisting: true });
assert.equal(r2.removedCount, 2);
assert.equal(r2.addedCount, 2);
assert.equal(data.markers.length, 2);

console.log('verify_speakers_assist: OK');
