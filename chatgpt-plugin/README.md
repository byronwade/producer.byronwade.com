# Producer Studio for ChatGPT

A desktop-only ChatGPT plugin that packages Producer's **existing** local MCP server. It does not create a second OBS control plane or a cloud media service.

## How the integration works

The package includes the two matching Windows release executables:

- `bin/producer-mcp.exe` — the existing MCP stdio bridge.
- `bin/producer.exe` — the desktop owner process that hosts the live Studio connection.

The root `mcp.json` launches:

```text
producer-mcp.exe --studio
```

Producer's existing `--studio` mode forwards stdio to its sibling `producer.exe --studio-mcp`. The desktop application owns the real project and applies all changes. The operator starts a temporary session in **Connected apps**, chooses permissions, compares a pairing code and approves the connection. The mock MCP backend is not used.

## Included MCP capabilities

The existing Studio MCP catalog exposes:
`studio_connect`, `studio_inspect`, `studio_scene`, `studio_compose`, `studio_layer`, `studio_grade`, `studio_motion`, `studio_performance`, `studio_direct`, `studio_model`, `studio_shot`, `studio_movie`, `studio_undo`, and `studio_disconnect`.

The server returns schemas and permission annotations for each tool. Its owner process validates inputs, scopes references to a temporary session, applies permission modes, and requires operator review for protected operations. Tool schemas returned by the live server remain authoritative.

## Platform and prerequisites

- Windows desktop only; this package contains Windows executables.
- Producer must be open from the same installation folder as the packaged executables.
- Use a build from the same source revision for both executables.
- The user must start a session in Producer's **Connected apps** panel and approve the pairing code.
- Blender is required only for compatible local shot-render workflows.
- A public submission containing local stdio MCP requires OpenAI's local-MCP partner eligibility and organization allowlisting.

## Build and package

From the repository root on Windows, build the two release binaries:

```powershell
python scripts/build_release.py --locked
```

Then package those exact binaries:

```powershell
py scripts/package_chatgpt_plugin.py --binaries target/release
```

The packager verifies both executable files exist, copies them into the plugin's `bin/` directory, validates the portable manifest and local stdio configuration, and creates:

`dist/producer-studio-chatgpt-plugin.zip`

The archive root contains `plugin.json`, `mcp.json`, `skills/`, and `bin/`. Do not upload a ZIP of the whole source repository.

## Local test

1. Extract the generated ZIP to a clean Windows test folder.
2. Launch `bin/producer.exe`.
3. Open **Settings → Accounts → Connected apps** and start a session with **View only** first.
4. Configure/test the local MCP package in the supported ChatGPT desktop environment.
5. Call `studio_connect`, compare the code in both places and approve it inside Producer.
6. Verify `studio_inspect` returns current scene metadata.
7. Test one small graphic proposal in **Review each edit** mode, approve it in Producer, and inspect the result.
8. Test disconnect, session expiry, stale revisions, and an active-output lock.
9. Repeat the clean-install test with the exact ZIP intended for submission.

Do not test on an important production project. Use a disposable project and independent copies of any media.

## Submission

OpenAI currently treats local stdio MCP packages as desktop-only. Local MCP submissions are limited to approved partners; ask your OpenAI representative to allowlist the submitting organization before attempting public submission. The OpenAI Platform portal must scan and validate the uploaded ZIP. A successful local structural check is not OpenAI approval.
