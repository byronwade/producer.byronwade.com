# Frontier 05: Multi-camera sync, network video, and the Reality Engine

**Maturity:** Design

Domain monograph supporting the [2026 recursive technology frontier synthesis](../recursive-technology-frontier-2026.md).
Subordinate to [README.md](../../../README.md), [Scene-lighting.md](../../Scene-lighting.md),
[Camera-setup.md](../../Camera-setup.md), and [Reality-engine-design.md](../../Reality-engine-design.md).
Labels: **[local]**, **[literature]**, **[external]**, **[modeled]**.

## 1. Current local protocols and verified defects

**[local]** Producer's physical production stack spans `lighting/` (shipped), `camera-link`
(experimental standalone CLI), `studio-room` (experimental pure-data library), and
`media-sync` (experimental offline DSP CLI). **Zero** physical cameras, phones, or lighting
fixtures outside software tests have been verified end-to-end (`docs/Camera-setup.md:5,138`;
`docs/Reality-engine-design.md:7,668-678`).

### A. Lighting (`crates/studio-app/src/lighting.rs`, `lighting/adapter.rs`, `studio-ui/lighting.js`)

- **Elgato Key Light HTTP-only on port `9123` [local]:** `adapter.rs:101-106,155-162` supports
  only unencrypted HTTP `GET/PUT` to a 4-string `productName` whitelist (`Key Light`,
  `Key Light Air`). Zero DMX, Art-Net, sACN, RDM, Hue, LIFX, mDNS discovery, or TLS.
- **12 sequential blocking HTTP calls per fade step [local]:** Each step issues
  `GET accessory-info` + `GET lights` + `PUT lights` + `GET lights` per panel sequentially
  before sleeping `INTERVAL = 280 ms` (`lighting.rs:28,120-124,384-398`;
  `adapter.rs:210-217,240-241`). A full 1→100% fade (33 steps) takes `>= 9.24 s` minimum
  (`15–40 s` typical over Wi-Fi) **[modeled]**, non-atomically across panels.
- **3 concrete safety/reliability bugs [local]:**
  1. `adapter.rs:86-91`: `private_address()` rejects any IPv4 ending in `.0` or `.255`,
     blocking valid host addresses on `/16`–`/23` studio LANs (`10.0.1.0`, `172.16.0.255`).
  2. `adapter.rs:240-245` + `lighting.rs:617-620`: strict exact-equality readback
     (`actual != next`) aborts the entire group fade and trips `held = true` on any 1-mired
     or 1-% rounding mismatch.
  3. `lighting.rs:451`: preview return fade passes `cue = None, preview = false`, disabling
     Program-change and live-output safety checks during the second half of a test fade.
- **Spot meter is manual, non-linear, and slow [local]:** `studio-ui/lighting.js:244-320`
  polls `studio_share_frame` up to `12 x 96 ms` (`1.15 s`), computes gamma-encoded 8-bit JPEG
  luma over `17% x 20%`, and suggests `±4%` to the local Key draft only (not closed-loop).

### B. Mobile cameras (`crates/camera-link`, experimental Windows-only)

- **Browser WebRTC + post-take HTTP chunked upload [local]:** Live preview uses
  browser-to-browser `RTCPeerConnection` (`iceServers: []`, `<=720p`, `30 fps`, `2.5 Mbps`,
  `web/camera.js:272-298`) signaled over WS `/api/live <-> /pc/live`; recording writes
  `<=8 MB` OPFS chunks uploaded post-take via `PUT /api/takes/{id}/pieces/{n}` with `X-Sha256`
  (`server.rs:647-706`). Zero WHIP, SRT, NDI, RTMP, NTP, PTP, or remote camera control.
