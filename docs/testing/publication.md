# Publication console verification

**Maturity:** Experimental

Offline acceptance tests live in `research/publication/test_publication.py` and
cover:

- Immutable Ed25519 trust enrollment (`scientist`, `publisher`, `release`).
- Separation of duties (refusal to self-approve; refusal to publish without
  review and approval signatures).
- Withdrawal tombstone handling even when a newer private draft exists.
- Real loopback HTTP static-site preview verification of `docs/research/`
  (`data-research-portal="producer-v1"` and `catalog.json`).
- Preflight rejection of secret/database files under `docs/research/`.
- Disabled `research.sqlite` event binding and transaction rollback safety.
- Interrupted production dispatch locking and signed reconciliation.

Run from repository root:

```powershell
python -B -E -m unittest research.publication.test_publication -v
```
