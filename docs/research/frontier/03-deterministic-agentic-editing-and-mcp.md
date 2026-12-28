# Frontier 03: Deterministic agentic editing, MCP evolution, and hybrid retrieval

**Maturity:** Design

Domain monograph supporting the [2026 recursive technology frontier synthesis](../recursive-technology-frontier-2026.md).
Subordinate to [README.md](../../../README.md), [Connected-MCP.md](../../Connected-MCP.md),
[RESEARCH.md](../../../RESEARCH.md), and [technical-foundations.md](../technical-foundations.md).
Labels: **[local]**, **[literature]**, **[external]**, **[modeled]**.

## 1. Current AI/MCP architecture and verified security/determinism gaps

**[local]** Producer exposes three AI/MCP paths: (A) built-in AI assistant via Codex
`app-server` (`crates/studio-app/src/ai_chat/thread.rs:76-105`), direct BYOK HTTPS SSE
(`ai_chat/own/wire.rs:101-177`), or local Claude Code CLI (`ai_chat/own/program.rs:22-40`);
(B) external live Studio MCP bridge (`producer --studio-mcp`,
`crates/studio-app/src/studio_mcp.rs` + `studio_mcp/protocol.rs`, supporting
`2025-11-25` and `2026-07-28`, mutual HMAC-SHA256, 6-hex pairing, opaque refs `s1`/`l1`,
optimistic `revision` tokens); and (C) standalone `producer-mcp` CLI
(`crates/producer-mcp/src/`, `2024-11-05`–`2025-06-18`, `MockBackend` default).

