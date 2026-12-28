# Producer workspace

The default workspace uses dark gray panels, a black monitor, and a left sidebar. Studio keeps your existing preferences. To try the new arrangement, click the sliders in the title bar.

1. In **Appearance**, choose **Dark** and set **Room position** to **Left sidebar**.
2. Open **Chats** in the sidebar to work with Producer alongside the picture.
3. In **Monitor**, choose **Black** for a blank idle monitor, or **Dusk** for the landscape. Press **Escape** to return to the workspace.

## Give the picture room

Use the six rooms on the left, or press **1–6** with focus outside a text field. **[** toggles the library and **]** toggles the assistant. Press **F** for cinema mode and **Escape** to return.

In Inputs, scenes sit above the searchable source list. Click the filter beside Sources for cameras or audio. Use **↑** and **↓** to move between sources, then **Enter** to inspect one. The eye stays in place when lock and solo controls appear. Close the inspector with **×** to return the space to the picture.

The monitor preserves the picture’s aspect ratio. Empty space around the image is black. Hover over the picture or focus the monitor to see **Guides**. Cycle through thirds, safe areas, both, and off. The rectangles sit 5% and 10% inside the image. Guides and assistant overlays stay inside the workspace and are separate from the program output.

## Build a scene

Choose **Add input** or the **+** beside Sources. Type to filter the choices and press **Enter** to open the first result. Use the arrow keys to move between options.

- **Camera or display** lists detected devices and screens. **Refresh** checks for new ones. **Microphone** opens audio inputs. **Phone camera** opens the DroidCam setup.
- Choose **Media file**, **Image**, **Text**, or **Solid color** to add a layer. Give it a unique name and check the destination scene before clicking **Add source**. The new layer is visible immediately in that scene.
- A solid color can be set with the swatch or a hex value. For media, choose a local file and turn on looping if needed. The inspector lets you change those choices later.
- **Advanced source settings** opens the underlying source command for other types and settings.

## Ask Producer

Open **Chats** in the sidebar. You can work beside the picture or expand the conversation with **Full screen**. Choose **Back to work** to restore the workspace. Closing the panel keeps your messages and draft for this session.

- Start with a suggestion or type `/` in an empty draft. For example, `/shot-list` starts a shot list and `/intro` starts an opening. Use the arrow keys and **Tab** or **Enter** to insert a draft. Nothing is sent when you pick a suggestion. **Escape** closes the list.
- Type `@` or choose **+ → Scene or source** to choose context. Selecting a region on the picture includes its coordinates. Use the × on the selection to clear the target without losing your draft.
- Pick a model below the draft. **Enter** sends by default and **Shift+Enter** adds a line. If you use the modified send shortcut, press **Ctrl+Enter** or **Cmd+Enter**. The composer warns you when you approach the 16,000-byte message limit.
- While Producer works, you can type your next draft. **Stop reply** cancels the remaining work where possible. Changes already made stay in effect. Expand a progress row to see the steps. Use **Show** or **Undo** on supported changes.
- A shot list can scroll sideways inside a reply. **Copy code** copies just the code. To quote a passage, select it and press **Quote**. Without a selection, **Quote** appends the full reply. **Reuse** adds an earlier prompt to your draft. Hover over an earlier message or focus its buttons with **Tab** to see its actions. On touch screens the actions stay visible.

## Find and revise conversations

Choose the title at the top of chat to search session titles and messages. **Enter** opens the first match. A separate chat window searches titles only. Within a chat, **Ctrl+F** or **Cmd+F** finds a message. **Enter** and **Shift+Enter** move between matching messages. Bookmark a message to add it to the bookmark menu in the chat header. The down arrow above the draft returns to the latest reply.

