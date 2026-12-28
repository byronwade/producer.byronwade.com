'use strict';
const assert = require('node:assert/strict');
const masterAssist = require('../studio-ui/master-assist.js');
const M = masterAssist.model;

assert.equal(M.FORMATS.length, 7);
assert.equal(M.TARGET_COLORS.length, 7);
assert.equal(M.SOURCE_COLORS.length, 10);
assert.equal(M.REVIEW_HEIGHTS.length, 4);

// isVideoClip
assert.equal(M.isVideoClip({ kind: 'video' }, { kind: 'video', offline: false }), true);
assert.equal(M.isVideoClip({ kind: 'video' }, { kind: 'video', offline: true }), false);
assert.equal(M.isVideoClip({ kind: 'audio' }, { kind: 'audio', offline: false }), false);
assert.equal(M.isVideoClip({ kind: 'image' }, { kind: 'image', offline: false }), false);

// sanitizeName
assert.equal(M.sanitizeName('Final Cut 01!'), 'Final_Cut_01');
assert.equal(M.sanitizeName('CON'), 'master');
assert.equal(M.sanitizeName('lpt1'), 'master');
assert.equal(M.sanitizeName(''), 'master');

// buildInspectSettings
const insp = M.buildInspectSettings({ source_color: 'bt709', sdr_white: '203', hlg_peak: '1000' });
assert.deepEqual(insp, { source_color: 'bt709', sdr_white: 203, hlg_peak: 1000 });
assert.equal(M.buildInspectSettings({ source_color: 'invalid', sdr_white: '9999' }).source_color, undefined);
assert.equal(M.buildInspectSettings({ sdr_white: '9999' }).sdr_white, 480);

// buildMasterSettings omits quality for ProRes/DNxHR, includes for HEVC/AV1, never emits audio.files
const pr = M.buildMasterSettings({ format: 'prores-422', color: 'bt709', name: 'reel 01', quality: 18, max_nits: 1000, audio_lufs: '-16' });
assert.equal(pr.format, 'prores-422');
assert.equal(pr.color, 'bt709');
assert.equal(pr.name, 'reel_01');
assert.equal(pr.quality, undefined);
assert.equal(pr.max_nits, undefined);
assert.deepEqual(pr.audio, { target_lufs: -16 });
assert.equal(pr.audio.files, undefined);

const hv = M.buildMasterSettings({ format: 'hevc', color: 'bt2020-pq', quality: 20, max_nits: 1200, audio_lufs: 'off' });
assert.equal(hv.quality, 20);
assert.equal(hv.max_nits, 1200);
assert.equal(hv.audio, undefined);

// buildReviewSettings validates watermark
const rev = M.buildReviewSettings({ watermark: '  STUDIO PREVIEW  ', timecode: true, height: '540', opacity: '0.45' });
assert.deepEqual(rev, { timecode: true, watermark: 'STUDIO PREVIEW', height: 540, opacity: 0.45 });
assert.throws(() => M.buildReviewSettings({ watermark: 'x'.repeat(81) }));
assert.throws(() => M.buildReviewSettings({ watermark: 'line1\nline2' }));

// histogramBars returns 64 normalized values 0..=100
const hist = Array.from({ length: 64 }, (_, i) => i);
const bars = M.histogramBars({ histogram: { percent: hist } });
assert.equal(bars.length, 64);
assert.equal(bars[0], 0);
assert.equal(bars[63], 100);
assert.deepEqual(M.histogramBars({}), []);

console.log('verify_master_assist: OK');
