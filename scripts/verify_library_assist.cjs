'use strict';
const assert = require('node:assert/strict');
const libraryAssist = require('../studio-ui/library-assist.js');
const M = libraryAssist.model;

assert.equal(M.KINDS.length, 4);
assert.equal(M.STATUSES.length, 5);
assert.equal(M.SORTS.length, 7);

assert.equal(M.formatBytes(0), '0 B');
assert.equal(M.formatBytes(512), '512 B');
assert.equal(M.formatBytes(2048), '2.0 KB');
assert.equal(M.formatBytes(5 * 1024 * 1024), '5.0 MB');
assert.equal(M.formatBytes(2 * 1024 * 1024 * 1024), '2.00 GB');

assert.equal(M.formatDuration(0), '');
assert.equal(M.formatDuration(12.34), '0:12.3');
assert.equal(M.formatDuration(75.5), '1:15.5');

assert.equal(M.formatResolution(1920, 1080), '1920×1080');
assert.equal(M.formatResolution(0, 0), '');

// Scan request validation
assert.throws(() => M.buildScanRequest({ folders: [], includeStudio: false }));
assert.deepEqual(
  M.buildScanRequest({ folders: [{ label: 'Media', grant: 'g1' }], includeStudio: true, threads: 4 }),
  { folders: ['g1'], include_studio: true, threads: 4 },
);
assert.throws(() => M.buildScanRequest({ folders: Array.from({ length: 17 }, (_, i) => 'g' + i) }));
assert.throws(() => M.buildScanRequest({ folders: ['g1'], threads: 99 }));

// Query request builder
const q1 = M.buildQueryRequest({ text: '  hero  ', kind: 'video', status: 'ok', tags: 'a, b, a', bin: 'Selects/Day 1', sort: 'rating', descending: true, minRating: 4 });
assert.equal(q1.sort, 'rating');
assert.equal(q1.descending, true);
assert.deepEqual(q1.query, { text: 'hero', kind: 'video', status: 'ok', bin: 'Selects/Day 1', tags: ['a', 'b'], min_rating: 4 });

const q2 = M.buildQueryRequest({ savedSearch: 'Hero Takes', text: 'ignored' });
assert.equal(q2.search, 'Hero Takes');
assert.equal(q2.query, undefined);

// Edit builders
assert.deepEqual(M.buildTagEdit(3, 'hero, broll, hero'), { do: 'tag', clips: [3], tags: ['hero', 'broll'] });
assert.deepEqual(M.buildTagEdit([3, 4], ['old'], true), { do: 'untag', clips: [3, 4], tags: ['old'] });
assert.throws(() => M.buildTagEdit([], ['hero']));
assert.throws(() => M.buildTagEdit([1], '  ,  '));

assert.deepEqual(M.buildBinEdit([2], 'Trip/Day 1'), { do: 'add_to_bin', clips: [2], bin: 'Trip/Day 1' });
assert.deepEqual(M.buildBinEdit(2, 'Trip', true), { do: 'remove_from_bin', clips: [2], bin: 'Trip' });
assert.throws(() => M.buildBinEdit([2], '   '));

assert.deepEqual(M.buildDescribeEdit([5], { rating: 4, note: 'Good' }), { do: 'describe', clips: [5], rating: 4, note: 'Good' });
assert.throws(() => M.buildDescribeEdit([5], { rating: 6 }));
assert.throws(() => M.buildDescribeEdit([5], {}));

assert.deepEqual(M.buildSaveSearchEdit('Selects', { min_rating: 4 }), { do: 'save_search', name: 'Selects', query: { min_rating: 4 } });
assert.throws(() => M.buildSaveSearchEdit(' '));
assert.deepEqual(M.buildDeleteSearchEdit('Selects'), { do: 'delete_search', name: 'Selects' });

assert.deepEqual(M.buildNotDuplicatesEdit([1, 2, 1]), { do: 'not_duplicates', clips: [1, 2] });
assert.deepEqual(M.buildNotDuplicatesEdit([1, 2], true), { do: 'maybe_duplicates', clips: [1, 2] });
assert.throws(() => M.buildNotDuplicatesEdit([1, 1]));

assert.deepEqual(M.buildRelinkEdit(7, 'abc123'), { do: 'relink', clip: 7, move_key: 'abc123' });
assert.throws(() => M.buildRelinkEdit(7, ''));
assert.deepEqual(M.buildSimpleClipEdit('accept_change', 9), { do: 'accept_change', clips: [9] });
assert.deepEqual(M.buildSimpleClipEdit('forget', [9, 10]), { do: 'forget', clips: [9, 10] });
assert.throws(() => M.buildSimpleClipEdit('delete_all', [9]));

console.log('verify_library_assist: OK');
