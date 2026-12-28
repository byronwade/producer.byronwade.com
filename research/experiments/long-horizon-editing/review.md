# Independent review & readiness checklist (PROD-INV-0004)

**Maturity:** Design

Before any phase may move from `awaiting custody` to `authorized`:

1. Six distinct human role names (`author`, `reviewer`, `implementer`,
   `custodian`, `verifier`, `operator`) and non-overlapping Ed25519 public keys.
2. Verified clean Git commit and `source.bundle` offline restore check.
3. Dual-copy immutable vault configured (`PRODUCER_RESEARCH_BACKUP` on a
   separate volume).
4. Zero unresolved lineage flags in `lineage.json`.
5. Substantive review remarks recorded for all six protocol files.
6. Explicit zero-API finance sign-off and operator execution deadline within
   36 hours.
7. Separate verifier review after phase completion before successor phase
   becomes eligible.
