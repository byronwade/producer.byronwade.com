# Producer scientific research engine V1

**Maturity:** Experimental

This local Python application studies bounded questions from the
[Producer research agenda](../RESEARCH.md). Execution starts disabled. No
worker, live provider call, or approval is needed to inspect the repository
evidence. The desktop product runs independently.

For the [private dashboard and signed research commands](../docs/operations/research-engine/assisted.md),
run `python -B -E -m research.assisted status` at the checkout root.
The original V1 worker keeps its own ledger. All assisted checks use
mocked providers. [Protocol 0004](experiments/long-horizon-editing/README.md)
is a draft registration awaiting independent review and authorization.

## Scientific record

Start with the [permanent record policy and recovery guide](RECORDS.md)
and [searchable index](index.jsonl). No scientific trials have been executed
yet; the index records the repository baseline (`8246d10714d217f84e4279e4edac379392379574`),
the V1 protocol, and four unstarted registrations (`PROD-INV-0001` through
`PROD-INV-0004`).

## Where to work

| Concern | Owner |
| --- | --- |
| Commands and scheduling | [engine.py](engine.py) and [worker.py](worker.py) handle the queue, leases, controls, retries and reproduction. |
| State and limits | [ledger.py](ledger.py) owns SQLite transactions, reservations and suspension. [local.example.json](local.example.json) is a sample local policy. |
| Scientific inputs | [protocol.json](protocol.json) fixes the Producer V1 experiment. [science.py](science.py) validates sources and calls the [Rust probe](../crates/producer-mcp/examples/research_probe.rs). |
| Method and fixtures | [Plan verification](experiments/plan-verification.md) links the experiment configuration, primary source, controls, pinned inputs and stopping rules. |
| Reasoning and findings | [advisory.py](advisory.py) uses offline fixtures. [review.py](review.py) challenges results. [knowledge.py](knowledge.py) links conclusions and disputes to evidence. |
| Outputs | [Evidence index](evidence/README.md) records the current unexecuted state and audit commands. |
| Provider check | [Isolated adapter](release/openai_check.py) and [mock tests](release/test_openai_check.py). Zero live calls have been authorized or run. |
| Assisted console | [assisted/](assisted/) and [operator/](operator/) provide multi-authority signing, nanodollar caps, and the loopback-only dashboard. |
| Publication console | [publication/](publication/) projects approved editions strictly to [docs/research/catalog.json](../docs/research/catalog.json). |

Keep the entry point, imports and protocol together. Their paths are part of
source fingerprints. The core [golden vector](../crates/producer-mcp/tests/golden.rs)
and the [studio seed fixture](../crates/studio-app/src/seed.json) remain in
their original homes. Use [architecture](../docs/architecture/research-engine.md)
for dependency details and [operations](../docs/operations/research-engine/README.md)
for authorized execution, recovery and shutdown.

## Verify offline

From the repository root use Python 3.12.10, Node and a cached locked Rust
toolchain. Run these commands without credentials. The unit tests use their
own disposable databases and mocked network responses.

```powershell
cargo build --frozen -p producer-mcp --example research_probe
cargo test --locked -p producer-mcp
python -B -E -m unittest discover -s research -v
python -B -I -m unittest discover -s research/release -v
node research/verify-evidence.mjs
```

## What belongs in Git

Track reviewed, small, redistributable fixtures, source metadata, protocol,
method, manifests, raw traces, decisions and validation records. Preserve failed
runs and counterexamples. Never edit a historical result in place. Link a
correction or challenge to the original digest and identify dependent claims
for reassessment.

Keep SQLite and sidecars, policy state, downloaded papers, credentials,
private datasets and disposable outputs under a protected external directory
or the ignored `.state/`, `private/`, `datasets/` and `outputs/` paths.

See the [budget policy](../docs/operations/research-engine/budget-policy.md),
[limitations](../docs/operations/research-engine/known-limitations.md) and
[acceptance matrix](../docs/testing/research-engine-v1.md) before acting on any result.
