'use strict';
const assert = require('node:assert/strict');
const notesAssist = require('../studio-ui/notes-assist.js');
const M = notesAssist.model;

assert.equal(M.FORMATS.length, 5);

const movie = {
  format: 'producer.movie/1',
  title: 'Notes Demo',
  width: 640,
  height: 360,
  rate: '30',
  assets: [
    { id: 'a1', name: 'ShotA.mp4', kind: 'video', path: 'C:\\Secret\\ShotA.mp4', grant: 'g1', duration: 6, audio: [{ index: 0 }] },
  ],
  tracks: [{ id: 'v1', name: 'Picture', role: 'picture' }],
  clips: [
    { id: 'c1', track: 'v1', asset: 'a1', kind: 'video', at: 0, n: 180, src: 0 },
    { id: 'cap1', track: 'v1', kind: 'caption', text: 'Hello brave world', at: 30, n: 60 },
  ],
  markers: [],
};

// sanitizeMovieForNotes strips path and grant without mutating original
const clean = M.sanitizeMovieForNotes(movie);
assert.equal(clean.assets[0].path, undefined);
assert.equal(clean.assets[0].grant, undefined);
assert.equal(movie.assets[0].path, 'C:\\Secret\\ShotA.mp4');
assert.equal(movie.assets[0].grant, 'g1');

// extractMovieWords
const words = M.extractMovieWords(movie);
assert.equal(words.length, 3);
assert.equal(words[0].text, 'Hello');
assert.ok(words[0].start >= 0.99 && words[2].end <= 3.01);

// buildReviewRequest
const rReq = M.buildReviewRequest(movie, { notes: '0:01-0:02 cut this', format: 'text', startTimecode: '01:00:00:00', answers: { '3': 'yes' } });
assert.equal(rReq.format, 'text');
assert.equal(rReq.start_timecode, '01:00:00:00');
assert.equal(rReq.movie.assets[0].path, undefined);
assert.equal(rReq.movie.assets[0].grant, undefined);
assert.deepEqual(rReq.answers, { '3': 'yes' });
assert.equal(rReq.words.length, 3);
assert.throws(() => M.buildReviewRequest(movie, { notes: '   ' }));

// buildApplyRequest rejects approve: 'all' and ['all']
assert.throws(() => M.buildApplyRequest('sid-1', { approve: 'all' }));
assert.throws(() => M.buildApplyRequest('sid-1', { approve: ['all'] }));
assert.throws(() => M.buildApplyRequest('sid-1', { approve: ['1', 'ALL'] }));
const aReq = M.buildApplyRequest('sid-1', { approve: ['1'], currentMovie: movie });
assert.deepEqual(aReq.approve, ['1']);
assert.equal(aReq.current_movie.assets[0].path, undefined);
assert.equal(aReq.current_movie.assets[0].grant, undefined);
const uReq = M.buildApplyRequest('sid-1', { undo: 'all' });
assert.equal(uReq.undo, 'all');

// mergeAppliedMovie keeps local assets verbatim while adopting edited tracks/clips/markers
const merged = M.mergeAppliedMovie(movie, {
  ...clean,
  clips: [{ id: 'c1', track: 'v1', asset: 'a1', kind: 'video', at: 0, n: 150, src: 0 }],
  markers: [{ id: 'm1', at: 30, name: 'Cut' }],
});
assert.equal(merged.assets[0].path, 'C:\\Secret\\ShotA.mp4');
assert.equal(merged.assets[0].grant, 'g1');
assert.equal(merged.clips.length, 1);
assert.equal(merged.clips[0].n, 150);
assert.equal(merged.markers[0].name, 'Cut');

console.log('verify_notes_assist: OK');
