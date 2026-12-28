# Research agenda: AI-assisted filmmaking with Producer

**Maturity:** Design

This document describes the research questions Producer is built to study, how
results will be evaluated, and the governance rules the project follows. It is
a plan and a description of the open-source system. It does **not** report
benchmark results, completed research trials, user studies, or outside
evaluations, because none have been executed or published for this project.

The [V1 scientific research engine](research/README.md) provides the local,
offline harness for bounded protocol verification. Execution starts disabled,
and zero live provider calls or budgets are authorized.

## Standing priorities

| Direction | An open question | Evidence that would matter |
| --- | --- | --- |
| Long-horizon agentic editing | How reliably can an AI agent carry out multi-step editing tasks without drifting from the request? | Fixed task sets, full run accounting including failed and abandoned runs, and deterministic timeline checks. |
| Deterministic pre-execution verification | Does dry-run verification prevent unintended live state mutations compared with fail-fast sequential dispatch? | `direct == replay` trace equality, zero-leak invariants, golden vectors, and matched baseline comparisons. |
| Token-efficient multimodal orchestration | How can an agent use transcripts, shot boundaries, thumbnails, and short context packs instead of whole recordings? | Measured byte/token budgets, recall on editing targets, and independent quality checks. |
| Real-time multi-camera production | How reliably can cameras and microphones stay synchronized and switched during live recording? | Measured clock drift, interruption recovery records, and hardware provenance. |
| Human control and disclosure | How should proposed edits be reviewed before application, and how should AI-altered media be disclosed? | Reviewable typed plans, safe single-step undo, and verifiable content credentials (C2PA). |

## Selecting investigations

1. Review prior Producer records in [research/index.jsonl](research/index.jsonl),
   including negative results and failures, plus closest published methods.
   State the specific new question and why repetition is justified if repeating.
2. Define baseline, competing hypothesis, resource caps, controls, falsification
   rule, reproducibility requirements, and stopping limit in advance.
3. Evaluate feasibility, measurement quality, novelty, and comparative
   advantage separately. Report regressions and uncertainty. Require
   independent verification before accepting a claim. Retire falsified
   hypotheses within their tested scope and preserve the negative result.

Use explicitly approved resources only under the
[budget policy](docs/operations/research-engine/budget-policy.md). See the
[investigation roadmap](docs/research/investigation-roadmap.md) for ranked
unstarted questions.

## Why this system

Film and video production is long, multi-step work that depends on judgment:
choosing takes, cutting to rhythm and story, matching color and sound, and
delivering several versions. An AI assistant that helps with this work has to
act over many steps, use tools that change real media, and leave a result a
person can check. Producer puts live production, recording, and editing in one
open-source program with a tool interface (a local MCP server and an AI command
bar), so these questions can be studied on a system whose code anyone can read,
run, and change.

## Current boundary

- **Root workspace (`1.1.0-preview.2` on `main`):** `crates/studio-app`,
  `crates/obs-bridge`, `crates/libobs-sys`, and `crates/producer-mcp`.
  Published release is `v1.0.1` for Windows x64; see [README.md](README.md).
- **Connected standalone tools:** listed with SHA-256 hashes in
  [crates/CONNECTED.md](crates/CONNECTED.md) (`media-core`, `media-tools`,
  `media-deliver`, `media-transcript`, `media-captions`, `media-textedit`).
- **Experimental standalone crates:** 34 crates brought in from backup, not
  members of the root workspace and not shipped in `1.0.1`.
- **Research engine V1 (`research/`):** standalone local Python harness
  invoking `crates/producer-mcp/examples/research_probe.rs` over
  `McpServer<MockBackend>`. It does **not** touch live OBS hardware, user
  media, or production credentials.

## Recorded investigations

Zero scientific trials have been executed or published yet.
[research/index.jsonl](research/index.jsonl) records the repository baseline
(`8246d10714d217f84e4279e4edac379392379574`), the V1
[plan-verification protocol](research/experiments/plan-verification.md), and
four unstarted registrations (`PROD-INV-0001` through `PROD-INV-0004`), all
awaiting independent review with execution disabled.