- **New chat** starts a fresh conversation. Each chat keeps its draft, selected model and target. The pencil renames it. Finish or stop an active reply before switching chats.
- **Branch from this response** makes a separate chat through the selected reply. **Edit in a new chat** copies the discussion before a question and puts that question in the new draft. Neither action sends a message or runs a tool. Use **Conversation options → Go to original message** while the original is still available.
- A branch starts without a selected target. Choose a scene or source again before requesting a change. Past changes and their undo controls belong to the original chat.
- **Remember this conversation** is on by default. Follow-ups may include the last 12 completed exchanges in that chat, with up to 1,400 characters from each question and reply. Turning it off clears that context. The visible thread stays available to read. A branch carries forward only eligible exchanges through its starting point. It cannot restore cleared context.
- Studio keeps up to ten conversations in memory for the session. Bookmarks belong to their chat. Quitting Studio ends the session.

## Preview, edit and export

1. In **Edit**, choose **Open media** or use the folder button beside **Media file**. The Windows picker accepts local audio and video. You can also paste a file path. The field shows the filename and reveals the full path when focused.
2. Preview starts paused and muted. Click the picture to play or pause. With the monitor focused, press **Space** for playback and **←** or **→** to seek five seconds. Use the scrubber for fine control, or change the preview speed. **Show studio** returns to the live picture. Leaving Edit stops playback.
3. Choose a **Type of edit**, then **Prepare edit**. **Review** shows the file and what the edit will do. **Start reviewed edit** saves a new copy. **Dismiss** leaves the file as it is. **Start edit** skips the review and edits a copy right away.
4. In **Deliver**, select a recording or choose a video, select a preset and click **Queue export**. For completed jobs, use **Copy path**, **Use in Edit**, or **Use for export** where available. Expand **Job details** to inspect the worker result.

Preview uses Windows WebView2 codecs. Studio can preview files you chose in Windows and recordings or renders in its own media folders. If a pasted path needs access, choose that file with the folder button. Processing can still be available when a codec cannot play in the monitor.

## Mix and inspect

The mixer contracts when there are no inputs. Choose **Connect microphone** to add one. Drag the top edge to change the mixer height. The channels adjust to fit. Use the chevron to collapse or reopen the mixer. Filter microphones before using bulk controls. The numbered buttons control tracks 1–6. In Audio, select a microphone to see its peak history. Pause or clear the graph without changing the signal.

Common source properties have labeled controls. **Advanced settings** exposes the same draft as JSON. **Reset** discards unsaved changes. **Apply** updates the source, including other scenes sharing it.

## Personalize the workspace

Open the sliders in the title bar, or press **Ctrl+K** and search for **Appearance**. The settings sidebar groups the controls.

- **Appearance** changes the theme, accent, density, navigation position, room icons and source rows.
- **Workspace** controls the preset, panel visibility and mixer height.
- **Assistant** changes placement, size, text, tool details, and frosted or solid surfaces.
- **Monitor** changes the idle artwork, control visibility and guides.
- **Saved layouts** stores three arrangements. Save to A, B, or C. To overwrite one, press **Save** then **Replace?** within three seconds. Use **Ctrl+K** and search for **Recall workspace A** to restore it.

Saved layouts include appearance, room, panel geometry and visibility. Camera settings, credentials, output destinations and conversation text stay outside the saved layout. Recall exits cinema mode.

The shortcuts in this guide are the defaults. The keyboard icon at the bottom of the left rail shows your active bindings.

## Running the Windows build

The v1.0.1 portable release bundles its OBS runtime in `obs-runtime/`; it does not require an OBS Studio installation. WebView2 is required. The local review build and screenshot gallery described below are separate review artifacts.

On a PC with OBS Studio and WebView2 installed, open the executable directly. This build uses the local OBS runtime. Processing and export use your existing Producer Python environment. Model replies require the Codex runtime and a connected ChatGPT account.

The accompanying **Studio review** is an offline gallery of screenshots captured with synthetic media. Choose **More views** to see the file player, portrait layout, export and other workflows. Press **B** to compare designs, then drag the divider. The earlier layout is on the left.
