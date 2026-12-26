# Story and video model contract

Version 1, December 21, 2026. Money and downloads changed on December 24, 2026. Tracker: FILM-19, ASSIST-15, ASSIST-07, ASSIST-08, GEN-01, GEN-03, GEN-05 to GEN-08.

A creator plans a film as scenes and shots, makes each shot with the method that suits it, and sends the result to Edit. Video models are plugins that run on the person's own key. "Must" and "never" are tested requirements.

## 1. Who builds what

| Part | Owns | Never |
|---|---|---|
| `crates/media-generate` | Story file, bible, request assembly, versions, staleness, animatic settings, edit list | Opens a socket, sees a key |
| `crates/media-models` | Plugins, keys, quotes, limits, approval, sending, checking, downloading, ComfyUI | Writes in a story folder |
| `studio-ui/story` | The Story workspace, including Models | Sends requests itself, stores a key |

- The two crates depend only on `media-core`, not on each other. They exchange the JSON below.
- `media-models` is the only place where the brief's "no network calls" rule is lifted, and only as sections 7 to 11 allow. In tests it may reach 127.0.0.1 only.
- The app side (later, by the coordinator) links both crates. When a job finishes it calls `version-add`, then `job-filed`. It does the same at startup for every finished job not yet filed. The page never has to be open.
- Existing work stays where it is: 3D shots are made in Animation (`creative.rs`), cutting and export in Edit (`movie.rs`, `movie-model.js`), script reading in `media-script`, animatics in `media-preprod`, permissions in `media-trust`.

### Calling

Both crates export the same function:

```rust
pub enum Caller { Person, Assistant, Program }
pub struct Problem { pub code: &'static str, pub message: String, pub details: Value }
pub fn call(&self, caller: Caller, action: &str, args: &Value) -> Result<Value, Problem>;
```

- `media_generate::Stories::new()` takes nothing. `media_models::Models::new(Settings { data_dir, permission_record, tools_dir }, on_event)` takes local paths and an event callback.
- `Person` is set by the app only for a call from Studio's main window. MCP and AI chat are always `Assistant`. **Actions marked P refuse every other caller** with code `person_only`.
- `main.rs` in each crate serves JSON lines as `Program`: `{"id":1,"action":"...","args":{}}` in, `{"id":1,"result":{}}` or `{"id":1,"error":{"code":"","message":"","details":{}}}` out, and events as `{"event":...}`. Keys are never accepted here.
- The interface receives `bridge.call(action, args)`, which resolves to the result or rejects with `{code, message, details}`, and `bridge.on(listener)`, which returns a function that stops listening. Without a real bridge it uses sample data labeled "Sample".
- `message` is one plain sentence for a creator. `code` is for programs. Unknown arguments and unknown fields in requests and plugins are errors.
- IDs match `^[a-z0-9][a-z0-9-]{0,63}$`. Times are RFC 3339 UTC. Hashes are lowercase SHA-256. Money is a decimal string with an ISO currency code, never a float.

## 2. The story file

```
<story folder>/story.json
<story folder>/files/<sha256>.<ext>          reference pictures and frames, copied in
<story folder>/versions/<version id>/        version.json, the media, first.png, last.png
```

```json
{
  "format": "logiccut.story/1", "id": "lantern", "revision": 12, "title": "The Lantern",
  "logline": "A keeper finds a light that was never lit.",
  "rate": "24", "width": 1920, "height": 1080, "script": null,
  "style": {
    "id": "style", "name": "Painted storybook", "realistic": false,
    "description": "Gouache painting, soft paper texture, warm lamplight",
    "traits": [{"id": "palette", "text": "amber, slate blue and cream only", "locked": true}],
    "references": []
  },
  "bible": [
    {
      "id": "mara", "kind": "character", "name": "Mara", "description": "A lighthouse keeper in her sixties",
      "person": {"real": false, "subject": null},
      "traits": [{"id": "hair", "text": "short silver hair", "locked": true}],
      "wears": ["oilskin"],
      "references": [{"id": "mara-front", "file": "files/0f3a.png", "people": "invented", "subjects": [], "main": true}]
    },
    {"id": "oilskin", "kind": "wardrobe", "name": "Oilskin coat", "description": "long yellow oilskin coat, brass clasps", "traits": [], "references": []},
    {"id": "lamp-room", "kind": "place", "name": "Lamp room", "description": "round glass room with a brass lens", "traits": [], "references": []},
    {"id": "lantern-prop", "kind": "prop", "name": "Lantern", "description": "dented copper hand lantern", "traits": [], "references": []}
  ],
  "scenes": [{
    "id": "s1", "number": "1", "heading": "INT. LAMP ROOM - NIGHT", "summary": "", "place": "lamp-room", "time": "night",
    "shots": [{
      "id": "s1-a", "number": "1A", "kind": "generated", "seconds": 4.5, "framing": "medium", "movement": "push_in",
      "description": "Mara lifts the lantern and it glows by itself.", "covers": [],
      "cast": [{"character": "mara", "wears": null}], "props": ["lantern-prop"], "place": null,
      "dialogue": [{"character": "mara", "text": "That was never lit.", "delivery": "whispered"}],
      "sound": {"effects": "glass humming", "ambience": "wind and surf", "music": ""}, "avoid": "text, watermark",
      "start": {"from": "none"}, "end": {"from": "none"},
      "target": {"connection": "kling", "model": "kling-4-0", "mode": null, "size": "1080p", "sound": true, "seed": null, "options": {}},
      "edits": {}, "use_references": null, "source": null, "chosen": null, "kept": null, "notes": ""
    }]
  }]
}
```

- Array order is the story order. IDs are unique across the whole story, including references, scenes and shots.
- `framing` and `movement` use exactly the `FRAMINGS` and `MOVEMENTS` words in `media-script/src/shots.rs`.
- `place: null` means the scene's place. `wears: null` means the character's usual clothes. A list replaces them for this shot.
- `rate` is one of the text rates in `movie-model.js`, such as `24000/1001`. Width and height are even.
- `start` and `end` are one of `{"from":"none"}`, `{"from":"file","file":"files/..","people":"none|invented|real","subjects":[]}`, `{"from":"version","shot":"..","version":"..","frame":"first|last"}`. `start` may also be `{"from":"previous"}`: the last frame of the chosen version of the shot before it, across scenes.
- `use_references: null` sends references in the order of section 4. A list of reference IDs chooses them by hand.
- Unknown fields written by a newer Studio are kept on save. An unknown `format` is refused.

### Shot kinds

All kinds share the same shot fields and version history. `source` depends on the kind:

| Kind | `source` | How a version is added |
|---|---|---|
| `generated` | `null` | A finished job |
| `animated` | `{"library":"<shot ID in Animation>"}` | Choose a finished render from Animation |
| `filmed` | `{"path":"<absolute path>","in":2.0,"out":6.5}` | The original is linked and never copied or changed |
| `still` | `{"move":"push_in"}` | A picture, with any move `media-preprod` knows |

Changing the kind keeps all versions.

## 3. Story actions

All take `folder`, the absolute path of the story folder.

