# Permanent Producer research record

This policy applies to every Producer investigation, round, attempt, result,
reproduction and conclusion, including negative findings and abandoned
approaches. Keep the scientific history recoverable locally without a chat,
network service, API key or live research database. The [index](index.jsonl)
locates the durable records. The [existing engine](README.md) owns V1
operational state. A catalog entry never schedules work.

## Find a record

From a local checkout, use Git or PowerShell 7. These queries do not run
the worker or create a database.

```powershell
$events = Get-Content -LiteralPath research/index.jsonl -Encoding utf8 |
    ForEach-Object { $_ | ConvertFrom-Json -Depth 64 }
$events | Format-Table id, kind, status, title
$events | Where-Object { $_.investigations -contains 'PROD-INV-0004' }
git log --follow -- research/index.jsonl
```

| Investigation | First round and status |
| --- | --- |
| `PROD-INV-0001` | Prefix fault injection (registered, awaiting independent review; zero runs). |
| `PROD-INV-0002` | Middle fault injection (registered, awaiting independent review; zero runs). |
| `PROD-INV-0003` | Suffix fault injection (registered, awaiting independent review; zero runs). |
| `PROD-INV-0004` | [Long-horizon editing & deterministic checks](experiments/long-horizon-editing/README.md) (draft preregistration, awaiting independent review; zero runs). |

## Register before work

1. Search by question, method, predecessor, inputs and rejected alternatives.
   Reserve a new permanent ID `PROD-INV-NNNN` and first round `-R01` in an
   isolated Git commit before work. Never renumber, reuse or silently replace
   a reserved ID, even after cancellation.
2. Preserve the verbatim original question, motivation, scope, hypotheses,
   nulls, competing explanations, assumptions, derivations, priors, falsifiers,
   objectives and unresolved issues. Record primary source documents with
   authors, title, publisher, date, stable URL, license, SHA-256 and scope.
3. Freeze the reviewed protocol and every approval by revision and digest.
   Record reviewer, date, dissent, host, budget, limits, splits, stopping
   rules, predictions, analysis and tolerances before observations.
4. Commit a reproducibility manifest and exact offline commands for every
   executable experiment.
5. Preserve raw outputs, intermediate records, processed results, timing,
   validation, checkpoints, exceptions and failed or partial work as they occur.
   Each retry is a separate attempt. Never silently rerun a missing or
   contradictory sample.
6. Append the final decision per claim, supporting and contrary evidence,
   uncertainty, limitations, negative findings, unresolved questions and
   dependencies. Keep independent verification and adversarial reviews.

## Index contract

Use one UTF-8 JSON object per line, no blank rows. Store small, reviewed
metadata in Git. Add lines only. Use a fresh unique `id` for every event.
`investigations` lists all affected IDs. `parents` contains exact earlier
event IDs and forms an acyclic graph. `kind`, `status`, `title` and `recorded`
describe the event.

Every artifact specifies a `locator`, `sha256:<hex>` `id`, identical lower-case
`sha256`, byte count `bytes`, `provenance` and `access` class (`git`,
`working-tree`, or `protected-local`). For `git` artifacts include the full
40-hex `git_commit` and digest raw blob bytes at that commit.

Before accepting an index update, run `node research/verify-evidence.mjs`
and verify preceding lines match byte-for-byte with parent history.

## Storage, checkpoints and recovery

- Track code, small redistributable data, definitions, sources' metadata,
  manifests, scientific documentation and reviewed validation records in Git.
- Store complete private originals, SQLite ledgers, signing challenges,
  downloaded papers, and large generated artifacts under access control outside
  Git (`research/.state/` or an external protected directory).
- Write new paths exclusively, verify SHA-256 before referencing, and maintain
  a second protected offline copy on separate media before running any
  authorized `PROD-INV-0004` phase (`PRODUCER_RESEARCH_BACKUP`).
- Quiesce writers and back up SQLite with the backup API (preserving WAL state).
  Verify `PRAGMA quick_check`, row counts, evidence chains and unsettled holds
  on an isolated restore before recovery.
