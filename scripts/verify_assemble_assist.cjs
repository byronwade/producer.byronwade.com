'use strict';
const assert = require('node:assert/strict');
const assembleAssist = require('../studio-ui/assemble-assist.js');
const M = assembleAssist.model;

assert.equal(M.PRESETS.length, 5);

// parseScriptBeats
const beats = M.parseScriptBeats('Hello everyone.\nSHOT: Wide desk\nALICE: Welcome back!\n');
assert.deepEqual(beats, [
  { id: 'beat-1', kind: 'spoken', text: 'Hello everyone.' },
  { id: 'beat-2', kind: 'picture', text: 'Wide desk' },
  { id: 'beat-3', kind: 'spoken', speaker: 'ALICE', text: 'Welcome back!' },
]);

// parseTurnsText
assert.deepEqual(M.parseTurnsText('Alice: 0.0-4.5\nBob, 4.5, 9.0'), [
  { speaker: 'Alice', start: 0, end: 4.5 },
  { speaker: 'Bob', start: 4.5, end: 9 },
]);
assert.throws(() => M.parseTurnsText('bad turn'));
assert.throws(() => M.parseTurnsText('Alice: 5.0-2.0'));

// extractCaptionWords
const srcMovie = {
  format: 'producer.movie/1',
  title: 'Demo',
  width: 1280,
  height: 720,
  rate: '30',
  assets: [
    { id: 'a1', name: 'TakeA.mp4', kind: 'video', path: 'C:\\Secret\\TakeA.mp4', grant: 'g1', size: 100, modified: '1', duration: 12, width: 1280, height: 720, audio: [{ index: 0 }] },
    { id: 'a2', name: 'TakeB.mp4', kind: 'video', path: 'C:\\Secret\\TakeB.mp4', grant: 'g2', size: 100, modified: '1', duration: 12, width: 1280, height: 720, audio: [{ index: 0 }] },
  ],
  tracks: [{ id: 'v1', name: 'Picture', role: 'picture' }],
  clips: [
    { id: 'c1', track: 'v1', asset: 'a1', kind: 'video', at: 0, n: 360, src: 0 },
    { id: 't1', track: 'v1', kind: 'caption', text: 'One time we built it', at: 0, n: 90 },
  ],
};
const words = M.extractCaptionWords(srcMovie, srcMovie.clips[0]);
assert.equal(words.length, 5);
assert.equal(words[0].text, 'One');
assert.ok(words[4].end > words[0].start);

// buildAssembleRequest strips raw paths in all presets
const scReq = M.buildAssembleRequest('script-assembly', srcMovie, { scriptText: 'One time we built it' });
assert.equal(scReq.takes[0].media.path, undefined);
assert.equal(scReq.takes[0].media.grant, 'g1');
assert.equal(scReq.takes[0].words.length, 5);

const mcReq = M.buildAssembleRequest('multicam', srcMovie, {
  cameras: [
    { assetId: 'a1', id: 'Cam 1', speakers: ['Alice'] },
    { assetId: 'a2', id: 'Cam 2', speakers: ['Bob'] },
  ],
  turnsText: 'Alice: 0.0-6.0\nBob: 6.0-12.0',
});
assert.equal(mcReq.cameras.length, 2);
assert.equal(mcReq.cameras[0].media.path, undefined);
assert.equal(mcReq.audio_media.path, undefined);
assert.equal(mcReq.turns.length, 2);

const socReq = M.buildAssembleRequest('social', srcMovie, { recordingAssetId: 'a1', targets: [15], shapes: ['vertical'] });
assert.equal(socReq.recording.media.path, undefined);
assert.equal(socReq.takes, undefined);
assert.deepEqual(socReq.options.shapes, ['vertical']);

// buildMovieFromAssembly produces valid producer.movie/1 with exact markers schema
const built = M.buildMovieFromAssembly(srcMovie, {
  preset: 'multicam',
  timeline: {
    fps: [30, 1],
    frames: 300,
    duration: 10,
    clips: [
      { id: 'V1-1', track: 'V1', asset_id: 'a1', camera: 'Cam 1', at_frame: 0, frames: 150, in: 0, out: 5, speed: 1 },
      { id: 'V1-2', track: 'V1', asset_id: 'a2', camera: 'Cam 2', at_frame: 150, frames: 150, in: 5, out: 10, speed: 1 },
      { id: 'A1-1', track: 'A1', asset_id: 'a1', at_frame: 0, frames: 300, in: 0, out: 10, speed: 1 },
    ],
    gaps: [{ at_frame: 150, frames: 15, reason: 'Missing line' }],
  },
}, { title: 'Rough Multicam', size: [1080, 1920] });
assert.equal(built.format, 'producer.movie/1');
assert.equal(built.width, 1080);
assert.equal(built.height, 1920);
assert.equal(built.rate, '30');
assert.equal(built.tracks.length, 2);
assert.equal(built.clips.length, 3);
assert.equal(built.markers[0].at, 150);
assert.equal(built.markers[0].name, 'Missing line');

console.log('verify_assemble_assist: OK');