| Action | Arguments | Result |
|---|---|---|
| `story-create` | `title, rate, width, height, shots?` (a `script-shots` result) | `{story}`. The folder must be new or empty |
| `story-open` | | `{story, versions, status}` |
| `story-save` | `base_revision, story` | `{revision, status}`. Code `changed_elsewhere` if the revision moved. Nothing is written |
| `script-update` | `base_revision, shots` | `{story, added, changed, orphaned}`. Matches by shot ID and never overwrites a person's text or removes a shot that has versions |
| `reference-add` | `file, people, subjects` | `{file, sha256, width, height}` |
| `shot-request` | `shot` or `shots`, `mode?` | `{requests:[...]}`, section 4 |
| `version-add` | `shot, file, made, inputs, people, subjects, extends?, job?` | `{version}`. Adding the same `job` again returns the first version |
| `extend-request` | `shot, version, seconds, text` | `{requests:[one]}`, section 5 |
| `animatic-settings` | `scenes?` | Settings for the `animatic` job |
| `edit-list` | `scenes?` | Section 12 |

`status` maps each shot ID to `{"state":"empty|waiting|ready|stale|missing_file","reasons":[],"too_short":false}`.

**From `script-shots`:** `id`, `number`, `framing`, `movement`, `description` and `covers` are copied. `subject` names become characters, one bible entry per name. Speech in the covered beats becomes `dialogue`. `seconds` is the larger of 3 and words of dialogue / 2.5 + 0.8, rounded up to 0.5, and is marked as an estimate in `notes`.

**Animatic settings:** top level `title`, `fps`, `size` (`"1920x1080"`) and `shots`. Each shot has only `id`, `number`, `scene`, `title`, `description`, `image`, `seconds`, `caption` and `move`. `image` is the chosen version's `first.png`, else the main place reference, else left out. `caption` is the dialogue. Movement becomes `move`: `push_in` and `pull_out` stay, `pan` and `tracking` become `pan_right`, `tilt` and `crane` become `tilt_up`, `static` and `handheld` become `none`.

## 4. From shot to request

`shot-request` builds the request from the story in a fixed order. It uses no AI and gives the same result every time.

```json
{
  "format": "logiccut.request/1", "story": "lantern", "shot": "s1-a", "revision": 12, "makes": "video",
  "target": {"connection": "kling", "model": "kling-4-0", "mode": null, "size": "1080p", "sound": true, "seed": null, "options": {}},
  "parts": [
    {"id": "style", "source": "style", "label": "Style", "auto": "Gouache painting, soft paper texture, warm lamplight. amber, slate blue and cream only.", "auto_sha256": "41d2", "text": "Gouache painting, soft paper texture, warm lamplight. amber, slate blue and cream only.", "edited": false, "source_changed": false, "missing_traits": []},
    {"id": "character-mara", "source": "mara", "label": "Mara", "auto": "Mara [[mara-front]]: A lighthouse keeper in her sixties. short silver hair.", "auto_sha256": "8e07", "text": "Mara [[mara-front]]: A lighthouse keeper in her sixties. short silver hair.", "edited": false, "source_changed": false, "missing_traits": []}
  ],
  "avoid": "text, watermark", "seconds": 4.5, "aspect": "16:9",
  "first_frame": null, "last_frame": null, "extends": null,
  "references": [{"id": "mara-front", "path": "C:/Films/lantern/files/0f3a.png", "sha256": "0f3a", "role": "character", "name": "Mara", "people": "invented", "subjects": []}],
  "realistic": false, "people": [], "inputs": {"style": "9b1c", "mara": "77e0"},
  "waiting": null
}
```

- Part order: `style`, `place`, one `character-<id>` each with the clothes worn, `prop-<id>`, `camera` (framing and movement in words), `action`, `dialogue`, `sound`. Empty parts are left out. The prompt is the part texts joined by line breaks.
- `[[id]]` marks a reference picture. `media-models` replaces it with the model's own tag, or removes it when that picture is not sent.
- **Editing:** the page shows every part. Changing one stores `"edits":{"<part id>":{"text":"..","auto_sha256":".."}}` in the shot. If the source changes later, the edit stays and `source_changed` is true, with both texts shown. Clearing the edit returns to the automatic text.
- **Locked traits** are always in the automatic text. If an edit drops the exact wording, it is listed in `missing_traits` and the request cannot be prepared until the wording is restored or the trait is unlocked.
- Reference order: main picture of each character, place, clothes, props, style, then the remaining pictures in the same order. Pictures over the model's limit are listed in the quote as `left_out`.
- First and last frames have the shape `{path, sha256, people, subjects}`.
- `waiting` is `{"for_shot":"s1-a","message":"..."}` when a needed frame does not exist yet. A waiting request cannot be prepared. When the earlier shot gets a chosen version, the shot is ready to review. It is never sent by itself.

## 5. Versions

`versions/<id>/version.json` is written once in a new folder. **No action changes or deletes a version.** Choosing one only sets `chosen` in the story.

```json
{
  "format": "logiccut.version/1", "id": "s1-a-v3", "story": "lantern", "shot": "s1-a", "number": 3,
  "created": "2026-12-21T22:10:00Z", "kind": "generated", "file": "clip.mp4", "path": null, "sha256": "ab12",
  "media": {"type": "video", "seconds": 5.0, "rate": "24", "width": 1920, "height": 1080, "sound": true},
  "people": "invented", "subjects": [], "extends": null, "segments": [{"version": "s1-a-v3", "in": 0, "out": 5.0}],
  "made": {
    "by": "connection", "connection": "kling", "plugin_version": "1.0.0", "plugin_digest": "c0de",
    "model": "kling-4-0", "mode": "omni", "seed": null, "settings": {"seconds": 5, "size": "1080p", "aspect": "16:9", "options": {}},
    "prompt": "..", "parts": [], "references": [{"id": "mara-front", "sha256": "0f3a", "role": "character"}],
    "first_frame": null, "last_frame": null, "permissions": [], "job": "7d0c", "task_id": "t-1", "seconds_taken": 94.2,
    "cost": {"currency": "USD", "estimate": "1.175", "charged": null, "entered": null, "unread": null, "counted": "1.175", "note": "Estimate. The usage page of the service is the real bill."},
    "stand_in": false
  },
  "inputs": {"style": "9b1c", "mara": "77e0"}
}
```

- `made.by` is `connection`, `animation`, `file` or `still`. For all but `connection`, the model fields are `null`.
- `seed` is the seed really used, or `null` when the service has none or did not report it.
- The first version of a shot becomes `chosen`. A later one does not, so the person compares first.
- `first.png` and `last.png` are the exact first and last decodable frames at full size. Frames take `people` and `subjects` from the version. For a generated version they come from its request: `real` if any picture or character sent was real, else `invented` if any was, else `none`. For animated, filmed and still versions the person must answer, and without an answer their frames cannot be used.
- For filmed shots `file` is `null` and `path` is the original. A changed hash gives the state `missing_file`.

**Continuing:** `{"from":"previous"}` resolves to the version, and `inputs` records that version's ID.

