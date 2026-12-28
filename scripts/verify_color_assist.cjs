'use strict';
const assert = require('node:assert/strict');
const colorAssist = require('../studio-ui/color-assist.js');
const M = colorAssist.model;

// trimOf handles normal, trimmed, sped-up, held-frame, and still clips.
assert.deepEqual(
  M.trimOf({ kind: 'video', src: 1.5, n: 60, speed: 1 }, { kind: 'video', duration: 10 }, 30),
  { start: 1.5, end: 3.5 }
);
assert.deepEqual(
  M.trimOf({ kind: 'video', src: 2, n: 90, speed: 2 }, { kind: 'video', duration: 5 }, 30),
  { start: 2, end: 5 }
);
assert.deepEqual(
  M.trimOf({ kind: 'video', src: 1, n: 90, speed: 0 }, { kind: 'video', duration: 10 }, 30),
  {}
);
assert.deepEqual(
  M.trimOf({ kind: 'image', src: 0, n: 90, speed: 1 }, { kind: 'image', duration: 0 }, 30),
  {}
);

// gradeOf returns null for default grades and normalizes non-defaults.
assert.equal(M.gradeOf({}), null);
assert.equal(M.gradeOf({ grade: { exposure: 0, contrast: -0, saturation: 0, temperature: 0, tint: 0, look: 'neutral' } }), null);
assert.deepEqual(
  M.gradeOf({ grade: { exposure: 0.456, look: 'warm' } }),
  { exposure: 0.46, contrast: 0, saturation: 0, temperature: 0, tint: 0, look: 'warm' }
);

// changedSliders flags only changed values and formats signs cleanly.
const delta = M.changedSliders({ exposure: 0, look: 'neutral' }, { exposure: 0.75, contrast: 0, temperature: -0.2, tint: 0, saturation: 0, look: 'cool' });
assert.equal(delta.filter(d => d.changed).map(d => d.key).join(','), 'exposure,temperature,look');
assert.equal(delta.find(d => d.key === 'exposure').text, '+0.75');
assert.equal(delta.find(d => d.key === 'temperature').text, '-0.20');
assert.equal(delta.find(d => d.key === 'look').text, 'Cool');

// referenceChoices lists other visual timeline clips first, then remaining visual library assets, excluding offline/audio.
const assets = new Map([
  ['a1', { id: 'a1', name: 'A-cam.mp4', kind: 'video', duration: 12, size: 100, modified: '10', grant: 'g1' }],
  ['a2', { id: 'a2', name: 'B-cam.mp4', kind: 'video', duration: 15, size: 200, modified: '20', grant: 'g2' }],
  ['a3', { id: 'a3', name: 'Ref.png', kind: 'image', duration: 0, size: 300, modified: '30', grant: 'g3' }],
  ['a4', { id: 'a4', name: 'Voice.wav', kind: 'audio', duration: 12, size: 400, modified: '40', grant: 'g4' }],
  ['a5', { id: 'a5', name: 'Gone.mp4', kind: 'video', offline: true, duration: 12, size: 500, modified: '50', grant: 'g5' }],
]);
const data = {
  clips: [
    { id: 'c1', kind: 'video', asset: 'a1', at: 0, n: 60, src: 0, speed: 1 },
    { id: 'c2', kind: 'video', asset: 'a2', at: 60, n: 90, src: 1, speed: 1, grade: { exposure: 0.3, look: 'warm' } },
    { id: 'c3', kind: 'audio', asset: 'a4', at: 0, n: 60, src: 0, speed: 1 },
    { id: 'c4', kind: 'video', asset: 'a5', at: 90, n: 60, src: 0, speed: 1 },
  ],
};
const refs = M.referenceChoices(data, 'c1', assets, 30);
assert.deepEqual(refs.map(r => r.key), ['clip:c2', 'asset:a3']);
assert.equal(refs[0].start, 1);
assert.equal(refs[0].end, 4);
assert.equal(refs[0].grade.exposure, 0.3);
assert.equal(refs[1].start, null);

// buildRequest builds strict schemas and rejects invalid inputs.
const autoReq = M.buildRequest('auto', data.clips[0], assets.get('a1'), 30, {
  white_balance: 'neutral', exposure: false, strength: 0.65, gray: [0.2, 0.3, 0.1, 0.1], manual: { contrast: 0.15 },
});
assert.deepEqual(autoReq, {
  tool: 'auto-color',
  media: { id: 'a1', grant: 'g1', size: 100, modified: '10' },
  settings: {
    strength: 0.65, start: 0, end: 2, white_balance: 'neutral', exposure: false,
    gray: [0.2, 0.3, 0.1, 0.1], manual: { contrast: 0.15 },
  },
});

const matchReq = M.buildRequest('match', data.clips[0], assets.get('a1'), 30, {
  parts: ['exposure', 'white_balance'], cast: 'match', strength: 0.9,
}, refs[0], assets.get('a2'));
assert.equal(matchReq.tool, 'match-color');
assert.equal(matchReq.reference.id, 'a2');
assert.equal(matchReq.settings.reference_start, 1);
assert.equal(matchReq.settings.reference_end, 4);
assert.deepEqual(matchReq.settings.reference_grade, { exposure: 0.3, contrast: 0, saturation: 0, temperature: 0, tint: 0, look: 'warm' });
assert.deepEqual(matchReq.settings.parts, ['exposure', 'white_balance']);
assert.equal(matchReq.settings.cast, 'match');

const lookReq = M.buildRequest('look', { ...data.clips[0], grade: { contrast: -0.1 } }, assets.get('a1'), 30, { strength: 0.8 }, refs[1], assets.get('a3'));
assert.equal(lookReq.tool, 'copy-look');
assert.equal(lookReq.reference.id, 'a3');
assert.equal(lookReq.settings.grade.contrast, -0.1);
assert.equal(lookReq.settings.reference_start, undefined);

assert.throws(() => M.buildRequest('auto', data.clips[2], assets.get('a4'), 30, {}));
assert.throws(() => M.buildRequest('match', data.clips[0], assets.get('a1'), 30, {}, null, null));
assert.throws(() => M.buildRequest('match', data.clips[0], assets.get('a1'), 30, { parts: [] }, refs[0], assets.get('a2')));

// sameJob differentiates reference clips and settings regardless of key ordering.
const job = {
  tool: 'match-color', subject: 'a1',
  source: { size: 100, modified: '10' },
  reference: { id: 'a2', size: 200, modified: '20' },
  asked: { cast: 'match', strength: 0.9, parts: ['exposure', 'white_balance'], start: 0, end: 2, reference_start: 1, reference_end: 4, reference_grade: { look: 'warm', tint: 0, exposure: 0.3, contrast: 0, saturation: 0, temperature: 0 } },
};
assert.equal(M.sameJob(job, 'match', assets.get('a1'), assets.get('a2'), matchReq.settings), true);
assert.equal(M.sameJob(job, 'match', assets.get('a1'), assets.get('a3'), matchReq.settings), false);
assert.equal(M.sameJob(job, 'match', assets.get('a1'), assets.get('a2'), { ...matchReq.settings, strength: 0.5 }), false);

console.log('color-assist model checks passed');
