# Cue UI and UX audit

The target is a simple, polished teleprompter: the script is the main surface; reading controls stay easy to reach; editing and settings must not interrupt a take unexpectedly or lose work. Existing Markdown, voice following, timed playback, mobile layouts, and local-network access remain part of the scope.

| Requirement | Current behavior | Verification |
| --- | --- | --- |
| A clear reading surface without a separate title | Warm reading type, one highlighted line, subdued readable context; short wraps are balanced without changing authored line breaks or Markdown emphasis. | Desktop, phone, small-phone and landscape captures; Markdown unit/browser checks. |
| Simple, reachable phone controls | Centered primary playback button, visible Scripts/Edit/Voice/More labels, a larger timeline target, fullscreen under More, explicit Exit in focus mode. | Geometry, touch and keyboard checks; visual review at 390x844, 360x640 and 844x390. |
| Controls explain the active reading mode | Voice shows matched-word progress and microphone state. Timing controls are shown only for timed reading; changing modes preserves the stored options. | Voice/settings browser checks; visual review of voice idle, permission error and settings. |
| Settings do not silently advance a take | Opening settings pauses playback and releases speech capture. Header and Done action remain visible while settings scroll. | Playback hold and microphone-release regressions; phone settings capture. |
| Editing protects the user's work | Close, Cancel, Escape and outside dismissal request confirmation when edits are unsaved. Keep editing restores the text and focus. Import errors stay with the form. | Editor interruption, import-error, Markdown and persistence tests. |
| Keyboard access works predictably | Editor tabs have selected states, panel relationships and arrow navigation. More exposes a menu, supports arrow navigation and Escape, restores focus and does not alter reading speed. | Keyboard and focus browser checks. |
| Phone keyboards do not hide actions or cover text | A compact editor retains text and Save; optional library naming gets its own space while expanded. | A 390x320 keyboard-viewport regression and rendered review. |
| Scripts are easy to find and identify | Most recently changed scripts appear first, the current script is identified, search can be cleared without leaving the input. | Library/search/persistence checks and a phone library capture. |
| Existing reading and device flows still work | Voice alignment and smooth motion, playback speed, seeking, countdown, looping, mirroring, themes, exports and local-network handoff remain available. | Full regression suite and a generated-audio read-through. |

## Design decisions

- Keep Manrope and the existing forest palette. This is a reading tool; decorative imagery, oversized product headings, and added dashboard panels would compete with the script.
- Make secondary actions discoverable through labels and progressive disclosure. All existing capabilities remain available.
- Preserve confirmed voice progress separately from the small interpolated visual lead. UI refinements must not reintroduce lag or mark unheard words as read.
- Use generated speech for audio verification. No live microphone recording is needed for development checks.

## Evidence and limits

Rendered captures are saved under `temp/cue-refined-*` and `temp/cue-polish-*`. Automated checks live in `tests/`, especially `ux-refinement.spec.mjs`, the voice and motion regressions, and the phone/network tests. The final verification outcome is recorded in `TODO.md`.

Browser emulation verifies responsive layout and interaction. It does not replace an on-device microphone or certificate-trust check; phone microphone access still uses the documented HTTPS setup. Scripts remain local to their browser origin.

Final outcome: production build succeeded, 22 unit tests and 34 browser tests passed. The compact editor passed a separate WebKit check at 390x320 for both script and library-name editing. The generated local-speech run completed 20/20 words, measured zero pixel drift during its pause, and released its microphone. All requirements in the table above have direct rendered or runtime evidence; no known required fixes remain from this audit.
