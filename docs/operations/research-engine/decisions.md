# Producer research decisions

**Maturity:** Experimental

## 2026-12-27 · Port of DITS five-pillar research architecture

Mirrored the DITS scientific research architecture into Producer with zero
changes to `Cargo.toml`, `Cargo.lock`, `crates/CONNECTED.md`, or shipped app
behavior:

1. **Canonical Rust probe (`crates/producer-mcp/examples/research_probe.rs`):**
   Pure-Rust FIPS 180-4 SHA-256 + canonical sorted-key JSON over
   `obs_export_scene_collection`, avoiding any new Cargo dependency. Runs
   `direct`, `replay`, and dry-run `guarded` passes over `McpServer<MockBackend>`.
2. **Core V1 engine (`research/`):** Kept `research/` as a namespace directory
   (no `__init__.py`) so sibling imports (`unittest discover -s research`) and
   package imports (`python -m research.assisted`, `python -m research.publication`)
   both work cleanly with a single `Invalid` exception identity.
3. **Unpinned primary literature (`science.PAPER = ""`):** Fails closed on live
   `retrieve()` until an operator independently fetches, inspects, and pins the
   SHA-256 of Yao et al. (arXiv:2210.03629).
4. **Zero fabricated results:** `research/evidence/` contains no completed
   envelopes and `docs/research/catalog.json` holds an empty schema-1 editions
   array with exact revision SHA-256 of `[]`.
5. **Static portal & CSP-strict operator UI:** Adapted publication delivery to
   Producer's existing `docs/` GitHub Pages site (`docs/research/`) with a
   loopback static preview verifier and zero npm/Cloudflare runtime coupling.
   Built `research/operator/` in pure HTML/CSS/JS with zero inline scripts or
   styles.
