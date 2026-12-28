# Producer research baseline

**Maturity:** Historical

Audit of baseline commit `8246d10714d217f84e4279e4edac379392379574` prior to
porting the research engine from `C:\Dev\dits`.

## Evidence inventory

- Root workspace (`Cargo.toml`, `1.1.0-preview.2`): `crates/libobs-sys`,
  `crates/obs-bridge`, `crates/producer-mcp`, `crates/studio-app`.
- `crates/producer-mcp` exposes deterministic JSON-RPC 2.0 MCP tools over
  `ObsController<MockBackend>` (`obs_create_scene`, `obs_add_source`,
  `obs_set_transform`, `obs_add_filter`, `obs_set_audio_tracks`,
  `obs_export_scene_collection`, plus feature tools).
- `crates/studio-app/src/seed.json` defines the default 4-scene, 12-source
  studio layout fixture (used as the out-of-panel fixture in V1).
- `crates/CONNECTED.md` tracks SHA-256 pins for six standalone media tool
  crates (`media-core`, `media-tools`, `media-deliver`, `media-transcript`,
  `media-captions`, `media-textedit`).
- 34 additional standalone experimental crates exist under `crates/` outside
  the root workspace.
- `docs/` hosts the static GitHub Pages website. No `research/` engine,
  immutable JSONL record index, Ed25519 signing boundary, or `docs/research/`
  portal existed at this baseline commit.

## Pinned baseline Git blobs

- `README.md`: `17099` B, `sha256:586f9f9351b67d8af12c1d5b098e126cb4d8b5ba55e4aeee36a252c7603dadc4`
- `RESEARCH.md`: `5557` B, `sha256:36f1edda469e159aa0bd955cc9bfe531c88e50a61ecc8837dabb660eabb590c9`
- `Cargo.lock`: `133901` B, `sha256:3f8a71bb86311aee2b86de4b39d23b525840a1033ee5faae3b6484d0a1647798`
- `crates/producer-mcp/src/lib.rs`: `17340` B, `sha256:8c9464ae9d5d0c5d0f266a31a23fb5dff0a6bf2b7fece4bb4585d988dfe54d13`
- `crates/studio-app/src/seed.json`: `3825` B, `sha256:02d2876c36675db7b27c88a489e2eb1543793ee3fa543783a26cb87000084ce9`
- `docs/ENGINEERING-v1.md`: `3882` B, `sha256:bb90e081ad675ff92b08aa632921351ffbb7a016c2c5ad360b21119c31e5b371`

## Research gap

Producer had a written agenda (`RESEARCH.md`) and unit tests, but no reusable
scientific harness enforcing preregistered protocols, immutable SQLite
ledgers, atomic budget reservations, replay verification, independent review
signing, or gated static-site publication. This port adds that infrastructure
with zero changes to `Cargo.toml`, `Cargo.lock`, or shipped app code.
