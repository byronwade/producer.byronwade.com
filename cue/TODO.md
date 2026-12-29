# Cue implementation

## Restore line reading

- [completed] Remove word highlighting and restore the previous natural pacing.
- [completed] Verify the restored reader and reopen the app.

Restored the previous whole-line highlight and punctuation-aware pacing. Removed the word-mode control and ignore saved word-mode preferences. Production build and all 22 unit tests passed. A browser check confirmed full-line highlighting, playback, pause, and migration from saved word mode. Reopened Cue through its launcher.

## Word-by-word reading (reverted)

- [completed] Define word highlighting and reading flow while preserving Markdown and voice following.
- [completed] Implement word focus, direct word seeking, and a simple reading-style control.
- [completed] Verify timing, highlighting, pause/resume, and phone layouts, then open the updated app.

This experiment was reverted at the user's request. The reader again highlights a whole line and uses the earlier punctuation-aware pacing. The verification below records the experiment before its reversal.

Verification: production build passed; 23 unit and 39 browser checks passed. The generated-audio check completed all 20 words with exactly one highlighted word throughout, reached the final highlighted word, held with zero pixel drift during silence, and released the microphone. Desktop and phone captures were reviewed. The updated app was opened through Start-Cue.ps1.

## UI and UX refinement

- [completed] Audit current desktop, phone, editing, and reading states against the simplified teleprompter experience.
- [completed] Refine hierarchy, reading controls, feedback, and interruption-safe editing.
- [completed] Verify the refined flows visually and with targeted browser checks, then audit remaining requirements.

Implemented: centered phone playback and labeled navigation; legible context text and balanced short-line wrapping; separate voice progress from timed duration; relevant settings per reading mode with fixed Done action; explicit touch exit from focus mode; pausing and microphone release when opening settings; guarded unsaved editor dismissal and inline import errors; keyboard editor tabs and action menus; current-script identification, recent-first ordering, and clearable library search.

Final UI verification: production build passed; all 22 unit tests and 34 serial browser tests passed. The compact 390x320 editor was also verified in WebKit, including library-name editing with the keyboard viewport. Reviewed desktop, phone, small-phone, landscape, library, settings, editor, unsaved-change and microphone-error captures. The generated-speech check completed all 20 words, held still during the pause (zero measured pixel drift), and released the microphone. Voice latency stayed at 1.14 words in the controlled regression. The full requirement/evidence audit is in `UI-AUDIT.md`; no known required UI fixes remain from this audit.

## Voice-flow refinement

- [completed] Measure uneven motion and tracking with a repeatable spoken-phrase regression.
- [completed] Fix confirmed jumps and reduce the voice-to-reader lag identified by the user.
- [completed] Verify continuous reading, pauses, corrections, and the complete audio path.

Findings: constant phrase updates caused short scrolling bursts. Voice movement now preserves velocity. The matcher also skipped to a later repeated sentence because it discarded matching candidates at or behind the current word; it now compares those candidates and anchors new sessions at the selected starting word. Audio capture now sends 80 ms batches instead of 200 ms. A separate visual position estimates the speaker's pace between matches, with a 1.5-word maximum lead; saved progress and completion still require recognized words.

Latency regression: a 200-wpm reader with 350 ms simulated recognition delay fell 2.53 words behind with the old movement. With pace interpolation, the same browser test measured approximately 1.1 words behind and no drift during its pause. This is controlled browser evidence, not a measurement of a live user's microphone.

Final verification: production build passed, 21 unit tests passed, and all 24 serial browser tests passed (including phone layouts, WebKit, secure voice controls, repetitions, corrections, natural pacing, and measured motion/latency). The final latency run measured 1.15 words behind. The generated WAV completed all 20 words through the real local recognition path, held its position during silence, and released the microphone at completion. HTTP and trusted HTTPS local-network addresses remain active.

## Voice following and smooth scrolling

- [completed] Reproduce jitter with a browser regression test and verify speech API requirements.
- [completed] Fix scrolling continuity and implement stable spoken-word alignment.
- [completed] Add microphone controls, pause/resume handling, and secure phone access where supported.
- [completed] Verify voice events, errors, silence, manual seeking, scrolling, and existing features.

Reproduction: the 60-wpm heading-to-paragraph browser test detected a 9.94-pixel backwards target jump. Interpolating between adjacent line centers removed the reversal. Pixel motion now has one requestAnimationFrame owner rather than restarting a CSS transition on every progress update.

Voice verification: all 13 unit tests and 21 browser tests passed. The scrolling regression passed three consecutive runs. A real audio-path check used a generated spoken WAV through Chromium microphone capture, an AudioWorklet, the local WebSocket connection, Vosk, and the script matcher: all 20 words were reached; the reader held for 3.7 seconds during the deliberate silence; microphone tracks were released at completion. No live user microphone was recorded during testing. Local speech runtime and model are installed; HTTP remains on 5173 and optional trusted HTTPS for phone microphones is on 5443. Certificate trust on a physical phone remains a user setup step. The earlier browser-service audio check returned no transcript, so on-computer recognition is the default for English.

