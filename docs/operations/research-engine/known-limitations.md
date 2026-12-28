# Known limitations and unresolved work

**Maturity:** Experimental

- Zero scientific trials (`PROD-INV-0001..0004`) have been executed yet.
- `science.PAPER` is intentionally empty (`""`), so live `literature`
  retrieval fails closed pending manual verification and SHA-256 pinning.
- No Ed25519 signing authorities have been enrolled, and no live provider
  project (`Producer-Research`), credit eligibility, or spending cap has been
  verified.
- `research/assisted/offline.py` implements custody intake, dual-copy vault,
  preflight, dossier, verification, and interruption sealing; the actual
  `PROD-INV-0004` phase executor intentionally fails closed awaiting
  independent review.
- `research/publication/delivery.py` performs real local loopback static
  verification; external GitHub Pages deployment remains disabled in this
  local checkout.
- Mock-backend findings (`McpServer<MockBackend>`) cannot establish live OBS
  hardware behavior, media rendering accuracy, encoder performance, or user
  editing quality.
- Private SQLite state assumes trusted local OS operators and filesystem ACLs.
