# Frontier 07: Cryptographic provenance (C2PA 2.2), updates, and supply-chain security

**Maturity:** Design

Domain monograph supporting the [2026 recursive technology frontier synthesis](../recursive-technology-frontier-2026.md).
Subordinate to [LICENSE](../../../LICENSE), [CONTRIBUTING.md](../../../CONTRIBUTING.md),
[THIRD_PARTY_NOTICES.md](../../../THIRD_PARTY_NOTICES.md), and [research/RECORDS.md](../../../research/RECORDS.md).
Labels: **[local]**, **[literature]**, **[external]**, **[modeled]**.

## 1. Existing security/provenance assets and verified gaps

**[local]** Producer already contains remarkably strong — but disconnected — cryptographic
implementations alongside several concrete security gaps in `studio-app`:

### A. Provenance & consent (`crates/media-trust`, experimental offline-only)

- Real **`c2pa = "0.90"`** (`rust_native_crypto`, `file_io`, no HTTP) + `x509-parser`
  (`Cargo.toml:10-18`, `src/credentials.rs:1-638`): reads/scans damaged JUMBF manifests,
  detects remote manifests without fetching, walks ingredient chains, extracts IPTC AI source
  types, and signs ES256/ES384/ES512/Ed25519/PS256 PKCS#8 keys with `c2pa.actions.v2` +
  `cawg.metadata`.
- Real **SHA-256 hash-chained consent ledger** (`src/ledger.rs:1-219`,
  `src/permissions.rs:1-711`): append-only, file-locked, clock-rollback guard, up to `100 MB`
  content-addressed evidence files, CSV formula-injection escaping, `reseal` invalidation.
- **Gaps [local]:** Disconnected from `studio-app`/`media-deliver`; **no RFC 3161 TSA
  timestamping**, **no OCSP/CRL trust-list revocation**, rejects password-protected PKCS#8
  keys, and no live/fragmented BMFF signing.

### B. Signed updates (`crates/media-update`, experimental)

- Real **Ed25519 `verify_strict`** multi-key feed signing (`ed25519-dalek`,
  `src/feed.rs:18-131`), monotonic `sequence`, optional `expires`, resumable HTTPS `Range`
  download (`src/fetch.rs:1-211`), strict Zip-Slip/symlink/case-collision/Windows-device-name/
  250-char unpacking (`src/tree.rs:62-316`), and **`studio-launcher`** trial/rollback with
  busy-hold locks (`recording`/`streaming`/`rendering`/`unsaved`) and 2-start health timeout
  (`src/start.rs:36-264`).
- **Gaps [local]:** Single-JSON-feed model (**not TUF** multi-role compromise resilience) and
  **full-ZIP redownloads** (no binary delta patches).

### C. Concrete `studio-app` / `media-core` security & license gaps **[local]**

| # | Issue | Severity | Exact source **[local]** |
| --- | --- | --- | --- |
| 1 | BYOK Custom SSRF gap (vs solved guard in `media-models`) | High | `crates/studio-app/src/ai_chat/own.rs:84-103` allows `https://` to RFC1918/link-local/metadata IPs & `http://127.0.0.1:<any port>` without DNS-pinned public-IP validation — even though `crates/media-models/src/net.rs:102-117,183-194` **already** implements DNS resolution + non-public IP rejection + TLS IP pinning |
| 2 | `destination_test` TCP port-reachability oracle | Medium | `crates/studio-app/src/phase6.rs:249-280`, `stream_places.rs:163-183` opens TCP connections to arbitrary `rtmp(s)://` hosts (including loopback/LAN) and reports `{reachable, connect_ms}` |
| 3 | `validate_paths` key-name allowlist & containment gaps | Medium-High | `crates/studio-app/src/security.rs:124-184` skips `"path"`, `"folder"`, `"dir"`, `"input"`, `"target"`, `"url"`; input keys accept any existing media/LUT file on any drive outside `codex`/`webview` |
| 4 | Bearer token in URL fragment & `Originals` weak hash | Medium | `crates/studio-app/src/control_server.rs:19` passes token via `/#token=...`; `crates/media-core/src/originals.rs:13-29` uses non-cryptographic `DefaultHasher` over 3x64 KiB samples with no OS file ID |
| 5 | License-string mismatch (`GPL-2.0` vs `GPL-2.0-or-later`) | High (governance) | `Cargo.toml:7` & `THIRD_PARTY_NOTICES.md:3` declare **`GPL-2.0-or-later`**, whereas `CONTRIBUTING.md:3,10,44` says **`GPL-2.0`**. Under GPL-2.0-only, Apache-2.0-only crates & GPLv3 FFmpeg conflict; under `GPL-2.0-or-later` (upgraded to GPLv3) they are compatible |
| 6 | Hardcoded GPL `libx264`/`libx265` across 6 experimental crates | Medium | `media-plate`, `media-reframe`, `media-restore`, `media-steady`, `media-camera` fail on LGPL FFmpeg builds with zero hardware/LGPL fallback |

## 2. Primary-source frontier evaluation

