# Operational readiness assessment

**Maturity:** Experimental

Current readiness status: **offline engineering verification only**.

- Execution disabled across V1 engine, release provider slot, assisted ledger,
  and `PROD-INV-0004` offline phase runner.
- Zero live API credentials configured or read.
- Zero completed scientific trials or published editions (`docs/research/catalog.json`
  has `editions: []`).
- Rust probe (`research_probe.rs`), golden vector (`golden.rs`), Python
  stdlib engine/assisted/publication/release modules, Node verifier, static
  portal (`docs/research/`), and CSP-strict operator UI (`research/operator/`)
  require zero new Cargo, Python, or npm dependencies.

See [V1 acceptance](../../testing/research-engine-v1.md) for remaining gates.
