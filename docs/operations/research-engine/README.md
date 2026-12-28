# Producer research operator guide

**Maturity:** Experimental

This page covers the V1 numerical worker (`research/engine.py`). See the
[assisted operator](assisted.md) for the loopback dashboard, signed plans,
assisted ledger, OpenAI/Claude adapters, and zero-API `PROD-INV-0004` custody.
Both ledgers start disabled with zero spending authority.

Run from the repository root in PowerShell with Git, stable Rust 1.91.1,
Python 3.12.10, and Node. State defaults to ignored
`research/.state/research.sqlite`. Pass `--state DIRECTORY` before every
subcommand for separate storage.

## Install and verify offline

```powershell
cargo build --frozen -p producer-mcp --example research_probe
cargo test --locked -p producer-mcp
python -B -E -m unittest discover -s research -v
python -B -I -m unittest discover -s research/release -v
node research/verify-evidence.mjs
```

No API keys or additional Python packages are needed. Tests use disposable
databases, mocked network sources, and real bounded Rust probe executions.

## Run a bounded local study (future authorization only)

Do not run `literature` until `science.PAPER` has been independently verified
and pinned. Once authorized:

```powershell
$state = Join-Path $PWD 'research\.state\authorized-v1'
python -B -E research/engine.py --state $state status
python -B -E research/engine.py --state $state budget --approve-local research/local.example.json
python -B -E research/engine.py --state $state start prefix --priority 5 --due 0
python -B -E research/engine.py --state $state worker --once
```

Controls: `pause <job>`, `resume <job>`, `stop <job>`, `usage`, `history`,
`report <job>`, `export <job> <new-file.json>`, `reproduce <export.json>`,
and `review <job> <review.json>`.

## Emergency shutdown

```powershell
python -B -E research/engine.py --state $state emergency
```

Deletes the local policy, suspends queued/running jobs, fences late writes,
and retains all recorded charges.

## Isolated V1 provider check

```powershell
python -B -I -m unittest discover -s research/release -v
python -B -I research/release/openai_check.py status
python -B -I research/release/openai_check.py stop
```

Do not run `verify --approved-single-request` without an explicit owner
approval file, verified `Producer-Research` scope, and spending cap.
