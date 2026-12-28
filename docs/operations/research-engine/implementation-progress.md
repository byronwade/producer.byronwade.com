# Implementation progress

**Maturity:** Experimental

## 2026-12-27 · Initial port from DITS

- Ported all five pillars into `producer.byronwade.com` branch
  `t3/copy-dits-research-system` from baseline commit
  `8246d10714d217f84e4279e4edac379392379574`.
- Built `crates/producer-mcp/examples/research_probe.rs` (pure-Rust FIPS 180-4
  SHA-256 cross-checked against Python `hashlib.sha256`: empty collection hash
  `f1189c047a17db81ebd8f0784a33280c9d9758dd5b072e8e38e8cf3d011ddec3`) and
  locked 24 golden step tuples in `crates/producer-mcp/tests/golden.rs`.
- Left `Cargo.toml`, `Cargo.lock`, `crates/CONNECTED.md`, and shipped app
  crates untouched.
- Created `research/` V1 engine, `research/release/`, `research/publication/`,
  `research/assisted/`, `research/operator/`, `docs/research/`, `AGENTS.md`,
  upgraded `RESEARCH.md`, and `docs/{architecture,operations,research,testing}/`.
- Execution remains disabled; zero live calls and zero fabricated results.