## Simplified reader and Markdown

- [completed] Review the reader, formatting model, and existing controls.
- [completed] Make Markdown formatting and natural, punctuation-aware pacing drive the script.
- [completed] Simplify the interface, remove titles from the reader, and keep existing features available.
- [completed] Verify Markdown, natural pacing, playback, mobile layouts, and local network delivery.

Verification: production build passed; 7 unit tests and 14 browser tests passed (13 Chrome, 1 WebKit). Coverage includes Markdown styling and spoken counts, optional library names, no title in the reader, safe handling of HTML, punctuation and paragraph pauses, steady pacing, exact ten-second seeking, retained controls, phone sizing, touch seeking, and LAN script transfer. Existing scripts and the network address remain available.

Direction: a single reading surface, one compact action bar, and one playback bar. Script library and reading options are opened only when needed. No script title, promotional heading, sidebar, or repeated status text surrounds the prompter. Script names are optional library metadata; Markdown headings belong to the script itself. Keep the existing neutral/forest palette and readable Manrope text.

## Mobile and local network refinement

- [completed] Review the existing app, Thorbis interface guidance, and local network setup.
- [completed] Refine the visual system and phone layouts, touch controls, and accessible sheets.
- [completed] Add local network serving and a simple device connection flow.
- [completed] Verify desktop, phone portrait/landscape, browser behavior, and network access; update launch instructions.

### Mobile and network verification

- Production build passed. All 3 engine tests and 11 browser tests passed (10 Chrome, 1 WebKit phone).
- Tested portrait at 320x568, 360x640, 390x844, and 430x932; landscape at 844x390; tablets at 768x1024 and 1024x768; desktop at 1280x800 and 1440x900. Playback stays in view without document overflow.
- Verified touch scrolling pauses and seeks, keyboard focus remains within sheets, and the editor's save action remains visible in a reduced viewport.
- Verified QR script handoff to an isolated phone browser on ordinary HTTP at the actual LAN address, including Unicode, local saving, duplication, and reload persistence.
- Confirmed requests to http://YOUR-PC-ADDRESS:5173 return the production app; /src/App.tsx returns 404 and the home-screen icon returns 200.
- Production server is running from the installed Node executable covered by the existing Windows firewall allowance. No firewall settings were changed. Replaced only the two verified, project-owned Vite processes, and retained the original port and browser storage origin.
- Verified Windows launcher reuse and reopened the finished app. Browser emulation is not a physical phone or router-isolation test.

Design direction: retain Cue's mint identity and the Spotify-inspired lyric stage, with neutral graphite chrome, warm white reading type, 13–16px interface text, 48px phone targets, a consistent 4px spacing scale, and one clear primary action. Mobile gets its own bottom navigation and bottom sheets. These choices adapt the hierarchy, touch target, typography, and quiet-surface principles at https://design.thorbis.com to a reading studio.

- [completed] Set up the local app and define the visual design.
- [completed] Build the script library, teleprompter playback, settings, and keyboard controls.
- [completed] Verify playback and persistence, check desktop and mobile layouts, and document local launch.

## Verification

- Production build passed (`npm run build`).
- Three engine tests passed (`npm test`).
- Five serial Chrome browser tests passed (`npx playwright test`).
- Browser checks cover creating/editing/saving/reloading/duplicating/exporting/deleting scripts; measured WPM; pause and seek; countdown and loop; themes, mirroring, and alignment; keyboard control; native fullscreen; desktop and mobile playback visibility.
- Desktop checked at 1440 × 900 and 1280 × 800; mobile at 390 × 844. Screenshots are in `test-results/`.
- The desktop viewport has no horizontal or vertical overflow at 1440 × 900, and all observed resource requests are local.
- Windows launcher verified both reusing the existing app and starting a fresh hidden server on port 5174. The temporary server was stopped after verifying its process identity; the main app remains on port 5173.

## Environment note

The shared toolkit's snapshot succeeded. Its reservation and job runner both failed because its configured project roots refer to a missing older workspace. No root configuration was changed. Build and test commands use the existing authorized workspace and direct process exit evidence instead.

## Design

Cue is a private rehearsal studio for people recording videos, presenting, or practicing a talk. The primary task is to paste words and read at a comfortable pace.

- Palette: studio #111313, panel #191c1b, border #2b302d, text #f2f4ef, muted #929b96, mint #b9edb6; the lyric stage fades from #245d4c to #173d34.
- Typography: locally hosted Manrope for controls and bold lyrics; system monospace for timers and shortcut keys.
- Layout: quiet script library on the left, dominant lyrics stage and playback controls in the middle, compact reading controls on the right. On smaller screens, settings and the library move into drawers.
- Signature: a large, smooth-scrolling field of lyrics with one bright current line, faded context, and a mint cue mark. It reflects the requested Spotify lyrics reading experience while retaining teleprompter control.
- Keep settings task-specific and make time, speed, and current position visible. No decorative data or stock imagery.
