'use strict';
const assert = require('node:assert/strict');
const interchangeAssist = require('../studio-ui/interchange-assist.js');
const M = interchangeAssist.model;

assert.equal(M.FORMATS.length, 4);
assert.deepEqual(M.FORMATS.map(f => f[0]), ['otio', 'fcpxml', 'fcp7', 'edl']);
assert.equal(M.EDL_RATES.length, 10);
assert.equal(M.DROP_RATES.has('30000/1001'), true);
assert.equal(M.DROP_RATES.has('30'), false);

// sanitizeMovieForExport strips transient path/thumb/peaks/url/poster while keeping grant
const movie = {
  format: 'producer.movie/1',
  title: 'Cut',
  width: 1280,
  height: 720,
  rate: '30000/1001',
  assets: [{
    id: 'a1',
    name: 'clip.mp4',
    path: 'C:\\Secret\\clip.mp4',
    thumb: 'blob:1',
    peaks: [1, 2],
    url: 'http://x',
    poster: 'p',
    grant: 'sealed-grant',
    size: 123,
    modified: '456',
  }],
  tracks: [],
  clips: [],
};
const req = M.buildExportRequest(movie, { format: 'fcp7', dropFrame: true, startTimecode: '01:00:00;00', verify: true });
assert.equal(req.format, 'fcp7');
assert.equal(req.drop_frame, true);
assert.equal(req.start_timecode, '01:00:00;00');
assert.equal(req.verify, true);
assert.equal(req.movie.assets[0].grant, 'sealed-grant');
for (const k of ['path', 'thumb', 'peaks', 'url', 'poster']) {
  assert.equal(k in req.movie.assets[0], false, k);
}
assert.throws(() => M.buildExportRequest(movie, { format: 'aaf' }));
assert.throws(() => M.buildExportRequest({ format: 'bad' }, { format: 'otio' }));

// buildImportRequest requires rate for EDL
assert.throws(() => M.buildImportRequest({ ext: 'edl', grant: 'g1' }, {}));
const edlReq = M.buildImportRequest({ ext: 'edl', grant: 'g1' }, { rate: '29.97', searchTakes: true, searchFolderGrant: 'fg1' });
assert.equal(edlReq.rate, 29.97);
assert.equal(edlReq.search_takes, true);
assert.equal(edlReq.search_folder, 'fg1');
const otioReq = M.buildImportRequest({ ext: 'otio', grant: 'g2' }, {});
assert.equal(otioReq.timeline_grant, 'g2');
assert.equal(otioReq.rate, undefined);

// buildConvertRequest
const cvt = M.buildConvertRequest({ ext: 'edl', grant: 'g1' }, 'fcpxml', { rate: 30 });
assert.equal(cvt.format, 'fcpxml');
assert.equal(cvt.rate, 30);
assert.equal(cvt.verify, true);
assert.throws(() => M.buildConvertRequest({ ext: 'otio', grant: 'g1' }, 'aaf', {}));

// summarizeCounts & filterReport
assert.deepEqual(M.summarizeCounts({ kept: 3, dropped: 2 }), { kept: 3, simplified: 0, dropped: 2, note: 0 });
const sample = [{ action: 'kept', what: 'a' }, { action: 'dropped', what: 'b' }, { action: 'dropped', what: 'c' }];
assert.equal(M.filterReport(sample, '').length, 3);
assert.equal(M.filterReport(sample, 'dropped').length, 2);
assert.equal(M.filterReport(sample, 'simplified').length, 0);

// formatBytes & formatStep
assert.equal(M.formatBytes(512), '512 B');
assert.equal(M.formatBytes(2450), '2 KB');
assert.equal(M.formatBytes(3400000), '3.40 MB');
assert.equal(M.formatStep('read'), 'Read');
assert.equal(M.formatStep('write'), 'Write');
assert.equal(M.formatStep('studio'), 'Studio');

console.log('verify_interchange_assist: OK');