- **Verified bugs & friction [local]:**
  - Blocking `fs::*` under `std::sync::Mutex` on Tokio async handlers (`server.rs:638,668,703`).
  - Silent WS `try_send` drops (`mpsc::channel(256)` at `server.rs:341,753,761`) and silent
    TCP drop above `PLACES = 96` (`server.rs:394,422`).
  - `20–25 s` offline detection (`5 s` ping x `quiet > 4`, `server.rs:766-773`), and WS
    `ping`/`pong` omits any server timestamp (`server.rs:812`; `camera.js:116-123`).
  - `cut_test` indexes `shown.get(frames - 1)` using total decoded frame count
    (`inspect.rs:397-402`), breaking on skipped leading B-frames/corrupted frames.
  - Self-signed Root CA install blocked by iOS Lockdown Mode / delayed 1 hr by Stolen Device
    Protection, persistent Android warning (`docs/Camera-setup.md:54,138,152-153`).
  - Windows-only `windows.rs:1-146`; `report.json` v1 silently replaced `missing` with
    `complete` (`docs/Reality-engine-design.md:589-592`), breaking `studio-room`.

### C. Reality Engine (`crates/studio-room`, experimental pure-data)

- **[local]** Pure Rust geometry/constraint/versioned-JSON engine (zero network/clock/I/O,
  `src/lib.rs:4-5`). Lights refused from persistence (`devices.rs:187-188,259,923`).
  `Verdict::enough_for_a_machine` is **never true for spatial moves/turns** because `judge`
  lacks 3D wall/object collision checks (`limits.rs:170,274`; `Reality-engine-design.md:303-304`).
  Missing `camera-link` `devices()/changes()/reports()` APIs (`Reality-engine-design.md:547-557`).

### D. Multi-camera sync (`crates/media-sync`, experimental offline DSP)

- **[local]** `8 kHz` STFT onset coarse match + GCC-PHAT (`120–3600 Hz`) fine match + linear
  RANSAC/OLS drift model (`src/sync.rs:17-24,265-366,539-608`). Audio-only WAV output
  (no video retime/remux) + FFmpeg stdin/stderr deadlock (`render.rs:58-100`).
- **Precision & timecode bugs [local]:**
  - `MAX_DRIFT = 1000e-6` (`±1000 ppm`, `sync.rs:22`) sits right at `23.976 <-> 24.000`
    (`1001 ppm`) and cannot model non-linear thermal clock wander `> 2 ms`.
  - `MIN_OVERLAP = 6.0 s` (`sync.rs:623-652`) fails on short clapperboard slates.
  - `timecode.rs:12` `filter(|n| *n > 0.)` rejects valid BWF `time_reference == 0`.
  - `timecode.rs:16-20` drops SMPTE timecode on audio-only files and trusts `r_frame_rate`
    on VFR phones; drop-frame math assumes 29.97/59.94 without validation (`timecode.rs:24-34`).

## 2. Primary-source frontier evaluation

