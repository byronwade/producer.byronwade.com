# Teleprompter

Producer includes [Cue](../cue/README.md), a teleprompter that lights up the line you are reading, like song lyrics. Turn it on with the switch at the bottom of the sidebar.

## Screens

**Teleprompter** in the sidebar opens the script and its controls. **Add a screen** gives a link and a code to scan:

- **This network** works on phones, tablets, and computers on the same network. At first only this PC can open the teleprompter, until you choose **Share on this network**. Windows may then ask whether Producer may use the network. **Stop sharing on this network** goes back to this PC only. Screens on this PC and on an **Anywhere** link read on.
- **Anywhere** makes a temporary link through [Cloudflare Tunnel](https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/do-more-with-tunnels/trycloudflare/). It needs the free `cloudflared` program on this PC. The script then travels through Cloudflare while the link is open. The link ends when you close it, turn the teleprompter off, or close Producer.

A reading link only shows the script. An editor link also lets people change the words and run the show. Several people can type at once. Anyone who has a link can use it, so choose **End all links** when the wrong person has one: everyone is disconnected and the links change.

**Delay** makes reading screens follow later, up to two minutes, to match a delayed stream. A reading screen can add a delay of its own under its settings.

If a screen loses its connection, it keeps showing the script and joins again by itself. Words typed meanwhile go into the script when it is back. If the script changed to a different one, the editor shows your version to copy. In Producer itself, it becomes a script of its own in the library.

Until Producer confirms your changes, the editor keeps a draft in the current tab. If you reload that tab, use **Copy my version** to recover the words. Compare them with the live script before pasting. If the browser cannot keep a backup, copy the text before reloading or closing the tab.

With **Voice follow** on, you can edit the current script while you read. Switching to another script or opening a duplicate stops listening on each screen. Press **Play** on a screen to start listening again.

Producer saves scripts as you write. A late save cannot overwrite a newer save during a reload. If Producer reports that another page has a newer save, copy your unsaved edits before reopening the teleprompter. The teleprompter asks before it turns off if a save failed.

## Limits

- Following your voice needs a microphone. Browsers allow that on this PC and through an **Anywhere** link, but not on a plain network link. The offline speech model of the separate Cue app is not part of Producer.
- Up to 200,000 characters in a script.
- Turning the teleprompter off stops playback. Scripts stay in Producer's library folder, under `prompter`.

## For developers

`crates/studio-app/src/prompter.rs` serves the pages and orders everyone's changes. The pages are the `producer` build of `cue`, kept in `crates/studio-app/cue` and built into the program:

```powershell
cd cue
npm ci
npm run build:producer
```

Run that after any change in `cue/src`, and then build Producer. `cue/tests/live-cases.json` holds the rule for simultaneous changes that both the Rust and the browser tests check.

```powershell
node --test cue/tests/*.test.mjs
cargo test -p studio-app --lib prompter
python scripts/verify_prompter_ui.py
python scripts/verify_prompter_ui.py --voice-switch
python scripts/verify_prompter_ui.py --guest-reload
python scripts/verify_prompter_ui.py --delete-pending
```

The Python checks need `PRODUCER_VERIFY_EXE` and a disposable `PRODUCER_ARTIFACT_DIR`. The voice check simulates speech on the host and editor. The guest check reloads a disconnected tab and checks the draft after it rejoins. The deletion check delays the last edit and the switch to the next script. With `PRODUCER_PROMPTER_INTERNET=1` the general check also opens a real temporary link to a sample script.
