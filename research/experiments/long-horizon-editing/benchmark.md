# Benchmark & resource bounds (PROD-INV-0004)

**Maturity:** Design

Zero provider calls and zero external compute are authorized.

Proposed upper bounds per phase (requires explicit approval in custody packet):
- API requests: `0`
- External spend USD: `0`
- Core seconds: `3600`
- Wall seconds: `7200`
- Peak RAM: `2 GiB`
- Scratch/vault storage: `4 GiB`
- Max attempts per phase: `2`

Metrics recorded separately: deterministic state preservation ratio, schema vs
semantic drift recall, false rejection rate on valid plans, wall time per
verification pass, and peak memory. Latency budgets must never relax exactness
or zero-leak invariants.