**Extending:** the last frame of a version becomes the first frame of a new clip. `extend-request` sets `extends` to the base version's ID, the job carries it, and `version-add` receives it. The result is a new version with `extends` set, the base version's `segments` plus one, and the base version's `inputs`, so extending does not make it stale. Its first frame is skipped because it repeats the last one. Files are never joined or re-encoded. Choosing the earlier version restores the original length.

**Stale:** `inputs` maps each source in the request (`style`, bible IDs, `shot`, `first_frame`, `last_frame`) to a hash of what it contributed, including its pictures. `shot` covers framing, movement, description, dialogue, sound, avoid and edits. A version is stale when any current hash differs, or a source was added or removed, and `reasons` says so in words: "Mara's hair changed after this was made." A new model, size or note does not make it stale. **Nothing is made again automatically.** "Keep this version" stores `"kept":{"version":"..","inputs":{}}`, which clears the mark until the inputs change again.

## 6. People

1. Every reference picture and frame must say who it shows: `none`, `invented` or `real`. Without an answer it cannot be used.
2. `real` needs one or more `subjects`, as named in `media-trust`. A character with `person.real` needs a subject too.
3. A real person's picture is refused as a first or last frame when the style is `realistic`, with or without permission. Studio offers no realistic face swap, face change, voice change or lip sync of a real person.
4. Any other use of a real person needs a permission: `likeness`, plus `voice_clone` if that person speaks and the chosen mode makes sound (`always`, or `choice` with sound on). For a drawn or painted style with a real frame, also `face_change`.
5. `media-models` asks the `media-trust` program for `permission-check` with `record`, `subjects`, `project` (story ID), `purpose` (`"film"`), `uses` and `item` (shot ID), when preparing **and again right before sending**. Only `allowed: true` counts. A missing program, missing record or error is a refusal.
6. `people` in the request is `[{"subject":"..","uses":["likeness"],"speaks":false}]`, one entry for each real character in the shot, with or without a picture, and each real subject in a picture. `media-models` adds `voice_clone` from `speaks` once it knows the mode. It also works out the subjects and uses that the pictures alone require, checks everything in either list, and refuses if a subject from a picture is missing from the request.

The app says plainly that this relies on what the person declares. Studio does not recognize faces. The model service's own rules also apply.

## 7. Plugins

A plugin is a folder of data. Studio never runs anything from it.

```
<plugin>/plugin.json        required, up to 1 MB
<plugin>/README.md          optional, shown as plain text
<plugin>/*.json             ComfyUI workflows named in plugin.json, up to 5 MB each
```

Any other file, subfolder, link or shortcut is refused. No logos: a look-alike could use one.

### plugin.json

These are parts of the included Kling plugin. `crates/media-models/plugins/kling/plugin.json` is the whole, with every model, mode, price and error. All six included plugins were written from public documentation. No request has been sent to any of the services.

```json
{
  "format": "logiccut.plugin/1", "id": "kling", "version": "1.1.0", "type": "online", "name": "Kling", "maker": "LogicCut Studio",
  "about": "Makes video from text and pictures with your own Kling API key.",
  "links": {"get_key": "https://kling.ai/dev/api-key", "terms": "https://kling.ai/document-api/guides/protocols/paid-service"},
  "api_hosts": ["api-singapore.klingai.com"],
  "file_hosts": [],
  "sign_in": {"type": "bearer", "label": "API key"},
  "pricing": {"currency": "USD", "checked": "2026-12-21", "source": "https://kling.ai/document-api/pricing/base/video"},
  "unconfirmed": ["The connection test assumes that an unknown task number is not an error."],
  "models": [{
    "id": "kling-4-0", "name": "Kling 4.0",
    "license": {"name": "Kling API terms", "url": "https://kling.ai/document-api/guides/protocols/paid-service", "commercial": "check"},
    "prices": [{"when": {"size": "1080p"}, "charges": [{"per": "output_second", "amount": "0.235"}]}],
    "modes": [{
      "id": "omni", "name": "References to video", "makes": "video",
      "accepts": {"first_frame": "optional", "last_frame": "optional", "references": 10},
      "prompt_max": 11000, "seconds": {"min": 3, "max": 30, "step": 1},
      "sizes": ["720p", "1080p", "4k"], "aspects": ["21:9", "16:9", "9:16", "1:1", "4:3", "3:4"],
      "sound": "always", "seed": false, "options": [],
      "pictures": {"send_as": "base64", "types": ["png", "jpg"], "max_mb": 30, "min_side": 300, "aspect_min": 0.4, "aspect_max": 2.5, "max_total": 10},
      "tag": {"id": "image_{n}", "in_prompt": "@image_{n}"},
      "submit": {
        "method": "POST", "path": "/omni-video/kling-4.0",
        "body": {
          "contents": [
            {"type": "prompt", "text": {"$": "prompt"}},
            {"$if": "first_frame", "then": {"type": "first_frame", "url": {"$picture": "first_frame"}}},
            {"$each": "references", "item": {"type": "refer_image", "id": {"$": "tag"}, "url": {"$picture": "reference"}}}
          ],
          "settings": {"resolution": {"$": "size"}, "aspect_ratio": {"$": "aspect"}, "duration": {"$": "seconds"}, "audio": "native"},
          "options": {"external_task_id": {"$": "client_id"}}
        }
      }
    }]
  }],
  "calls": {
    "headers": {},
    "good": [{"at": "/code", "is": [0]}],
    "submitted": {"task_id": "/data/id"},
    "test": {"method": "GET", "path": "/tasks", "query": {"external_task_ids": "logiccut-connection-test"}},
    "find": {"method": "GET", "path": "/tasks", "query": {"external_task_ids": {"$": "client_id"}}, "task_id": "/data/0/id"},
    "check": {
      "method": "GET", "path": "/tasks", "query": {"task_ids": {"$": "task_id"}},
      "every_seconds": 10, "give_up_minutes": 120, "state": "/data/0/status",
      "states": {"submitted": "waiting", "processing": "running", "succeeded": "finished", "failed": "failed"},
      "progress": null,
      "result": {"at": "/data/0/outputs", "where": {"type": "video"}, "url": "/url"},
      "charged": {"at": "/data/0/billing", "where": {"charge_type": "cash"}, "amount": "/amount", "currency": "/currency"},
      "failure": {"code": null, "message": "/data/0/message"}
    },
    "cancel": null
  },
  "errors": {
    "code": "/code", "message": "/message",
    "list": [{"code": [1101, 1102], "kind": "no_credit", "say": "This Kling account has no credit left. Add credit at Kling, then try again."}]
  }
}
```

### Rules for the fields

