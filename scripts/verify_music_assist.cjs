'use strict';
const assert = require('node:assert/strict');
const musicAssist = require('../studio-ui/music-assist.js');
const M = musicAssist.model;

assert.equal(M.SNAP_MODES.length, 3);
assert.equal(M.isAudioClip({ kind: 'audio', speed: 1 }, { offline: false }), true);
assert.equal(M.isAudioClip({ kind: 'video', speed: 1 }, { offline: false, audio: [{ channels: 2 }] }), true);
assert.equal(M.isAudioClip({ kind: 'video', speed: 1 }, { offline: false, audio: [] }), false);
assert.equal(M.isAudioClip({ kind: 'audio', speed: 0 }, { offline: false }), false);
assert.equal(M.isAudioClip({ kind: 'audio', speed: 1, reverse: true }, { offline: false }), false);

// extractPictureCuts & extractDialogueRanges
const data = {
  rate: '30',
  assets: [
    { id: 'a1', kind: 'video', duration: 4, offline: false },
    { id: 'a2', kind: 'video', duration: 4, offline: false },
    { id: 'a3', kind: 'video', duration: 4, offline: false },
    { id: 'm1', kind: 'audio', duration: 24, offline: false },
  ],
  tracks: [
    { id: 'v1', role: 'picture' },
    { id: 'd1', role: 'dialogue', mute: false },
  ],
  clips: [
    { id: 'c1', track: 'v1', kind: 'video', asset: 'a1', name: 'S1', at: 0, n: 63, src: 0, speed: 1 },
    { id: 'c2', track: 'v1', kind: 'video', asset: 'a2', name: 'S2', at: 63, n: 84, src: 0.4, speed: 1 },
    { id: 'c3', track: 'v1', kind: 'video', asset: 'a3', name: 'S3', at: 147, n: 78, src: 0.4, speed: 1 },
    { id: 'dl1', track: 'd1', kind: 'audio', at: 135, n: 30 },
    { id: 'dl2', track: 'd1', kind: 'audio', at: 155, n: 30 },
  ],
  markers: [],
};
const cuts = M.extractPictureCuts(data, 'v1', 30);
assert.equal(cuts.length, 2);
assert.equal(cuts[0].frame, 63);
assert.equal(cuts[1].frame, 147);
const dlg = M.extractDialogueRanges(data, 30);
assert.deepEqual(dlg, [{ start: 4.5, end: 6.166667 }]);

// buildRetimeRequest / buildLengthsRequest / buildAlignRequest
const rReq = M.buildRetimeRequest(
  { kind: 'audio', speed: 1 },
  { id: 'm1', grant: 'g1', size: 100, modified: '1', offline: false },
  { seconds: 16, beatsJobId: '00000000-0000-0000-0000-000000000001', wholePhrasesOnly: true, maxSpeedPercent: 0.5, crossfadeMs: 60 },
);
assert.equal(rReq.tool, 'retime-music');
assert.equal(rReq.settings.seconds, 16);
assert.equal(rReq.settings.whole_phrases_only, true);
assert.throws(() => M.buildRetimeRequest({ kind: 'audio' }, { id: 'm1', offline: false }, { seconds: 2 }));

const lReq = M.buildLengthsRequest({ kind: 'audio' }, { id: 'm1', grant: 'g1', offline: false }, { beatsJobId: 'b1' });
assert.equal(lReq.beats_job_id, 'b1');

const aReq = M.buildAlignRequest(cuts, { at: 0, src: 0, kind: 'audio' }, { id: 'm1', grant: 'g1', offline: false }, {
  beatsJobId: 'b1', fps: '30', fpsNum: 30, protectedRanges: dlg, lockedIds: new Set([cuts[1].id]),
});
assert.equal(aReq.cuts[1].locked, true);
assert.equal(aReq.protected.length, 1);

// applyAlignedCuts (mock movieModel) preserves shallow undo snapshots like movie-model.js:draft()
const mockM = {
  rate: r => Number(r),
  fitsMedia: (c, a, fps) => (c.src || 0) + (c.n * (c.speed || 1)) / fps <= a.duration + 0.05,
  uid: () => 'id-' + Math.random().toString(16).slice(2, 10),
};
const snapClips = data.clips.slice();
const draftData = { ...data, clips: data.clips.slice(), assets: data.assets.slice(), markers: data.markers.slice() };
const res = M.applyAlignedCuts(draftData, [
  { id: cuts[0].id, moved: true, after: 2.0 },
  { id: cuts[1].id, moved: false, after: 4.9 },
], 'v1', mockM);
assert.deepEqual(res, { applied: 1, skipped: 0 });
assert.equal(draftData.clips[0].n, 60);
assert.equal(draftData.clips[1].at, 60);
assert.equal(draftData.clips[1].n, 87);
assert.equal(snapClips[0].n, 63);
assert.equal(snapClips[1].at, 63);
assert.equal(snapClips[1].n, 84);
assert.notEqual(draftData.clips[0], snapClips[0]);
assert.notEqual(draftData.clips[1], snapClips[1]);

// applyAlignedCuts skips edits lacking handle
const badRes = M.applyAlignedCuts(draftData, [{ id: cuts[0].id, moved: true, after: 0.5 }], 'v1', mockM);
assert.equal(badRes.skipped, 1);

// applyRetimedMusic registers asset without duplication and preserves shallow undo snapshots
const musicClip = { id: 'mc1', track: 'm', kind: 'audio', asset: 'm1', at: 0, n: 720, src: 0 };
draftData.clips.push(musicClip);
const retDraft = { ...draftData, clips: draftData.clips.slice(), assets: draftData.assets.slice(), markers: draftData.markers.slice() };
const newA = { id: 'ret1', kind: 'audio', path: 'retimed.wav', size: 1000, modified: '2', duration: 16 };
M.applyRetimedMusic(retDraft, 'mc1', newA, true, [0.0, 0.5, 1.0], mockM);
assert.equal(retDraft.clips.at(-1).asset, 'ret1');
assert.equal(retDraft.clips.at(-1).n, 480);
assert.equal(retDraft.markers.length, 3);
assert.equal(musicClip.asset, 'm1');
assert.equal(musicClip.n, 720);
assert.notEqual(retDraft.clips.at(-1), musicClip);
const assetsBefore = retDraft.assets.length;
M.applyRetimedMusic(retDraft, 'mc1', { ...newA, id: 'ret2' }, false, [], mockM);
assert.equal(retDraft.assets.length, assetsBefore);

console.log('verify_music_assist: OK');
