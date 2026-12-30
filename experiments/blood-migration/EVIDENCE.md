# Tested evidence and limitations

Audit host: Linux x86_64, Node v24.24.0, system FFmpeg 7.1.6 (not used by probe). The host does not have clang, lld or rustc, and is not Windows. No GPU render or device capture was attempted. No API calls to paid AI providers, no secrets, no production execution.

## Provenance

Official Linux x64 release archives were downloaded from the upstream release and SHA-256 matched the published release digests before running. The Windows archive digests were recorded from release metadata only; the archives were not downloaded or executed.

| Release archive | SHA-256 | Verification |
|---|---|---|
| Blood 0.0.23 Linux x64 | 22bc7b4896607dfc0d69dab91db54416b94367b81646e77d12054f682866ec9a | verified locally |
| Blood 0.0.27 Linux x64 | cf8ed8424b7a6bf28425c3464ba9f4d4c005bd0a3c424a14df612ece0e28878a | verified locally |
| Blood 0.0.23 Windows x64 | 5db3eb5c56217271f373b0000e5e6f8943a2eb22bf043af9d9da8aa95a2869dc | published only |
| Blood 0.0.27 Windows x64 | 38552892462cdf22eb3e1cf50a91ad9946105e298c2b87b2864ae0acc6eb0051 | published only |

Compiler identity: `blood 0.0.23 (#304e45c1, store vintage #ce5d0f30)`; `blood 0.0.27 (#b574eb11, store vintage #b6a0044a)`. Bloodshot's pinned Blood and latest Blood were tested separately; this is not a Bloodshot upgrade test.

Existing Producer oracle: exact file bytes fetched from `studio-ui/movie-model.js` at baseline f495d20358afb5932d0b99fc859e5fc99f13b215; git blob `76c9c6b398bbf8fdbc39bf7ab98f45c6f916739b`, SHA-256 `6d348799cbb7980f8a3a3be0e506bf048897e8bc388359a8d798f38066cfedf4`. The oracle was loaded via Node, not a hand-written approximation. The generator reports the hash so users can detect baseline drift.

Experiment source hashes:
- main.blood: 9b79ce3663c205f7130cc37553e55a96c5ea968d6876239d72a744ac62e5d5c5
- generate-parity.cjs: 067533249bf363b00642080b82fc07e33778000ac978b2e8614908954432fec2
- package.blood: f0d184485a00d12485455c561b8f891e8f78c06f7d71f3b62ea3d062a4868ae1

## Results (executed, not estimated)

| Check | 0.0.23 | 0.0.27 |
|---|---|---|
| Official release compiler version | PASS | PASS |
| blood check | PASS | PASS |
| blood test --engine vm, final source | PASS 145/145 | PASS 145/145 |
| Native test and run | BLOCKED: clang missing | NOT RUN: same host limitation |
| Windows target IR/native | BLOCKED: compiler identity required clang for attempted cross-target IR | NOT RUN |
| Windows executable, GPU render, real app | NOT RUN | NOT RUN |

Both final VM test runs returned exit 0:
```text
ok listed=0 picked=145 executed=145 passed=145 failed=0 skipped=0 refused=0
```

The generator produced 144 cases: 6 frame rates (24, 25, 30000/1001, 60, 60000/1001, 120), 2 directions, 4 speeds (0, 0.5, 1, 2), 3 interior cuts. Each checks left/right position and duration, source inpoints, sampled endpoint source times, and preserved total duration. Comparison tolerance for seconds is absolute 1e-9. A separate test rejects stale revision, locked track, edge cuts and zero fps through a proposed guard. The guard is not a test of Producer's transport permission logic.

The native test lane explicitly refused missing Clang. Native run and the attempted Windows cross-target IR path failed before executable generation due to the missing compiler. Attempted apt installation failed on access to the dpkg lock; no privilege bypass. No native binary is delivered. VM tests actually execute Blood, not a JS emulation of Blood. The smoke main itself was compiler-checked but native run was blocked.

## Limits of the claim

Single constant-speed clip only, synthetic fixture values, valid finite rates, bounded record frames. No parsing, effects/keyframes, linked tracks, ripple edits, transitions, handles, audio resampling, timecode, persistence, concurrency, malformed external input, fuzz campaign, rendering, interactive UI or production mutation. The experiment intentionally does not accept untrusted input. No native ABI or FFmpeg/OBS integration demonstrated. Tests cover the specified samples, not exhaustive equivalence. Neither performance nor memory improvement is measured; any proposed threshold in the plan is an acceptance target, not a result.
