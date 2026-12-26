# Research agenda: AI-assisted filmmaking with LogicCut Studio

This document describes the research questions LogicCut Studio is built to study, how results would be evaluated, and the practices the project follows. It is a plan and a description of the open-source system. It does not report benchmark results, user studies, or outside evaluations, because none have been published for this project.

## Why this system

Film and video production is long, multi-step work that depends on judgment: choosing takes, cutting to rhythm and story, matching color and sound, and delivering several versions. An AI assistant that helps with this work has to act over many steps, use tools that change real media, and leave a result a person can check. LogicCut Studio puts live production, recording, and editing in one open-source program with a tool interface (a local MCP server and an AI command bar), so these questions can be studied on a system whose code anyone can read, run, and change.

## Research questions

1. **Long-horizon agentic video editing.** How reliably can an AI agent carry out a multi-step editing or production task, such as assembling a rough cut from a script and a set of takes and then revising it from review notes, without drifting from the request? Which steps fail, and where does the agent need a person?
2. **Deterministic timeline verification.** Can the result of an automated edit be checked by deterministic tests instead of by trusting the agent's own report? Examples in the code include checking an exported frame against its media, checking an edit against its script, verified copies, loudness and quality checks, and shot detection.
3. **Token-efficient multimodal orchestration.** How can an agent work with video, audio, transcripts, and images while sending models only what a step needs, such as transcripts, shot boundaries, thumbnails, or short context packs instead of whole recordings?
4. **Real-time multi-camera production.** How can several cameras and microphones, including phones used as cameras, be recorded, synchronized, and switched reliably, and what can an assistant safely control during a live recording?
5. **Human control and disclosure.** How should proposed edits be shown so a person can review, change, or reject them before they are applied, and how should AI-generated or AI-altered media be disclosed?

## Where the code relates to these questions

- The desktop app and its assistant: `crates/studio-app`, `studio-ui`, and the local MCP server in `crates/logiccut-mcp`.
- Word-based editing of recordings: `crates/media-textedit`.
- Captions and transcripts: `crates/media-captions`, `crates/media-transcript`.
- Offline checks: `crates/media-tools` (verified copy, loudness, quality checks, shot detection).
- Experimental crates brought in from the private development backup, such as `crates/media-assemble`, `crates/media-notes`, `crates/media-flow`, `crates/media-check`, `crates/media-index`, `crates/camera-link`, `crates/studio-room`, and `crates/media-trust`. These are standalone and not yet connected to the app. See the README.

## Evaluation methodology

The project intends to evaluate agents and tools in a way others can repeat:

- **Fixed inputs.** Use media that can be shared legally, and record the source and license of each clip. Do not evaluate on private recordings.
- **Task sets.** Write each task as a starting project, an instruction, and a description of an acceptable result.
- **Deterministic checks first.** Score results with checks on the project and the exported media (timeline structure, durations, frame content, loudness, sync), and keep the check output.
- **Human review.** Where quality is a matter of judgment, have people compare results, blind where possible, and report how many reviewers and tasks were used.
- **Record the setup.** Report the app commit, model and version, prompts or tool settings, hardware, and date.
- **Report failures.** Count failed and abandoned runs, not only successful ones.

No results from this methodology are published yet. Any future result should link to the commit, inputs, and scripts that produced it.

## Safety, transparency, and privacy

- **Human in the loop.** Automated edits are meant to be proposed and reviewed before they become final. Features that change media should keep the original and make changes that can be undone or reproduced.
- **Disclosure of AI content.** AI-generated or AI-altered media should be identifiable. `crates/media-trust` works with content credentials (C2PA) and records generated parts.
- **Local-first execution.** Media processing is designed to run on the user's own PC. Network access is limited to features that need it, such as signing in to an AI provider, model plugins, or collaboration.
- **Private details stay private.** Builds and assistant messages are checked so that the user's home folder and PC name are not exposed, and keys are kept out of logs and messages.
- **Honest reporting.** Documentation should say what was tested and on what, and should not describe untested hardware or services as working.

## Open source

LogicCut Studio is licensed under the GNU General Public License v2.0 (see `LICENSE`). The source, build scripts, and tests are in this repository so that others can reproduce, inspect, and extend the work.

## Funding and affiliation

This agenda does not claim any academic affiliation, institutional partnership, or grant. Any application for research support should describe the applicant's actual affiliation and the actual state of the work.
