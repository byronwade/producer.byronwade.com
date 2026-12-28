# Producer workbench

The sidebar and the window caption share one background. The caption holds the project, the current document, its save state and the recording controls. The inset work surface starts with open views and the tools for the current view. This follows the [Thorbis shell](https://design.thorbis.com/#shell) and [room layouts](https://design.thorbis.com/#rooms).

## Moving around

- **Edit** opens the source clip. **Film** opens the project's multitrack timeline. Switching between them keeps the same edit document and the current source. Use **Clip** on the timeline toolbar to load the selected clip's original.
- To find **Film** with the keyboard, press **Ctrl+K**, type **Film** and press **Enter**. It is also under **More places** in the project menu and in the **+** menu when away from the timeline.
- **Ctrl+Tab** switches open views. **Ctrl+W** closes a view while keeping the project's contents. On a narrow screen the sidebar becomes a bottom bar. **More** opens the remaining places and Settings.
- In the Windows app, drag the empty part of the caption to move the window. Double-click it to maximize or restore. The middle window button changes with Windows, including when Windows itself resizes the app. Closing goes through Producer's normal save and shutdown checks.

## Verification

Use a new disposable folder for each run. These checks use simulated capture. They require Windows, WebView2, Edge and Python Playwright.

```powershell
cargo build --locked -p studio-app --bin producer
$env:PRODUCER_VERIFY_EXE = (Resolve-Path target/debug/producer.exe).Path
$env:PRODUCER_ARTIFACT_DIR = Join-Path (Get-Location) ("target/workbench-" + [guid]::NewGuid())
$env:PRODUCER_AUTH_HOME = Join-Path $env:PRODUCER_ARTIFACT_DIR "account"
python scripts/verify_workbench_ui.py
python scripts/verify_workbench_ui.py --native
```

The layout check captures the work surface at 1440×900, 960×540, 940×500 and 390×844. It checks clipping, keyboard access, the positions of Record and Go live, Film navigation and the available themes. A set `PRODUCER_UI_DIR` overrides the gateway's embedded files for iteration. Leave it unset to test the build.

The native check briefly shows its own test window. It reads maximize and minimize state from Windows, checks the restore glyph and verifies a clean close. It always uses the bundled UI. Neither check requires a personal library, a connected account or real recording hardware.
