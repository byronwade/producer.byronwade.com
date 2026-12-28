# Producer scientific research engine

**Maturity:** Experimental

Standalone local developer tool. The supported Producer product boundary in
[README.md](../../README.md) and [ENGINEERING-v1.md](../ENGINEERING-v1.md) is
unchanged. See [baseline](../research/baseline.md) and
[decisions](../operations/research-engine/decisions.md).

## Data flow

1. Operator runs `research/engine.py` in the pinned Python 3.12.10 environment.
   Only `literature` contacts the fixed primary-source endpoint
   (`https://arxiv.org/abs/2210.03629` and PDF URL); no redirects or arbitrary
   URLs. `science.PAPER` is currently unpinned so live retrieval fails closed
   until independently verified and pinned.
2. An approved start records protocol, source, prior findings, build inputs,
   due time, and priority. A unique fingerprint folds equivalent proposals.
3. `worker.py` claims one checkpoint inside a SQLite `BEGIN IMMEDIATE`
   transaction. `ledger.py` reserves the worst-case local units and assigns a
   120-second lease. Compute runs outside the write transaction. Every publish
   checks lease token and expiry, then settles usage and appends evidence
   atomically.
4. `crates/producer-mcp/examples/research_probe.rs` reads at most 2,097,153
   bytes (+ overflow sentinel) and up to 256 tool steps on stdin. It runs two
   independent `McpServer<MockBackend>` sequential passes (`direct`, `replay`)
   and one dry-run-guarded pass (`guarded`), computing pure-Rust FIPS 180-4
   SHA-256 digests over canonical `obs_export_scene_collection` JSON. It has
   no OBS hardware access, file writes, or credentials. Worker children receive
   a restricted `ENV` stripped of provider keys.
5. `review.py` regenerates plans and checks state transitions and exact
   `Fraction` arithmetic independently. `advisory.py` uses fixed offline
   response fixtures only. `knowledge.py` links evidence to the original job
   and keeps challenged findings visible.
6. `export` writes a new checksummed JSON envelope. `reproduce` regenerates
   inputs, validates immutable scientific fields at every step, and stores a
   separate run.

## State machine

`queued -> running -> queued` after each verified checkpoint, then `complete`
(11 checkpoints: step 0 controls, steps 1–9 paired plans + seed fixture,
step 10 analysis/audit/review). A typed transient failure permits one retry
at that checkpoint. Lease loss counts toward the 2-attempt bound. `pause`,
`stop`, and `emergency` revoke publishing rights immediately.

## Trust and storage

Trust a reviewed checkout, locally built probe binary, OS clock, local user
account, and private filesystem. SQLite uses WAL + `synchronous=FULL` with
immutable `BEFORE UPDATE`/`DELETE` triggers. Separate ledgers isolate:
- V1 numerical worker: `research/.state/research.sqlite`
- Release provider slot: `research/.state/v1-provider.sqlite`
- Assisted multi-authority ledger: `research/.state/operator/assisted.sqlite`
- Publication register: `research/.state/publication/publication.sqlite`

## Release-only provider boundary

`research/release/openai_check.py` runs separately under isolated Python
(`-I`) with one durable lifetime slot (`id CHECK(id=1)`) and emergency halt
table. Zero live calls are authorized.

## Assisted console and publication boundary

`research/assisted/` adds Ed25519-signed multi-authority approvals
(`ssh-keygen -Y`), nanodollar USD preauthorization holds, OpenAI and Claude
non-streaming REST adapters, offline phase custody (`offline.py`), and a
loopback-only operator console (`research/operator/`).
`research/publication/` projects approved editions strictly to
`docs/research/catalog.json` with loopback static-site verification.
