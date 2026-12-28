'use strict';
const assert = require('node:assert/strict');
const scopesDesk = require('../studio-ui/scopes-desk.js');
const { DEFAULTS, VALID_SCOPES, normalizePrefs, gradeMatrix, pickMovieSource, hostKind, colorRoomGrade } = scopesDesk.model;

// normalizePrefs
assert.deepEqual(normalizePrefs(null), DEFAULTS);
assert.deepEqual(normalizePrefs({ mode: 'all', range: 'limited', brightness: 1.44, width: 452.6 }), {
  mode: 'all',
  range: 'limited',
  brightness: 1.4,
  width: 453,
});
assert.deepEqual(normalizePrefs({ mode: ['parade', 'waveform', 'histogram'], range: 'bogus', brightness: 9, width: 100 }), {
  mode: DEFAULTS.mode,
  range: 'full',
  brightness: 2,
  width: 280,
});
assert.deepEqual(normalizePrefs({ mode: ['waveform', 'waveform'], brightness: 0.1, width: 9999 }), {
  mode: DEFAULTS.mode,
  range: 'full',
  brightness: 0.5,
  width: 620,
});
assert.deepEqual(normalizePrefs({ mode: VALID_SCOPES }), {
  mode: ['waveform', 'parade', 'vectorscope', 'histogram'],
  range: 'full',
  brightness: 1,
  width: 380,
});

// gradeMatrix
const fakeMatrix = v => [v.exposure, v.contrast, v.saturation, v.temperature, v.tint, v.look];
assert.equal(gradeMatrix(null, fakeMatrix), null);
assert.equal(gradeMatrix({ exposure: 0, contrast: 0, saturation: 0, temperature: 0, tint: 0, look: 'neutral' }, fakeMatrix), null);
assert.deepEqual(gradeMatrix({ exposure: 0.5 }, fakeMatrix), [0.5, 0, 0, 0, 0, 'neutral']);
assert.deepEqual(gradeMatrix({ look: 'warm' }, fakeMatrix), [0, 0, 0, 0, 0, 'warm']);
assert.equal(gradeMatrix({ exposure: 0.5 }, null), null);

// pickMovieSource
const elA = { tag: 'A' }, elB = { tag: 'B' }, elPreview = { tag: 'P' };
const pool = new Map([
  ['v1', { content: elA, offline: false }],
  ['v2', { content: elB, offline: false }],
  ['off', { content: { tag: 'OFF' }, offline: true }],
]);
const clips = [
  { id: 'v1', kind: 'video', name: 'A', grade: { exposure: 0.4 } },
  { id: 't1', kind: 'title', text: 'Title' },
  { id: 'v2', kind: 'video', name: 'B', grade: { contrast: 0.2 } },
  { id: 'off', kind: 'video', name: 'Missing' },
];

// 1. Preview wins over timeline clips
const pSrc = pickMovieSource({
  preview: { player: elPreview, still: true },
  selectedId: 'v1',
  visibleClips: clips,
  poolMap: pool,
  matrixFn: fakeMatrix,
});
assert.equal(pSrc.element, elPreview);
assert.equal(pSrc.grade, null);
assert.equal(pSrc.live, false);
assert.equal(pSrc.label, 'Output frame');

const pVideo = pickMovieSource({
  preview: { player: elPreview, still: false },
  visibleClips: clips,
  poolMap: pool,
  matrixFn: fakeMatrix,
});
assert.equal(pVideo.label, 'Preview');

// 2. Selected visual media clip beats topmost
const sel = pickMovieSource({
  selectedId: 'v1',
  visibleClips: clips,
  poolMap: pool,
  matrixFn: fakeMatrix,
  labelOf: c => c.name,
});
assert.equal(sel.element, elA);
assert.deepEqual(sel.grade, [0.4, 0, 0, 0, 0, 'neutral']);
assert.equal(sel.label, 'A');

// 3. gradePreview overrides selected clip's committed grade
const gp = pickMovieSource({
  selectedId: 'v1',
  visibleClips: clips,
  poolMap: pool,
  gradePreview: { clip: 'v1', grade: { exposure: 1.2, look: 'cool' } },
  matrixFn: fakeMatrix,
  labelOf: c => c.name,
});
assert.equal(gp.element, elA);
assert.deepEqual(gp.grade, [1.2, 0, 0, 0, 0, 'cool']);
assert.equal(gp.label, 'A · Preview');

// 4. Falls back to topmost non-offline visual clip when nothing selected
const top = pickMovieSource({
  selectedId: 't1',
  visibleClips: clips,
  poolMap: pool,
  matrixFn: fakeMatrix,
  labelOf: c => c.name,
});
assert.equal(top.element, elB);
assert.deepEqual(top.grade, [0, 0.2, 0, 0, 0, 'neutral']);
assert.equal(top.label, 'B');

// 5. Solid clip fallback when only solid clips visible
const solid = pickMovieSource({
  visibleClips: [{ id: 's1', kind: 'solid', name: 'Backdrop', color: '#336699', opacity: 0.7 }],
  poolMap: new Map(),
  background: '#111111',
  matrixFn: fakeMatrix,
  labelOf: c => c.name,
});
assert.deepEqual(solid, {
  solid: '#336699',
  background: '#111111',
  opacity: 0.7,
  grade: null,
  live: false,
  label: 'Backdrop',
});

// 6. Empty fallback
assert.deepEqual(pickMovieSource({ visibleClips: [], poolMap: new Map(), matrixFn: fakeMatrix }), {
  element: null,
  grade: null,
  live: false,
  label: '',
});

// hostKind
assert.equal(hostKind('edit', true, false, false), 'movie');
assert.equal(hostKind('edit', false, false, false), 'panel');
assert.equal(hostKind('color', false, false, false), 'color');
assert.equal(hostKind('inputs', false, false, false), 'panel');
assert.equal(hostKind('live', false, false, false), 'panel');
assert.equal(hostKind('design', false, false, false), 'panel');
assert.equal(hostKind('audio', false, false, false), 'none');
assert.equal(hostKind('deliver', false, false, false), 'none');
assert.equal(hostKind('plugins', false, false, false), 'none');
assert.equal(hostKind('color', false, false, true), 'none');
assert.equal(hostKind('edit', true, true, false), 'none');
assert.equal(hostKind('edit', true, false, true), 'none');

// colorRoomGrade: never double-apply matrix on live OBS Program feed
const sampleMatrix = [1.2, 0, 0, 0, 0];
assert.equal(colorRoomGrade(true, sampleMatrix), null);
assert.equal(colorRoomGrade(true, null), null);
assert.deepEqual(colorRoomGrade(false, sampleMatrix), sampleMatrix);
assert.equal(colorRoomGrade(false, null), null);

console.log('scopes-desk model checks passed');
