# Cue

A private, local teleprompter with a simple reading view. Paste a Markdown script, choose a pace, and read with one clear line in focus.

Producer has its own copy of Cue inside it, with shared scripts and live screens. See [docs/Teleprompter.md](../docs/Teleprompter.md). This page describes Cue on its own.

## Open the app

**On this Windows computer, double-click `Start-Cue.cmd`.** It builds updated files when needed, opens http://127.0.0.1:5173, and serves Cue to your local network. The server runs quietly in the background and is reused on subsequent launches.

**On your phone or tablet:** connect to the same home network and open **http://YOUR-PC-ADDRESS:5173**. Alternatively, use **More (⋯) → Open on another device** to scan a QR code. The connection sheet always shows the current address; the computer's address may change after a router reconnect. Keep the computer on and Cue's server running.

Choose **Include script** in the connection sheet to send the current script. The receiving device shows a preview before saving its own copy. This creates a random, temporary link on your computer, expires after 20 minutes, and is cleared when the server stops. Edits on different devices remain independent.

Or, from this folder:

```sh
npm install
npm run build
npm start
```

Open a local or network address shown in the terminal. Node.js 22 LTS or newer is recommended. With dependencies installed, Cue works without an internet connection. Fonts, icons, and QR codes are served locally. `npm run dev` runs the development server; the Windows launcher uses the production server, which serves only built application files.

## What you can do

- Create, paste, edit, search, duplicate, and delete scripts. Names are optional and appear only in the library; a new script gets a name from its first line.
- Format with Markdown headings, **bold**, *italics*, lists, quotes, inline/fenced code, strikethrough, and link labels. The editor has formatting buttons and a preview.
- Import `.txt` or `.md` files, and export `.md` files with their original formatting preserved.
- Play, pause, restart, seek on the timeline, click any line, or move one line at a time.
- Set an exact speed from 40–300 words per minute. Script duration adjusts to your pace.
- Natural pacing adds brief pauses at commas, sentence endings, headings, and paragraph breaks. The overall reading rate remains the selected WPM. Turn it off in Reading settings for a steady pace.
- Switch between line-by-line lyrics and continuous scrolling.
- Change text size, line spacing, alignment, and color theme.
- Mirror horizontally or flip vertically for a physical teleprompter.
- Add a reading guide, 3/5/10-second countdown, or repeat the script.
- Enter focus mode or browser fullscreen, with a focus fallback for phone browsers that do not support native fullscreen.
- Use the compact toolbar, touch-friendly settings sheets, and portrait/landscape layouts on phones. Swipe the reading area to find your place.
- Reading settings pause the current take, keep the Done action visible, and show only the controls relevant to timed or voice reading. Voice progress shows matched words rather than a fixed-speed time estimate.
- Closing an editor with unsaved changes lets you keep editing or discard them. Arrow keys switch editor tabs and navigate the More menu. The phone editor compacts around the on-screen keyboard.
- Open Cue anywhere on the local network, scan a connection QR code, or send a temporary script link to another device.
- Keep scripts, settings, and reading positions in this browser on this device.

Your scripts are stored in browser local storage. They are not sent to a server unless you explicitly choose **Include script**, which holds that single copy temporarily on your own computer. Clearing browser data or switching to another browser/origin does not preserve local copies. Use **More (⋯) → Export Markdown** for a backup. A storage warning appears if saving is unavailable. Switching tabs pauses a running take.

Markdown formatting symbols and link destinations are excluded from spoken word counts and timing. Raw HTML is not rendered or executed. Markdown headings are part of your script; the separate library name never appears in the teleprompter. Plain-text scripts continue to work, and existing saved scripts are retained.

For example, paste this into **Edit script**. The **Preview** tab shows the formatting before you save:

```md
Take a **slow breath**.
Speak *like yourself*.

- One thought at a time.
- Let the words land.

> There is no rush.
```

The launcher uses an installed Node runtime when available. On this computer, its existing Windows firewall allowance covers the private network. On another computer, allow that runtime on the private network if Windows prompts. Cue does not configure router port forwarding or require a cloud account. Guest Wi-Fi networks may isolate devices from each other.

