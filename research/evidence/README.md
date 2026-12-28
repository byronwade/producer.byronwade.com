# Evidence index

**Maturity:** Design

No scientific experiment trials have been executed or exported yet for
Producer. This directory intentionally contains no fabricated results,
synthetic run envelopes, or provider-check observations.

Offline structural checks currently available from the repository root:

```powershell
cargo build --frozen -p producer-mcp --example research_probe
cargo test --locked -p producer-mcp
node research/verify-evidence.mjs
```

`node research/verify-evidence.mjs` validates `research/protocol.json`,
the 24-step golden vector in `crates/producer-mcp/tests/golden.rs`,
`crates/studio-app/src/seed.json`, every entry and pin in
`research/index.jsonl`, and any future committed experiment envelopes.

Do not commit downloaded papers, raw SQLite databases, signing challenges,
API keys, or private reviewer documents to this directory.
