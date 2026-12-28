# PROD-INV-0004: Long-horizon editing & deterministic checks

**Maturity:** Design
**Status:** Draft preregistration awaiting independent review. Execution disabled. Zero API calls permitted.

## Question

Can deterministic pre-execution timeline and studio checks detect multi-step
agent drift and preserve human control across long-horizon editing tasks
without increasing turnaround latency beyond interactive bounds?

## Hypotheses

- **H1 (Detection & preservation):** Pre-execution typed plan checking plus
  deterministic timeline/scene invariant verification detects injected drift
  and preserves original state with zero leaked mutations across multi-step
  tasks.
- **H0 (Null / competing):** Verification overhead exceeds interactive latency
  bounds or misses semantic drift that satisfies syntactic schemas.

## Phase order

1. `inventory` — source, license, lineage and baseline pin inventory
2. `controls` — empty, single-step, valid and invalid boundary controls
3. `development` — calibration tasks on synthetic/redistributable fixtures
4. `prediction-lock` — freeze thresholds and predictions before test access
5. `test` — held-out multi-step editing task panel
6. `transfer` — out-of-family tasks including seed/fixture projects
7. `verification` — independent recount and trace audit
8. `replication` — fresh-state reproduction from sealed manifests
9. `adjudication` — human disposition, dissent preservation and record close

Each phase requires independent scientific review, implementation review,
finance zero-API confirmation, operator execute approval, and signed custody
(`research/assisted/offline.py`). No automatic successor execution exists.