## Follow your voice

1. Open Cue at **http://127.0.0.1:5173** on the computer running it.
2. Select **Voice** in the top bar, then press **Play** and allow microphone access.
3. Read your script. Matched words advance it; pauses and unrelated speech hold your place. Press Pause to release the microphone. Tapping a line or dragging the timeline pauses listening so you can choose a new starting point.

The reader learns your pace and eases between speech updates to reduce lag. A small visual lead is limited to 1½ words beyond the last match, stops extending when speech becomes quiet or matching stops, and never marks unrecognized words as read. Repeated phrases are matched against your current place so they do not skip to a later copy of the sentence.

English voice following uses an on-computer Vosk recognizer when the local speech runtime is installed. Audio travels only to this computer over the local connection and is processed in memory; Cue does not record audio or save transcripts. This works with microphone-capable browsers including Chrome, Edge, and Safari. Other languages, or installations without the local runtime, can use the browser's speech service, which may process audio online. The mode is stated below the player before listening starts. Choose **Set pace** to return to automatic scrolling.

Local recognition is installed on this computer. For a fresh copy, run `npm run setup:voice` once (Python is required; the runtime and English model download need internet). Restart Cue afterward. The downloaded runtime and model are kept in `.voice-runtime` and `.voice-models`, separate from scripts. The small English model is provided by [Vosk](https://alphacephei.com/vosk/models) under Apache 2.0.

Phones require a trusted HTTPS page for microphone access. Open **http://YOUR-PC-ADDRESS:5173/voice-setup** on the phone and follow its certificate instructions, then use **https://YOUR-PC-ADDRESS:5443**. The setup screen can transfer the current script to the secure address. The certificate authority is generated for this computer and stored privately in `.cue-tls`; it is never installed automatically. Install it only on your own devices, and remove its trust when no longer needed. HTTP and HTTPS keep separate browser storage.

The local HTTP server remains available for reading without the microphone. No router port forwarding or cloud tunnel is used.

For an end-to-end local-audio check, run `powershell.exe -File scripts/create-speech-fixture.ps1` and `node scripts/real-speech-smoke.mjs`. It uses a generated WAV with a deliberate silent interval, never the real microphone.
The generator also writes word-onset timings beside the WAV. Setting `CUE_SPEECH_TRACE=1` for the smoke check saves its generated-speech events and reading positions in `temp/voice-flow-trace.json` for diagnosis; the app itself does not save speech.

## Keyboard controls

| Key | Action |
| --- | --- |
| Space | Play / pause |
| Left / right | Previous / next line |
| Down / up | Slower / faster by 10 wpm |
| J / L | Back / forward 10 seconds |
| − / + | Smaller / larger text |
| Home | Restart |
| F | Toggle focus mode |
| M | Mirror text |
| ? | Keyboard shortcuts |
| Escape | Close a dialog or leave focus mode |

Shortcuts stay out of the way when typing in a field. Arrow-key presentation remotes also work.

## Build and verify

```sh
npm run build
npm test
npx playwright test
```

The browser tests run serially in installed Google Chrome and Playwright WebKit. They cover script persistence, editing, exports, playback timing, countdown, looping, keyboard controls, native fullscreen, phone portrait/landscape sizes, accessible sheets, ordinary HTTP LAN use, QR handoff, and invalid transfer requests. To install the WebKit test runtime on a new machine, run `npx playwright install webkit`. Browser simulation is not a physical-device test.

`npm run preview` is an optional static preview; use `npm start` or the Windows launcher for network discovery and script handoff. `Start-Cue.ps1 -Port 5174` starts Cue on an alternate port if needed; a different port has separate browser storage.

## Design reference

The phone refinement applies [Thorbis's interface principles](https://design.thorbis.com): readable interface type, clear hierarchy, generous touch targets, restrained surfaces, and navigation suited to the host. Cue keeps its own mint identity and Spotify-inspired reading stage.