| Field | Rule |
|---|---|
| `id`, `version` | An ID as in section 1. Version is `major.minor.patch` |
| `links` | HTTPS only. Shown in full and opened in the browser only on a click |
| `api_hosts` | 1 to 4 exact host names. The first is used unless a call has `"host"` naming another. **Only these may receive the key** |
| `file_hosts` | Up to 8 names, exact or `*.example.com`. Downloads only, never the key. A plugin that comes with Studio names only hosts that the service's own documents state for finished clips, not one from an example answer. With none, the first clip waits until the person allows its host (section 11) |
| `sign_in` | `{"type":"bearer","label":".."}` or `{"type":"header","name":"x-api-key","label":".."}`. Studio adds the key itself. No plugin field can refer to it. Keys in addresses, bodies and signed tokens are not supported |
| `sizes` | `480p`, `720p`, `1080p`, `1440p` or `4k`, meaning the short side |
| `aspects` | A list, or `"first_frame"` when the picture decides |
| `accepts` | `no`, `optional` or `required` for frames, and the most references allowed |
| `sound` | `never`, `always` or `choice` |
| `seconds` | `{min,max,step}` or a list. `null` for pictures |
| `prompt_max` | In UTF-16 units. A longer prompt is refused, never cut |
| `options` | `{"id","label","type":"choice\|number\|switch","choices"?,"min"?,"max"?,"default"}` |
| `license.commercial` | `yes`, `no` or `check` |
| `prices` | The first row whose `when` matches is used. `when` may name `size`, `seconds`, `sound`, `mode` or an option ID. `per` is `output_second`, `picture` or `request`. No matching row means the price is unknown. |
| `price_varies` | Optional list of `seconds` and `size`: what this model's rate depends on. A price row that does not name each of them in `when` does not count as a price, because it could be too low |
| `unconfirmed` | Shown in the plugin's details as "Not yet checked with the real service" |

Host names are lowercase ASCII with at least two labels. IP addresses, ports, user names, `xn--` names, `localhost`, and wildcards directly above a public suffix such as `*.com` or `*.co.uk` are refused, as are shared storage and delivery domains such as `*.amazonaws.com` and `*.cloudfront.net`. Name the exact host instead.

**Which way is used:** with `mode: null`, look only at modes that make the right thing, have their required frames and accept every frame supplied. Use the one that can send the most of the shot's references, and the earliest in the list if equal. `max_total` counts frames and references together, frames first. References that do not fit are in `left_out`. If no mode is left, the request is `unsupported`.

**Shape:** if the story's shape is not in `aspects`, the nearest one is used with a warning, and Edit fits the clip to the frame.

**Lengths:** the shot's `seconds` are rounded up to the next allowed length and priced at that length. Edit trims the extra. A shot longer than the maximum must be split or extended.

### Placeholders

Request bodies and queries are JSON. Everything is copied as it is, except these objects. No other `$` key is allowed.

| Form | Meaning |
|---|---|
| `{"$":"name"}` | The value with its own type. If it has no value, the whole field or list item is left out |
| `{"$":"name","map":{"16:9":"1280:720"}}` | The mapped value. A value not in the map is refused at preparation |
| `{"$picture":"first_frame"}` | The picture, encoded as `base64` or `data_uri`. Also `last_frame`, and `reference` inside `$each` |
| `{"$if":"name","then":X}` | `X` if the value exists, otherwise left out |
| `{"$each":"references","item":X}` | In a list: `X` once for each picture, in order |

Names: `prompt`, `avoid`, `seconds`, `size`, `aspect`, `sound`, `seed`, `first_frame`, `last_frame`, `client_id`, `task_id` (after submitting), `tag` (inside `$each`) and `option.<id>`. If a mode has no `avoid` placeholder, that text is added to the prompt as "Avoid: ..". `seconds` is an integer when whole.

Paths may contain `{task_id}`, which must match `^[A-Za-z0-9._:-]{1,128}$`. Locations such as `/data/0/id` are JSON Pointers. Inside `result`, `at` finds a value or list, `where` keeps items with equal fields, and `url` is a pointer within each item, with `""` meaning the item itself. The first result is used. `gone` is an optional sentence for the person, shown when a finished clip's place holds `null`.

`charged` is the one place where Studio looks for a cost: `at` is a value or a list, `amount` is a pointer within each item, and **exactly one** of `currency` (a pointer) or `unit` (a word such as `credits`, for a service that does not give money). Rows of cash in the currency of the limit are added together. Any other row is shown and settled by the person. Two more fields are optional. `where`, only next to `currency`, says by texts which rows are money: any other row is units, even when it names a currency. `settles_later: true` says that the bill can come after the clip has ended: an empty amount is then no bill yet, and is not asked about.

`headers` holds fixed text. `authorization`, `cookie`, `host`, `content-length`, any `proxy-` name and the sign-in header are refused.

States are `waiting`, `running`, `finished`, `failed` and `cancelled`. An unknown state counts as running.

`good` is optional and is checked after HTTP 2xx. `find`, `cancel`, `charged` and `test` may be `null`. The `task_id` of `find` points into the list of clips that comes back. Only an empty list says that the service has no such clip, and a clip in it counts as found only when it repeats Studio's number. In the same way, an answer to a `check` that does not carry the task number in its address must repeat it. An answer about another clip teaches Studio nothing. `progress` is a pointer to 0 to 1 and may be `null`. Prices of services that sell credits are written in money, with the conversion explained in README.md. A bill in credits is never converted.

Format 1 does not support uploading files before a request, sending video or sound, results returned inside the reply, or webhooks. A model that needs one is left out of the plugin.

### Errors

An entry matches by `code`, else by `http` (a list of statuses). The service's code is checked first, because one status can mean different things: Kling uses 429 for both an empty account and a short wait. A submit answer whose code is listed as `busy` is told as busy with any HTTP status. With no match, 401 is `key_refused`, 403 `no_access`, 429 `busy`, other 4xx `bad_request` and 5xx `service_down`. A task that fails after starting uses `failure` and the same list, and otherwise has kind `failed`.

Kinds: `key_refused`, `no_access`, `no_credit`, `bad_request`, `content`, `busy`, `service_down`, `failed`. A job keeps the kind, `say` or Studio's own sentence, and the service's code if it is up to 64 letters, digits and `. _ : -`. The service's own message is sent to the page once, as the event `said`, and is never saved.

### Installing, updating and removing

1. `plugin-inspect` reads the folder and changes nothing. A folder that holds one of the person's keys is refused with `key_in_text`; so is saving a key that an added plugin already holds. It returns the name, maker, version, `receives` (every host once, with everything it gets), `calls` (**every call that the plugin can make**, each as `{does, method, address, query, headers, body, rows}` with its complete settings and a note in place of the key; for ComfyUI also every workflow), `bills` (where a cost is read, in words), sign-in, models, prices with date, unconfirmed points, and `digest`, the hash of all files. Studio does not say what a setting means. `warnings` holds only facts about the name, the maker and the key.
2. The person sees this and chooses "Install". `plugin-install` needs that same `digest`, so a folder changed in between is refused.
3. Studio copies the files into its own data folder and checks the digest at every start and before every send. A changed copy is turned off with "This plugin's files changed. Install it again."
4. The **contact digest** is the hash of `id`, `type`, `api_hosts`, `file_hosts`, `sign_in`, the `headers`, and every call's method, host and path. If an update changes it, the old version keeps working and the person sees what changed, old beside new, before allowing it.
5. The **key digest** is the hash of `id`, `api_hosts` and `sign_in`. If it changes, the saved key is deleted when the update is allowed and must be entered again.
6. A plugin with an installed ID is always treated as an update, whatever its name or maker. If a new ID has the name of an installed plugin, or shares a host with it, the page says so before installing. It never gets the other plugin's key.
7. Only plugins shipped with Studio say "Included with Studio". All others say "From a folder you chose. Studio has not checked it." Included plugins also ask before first use.
8. The hosts that a person allowed for finished clips belong to the plugin ID and stay through every update. Removing a plugin deletes them with its key and settings. Its versions, receipts and spending record stay.

