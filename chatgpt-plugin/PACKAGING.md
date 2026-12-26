# Build and package Producer Studio

The plugin uses the repository's existing MCP server. It must ship the matching desktop owner executable because `producer-mcp --studio` forwards its stdio connection to its sibling `producer.exe --studio-mcp`.

On Windows, from the repository root:

```powershell
python scripts/build_release.py --locked
py scripts/package_chatgpt_plugin.py --binaries target/release
```

The build step creates both release binaries from the same source revision. The packaging step copies them into the plugin's `bin/` directory and writes `dist/producer-studio-chatgpt-plugin.zip`.

Do not substitute the published 1.0.1 binaries for binaries built from the current source unless you have confirmed they contain the same `--studio` / `--studio-mcp` protocol and tool catalog. The repository README distinguishes the published release from newer main-branch development.

The ZIP root must contain:
- `plugin.json`
- `mcp.json`
- `skills/producer-studio/SKILL.md`
- `bin/producer.exe`
- `bin/producer-mcp.exe`

The packager checks structure and file presence/size. It does not prove runtime pairing or OpenAI eligibility.