| Standard / Crate | Primary source & license | Architectural advance for Producer |
| --- | --- | --- |
| **C2PA 2.1 / 2.2 Specification** | C2PA 2.1 (Sept 2024: validation semantics, watermarks), C2PA 2.2 (May 2025: **Soft Binding Resolution API**, post-signing timestamps, trust anchors); `c2pa` crate (`MIT OR Apache-2.0`, `0.92.x` on crates.io, `0.90` local) **[literature]/[external]/[local]** | Elevates `media-trust` to current C2PA 2.2 conformance: ISO BMFF `uuid` box exclusion hashing, `c2pa.actions.v2` edit history, `trainedAlgorithmicMedia` disclosures for AI-generated/processed assets, and RFC 3161 TSA timestamping so signatures survive certificate expiry. |
| **The Update Framework (TUF) / `tough`** | TUF spec; AWS `tough` crate (`MIT OR Apache-2.0`); compare `tauri-plugin-updater` (Minisign Ed25519 single-key) **[external]** | `media-update` already surpasses `tauri-plugin-updater` in launcher trial/rollback and busy-hold safety. Layering TUF role separation (`root`, `targets`, `snapshot`, `timestamp` with offline root key) closes single-feed key-compromise and freeze/rollback gaps without losing `studio-launcher`. |
| **Content-addressed / delta updates** | Deterministic `zstd` patch / `bsdiff` / chunked binary diffing over `media-update` archives **[external]** | Cuts multi-hundred-MB full-preview downloads (OBS DLLs + Python + FFmpeg + Rust exes change sparsely between preview builds) down to delta patches verified by full post-apply SHA-256 + Ed25519/TUF targets digest. |
| **`cargo-deny` + CycloneDX SBOM** | Automated CI license/advisory/duplicate-crate gating against `GPL-2.0-or-later` **[external]** | Prevents accidental AGPL, proprietary SDK, or unvetted `Apache-2.0`-only dep entry and generates reproducible third-party notices automatically (keeping `THIRD_PARTY_NOTICES.md` exact). |
| **BLAKE3 (`CC0-1.0 OR Apache-2.0`)** | Official `blake3` crate (`CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception`) **[external]** | Upgrades `media-core/src/originals.rs`'s `DefaultHasher` to collision-resistant, SIMD-accelerated cryptographic identity paired with Windows `FILE_ID_INFO` (matching `movie.rs:344-420`). |

## 3. Modeled update download & provenance survival trade-offs

**[modeled]** Preview archive size `~450 MB` unpacked (`~190 MB` ZIP); typical point release
changes `producer.exe` + UI assets + 1–2 tool exes (`~15–25 MB` compressed diff). Full ZIP
update = `~190 MB` / release; signed zstd delta (with full-ZIP fallback when base hash
misses) = `~15–30 MB` (~6–12x reduction), verified identically against the target tree
SHA-256 before `studio-launcher` arms the 2-start trial.

## 4. Wave-3 adversarial critique & falsifiers

- **Do NOT replace `media-update` with `tauri-plugin-updater`:** Tauri's Minisign updater
  lacks Producer's broadcast-aware busy holds (`recording`/`streaming`/`rendering`/`unsaved`)
  and automatic 2-start trial rollback (`studio-launcher`). Keep `media-update` and add TUF
  multi-role metadata + delta fallback.
- **No silent remote manifest fetches:** Preserve `media-trust`'s offline-by-default stance
  (never phone home automatically on untrusted imported media — prevent tracking-pixel
  beaconing and SSRF via remote C2PA URLs).
- **Reconcile `CONTRIBUTING.md` first:** Align `CONTRIBUTING.md:3,10,44` with `Cargo.toml:7`
  (`GPL-2.0-or-later`) and `THIRD_PARTY_NOTICES.md:3` via maintainer sign-off before adding
  any Apache-2.0-only dependency, and keep preferring `MIT OR Apache-2.0` dual-licensed crates.
- **Falsifier:** C2PA export integration fails acceptance (`investigation-roadmap.md` Rank #9)
  if re-muxing/transcoding via `media-deliver` silently breaks hard-binding verification without
  warning the operator, or if signing adds `> 500 ms` on a 10-minute MP4 via BMFF exclusion
  hashing vs full-file fallback. SSRF fixes fail if DNS rebinding to `169.254.169.254` or
  `[::ffff:127.0.0.1]` succeeds in a unit test against `ai_chat/own.rs`.

## 5. Verdicts

| Candidate | Verdict | Target files / crates |
| --- | --- | --- |
| Reuse `media-models/src/net.rs` DNS-pinned public-IP SSRF guard across `ai_chat/own.rs`; gate `destination_test` loopback probes; tighten `validate_paths` | **Adopt** | `ai_chat/own.rs`, `phase6.rs`, `stream_places.rs`, `security.rs` |
| Upgrade `media-core/src/originals.rs` from `DefaultHasher` to `BLAKE3`/`SHA-256` + `FILE_ID_INFO` | **Adopt** | `crates/media-core/src/originals.rs` |
| Reconcile `CONTRIBUTING.md` to `GPL-2.0-or-later` + add `cargo-deny` CI gate | **Adopt** *(maintainer sign-off on license text)* | `CONTRIBUTING.md`, CI config |
| Wire `media-trust` (`c2pa` `MIT OR Apache-2.0`) opt-in C2PA 2.2 signing (`c2pa.actions.v2`, `trainedAlgorithmicMedia`, BMFF exclusion) into `media-deliver` & `studio-app` exports | **Prototype** | `crates/media-trust`, `media-deliver`, `studio-app` |
| Add RFC 3161 TSA timestamping & optional offline trust-list revocation to `media-trust` | **Prototype** | `crates/media-trust/src/credentials.rs` |
| Wire `media-update` + `studio-launcher`, then layer TUF (`tough`, `MIT OR Apache-2.0`) + zstd delta fallback | **Prototype** | `crates/media-update`, release pipeline |
| Replace `media-update` with `tauri-plugin-updater` | **Reject** | Loses broadcast busy-holds and 2-start trial rollback |
| Automatic network fetching of untrusted remote C2PA manifests on file open | **Reject** | Privacy beacon / SSRF vector |
