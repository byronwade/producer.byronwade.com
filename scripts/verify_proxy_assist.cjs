'use strict';
const assert = require('node:assert/strict');
const proxyAssist = require('../studio-ui/proxy-assist.js');
const M = proxyAssist.model;

// HEIGHTS & predicates
assert.equal(M.HEIGHTS.length, 4);
assert.equal(M.isVideoAsset({ id: 'a1', kind: 'video' }), true);
assert.equal(M.isVideoAsset({ id: 'a2', kind: 'audio' }), false);
assert.equal(M.isVideoAsset(null), false);
assert.equal(M.isOfflineAsset({ id: 'a1', offline: true, held: false }), true);
assert.equal(M.isOfflineAsset({ id: 'a1', offline: true, held: true }), false);
assert.equal(M.isOfflineAsset({ id: 'a1', offline: false }), false);

// buildMakeRequest
const req = M.buildMakeRequest(
  { id: 'v1', kind: 'video', offline: false, grant: 'tok', size: 1234, modified: '99' },
  { height: 360, gpu: true },
);
assert.deepEqual(req, {
  tool: 'make-proxy',
  media: { id: 'v1', grant: 'tok', size: 1234, modified: '99' },
  settings: { height: 360, gpu: true },
});
assert.throws(() => M.buildMakeRequest({ id: 'a1', kind: 'audio', offline: false }));
assert.throws(() => M.buildMakeRequest({ id: 'v1', kind: 'video', offline: true }));
assert.throws(() => M.buildMakeRequest({ id: 'v1', kind: 'video', offline: false }, { height: 100 }));
assert.throws(() => M.buildMakeRequest({ id: 'v1', kind: 'video', offline: false }, { height: 4320 }));

// findProxyJobForAsset & proxyPlaybackOffset
const jobs = [
  { id: 'j1', tool: 'make-proxy', subject: 'v1', status: 'done', created: '2026-01-01', result: { discarded: false, source_time_at_zero: 0.5, source_sha256: 'a'.repeat(64) } },
  { id: 'j2', tool: 'make-proxy', subject: 'v1', status: 'done', created: '2026-01-02', result: { discarded: true, source_time_at_zero: 0 } },
  { id: 'j3', tool: 'make-proxy', subject: 'v2', status: 'done', created: '2026-01-03', result: { discarded: false, source_time_at_zero: -0.25 } },
];
assert.equal(M.findProxyJobForAsset(jobs, 'v1').id, 'j1');
assert.equal(M.proxyPlaybackOffset(jobs[0]), 0.5);
assert.equal(M.proxyPlaybackOffset(jobs[2]), -0.25);
assert.equal(M.proxyPlaybackOffset(null), 0);

// buildRelinkRequest attaches proxy_job_id when hash exists & skips zero-size/held
const relink = M.buildRelinkRequest(
  [
    { id: 'v1', name: 'Cam A', fileName: 'Camera A.mp4', folderHint: 'Shoot/CardA', size: 1000, duration: 5.5, offline: true, held: false },
    { id: 'v2', name: 'Cam B', fileName: 'Camera B.mp4', size: 0, offline: true, held: false },
    { id: 'v3', name: 'Cam C', fileName: 'Camera C.mp4', size: 2000, offline: true, held: true },
    { id: 'v4', name: 'Cam D', fileName: 'Camera D.mp4', size: 3000, offline: false },
  ],
  jobs,
  { folders: ['fgrant'], library: true },
);
assert.equal(relink.items.length, 1);
assert.equal(relink.items[0].id, 'v1');
assert.equal(relink.items[0].proxy_job_id, 'j1');
assert.equal(relink.items[0].folder_hint, 'Shoot/CardA');
assert.deepEqual(relink.folders, ['fgrant']);
assert.equal(relink.library, true);

// summarizeCheck & statusBadge
const ready = M.summarizeCheck({ status: 'ready', reconnected: true, edit_with: null, edit_ready: true, export_ready: true });
assert.equal(ready.label, 'Reconnected');
assert.equal(ready.warn, false);
const miss = M.summarizeCheck({ status: 'source_missing', message: 'Missing', edit_ready: true, export_ready: false });
assert.equal(miss.label, 'Original missing');
assert.equal(miss.warn, true);
assert.equal(M.statusBadge({ result: { discarded: true } }).label, 'Discarded');
assert.equal(M.statusBadge(null).label, 'None');

// formatRatio
assert.equal(M.formatRatio(100, 340, 3.4), '3.4× smaller');
assert.equal(M.formatRatio(100, 250, null), '2.5× smaller');
assert.equal(M.formatRatio(300, 200, 0.67), 'Not smaller');

console.log('verify_proxy_assist: OK');
