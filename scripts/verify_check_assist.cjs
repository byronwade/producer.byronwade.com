'use strict';
const assert = require('node:assert/strict');
const checkAssist = require('../studio-ui/check-assist.js');
const M = checkAssist.model;

assert.equal(M.PROFILES.length, 8);
assert.equal(M.STORY_CHECKS.length, 6);

// parseBriefInput: empty, plain text, JSON, and forbidden keys
assert.equal(M.parseBriefInput('   \n  '), null);
assert.deepEqual(
  M.parseBriefInput('SCENE: INT. CAFE\nTITLE: Paris, 1943\nSHOT: Wide street\nNAME: Paris\nHello there.\n'),
  {
    scenes: [{ number: '1', heading: 'INT. CAFE' }],
    lines: ['Hello there.'],
    titles: ['Paris, 1943'],
    shots: [{ number: '1', description: 'Wide street', required: true }],
    names_to_spell: ['Paris'],
  },
);
assert.deepEqual(M.parseBriefInput('{"titles":["Paris, 1943"]}'), { titles: ['Paris, 1943'] });
assert.throws(() => M.parseBriefInput('{bad json'));
assert.throws(() => M.parseBriefInput('{"shots":[{"id":"1","files":["C:/x.mp4"]}]}'));
assert.throws(() => M.parseBriefInput('{"shots":[{"id":"1","reference":"C:/x.png"}]}'));

// sanitizeMovieForCheck strips raw asset paths while keeping grants and metadata
const movie = {
  format: 'producer.movie/1',
  assets: [{ id: 'a1', path: 'C:\\Secret\\ShotA.mp4', grant: 'g1', size: 100 }],
  tracks: [],
  clips: [],
};
const clean = M.sanitizeMovieForCheck(movie);
assert.equal(clean.assets[0].path, undefined);
assert.equal(clean.assets[0].grant, 'g1');
assert.equal(movie.assets[0].path, 'C:\\Secret\\ShotA.mp4');

// buildFrameRequest
const fReq = M.buildFrameRequest(movie, { playhead: 15.4, profile: 'prores', previewPng: 'data:image/png;base64,AAAA' });
assert.equal(fReq.playhead, 15);
assert.equal(fReq.profile, 'prores');
assert.equal(fReq.preview_png, 'data:image/png;base64,AAAA');
assert.equal(fReq.movie.assets[0].path, undefined);

const fNoPng = M.buildFrameRequest(movie, { playhead: 0, profile: 'unknown', previewPng: 'http://evil.example/a.png' });
assert.equal(fNoPng.profile, 'web');
assert.equal(fNoPng.preview_png, undefined);

// buildStoryRequest
const sReq = M.buildStoryRequest(movie, { checks: ['repeated_shots', 'bogus', 'titles'], brief: 'TITLE: Paris, 1943' });
assert.deepEqual(sReq.checks, ['repeated_shots', 'titles']);
assert.deepEqual(sReq.script, { titles: ['Paris, 1943'] });
assert.throws(() => M.buildStoryRequest(movie, { checks: [] }));
assert.throws(() => M.buildStoryRequest(movie, { brief: '{"shots":[{"files":["x"]}]}' }));

console.log('verify_check_assist: OK');
