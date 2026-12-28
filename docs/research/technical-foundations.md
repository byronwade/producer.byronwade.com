# Technical foundations and primary literature

**Maturity:** Design

## Primary source provenance

- **Shunyu Yao et al. (ICLR 2023):** *ReAct: Synergizing Reasoning and Acting
  in Language Models*. Stable landing page:
  <https://arxiv.org/abs/2210.03629>. PDF endpoint:
  `https://arxiv.org/pdf/2210.03629.pdf`.
- **Scope:** Method provenance for interleaved reasoning and tool-use loops.
  It does **not** establish determinism, zero-leak rollback safety, or
  editing quality in Producer. `science.PAPER` remains unpinned (`""`) so live
  retrieval fails closed until an operator retrieves, inspects, and pins the
  verified PDF SHA-256 locally.

## Studio determinism invariants

1. `crates/producer-mcp` accepts newline-delimited JSON-RPC 2.0 requests
   (`2024-11-05`, `2025-03-26`, `2025-06-18`) and validates arguments with
   compiled `jsonschema` validators.
2. `crates/obs-bridge` allocates IDs sequentially from `next_id = 1`:
   `create_scene` assigns `scene-<id>`; `add_source` assigns `item-<id>` then
   `source-<id+1>`.
3. `obs_export_scene_collection` emits deterministic JSON containing
   `current_program_scene`, `current_scene`, `current_transition`, `groups`,
   `name`, `quick_transitions`, `scene_order`, `sources`, `transition_duration`,
   and `transitions`.
4. `crates/producer-mcp/examples/research_probe.rs` hashes canonical
   sorted-key compact JSON with pure-Rust FIPS 180-4 SHA-256 (cross-checked
   against Python `hashlib.sha256` on the empty collection:
   `f1189c047a17db81ebd8f0784a33280c9d9758dd5b072e8e38e8cf3d011ddec3`).

## Known failure modes to guard

- Sequential tool dispatch leaks partial mutations when a later step fails.
- Replaying an ambiguous provider request can double-charge or mutate state.
- Unpinned literature metadata or PDF bytes can silently drift.
- Self-approved research claims or unreviewed catalog edits compromise the
  permanent scientific record.
