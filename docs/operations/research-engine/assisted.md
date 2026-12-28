# Bounded AI assistance for Producer research

**Maturity:** Experimental

Execution starts disabled. All read-only commands work without credentials,
signing keys, or an initialized ledger:

```powershell
python -B -E -m research.assisted --help
python -B -E -m research.assisted investigations
python -B -E -m research.assisted preflight
python -B -E -m research.assisted check-plan openai --preview
python -B -E -m research.assisted check-plan anthropic --preview
python -B -E -m research.assisted status
python -B -E -m research.assisted usage
```

## Private loopback console

```powershell
python -B -E -m research.assisted serve
```

Starts read-only on `http://127.0.0.1:8765/research/operator` serving
`research/operator/{index.html,app.js,app.css}` with strict CSP, no-store
headers, Host/Origin/Sec-Fetch-Site checks, an ephemeral scrypt passphrase
(24–128 printable ASCII chars), one 30-minute bearer session, and 6-attempt
5-minute lockout. Add `--operate` for signed local controls and `--live` only
with explicit authorization for provider dispatch.

## Operator custody and signing

Enroll once using five bare Ed25519 public keys (`scientist`, `implementer`,
`finance`, `operator`, `verifier`) or four (without `implementer`, excluding
offline phases):

```powershell
python -B -E -m research.assisted init C:\ProducerPrivate\assisted-public-keys.json
```

All decisions use `ssh-keygen -Y sign -f <key> -n producer-research-v1 <challenge>`.
Roles: `review`/`reject` (`scientist`), `implementation` (`implementer`),
`budget`/`settle` (`finance`), `execute` (`operator`), `verify`/`dispute`
(`verifier`).

## Provider ceilings (USD nanodollars)

| Snapshot | Input | Cached input | Output | Max hold (512 out) |
| --- | ---: | ---: | ---: | ---: |
| `gpt-5.4-mini-2026-03-17` | 0.75 | 0.075 | 4.50 | $0.008448 |
| `gpt-5.4-2026-03-05` | 2.50 | 0.25 | 15.00 | $0.02816 |
| `claude-haiku-4-5-20251001` | 1.00 | 0.10 | 5.00 | $0.20256 |

Ceilings are bounded to at most $160 inside a $180 envelope ($20 reserve).
Zero live provider calls are authorized.

## PROD-INV-0004 offline custody

Requires `PRODUCER_RESEARCH_BACKUP` pointing to a protected directory on a
separate volume, six distinct human role names, a detached custodian Ed25519
signature (`producer-custody-v1`), zero API usage, and zero external spend.
Use `preflight`, `dossier <phase>`, `phase <custody.json>`, `verify-attempt`,
and `seal-interruption`.