## Research questions

1. **Long-horizon agentic video editing.** How reliably can an AI agent carry
   out a multi-step editing or production task, such as assembling a rough cut
   from a script and a set of takes and then revising it from review notes,
   without drifting from the request? Which steps fail, and where does the
   agent need a person?
2. **Deterministic timeline verification.** Can the result of an automated edit
   be checked by deterministic tests instead of by trusting the agent's own
   report? Examples in the code include checking an exported frame against its
   media, checking an edit against its script, verified copies, loudness and
   quality checks, and shot detection.
3. **Token-efficient multimodal orchestration.** How can an agent work with
   video, audio, transcripts, and images while sending models only what a step
   needs, such as transcripts, shot boundaries, thumbnails, or short context
   packs instead of whole recordings?
4. **Real-time multi-camera production.** How can several cameras and
   microphones, including phones used as cameras, be recorded, synchronized,
   and switched reliably, and what can an assistant safely control during a
   live recording?
5. **Human control and disclosure.** How should proposed edits be shown so a
   person can review, change, or reject them before they are applied, and how
   should AI-generated or AI-altered media be disclosed?

## Where the code relates to these questions

- The desktop app and its assistant: `crates/studio-app`, `studio-ui`, and the
  local MCP server in `crates/producer-mcp`.
- Word-based editing of recordings: `crates/media-textedit`.
- Captions and transcripts: `crates/media-captions`, `crates/media-transcript`.
- Offline checks: `crates/media-tools` (verified copy, loudness, quality
  checks, shot detection).
- Experimental crates such as `crates/media-assemble`, `crates/media-notes`,
  `crates/media-flow`, `crates/media-check`, `crates/media-index`,
  `crates/camera-link`, `crates/studio-room`, and `crates/media-trust`. These
  are standalone and not yet connected to the app.

## Evaluation methodology

The project intends to evaluate agents and tools in a way others can repeat:

- **Fixed inputs.** Use media or synthetic plans that can be shared legally,
  and record the source and license of each item. Do not evaluate on private
  recordings.
- **Task sets.** Write each task as a starting state, an instruction, and a
  description of an acceptable result.
- **Deterministic checks first.** Score results with checks on the state hash,
  timeline structure, durations, frame content, loudness, and sync, and keep
  the check output.
- **Human review.** Where quality is a matter of judgment, have people compare
  results, blind where possible, and report how many reviewers and tasks were
  used.
- **Record the setup.** Report the app commit, model and version, prompts or
  tool settings, hardware, and date.
- **Report failures.** Count failed and abandoned runs, not only successful
  ones.

## Safety, transparency, and privacy

- **Human in the loop.** Automated edits are proposed and reviewed before they
  become final. Changes keep originals intact and remain undoable or
  reproducible.
- **Disclosure of AI content.** AI-generated or AI-altered media should be
  identifiable. `crates/media-trust` works with content credentials (C2PA).
- **Local-first execution.** Media processing runs on the user's own PC.
- **Private details stay private.** Builds and assistant messages exclude user
  paths, PC names, keys, and billing records.
- **Honest reporting.** State clearly what was tested and on what, and never
  describe untested hardware or services as working.

## Reproducible offline checks

```powershell
cargo build --frozen -p producer-mcp --example research_probe
cargo test --locked -p producer-mcp
python -B -E -m unittest discover -s research -v
python -B -I -m unittest discover -s research/release -v
node research/verify-evidence.mjs
```

## Open source

Producer is licensed under the GNU General Public License v2.0 (see `LICENSE`).
The Rust crates declare `GPL-2.0-or-later`. It builds on libobs from OBS
Studio, which is GPL-2.0-or-later.

## Funding and affiliation

This agenda does not claim any academic affiliation, institutional partnership,
or grant. Any application for research support should describe the applicant's
actual affiliation and the actual state of the work.
