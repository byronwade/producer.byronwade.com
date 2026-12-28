# Dataset specification (PROD-INV-0004)

**Maturity:** Design

All inputs must be synthetic or explicitly redistributable media/project
fixtures. Private recordings and user footage are strictly excluded.

- Synthetic studio plans generated deterministically from pinned 32-bit seeds
  disjoint from V1 (`[0x12345678, 1..7]`).
- Repository fixture: `crates/studio-app/src/seed.json` (calibration only).
- Each held-out task specifies: starting state hash, structured instruction,
  allowed tool catalog, injected drift class (schema error, stale revision,
  unintended target, or valid baseline), and deterministic acceptance checker.
- Prior V1 evidence files and lineage flags must be adjudicated before
  leaving `inventory`.
