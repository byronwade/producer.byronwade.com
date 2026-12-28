# Ranked Producer research questions

**Maturity:** Design

All questions below remain unstarted proposals. None confers execution
permission or spending authority.

| Rank | Question in brief | Primary direction |
| --- | --- | --- |
| 1 | Dry-run pre-execution verification vs fail-fast sequential dispatch (`PROD-INV-0001..0003`) | Deterministic verification |
| 2 | Multi-step drift detection and interactive latency (`PROD-INV-0004`) | Long-horizon agentic editing |
| 3 | Semantic vs schema-only plan validation on timeline edits | Deterministic verification |
| 4 | Context-pack size vs edit-target recall using transcripts and shot bounds | Token-efficient multimodal orchestration |
| 5 | Deterministic frame/loudness checks vs agent self-reports after export | Deterministic verification |
| 6 | Multi-camera clock drift and reconnect recovery under live switching | Real-time multi-camera production |
| 7 | Word-edit cut smoothness across silence/filler heuristics | Long-horizon agentic editing |
| 8 | Review UI clarity and false-approval rates under proposed batch edits | Human control and disclosure |
| 9 | C2PA provenance survival across export/transcode presets | Human control and disclosure |
| 10 | Cross-session undo safety across scene removal, restore, and nested scenes | Human control and disclosure |

## Rules for any protocol

- Freeze dataset manifest, code revision, metrics, holdouts, tolerances, and
  stopping rule before inspecting outcomes.
- Compute paired effects with exact integers/rationals where applicable; hold
  out entire source families before calibration.
- Report failed, timed-out, and abandoned runs alongside successes.
- Keep synthetic mock-backend studies strictly separate from live hardware or
  real media studies.