| Technology | Primary source & license | Fit for Producer |
| --- | --- | --- |
| **WHIP (IETF RFC 9725)** | IETF RFC 9725 (March 2025) **[literature]** | Standardized single-POST WebRTC ingest natively supported by `libobs` (`whip_output`). Lets mobile apps / remote guests push sub-second live video without custom WS signaling or fragile root-CA setup when paired with standard TLS or trusted LAN pairing. |
| **SRT & Enhanced RTMP v2** | SRT (`obs-ffmpeg`/Haivision) + Veovera Enhanced RTMP v2 **[external]** | Battle-tested encrypted multi-cam ingest over lossy Wi-Fi/WAN with ARQ recovery and AV1/HEVC/HDR multitrack framing. |
| **Media over QUIC (`MOQT`)** | IETF `draft-ietf-moq-transport`; Rust `moq-transport` (`MIT OR Apache-2.0`) **[literature]/[external]** | Emerging sub-second relay transport bridging WebRTC interactivity and CDN-style track/group fanout. Ideal prototype for multi-camera LAN/cloud preview distribution and collaborative Producer crew rooms. |
| **SMPTE ST 2059-2 (PTPv2) & NTP offset** | `SMPTE ST 2059-2` / `IEEE 1588` **[literature]** | Sub-microsecond studio clock sync on managed Ethernet. For consumer Wi-Fi phones, upgrade `camera-link`'s WS `ping`/`pong` to 4-timestamp NTP-style `(t0, t1, t2, t3)` offset estimation plus rolling drift tracking. |
| **ANSI E1.31 sACN** (+ Art-Net 4) | `ANSI E1.31`; Rust `sacn` crate (`MIT OR Apache-2.0`) **[literature]/[external]** | Industry-standard UDP multicast DMX512-over-IP with universe discovery, priority arbitration, and **synchronization packets** — delivers atomic multi-fixture updates in `< 25 ms` **[modeled]** (400–1600x faster than Producer's 12-request sequential Elgato fade!). |
| **Piecewise-linear / B-spline drift sync + LTC/slate** | `GCC-PHAT` literature + `media-sync` **[literature]/[local]** | Expands `media-sync` beyond `±1000 ppm` linear drift to piecewise thermal-wander correction, short-slate (<6 s) transient spike detection, and optional video remux/OTIO offset export. |

## 3. Wave-3 adversarial critique & falsifiers

- **Reject — proprietary NDI SDK:** NDI's binary SDK licensing and redistribution terms are
  incompatible with clean `GPL-2.0-or-later` source-correspondence bundling without an
  optional user-installed plugin boundary. Prefer open RFC/IETF transports (WHIP RFC 9725,
  SRT, Enhanced RTMP v2, MOQT).
- **Safety gate — NO autonomous closed-loop physical lighting:** Retain `Scene-lighting.md`'s
  mandatory 30-min arming timeout, physical range limits, manual Hold/Restore, and explicit
  approval per cue. Linearized RGB/CCT metering should remain an *advisory* draft helper
  until supervised venue calibration passes.
- **No silent schema drift:** Enforce versioned JSON schemas + `#[serde(deny_unknown_fields)]`
  between `camera-link` and `studio-room` (preventing repeats of the Dec 24 `report.json` break).
- **Falsifier:** Upgrading `camera-link` sync/ingest fails if median inter-camera glass-to-glass
  skew exceeds `1` video frame (`33 ms` @ 30 fps) over a 60-minute Wi-Fi rehearsal, or if sACN
  group cue skew exceeds `1` DMX refresh cycle (`~23 ms` @ 44 Hz) across wired test receivers.

## 4. Verdicts

| Candidate | Verdict | Target files / crates |
| --- | --- | --- |
| Fix Elgato `.0`/`.255` bug, tolerance readback, preview return-fade guard, parallel panel HTTP | **Adopt** | `lighting/adapter.rs`, `lighting.rs` |
| Fix `camera-link` Tokio blocking I/O, WS `try_send` drop, `cut_test` bug, 4-timestamp NTP ping, versioned `report.json` + `devices()/changes()/reports()` | **Adopt** | `crates/camera-link`, `crates/studio-room` |
| Fix `media-sync` `time_reference == 0`, audio-only TC, `±1000 ppm` pull-down, short-slate match, pipe deadlock | **Adopt** | `crates/media-sync` |
| Add `ANSI E1.31` sACN (`sacn`, `MIT OR Apache-2.0`) DMX-over-IP backend behind existing arm/Hold/Restore guard | **Prototype** | `lighting/` + optional Art-Net 4 |
| `WHIP` (`RFC 9725`) / `SRT` camera ingest + `studio-room` 3D AABB/OBB collision checks | **Prototype** | `camera-link`, `obs-bridge`, `studio-room` |
| `MOQT` (`moq-transport`, `MIT OR Apache-2.0`) multi-cam / crew relay | **Prototype** | Post-WHIP relay experiment |
| `SMPTE ST 2059-2` PTPv2 hardware grandmaster lock | **Defer** | Managed broadcast LANs only |
| Proprietary NDI SDK bundled inside Producer | **Reject** | Use open standards (WHIP/SRT/Enhanced RTMP v2/MOQT) |
| Autonomous unapproved closed-loop physical lighting adjustments | **Reject** | Violates `Scene-lighting.md` safety contract |