Digests hash canonical JSON: sorted keys, no spaces, UTF-8.

## 8. Keys

- A key enters in one place: the password field on the plugin's page, through `key-save` (P). The page clears the field at once and keeps no copy. A key is 8 to 4,096 printable ASCII characters, trimmed. A text that is no key is refused with `bad_key` before Studio remembers it, and so is one that stands in an included plugin, such as a web address or a product name. An ordinary word can still be saved by mistake; see `key-forget`.
- `media-models` stores it in `<data_dir>/keys.json` as `{"<plugin id>":{"key_digest":"..","saved":"..","sealed":"<base64>"}}`. `sealed` comes from Windows `CryptProtectData` for the current user, with no prompt, and with entropy `SHA-256("logiccut-key/1\n" + key_digest)`. The helper in `phase6.rs` is private and has no entropy, so write a new one. If Windows protection fails, nothing is saved.
- Opening it needs the installed plugin's current key digest to equal the stored one.
- One function adds the key to a request. It checks that the scheme is HTTPS (or a stand-in on 127.0.0.1), the host is in `api_hosts` and the plugin digest is unchanged. No other code can read a key, and no type holding one can be printed or serialized.
- **No action returns a key, part of a key, or its length.** The page sees `{"key":"none|saved|refused","saved":".."}`.
- A key never appears in a story, version, plugin, log, event, error, receipt, command line, environment variable, crash text or assistant message. Free text from a service is never saved at all.
- `key-remove` (P) works at any time. Work already sent keeps its task ID, but Studio needs a key to check it, and says so.

### Key rules

- **K1.** Studio saves only the fields it needs from a service: a state from a fixed list, a task number (`^[A-Za-z0-9._:-]{1,128}$`), the result link while the clip is being fetched, numbers, and an error code of up to 64 such signs beside Studio's own sentence. Any of these that holds a current or replaced key is left out. Free text goes to the page once, as the event `said`, cut to 300 signs and with every current and replaced key taken out.
- **K2.** A key goes only to the exact `api_hosts` the person saw and accepted, in the place `sign_in` names. It never goes to a download host, across a redirect, or into a link, another header or a body. A result link is opened only over HTTPS on port 443 at a public address, without the key, on a host in `file_hosts` or `api_hosts` or one that the person allowed for this plugin. That is checked for the link and for each of up to 5 redirects. A host that nobody named holds the clip (`needs_host`). An address of another kind, and one that holds a current or replaced key as written, percent-coded or in Base64, ends it with the error code `host`. The link is judged as the service wrote it, before anything is cut from it. A shot that holds a key is refused with `key_in_text`. If the text is only on the list of old keys, the refusal has `old_key: {id, name, replaced}`, and the person can take it off that list.
- **K3.** The Test button names every host that gets the key. That is one host, `test_host`. With no free `test` call, `test_host` is null, there is no button, and the page says so.

`old-keys.json` holds, for each replaced or removed key, an ID, the plugin's name, the date, and the length and a salted fingerprint of its forms. The salt is sealed by Windows. If that file is damaged, Studio cannot tell whether a link holds a key, so it opens none, says why, and starts the list again when a key is saved. If `keys.json` is damaged, no key is sent until it is saved again, and the keys that were in it can no longer be recognized. A file that another program holds is not a damaged one: Studio tries for about a second and then does not start (`disk`), so it never goes on as if there were no keys.

**Out of scope:** a service that already has the key and misuses it on purpose, for example by sending it back in pieces or inside a picture.

## 9. Model actions