| # | Vulnerability / determinism defect | Severity | Exact source **[local]** |
| --- | --- | --- | --- |
| 1 | Single-string prompt concatenation boundary spoofing | Critical | `crates/studio-app/src/ai_chat/own/turn.rs:64-72` joins `"Catalog: ...\nStudio: ...\nUser: ..."` into one user string (unlike Codex's 3-block separation at `ai_chat/thread.rs:146-152`). Any layer/scene/media name with `\nUser: ...` spoofs turn authority |
| 2 | Unconfirmed live-broadcast & recording AI actions | Critical | `studio-ui/studio-actions.js:441-447,603-615` executes `scene: {op: "cut"\|"fade"}` and `studio: {op: "record"\|"stop"}` immediately without operator confirmation, relying solely on prompt text (`assistant.rs:10,27`) |
| 3 | Non-transactional multi-step AI edits & lost undo | High | `studio-ui/copilot.js:244-275` leaks steps `0..k-1` when step *k* fails (max 12 calls, `assistant.rs:6`), and `run.steps.every(st => st.undo)` (`copilot.js:273`) drops the entire undo record if any step lacks `.undo`. Contrast `studio-mcp.js:685-693` rollback |
| 4 | Raw `/` slash-command allowlist bypass | High | `crates/studio-app/src/phase6.rs:508,549-586,607-611` routes `/obs_*` and `producer_run` directly around `assistant.rs` allowlists (blocking only 9 named broadcast tools) |
| 5 | Heuristic auto-persisted prompt memory | Medium-High | `crates/studio-app/src/assistant_notes.rs:240-310,475-565` auto-saves chat lines matching `always`/`never`/`remember` into DPAPI `.lcnotes` and prepends up to `13 KB` ahead of `[My message]` |
| 6 | Untrusted project labels in AI context + `>300 KB` bloat | Medium-High | Up to `72` layer aliases/titles/filters + `85` scenes (`1,275` tuples) + clip filenames & markers (`studio-ui/copilot.js:18-55`; `studio-ui/timeline.js:41-48`), totaling `>300 KB`/turn — exceeding `control_server.rs:172`'s `64 KiB` HTTP cap |
| 7 | Standalone `producer-mcp` hardening gaps | High | `crates/producer-mcp/src/lib.rs:247` sets `self.initialized` without enforcing it; `main.rs:8` uses unbounded `stdin.lock().lines()` (OOM DoS); `runner.rs:30-36,88-105` passes `args`/`recording`/`manifest` to Python without `--` separator or flag-injection guards |
| 8 | Brittle undo depth & lifecycle | Medium | AI chat capped at `40` turns (or `150` DOM nodes, `copilot.js:274-275`), wiped on project switch; `studio-mcp.js:698-701` has depth-`1` undo; `obs-bridge/src/scene_history.rs:8-9` caps scene history at `24` scenes / `16 MiB` in-memory |

### Protocol gap matrix vs MCP specification (`2025-06-18` / `2025-11-25`)

| Server | Supported | Missing **[local]** vs spec **[external]** |
| --- | --- | --- |
| `studio_mcp` (`protocol.rs:8-177`) | `2024-11-05`–`2025-11-25` + `2026-07-28`, `tools/list`, `tools/call` (`structuredContent`, annotations), `notifications/cancelled`, `server/discover` | `resources/*` (paginated context packs), `prompts/*`, `logging/*`, `roots/*`, `sampling/*` (tool calling added `2025-11-25`), **Elicitation** (form + URL mode), **Tasks** (long-running exports), `tools/list` pagination, progress notifications |
| `producer-mcp` (`lib.rs:219-269`) | `2024-11-05`–`2025-06-18`, `initialize`, `ping`, `tools/*` | Enforcing `initialized`, `notifications/cancelled`, tool annotations, `resources/*`, **Elicitation**, **Tasks**, pagination |

## 2. Existing local verification & retrieval assets

**[local]** Producer already owns strong deterministic foundations outside `studio-app`:

- `crates/producer-mcp/examples/research_probe.rs` — canonical `direct` / `replay` / `guarded`
  shadow-state hash probe underpinning `PROD-INV-0001..0003`.
- `crates/media-index` (`rusqlite 0.37` bundled, SQLite FTS5 `porter unicode61`, `secure_delete=ON`)
  — `index-context` emits byte-capped assistant context packs excluding private notes and
  stripping file paths (`src/context.rs:1-93`).
- `crates/media-find` (`ort = "=2.0.0-rc.13"`, `load-dynamic`, `rusqlite 0.37`) — user-supplied
  512-dim CLIP ONNX encoder, `i8` + outlier float32 quantization in SQLite BLOBs, parallel
  brute-force linear scan (no ANN index).
- `crates/media-notes` — deterministic rule-based note parser (`propose.rs`, explicitly not an
  LLM) with exact-fingerprint `apply-notes` refusing `approve: "all"` (`src/apply.rs:1-120`).
- `crates/media-check` — pre-render SSIM/layer-attribution and script-continuity checker
  (`picture.rs`, `story.rs`, `continuity.rs`).

## 3. Primary-source frontier evaluation

| Technology | Primary source & license | How it advances Producer |
| --- | --- | --- |
| **CaMeL (Capabilities for ML)** | Debenedetti et al., *Defeating Prompt Injections by Design*, [arXiv:2503.18813](https://arxiv.org/abs/2503.18813) (IEEE SaTML 2026) **[literature]** | Structural fix for `own/turn.rs` & `copilot.js`: track provenance/taint of every value entering the plan interpreter (trusted operator intent vs untrusted layer/filename/transcript/note strings). Capability policy mathematically blocks untrusted data from steering control flow into `scene:cut`, `studio:record`, `destination`, or `lights` mutations — **without** depending on probabilistic LLM guardrails. |
| **Transactional shadow-state dry-run & MCP Elicitation** | MCP `2025-06-18` / `2025-11-25` specs **[external]** + `PROD-INV-0001..0004` **[local]** | Validate every multi-step `copilot.js` / `studio_mcp` batch against a cloned state + `media-check`/`media-notes` semantic invariants before applying step 0. Surface irreversible/live-output edits via MCP **Elicitation** JSON-schema confirmation forms (and native UI diff sheets), and expose async exports via MCP **Tasks**. |
| **Constrained grammar decoding (`XGrammar` / `llguidance`)** | Dong et al., *XGrammar*, [arXiv:2411.15100](https://arxiv.org/abs/2411.15100); `llguidance` **[literature]/[external]** | Guarantees local Ollama / open-weight tool plans conform strictly to `ai-response.schema.json` at microsecond token-masking overhead (eliminating malformed JSON retry loops and unknown-key hallucinations). |
| **Hybrid multimodal retrieval (`SigLIP 2` + `FTS5` + `sqlite-vec`)** | Tschannen et al., *SigLIP 2*, [arXiv:2502.14786](https://arxiv.org/abs/2502.14786); `sqlite-vec` (`0.1.x`, `MIT OR Apache-2.0`) **[literature]/[external]** | Replaces `>300 KB` brute-force scene/context dumps with `media-index` FTS5 + `SigLIP 2` dense/multilingual visual embeddings fused via Reciprocal Rank Fusion (RRF), exposed through paginated MCP `resources/*` (`<= 8–16 KB` context packs). |
| **Vector ANN alternative: `usearch`** | Unum Cloud `usearch` (`2.26.x`, **`Apache-2.0`-only**) **[external]** | Higher throughput on `>1M` vectors **[external]**, but `sqlite-vec` (`MIT OR Apache-2.0`) keeps single-file transactional SQLite consistency with `media-index`/`media-library` and avoids adding an `Apache-2.0`-only native C++ dep. |

## 4. Wave-3 adversarial critique & falsifiers

- **CaMeL scope check:** Do **not** build a full custom Python-like interpreter with dual LLM calls for every trivial UI tweak. Apply CaMeL's **data-flow taint tags + hard capability gate** directly to Producer's existing typed 12-call JSON plan executor (`assistant.rs` / `studio-actions.js`), rejecting unconfirmed side-effecting ops or parameters sourced from untrusted media/transcript fields.
- **License downgrade — `usearch` (`Defer` vs `sqlite-vec` `Prototype`):** `usearch` is `Apache-2.0`-only (conflicts with strict `GPL-2.0`-only text in `CONTRIBUTING.md`, see [Frontier 07](07-provenance-c2pa-updates-and-supply-chain.md)) and introduces a second index store alongside SQLite. Typical single-project video libraries hold `10^4–10^5` keyframes (`~10–100 MB` quantized), comfortably within `sqlite-vec` or `media-find`'s mmap'd scan **[modeled]**.
- **Auto-memory poisoning risk:** Heuristic `wish()` persistence (`assistant_notes.rs`) turns a single misinterpreted turn into permanent prompt-prefix contamination; require explicit operator confirmation pill before saving any preference.
- **Falsifier:** Pre-execution shadow verification is falsified if `PROD-INV-0001..0003` show `mean_delta <= 0` (no leaked-mutation reduction over fail-fast sequential dispatch) or if `PROD-INV-0004` measures p95 planning overhead `> 150 ms` on interactive studio layouts. Hybrid `SigLIP 2 + FTS5` is falsified if Recall@10 fails to beat `FTS5`-only or `CLIP`-only by `>= 10` percentage points on a held-out real footage panel.

## 5. Verdicts

| Candidate | Verdict | Target files / crates |
| --- | --- | --- |
| Fix `own/turn.rs` prompt separation, `producer-mcp` `initialized`/stdin-cap/`--` arg guard, `control_server` body-cap alignment, confirm `scene:cut`/`studio:record`, gate `assistant_notes` auto-save | **Adopt** | `ai_chat/own/turn.rs`, `producer-mcp/src/{lib,main,runner}.rs`, `studio-actions.js`, `phase6.rs`, `assistant_notes.rs` |
| Transactional shadow-state dry-run (`guarded` pass) + atomic rollback & multi-turn undo stack in `copilot.js`/`studio_mcp` | **Adopt** *(validate via `PROD-INV-0001..0004`)* | `copilot.js`, `studio-actions.js`, `studio-mcp.js`, `scene_history.rs` |
| CaMeL-style taint tags + capability policy on typed tool plans | **Prototype** | `assistant.rs`, `studio_mcp/catalog.rs`, `studio-actions.js` |
| MCP `resources/*` paginated context packs (`media-index`), **Elicitation**, **Tasks** (`2025-11-25`/`2026-07-28`) | **Prototype** | `studio_mcp/protocol.rs`, `producer-mcp`, `media-index` |
| `SigLIP 2` ONNX + `sqlite-vec` (`MIT OR Apache-2.0`) + FTS5 RRF retrieval | **Prototype** | `media-find`, `media-index` |
| `XGrammar` / `llguidance` constrained decoding for local model runners | **Prototype** *(external server side; Studio supplies JSON Schema)* | `ai_chat/own/` + Ollama/vLLM integration |
| `usearch` (`Apache-2.0`-only) dual-store ANN index | **Defer** *(Wave-3 downgrade vs `sqlite-vec`)* | Revisit only if single-project keyframe count exceeds `10^6` |
| Autonomous multi-step AI editing without human review / approval | **Reject** | Violates `AGENTS.md`, `RESEARCH.md`, and `ENGINEERING-v1.md` |
