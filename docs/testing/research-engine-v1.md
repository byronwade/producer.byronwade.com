# Producer scientific research engine V1 acceptance

**Maturity:** Experimental

**Release blocked.** Every row must pass before promoting V1. Local offline
evidence cannot clear a live provider or independent human-review gate.

| # | Required observable result | Evidence and disposition |
|---|---|---|
| 1 | Authenticate approved organization and `Producer-Research` project, verify permissions/rates/credits, reconcile a permitted request | Blocked. Zero live authorization; offline mock tests only (`research/release/test_openai_check.py`). |
| 2 | Select eligible economical and capable routes and reject unknown/incompatible models | Partial. Both routes tested offline. Zero live verification. |
| 3 | Prove reservations, settlement and all ceilings under concurrency and real API usage | Partial. Offline transactions, limits, contention and mock usage pass. Live settlement unrun. |
| 4 | Reopen SQLite and recover the same verified step and history | Pass (offline). `test_process_crash_and_durable_resume` and `test_recover_expired_worker_and_fence`. |
| 5 | Retrieve cited publisher record and PDF, validate metadata and digest, reject changed material | Partial. Rejection/validation tested offline; `science.PAPER` intentionally unpinned until operator review. |
| 6 | Resolve a finding to a job, raw cases, procedure and cited source | Pass (offline). `test_corrupt_then_correct_and_replicate`. |
| 7 | Execute canonical `producer-mcp` probe on matched baseline and edited plans | Pass (offline). `research_probe.rs` built and exercised. |
| 8 | Match all 24 golden step tuples for seed `0x12345678` | Pass (offline). `crates/producer-mcp/tests/golden.rs` and `node research/verify-evidence.mjs`. |
| 9 | Inject a wrong edited hash and prohibit checkpoint advancement | Pass (offline). `test_corrupt_then_correct_and_replicate`. |
| 10 | Regenerate once, revalidate and stop after a second persistent error | Pass (offline). `test_corrupt_then_correct_and_replicate` and `test_repeated_failure_terminates`. |
| 11 | Reproduce exported trials in fresh state and reject altered manifests | Pass (offline). `test_corrupt_then_correct_and_replicate`. |
| 12 | Recover failed evidence and prevent deletion via normal writes | Pass (offline). SQLite `BEFORE UPDATE`/`DELETE` triggers tested. |
| 13 | Exit worker after reservation, expire lease, recover once and fence stale output | Pass (offline). Exit code 23 child crash test and stale-token test. |
| 14 | Obtain independent human scientific review of design, data, counterexamples, and replication | Blocked. No completed scientific runs or human attestation yet. |
| 15 | Stop unaffordable work before dispatch and retain state under each ceiling | Pass (offline). `test_each_budget_ceiling` and release shortfall tests. |
| 16 | Finish after 11 verified steps, never retry success, refuse duplicate jobs | Pass (offline). `test_schedule_dedupe_and_controls` and `test_inference_and_adversarial_review`. |
| 17 | Run standalone worker without Codex IPC or credentials | Pass (offline). CLI subprocess tests with canary `OPENAI_API_KEY` stripped. |
| 18 | Start, pause, resume, stop and recover while protecting stale checkpoints | Pass (offline). CLI transition tests in `test_engine.py`. |
| 19 | Document setup, operation, recovery, review, billing, publication and shutdown | Pass (docs). See `docs/operations/research-engine/`. |
| 20 | Resolve critical defects and mandatory gates with reproducible checks | Blocked. Live provider gates, paper pinning, and human scientific reviews remain open. |