| Action | Arguments | Result |
|---|---|---|
| `connections` | | `{connections:[...], old_keys:[{id, name, replaced}]}`: plugin details, `test_host`, `key_hosts` (the hosts that get the key, read from the calls), `finds` (whether the service can be asked for a clip by Studio's own number), `receives`, `headers`, `calls`, `bills`, `key`, `key_checked` (whether the person has compared the first charge of this key), `state` (`ready`, `needs_key`, `needs_permission`, `changed`, `not_running`), models with modes, limits, prices and license |
| `plugin-inspect` P | `folder` | `{digest, plugin, changes, warnings}` |
| `plugin-install` P | `folder, digest` | `{connection}` |
| `plugin-allow` P | `plugin, digest` | `{connection}`, for included plugins |
| `plugin-remove` P | `plugin` | `{removed:true}` |
| `key-save` P | `plugin, key` | `{"key":"saved"}`. A new key starts with one paid clip at a time (M5) |
| `key-remove` P | `plugin` | `{"key":"none"}` |
| `key-forget` P | `old_key` | `{forgotten:true, old_keys}`. Takes one text off the list of old keys, for an ordinary word that was saved by mistake. A key in use is still looked for. Error: `not_found` |
| `key-test` P | `plugin` | `{ok, message, said, sent_to, hosts}`. Uses only the free `test` call and sends only the key. `hosts` lists every host that got it. `said` holds the service's own words, to be shown once. The click is the approval, so the button names them (K3) |
| `host-allow` P | `plugin, host, allow` | `{connection}`. Allows one exact host for the finished clips of a plugin, only while a clip waits there (`not_found`), or takes that back |
| `comfy-port` P | `port` | `{state, version}` |
| `request-prepare` | `story_folder, requests` | `{quotes, total, limits}`, section 10. Sends nothing |
| `request-start` P | `quotes:[{id,digest}], approve:{total,currency}` | `{jobs}` |
| `jobs` | `story?` | `{jobs}` |
| `job-cancel` P | `job` | `{job, stopped, message}` |
| `job-check` P | `job` | `{job, message}`. Asks the service once about its clip or bill, also for a job that ended, and follows it again when it is there. `message` says what came of it |
| `job-bill` P | `job, amount` | `{job, message}`. The answer to "What did it cost?", in the currency of the job (M2). `not_ended` while Studio follows the clip |
| `job-filed` | `job, version` | `{job}`. Refused for `Assistant` |
| `limits` | | `{limits, spent, reserved, unsettled}`. `spent` counts the clips sent today and this month, `reserved` those on their way, and `unsettled` (`{"USD":{"day","month"}}`) older ones whose cost nobody knows (M3). All three count against the limits |
| `limits-set` P | `limits` | `{limits}` |
| `price-set` P | `plugin, model, prices, currency` | `{connection}`. The person's own price, shown as theirs |

An assistant can read, prepare and explain. It cannot start, spend, install, raise a limit, allow a host or handle a key.

## 10. Quote, limit, approval

```json
{
  "id": "q-1", "digest": "5ab3", "expires": "2026-12-21T22:20:00Z", "story": "lantern", "shot": "s1-a", "online": true, "stand_in": false,
  "connection": "kling", "model": "Kling 4.0", "mode": "omni", "mode_name": "References to video",
  "seconds_wanted": 4.5, "seconds_made": 5, "size": "1080p", "aspect": "16:9", "seed": null,
  "cost": {"known": true, "currency": "USD", "amount": "1.175", "how": "5 seconds at $0.235", "checked": "2026-12-21", "source": "https://kling.ai/document-api/pricing/base/video", "old": false},
  "leaves": {
    "to": ["api-singapore.klingai.com"], "text": "the exact final prompt",
    "pictures": [{"name": "Mara", "role": "character", "path": "C:/Films/lantern/files/0f3a.png", "bytes": 482113, "sha256": "0f3a"}],
    "settings": {"resolution": "1080p", "aspect_ratio": "16:9", "duration": 5, "audio": "native"},
    "also": "Your key, in the sign-in header. The service also sees your internet address.",
    "request": {
      "method": "POST", "address": "https://api-singapore.klingai.com/omni-video/kling-4.0", "query": {},
      "headers": {"Host": "api-singapore.klingai.com", "Content-Type": "application/json", "Content-Length": "2318", "Authorization": "Bearer (your key)"},
      "body": {"every": "value that is sent"},
      "rows": {"query": [], "headers": [[["Authorization"], {"blank": "your key", "before": "Bearer "}]], "body": [[["every"], "\"value that is sent\""]]}
    },
    "before": []
  },
  "earlier": [{"job": "7d0c", "service": "Kling", "sent": "2026-12-21T21:40:00Z", "currency": "USD", "amount": "1.175", "why": "lost", "today": true}],
  "included": true, "left_out": [], "warnings": [], "refused": null
}
```

- `leaves` is made from the exact body that will be sent. `request` is the complete request: method, address, query, every header with a note in place of the key, and every value of the body, with each picture replaced by its name and size. The sender uses the same code. `before` lists the requests that leave first, in order: for ComfyUI, one upload for each picture. `included` is false for a plugin that did not come with Studio. File paths and names, story titles and location data never leave. Pictures are copied without metadata before encoding.
- `rows` is what the page shows: `[place, value]` for each value. `place` is a list of names and numbers, or `{when}` and `{each}` for the parts of a plugin's template. `value` is the JSON text of the value as it is sent, so 9007199254740993, `1.0`, `"2"` and `null` stay what they are, or `{blank, before, map, else}` for what Studio fills in.
- A header that the plugin sets, or the header with the key, replaces Studio's own of that name. Each header leaves once.
- `earlier` names every paid clip that was sent before for this shot, or is about to be, the oldest first, with its time and what it counts. `why` is what Studio knows about it: `making`, `host` (it waits for M8), `lost`, `no_bill`, `typed` (the person said what it cost) or `billed`. `today` says whether today counts it. The page shows all of them before the approval, because making a shot again can cost twice.
- `request-prepare` picks `client_id`, and a random seed if the model takes one and none is set, and keeps them with the quote. `request-start` reuses them, so an unchanged request always gives the same body.
- `digest` covers the body, picture hashes, host (for ComfyUI with its port), plugin digest, price, `earlier`, and from the permission result only `allowed`, subjects, uses and grant IDs. `request-start` builds everything again and refuses with `changed` if the digest differs.
- An approval works once, lasts 10 minutes and covers only the listed quotes, all in one currency. `approve.total` must equal the total shown. **There is no "always allow".** One approval may cover several shots when each is listed. It may make one shot twice, as for a comparison of two models, only when both come from the same `request-prepare`, so that one sheet shows both.
- `refused` is `{code, message}`. The page shows `message`. Codes: `needs_key`, `needs_permission`, `person`, `waiting`, `missing_trait`, `unsupported`, `price_unknown`, `over_limit`, `unread_bill`, `unchecked`, `first_clip`, `disk`, `api_node`, `key_in_text`.
- **Limits:** `{"USD":{"request":"5.00","day":"10.00","month":"50.00"}}` is the starting value. Only a person can change it. Other currencies have no limit yet and are refused until one is set.
- An unknown price is refused with `price_unknown` until the person enters one with `price-set`. When a model's price depends on length or size (`price_varies`) and this clip's own price is not known, `cost` is `{"known": false, "missing": "10 seconds at 720p"}` with no amount, so no lower figure can be approved or counted against a limit. The quote is not in `total`. A price checked more than 30 days ago stays usable, with `old: true` and "Check the price at the service".
- Starting reserves the estimate under a lock, so two requests cannot both use the last of a limit. What counts from then on follows the money rules below.
- The page says "Estimate" everywhere. **Studio limits what it starts by the prices in Models, and raises its figure for a model when a clip really cost more (M7). The usage page of the service is the real bill.**
- Local ComfyUI requests cost nothing here, use the same quote, and start with `approve: null`.

### Money rules

`money.rs` is the only place that decides what counts. `cases.json` in this folder lists sequences of what a person and a service can do and, after each step, what counts, what the clip offers and what the sheet names. The engine (`tests/cases.rs`) and the sample engine of the page (`tests/cases.test.mjs`) both play it, so the copy cannot differ in silence.

**The one rule.** A paid request counts the highest amount that is known for it (its estimate, its bill, what the person entered) for the day and the month in which it was sent, from before it leaves, for good. Nothing that a person clicks or types, a service says or a restart does lowers that. More room today comes only from a higher limit.

- **M1, sending.** Before the first byte leaves, the record on disk says when it was sent and what it counts. Only a connection that was never made takes this back. Studio sends a paid request once, whatever the answer, also 429. Making the shot again is a new quote and approval that names the first clip.
- **M2, "What did it cost?"** The one thing that a person says about money (`job-bill`), and 0 is an answer. It ends the stop (M4, M6) and the carry-over (M3), and nothing else. Studio goes on looking for the clip. When it turns up it is added to its shot, and its bill raises the count of the day it was sent.
- **M3, later days.** While nobody knows what a clip cost, it counts on every later day and month too. A cash bill above 0 for a clip that was made or ended, or the answer of the person, ends that.
- **M4, odd bills.** A row at the declared place that is not cash in the currency of the limit is kept in `cost.unread` as `{amount, unit, why}`, where `why` is `units`, `no_currency`, `other_currency` or `odd_number`. No other paid clip starts on that connection (`unread_bill`) until the person says what it cost. The same rows are not asked about twice. Studio looks for a cost nowhere else.
- **M5, new keys.** One paid clip at a time (`first_clip`), until the person has entered the real charge of a finished clip of that key, above 0 and not above Studio's figure. A clip that Studio does not have stands in the way until it comes or the person says what it cost.
- **M6, lost records.** A clock that goes back, a record that cannot be saved or a crash leaves the count the same or higher. The record is flushed to the disk before the request leaves. While one cannot be saved, no paid request starts (`disk`). When the job's file is held open, the record goes to `<id>.later.json`, and the newest of the two is read at the next start; if one cannot be read then, Studio does not start with the older one. Before each question about a paid clip the record says that it is open. If Studio is closed while it is, an answer may be lost: the job has `unchecked: true`, and no paid clip starts on **any** connection until the person says what this one cost. No answer of a service ends this stop, because nothing shows that it is the bill that was lost.
- **M7, the figure.** Studio's figure for a clip is its price in Models. When an earlier clip of the same model really cost more, the figure is raised in the same proportion, so a clip with the same settings never has a lower figure than the highest charge that Studio knows. `cost.how` says so. The quote, the limits and the check just before the request leaves use this one figure.
- **M8, finished clips.** When the signed-in answer of the service gives a link on a host that nobody named, the clip is held as `needs_host`, and `host` names it. The person allows this exact host with one click (`host-allow`), for this plugin only, also for later clips. Studio then asks the service for the clip again, because links expire, and downloads it. A redirect needs a named host too.

The plugin, not Studio, decides what is ordered. Studio shows the complete request and does not judge it. Only the approved call may POST, PUT or DELETE to a path that makes clips: a plugin with another such call is refused, and the sender refuses it again (`paid_address`).

## 11. Jobs

```json
{
  "id": "7d0c", "story": "lantern", "story_folder": "C:/Films/lantern", "shot": "s1-a", "extends": null, "connection": "kling", "service": "Kling", "model": "kling-4-0", "mode": "omni",
  "state": "unknown", "words": "Needs a look", "progress": null, "started": "2026-12-21T22:11:00Z", "sent": "2026-12-21T22:11:02Z", "sends": 1,
  "task_id": null, "can_cancel": false, "stand_in": false, "file": null, "version": null, "unsaved": false,
  "cost": {"currency": "USD", "estimate": "1.175", "charged": null, "entered": null, "unread": null, "counted": "1.175", "held": true},
  "searches": [{"said": "no_answer", "at": "2026-12-21T22:21:00Z", "times": 5}], "looking": false, "new_key": false, "wait": "2026-12-22T22:11:02Z",
  "host": null, "unchecked": false, "offers": ["look", "cost"], "error": {"code": "unknown", "message": "Kling may have received this.", "service_code": null}
}
```

- `cost.charged` is the highest cash bill, `entered` what the person said, `unread` the rows of M4, and `counted` what counts. `held` is true while M3 waits for an answer.
- `offers` lists what the person can do, and the page draws its buttons only from it: `look` (`job-check`), `cost` (`job-bill`) and `host` (`host-allow`).
- `searches` keeps what each search for a lost clip brought: `found`, `not_there` (only a good answer with an empty list) or `no_answer`. Equal results in a row are one entry. **"Did not have it" is said only after `not_there`.** `looking` is true while planned searches are left.
- `new_key` says that a key was saved after this clip was sent. If it is from another account, no search can find the clip.
- `wait` is set for an `unknown` clip: the time it was sent plus the plugin's `give_up_minutes`. Until then an empty usage page proves nothing. It is advice and stops nothing.
- `error` is `{code, message, service_code}` with Studio's own message. The codes `plugin`, `key` and `key_refused` of an `unknown` clip name what Studio needs to ask again.
- `service` is the name of the service, also after its plugin is gone. `sends` is 1 once the request may have left this computer.

A record from an older version counts the same or more. One without these fields gets them when it is read.

States: `queued`, `sending`, `waiting`, `running`, `downloading`, `needs_host`, `unknown`, `finished`, `failed`, `cancelled`. An `unknown` clip was sent, and Studio does not have it. It stays so after the person said what it cost, because it can still come.

A finished job also has `made`, `inputs`, `people` (`none`, `invented` or `real`) and `subjects`, ready to pass to `version-add` with `extends`. `story_folder` only tells the app where to file the result. `media-models` never opens it, and it never leaves the computer.

Events:

- `{"event":"snapshot","jobs":[],"connections":[]}` first, and after a slow listener falls behind.
- `{"event":"job","change":"added|state|progress|filed","job":{}}`, with progress at most 4 times a second.
- `{"event":"said","job":"..","text":".."}`: the service's own words, once, as plain text without keys. They are in no record, log or snapshot. Do not save them.
- `{"event":"connections"}` and `{"event":"limits"}` mean "ask again".

**Sending safely**

1. Write the job to disk with its `client_id`, then send, then write `task_id` at once.
2. **A submit is never repeated, whatever the answer.** An answer with a task number is followed. A complete answer without one ends the job as `failed`, and a lost or broken one, a 2xx or a 5xx without a number leaves it `unknown`. For an `unknown` job without a number Studio calls `find` if the plugin has it, 5 times over 10 minutes (after 5, 35, 125, 305 and 595 seconds). It begins again at each start, when the plugin or a key is back, and when the person asks, also after an amount was entered. After `wait` and a clear `not_there`, only the person's click asks again.
3. If a connection was never made, the job is `failed`, `sends` is 0 and nothing counts.
4. `check`, `find`, `test` and a download may be repeated. After a restart, checking continues from `task_id` without a new approval.
5. After `give_up_minutes` checking pauses. The job is `unknown` with the code `slow`, counts, and can be checked by hand.
6. **Cancel:** before sending, it is always clean. Later, it uses `cancel`. If the plugin has none: "Kling cannot stop a clip that has started, and may still charge for it." Studio then keeps checking, so a paid clip is not lost.

**Network rules**

- HTTPS with certificate checks. The proxy environment variables are ignored. Private, local and link-local addresses are refused after the name is resolved, and the checked address is the one used. The only exceptions are ComfyUI and stand-in plugins, on 127.0.0.1.
- Calls to `api_hosts` never follow redirects. Replies are limited to 4 MB.
- Downloads never carry the key. K2 says which addresses are opened.
- A clip is kept as it came. Downloads go to a new file, up to 4 GB, and must open as the expected video or picture type with `ffprobe`. Otherwise the job fails and the file is deleted.

## 12. ComfyUI on this computer

A ComfyUI plugin has `"type":"comfyui"`, no hosts, sign-in, pricing, calls or errors, and modes with `workflow` in place of `submit`:

```json
{
  "id": "video", "name": "Picture to video", "makes": "video",
  "accepts": {"first_frame": "required", "last_frame": "no", "references": 0},
  "prompt_max": 4000, "seconds": {"min": 1, "max": 5, "step": 1}, "sizes": ["480p"], "aspects": ["16:9", "9:16"],
  "sound": "never", "seed": true, "options": [],
  "pictures": {"send_as": "upload", "types": ["png"], "max_mb": 50, "min_side": 64, "aspect_min": 0.25, "aspect_max": 4, "max_total": 1},
  "workflow": {
    "file": "video.json", "output": "9",
    "set": [
      {"node": "6", "input": "text", "value": "prompt"},
      {"node": "3", "input": "seed", "value": "seed"},
      {"node": "12", "input": "width", "value": "width"},
      {"node": "12", "input": "height", "value": "height"},
      {"node": "12", "input": "length", "value": "frames", "fps": 16, "multiple": 4, "plus": 1},
      {"node": "15", "input": "image", "value": "first_frame"}
    ]
  },
  "needs_files": ["example-video-model.safetensors"]
}
```

- `file` is a workflow saved from ComfyUI in API format. Width and height come from size and aspect, rounded to multiples of 16. Frames are the smallest `multiple × k + plus` that covers the length.
- The address is always `http://127.0.0.1:<port>`, 8188 by default. Studio never starts ComfyUI or downloads a model. Missing files and nodes are listed by name.
- Calls: `/system_stats`, `/object_info`, `/upload/image`, `/prompt` (with the job's UUID as `prompt_id`), `/queue`, `/history/{id}`, `/view`, and `/interrupt` with our `prompt_id` only. Never a general interrupt, which would stop someone else's work.
- The person sees the uploads and the `/prompt` request with address, headers and body as they leave. If ComfyUI keeps a picture under another name, or its port changed since the quote, nothing is run.
- Before each run every node type is looked up in `/object_info`. A node with `api_node: true` is refused, because it goes online and may cost money. The page says that Studio cannot prove what other custom nodes do.
- One local job runs at a time, in the order in which they were started. It waits while Studio is recording or live.

## 13. Hand-off to Edit

```json
{
  "format": "logiccut.cut/1", "story": "lantern", "revision": 12, "title": "The Lantern", "rate": "24", "width": 1920, "height": 1080,
  "clips": [{"shot": "s1-a", "version": "s1-a-v3", "label": "1A Mara lifts the lantern", "kind": "video", "path": "C:/Films/lantern/versions/s1-a-v3/clip.mp4", "at": 0, "n": 108, "src": 0, "audio": true, "stale": false}],
  "gaps": [{"shot": "s1-b", "at": 108, "n": 72, "label": "1B Not made yet"}],
  "record": [{"shot": "s1-a", "version": "s1-a-v3", "kind": "generated", "model": "Kling 4.0", "cost": "1.175 USD (estimate)", "stand_in": false}],
  "problems": []
}
```

- `at` and `n` are whole frames at `rate`. `src` is seconds in the source, as in `movie-model.js`. An extended version gives one clip per segment.
- Shots follow each other without holes. A clip that is too short keeps its real length and is listed in `problems`. A gap becomes a title clip with its label.
- The page adds the files through Edit's normal media import, which inspects and grants them, then places the clips as **one undoable edit** in a new movie or at the playhead. The edit list never overwrites a movie.

## 14. What the page must show

- Story, Bible and Models views. A beginner can write one line, choose a connection and see the price. Everything else is one step further in.
- Each shot's kind, state, chosen version and reason if stale. Versions compare side by side with seed, model, settings, references, time and cost.
- Before starting: price, limit left, where it goes, the text, every picture, and what was left out. The button names the action and price: "Make clip, about $1.18". Displayed prices round up.
- A form with a price for each length and size when `price_varies` is set. Until a clip's own price is known, the page says the price is incomplete and leaves that clip out.
- On that sheet every row of `earlier`: service, time, amount and what Studio knows, in plain words that making the shot again can cost twice, and what today already counts because of these clips.
- For a clip whose cost nobody knows: one question, "What did it cost?", where 0 is allowed. Beside it: until when the service can still charge (`wait`), that the highest amount counts whatever is typed, and which day counts it. What was entered can be changed.
- For a lost clip: whether Studio still looks, what the last search brought, what Studio needs to ask again, and that a key was saved since. For a held download: the host, that the key is not sent there, and one click to allow it. Allowed hosts are listed in Models, where they can be taken back.
- For the first finished clip of a new key: Studio's figure beside a field for the real charge.
- The complete request before each approval, each value on one line of its own: open for a plugin that did not come with Studio, one click away ("Show the full request") for an included one. Values are shown as JSON, so text is in quotation marks and what Studio fills in is in brackets. Line breaks, hidden signs, unusual spaces and wide gaps are written out (`\n`, `\u{200b}`, `\{3 spaces}`), so no text can look like another line or another value.
- For a plugin that did not come with Studio: every call it can make, open, with its complete settings, before installing, and once the sentence that the plugin, not Studio, decides what is ordered.
- Every host that gets the key on the Test button. Elsewhere `key_hosts`, never `api_hosts`. What each host gets (`receives`), on the plugin's page and before installing.
- A step to forget a text that was saved as a key by mistake.
- A record that could not be saved. The service's own words (`said`), once, as plain text.
- Permanent "Stand-in" labels on test clips, in the page, the version and the hand-off record.
- Honest empty states: with no connection, "No video model is connected", with the ways to add one.

## 15. Tests

**Stand-in server:** a plugin with `"stand_in": true` may use only `127.0.0.1:<port>` over HTTP as its host, and no plugin without it can. Every result is marked. To test Kling's mapping, the test loads the shipped Kling plugin, replaces the ID and hosts, and adds `stand_in`. There is no address override in Studio. Test keys look like `test-key-not-real-0001`. Fixtures are tiny FFmpeg test patterns with "STAND-IN" in the picture.

Must pass:

1. Story: ten shots from a script. Two saves from the same revision: the second is refused. A version folder's bytes never change through edits, new versions and extensions.
2. Changing one character marks only the shots that use it, and says why. "Keep this version" clears it until the next change. A newly extended version is not stale.
3. The Kling text, picture and reference bodies and those of Runway equal expected JSON written by hand from their documentation. Eleven references and no frames use `omni`, send ten and list one as left out.
4. Prices: 4.5 seconds at 1080p is 5 seconds and exactly 1.175. An unknown price, each limit, and two starts racing for the last dollar are refused correctly.
5. Approval: an unchanged quote starts, including one with a random seed and one with a permission. Changed text, picture, price or plugin, a second use, an expired quote, and `Assistant` or `Program` as caller are all refused, with no connection made to the server.
6. Key: after success, every error, a server that echoes the key, and a crash, search every written file, event, reply and log for the key as plain, URL-encoded and Base64 text. Include a positive control. Moving `sealed` to another plugin ID, or changing a host, makes it unreadable.
7. Hosts: redirects to another host, a private address and a result host that nobody named never receive the key or a request. Only the person can allow one, and only one where a clip waits.
8. Plugins: a changed copy, an update with a new host, a look-alike name, a script file, and `*.com` are caught. An update that changes only a price keeps the key.
9. Lost reply after submit, then restart: exactly one submit reaches the server, also after a 429. `find` recovers the task. Without `find`, the job stays `unknown`. A Kling 5002 reply to a submit does the same.
10. People: unanswered, real without permission, permission revoked between quote and start, a real frame in a realistic style, and a missing `media-trust` are refused. A real character with permission who speaks is accepted.
11. ComfyUI stand-in: a finished run, cancel of our job only, an `api_node` refusal, and a missing node by name.
12. The edit list opens in `movie-model.js` through its normal import, with exact frame positions, and undoes in one step.
13. The rules of this contract about money, keys and plugins, each with a test that fails without it, in `crates/media-models/tests/rules10.rs`. `rules.rs` holds the tables: every status from 200 to 599, records of older versions, and bills at each step with restarts. `cases.rs` plays `cases.json`. `searches.rs` holds what Studio does about a lost clip, and M7. `one_rule.rs` runs random orders of starts, answers, bills, failed saves, kills, new days, lost keys and plugins and what the person does, and checks after each step that no day counts less than the highest amount that was known for it. `repairs.rs` holds one test for each fault found in review.

A real key with Kling and one other service stays an open check in ASSIST-15. Until it passes, no text may say that a real clip was generated.
