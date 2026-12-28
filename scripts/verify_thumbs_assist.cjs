'use strict';
const assert = require('node:assert/strict');
const thumbsAssist = require('../studio-ui/thumbs-assist.js');
const M = thumbsAssist.model;

assert.deepEqual(M.COUNTS, [4, 6, 9, 12]);
assert.equal(M.FORMATS.length, 3);
assert.equal(M.TYPEFACES.length, 4);

assert.equal(M.isVisualClip({ kind: 'video' }, { offline: false }), true);
assert.equal(M.isVisualClip({ kind: 'image' }, { offline: false }), true);
assert.equal(M.isVisualClip({ kind: 'audio' }, { offline: false }), false);
assert.equal(M.isVisualClip({ kind: 'video' }, { offline: true }), false);

// buildPickRequest
const pick = M.buildPickRequest(
  { kind: 'video' },
  { id: 'v1', kind: 'video', grant: 'tok', size: 100, modified: '1', offline: false },
  { count: 9, range: [1.25, 4.5] },
);
assert.deepEqual(pick, {
  tool: 'pick-thumbs',
  media: { id: 'v1', grant: 'tok', size: 100, modified: '1' },
  settings: { count: 9, start: 1.25, end: 4.5 },
});
assert.throws(() => M.buildPickRequest({ kind: 'audio' }, { id: 'a1', offline: false }));
assert.throws(() => M.buildPickRequest({ kind: 'video' }, { id: 'v1', offline: false }, { count: 20 }));

// buildConsentAnswer
assert.deepEqual(M.buildConsentAnswer('pic1', 'nobody'), { picture: 'pic1', answer: 'nobody' });
assert.deepEqual(
  M.buildConsentAnswer('pic1', 'approved', 'Maya, Sam', 'Channel Owner'),
  { picture: 'pic1', answer: 'approved', names: ['Maya', 'Sam'], approved_by: 'Channel Owner' },
);
assert.deepEqual(
  M.buildConsentAnswer('pic1', 'not_real', '', 'Producer'),
  { picture: 'pic1', answer: 'not_real', approved_by: 'Producer' },
);
assert.throws(() => M.buildConsentAnswer('pic1', 'approved', '', 'Owner'));
assert.throws(() => M.buildConsentAnswer('pic1', 'approved', 'Maya', ''));
assert.throws(() => M.buildConsentAnswer('', 'nobody'));

// buildDesignRequest
const des = M.buildDesignRequest(
  { kind: 'video' },
  { id: 'v1', kind: 'video', grant: 'tok', size: 100, modified: '1', offline: false },
  {
    title: 'Studio Test',
    shortTitle: 'Test',
    formats: ['youtube', 'square'],
    typeface: 'tall',
    accentColor: '#ffd400',
    pickJobId: '00000000-0000-0000-0000-000000000001',
    frameIndex: 2,
    people: [{ picture: 'pic1', answer: 'nobody' }],
  },
);
assert.equal(des.tool, 'design-thumbs');
assert.equal(des.settings.title, 'Studio Test');
assert.equal(des.settings.colors[0], '#FFD400');
assert.deepEqual(des.settings.pictures, [{ pick_job_id: '00000000-0000-0000-0000-000000000001', frame_index: 2 }]);
assert.throws(() => M.buildDesignRequest({ kind: 'video' }, { id: 'v1', offline: false }, { title: '' }));

// buildRenderRequest
const rr = M.buildRenderRequest('j1', 'full-youtube', { text: 'New', typeface: 'serif', align: 'left', capitals: true, ink: '#ffffff' });
assert.equal(rr.edits.text, 'New');
assert.equal(rr.edits.ink, '#FFFFFF');
assert.throws(() => M.buildRenderRequest('j1', 'full-youtube', { text: '   ' }));

// applyThumbStillToMovie
let placed = null;
const mockData = { assets: [], clips: [] };
const mockAsset = { id: 'img1', kind: 'image', path: 'a.png', size: 10, modified: '1' };
const mockM = { placement: (d, a, at, role, mode) => { placed = { d, a, at, role, mode }; return 'c1'; } };
assert.equal(M.applyThumbStillToMovie(mockData, mockAsset, 45, mockM), 'c1');
assert.equal(mockData.assets.length, 1);
assert.deepEqual(placed, { d: mockData, a: mockAsset, at: 45, role: null, mode: 'add' });
// Re-adding the same file reuses the existing asset record without duplicating it.
assert.equal(M.applyThumbStillToMovie(mockData, { ...mockAsset, id: 'img2' }, 60, mockM), 'c1');
assert.equal(mockData.assets.length, 1);
assert.equal(placed.a.id, 'img1');

// formatBytes
assert.equal(M.formatBytes(500), '500 B');
assert.equal(M.formatBytes(12300), '12 KB');
assert.equal(M.formatBytes(1450000), '1.45 MB');

console.log('verify_thumbs_assist: OK');
