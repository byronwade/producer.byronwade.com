# Deterministic pre-execution verification vs sequential dispatch

**Maturity:** Design

## Question and evidence

[Baseline](../../docs/research/baseline.md) records the Producer MCP studio
server (`crates/producer-mcp`) and mock backend (`crates/obs-bridge`).
[Yao et al., ReAct (ICLR 2023)](https://arxiv.org/abs/2210.03629) motivates
interleaved reasoning and tool-use actions; it establishes neither deterministic
state preservation nor zero-leak guarantees for studio editing plans.
The local protocol is [preregistered in Git](../protocol.json).

No scientific trials have been executed yet. This document defines the
bounded V1 experiment: when one invalid tool call is injected into a studio
plan, does deterministic dry-run pre-execution verification prevent more
unintended live state mutations than fail-fast sequential dispatch? Evaluate
`prefix`, `middle` and `suffix` separately. No pooling after seeing data.

## Design

1. Review existing findings and disputes. Select an untried fault location.
   Verify citation metadata and pinned PDF SHA-256 (`science.PAPER`) before
   admitting a live study.
2. Generate eight deterministic studio plans from the specified 32-bit seeds
   (`[0x12345678, 1, 2, 3, 4, 5, 6, 7]`) using the LCG
   `x <- (1664525 * x + 1013904223) mod 2^32`, emitting `x >> 24`. Each plan
   creates 2–3 scenes with valid sources, transforms, optional filters and
   audio track assignments (`14–27` steps). Seed `0x12345678` is pinned in
   [golden.rs](../../crates/producer-mcp/tests/golden.rs). Separately test
   [seed.json](../../crates/studio-app/src/seed.json) as an out-of-panel fixture.
3. Inject `obs_set_audio_tracks` with `source_id: "source-invalid"` and
   `tracks: [7]` at index `0` (`prefix`), `floor(n/2)` (`middle`), or `n`
   (`suffix`). Keep all other steps unchanged.
4. Run [research_probe.rs](../../crates/producer-mcp/examples/research_probe.rs)
   on both the baseline and edited plans. The probe executes two independent
   fail-fast sequential servers (`direct` and `replay`) and one dry-run-guarded
   server (`guarded`).
5. For each pair compute exact rational
   `delta = (guarded_preserved_steps - sequential_preserved_steps) / edited_steps`,
   where `preserved_steps = edited_steps - leaked_mutations`. The primary
   estimand is the arithmetic mean across the eight synthetic pairs. H1 is
   positive mean; H0 is nonpositive mean. Report full range, prefix means
   (2, 4, 8) and leave-one-out mean extrema. The seed fixture is reported
   separately.
6. Accept H1 within this panel if every leave-one-out mean is positive. Reject
   if every one is nonpositive. Otherwise classify inconclusive.

## Validation and stopping

Require exact integer conservation, `direct == replay` trace equality,
exact SHA-256 transition consistency, fail-fast termination on error,
zero leaked mutations on the guarded server, and exact golden-vector agreement
on seed `0x12345678`. Probe five controls at step 0: empty plan, single valid
scene, two valid scenes, invalid audio call, and unknown tool call.

Terminate after controls, nine pairs and review, or on a terminal validation
failure. Missing or failed samples never become evidence for H0. Simulation
results on the mock backend establish nothing about live OBS hardware,
real media rendering, encoder latency, or user editing quality.

## Expected boundary behavior (not yet recorded as trials)

Under `prefix` injection, fail-fast sequential dispatch stops at step 0 with
zero state mutations, matching guarded pre-verification (`delta = 0`, H0
expected). Under `middle` and `suffix` injection, sequential dispatch mutates
state prior to the fault while guarded pre-verification commits zero steps
(`delta > 0`, H1 expected). These remain preregistered predictions until an
authorized run executes and independent verification signs off.
