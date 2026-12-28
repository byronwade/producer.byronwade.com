# Producer research publication console

**Maturity:** Experimental

Use `python -B -m research.publication` to project independently reviewed
editions into `docs/research/catalog.json`. Never hand-edit `catalog.json`.

## Inspect

```powershell
python -B -m research.publication --help
python -B -m research.publication status
python -B -m research.publication verify-source
```

By default private state lives in `research/.state/publication/`. Pass
`--state DIRECTORY` before any subcommand for an external protected directory.

## Separation of roles

Enroll once with bare Ed25519 public keys (`scientist`, `publisher`, and
optional `release`):

```powershell
python -B -m research.publication trust C:\ProducerPrivate\reviewers.json
```

Signing namespace is `producer-publication-v1` using system OpenSSH
`ssh-keygen -Y sign`. Scientific review (`scientist`), disclosure approval or
withdrawal (`publisher`), and production promotion (`release`) require distinct
keys.

## Local preview and delivery

After `stage`, `submit`, `review`, and `approve`, the delivery queue writes
only `docs/research/catalog.json` atomically, verifies the served static
portal on an ephemeral loopback port (`127.0.0.1:0`), confirms the
`data-research-portal="producer-v1"` marker and canonical catalog bytes, and
records a local `preview` receipt. External production deployment fails closed
unless explicitly authorized and configured.
