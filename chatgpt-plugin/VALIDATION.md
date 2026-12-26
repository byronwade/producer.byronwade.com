# Producer Studio — Pre-submission validation

Review basis: Producer repository source and OpenAI plugin packaging/desktop-only submission documentation, checked 2026-12-26.

## Source verification

- Existing local MCP crate: `crates/producer-mcp`.
- Existing desktop MCP owner: `crates/studio-app/src/studio_mcp.rs`.
- Existing tool catalog: `crates/studio-app/src/studio_mcp/catalog.rs`.
- Existing local bridge mode: `producer-mcp --studio`.
- Existing desktop owner mode: `producer.exe --studio-mcp`.
- Existing build script builds both `studio-app` and `producer-mcp`.
- Existing Connected apps workflow provides temporary session, pairing code, operator approval, permission mode, revision-bound edits and disconnect.

## Package checks

- Portable root manifest: included.
- Root `mcp.json`: included with stdio transport.
- MCP command: packaged `bin/producer-mcp.exe --studio`.
- Companion desktop executable: packaged `bin/producer.exe` in the same folder.
- Skills directory: included.
- Binary platform: Windows x64 release artifacts from one source revision.
- Credentials and secrets: none included.
- No remote endpoint, API key, OAuth client secret, or media upload path is declared.

## Safety and capability checks

- Local app must be open and explicitly authorize a temporary Connected apps session.
- Pairing code approval occurs in Producer, not in ChatGPT.
- Tool schemas and permission annotations are provided by the existing server catalog.
- The owner process scopes tools to the current project and temporary session.
- Edits are revision-bound; protected edits require in-app approval.
- The MCP interface does not expose raw media frames, microphone audio, arbitrary filesystem reads, device pairing, output start/stop, publishing, or script execution.
- The package skill documents these boundaries and prohibits claims that the model has watched/listened to raw media.

## External blockers

1. OpenAI local-MCP public submissions are restricted to approved partners. Confirm organization allowlisting.
2. Build the matching Windows binaries locally with `python scripts/build_release.py --locked`.
3. Run the packaging script with the directory containing both executables.
4. Test the exact ZIP on a clean Windows desktop with Producer pairing and a disposable project.
5. Run OpenAI Platform upload validation and resolve all portal findings.
6. Complete developer/business identity verification and review attestations.

## Verification status

Repository source and the MCP tool catalog were inspected. Package files and validators are authored on a feature branch. The release executables are not committed to Git and have not been built or packaged in this GitHub-only session. No end-to-end local pairing test or OpenAI Platform scan has been performed. No submission or approval is claimed.
