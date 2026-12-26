# Write a video model plugin

A plugin tells Studio how to talk to one video service. It is one text file, `plugin.json`, in a folder. **There is no code in it**, and Studio never runs anything from it. If you can read a service's API page, you can write one.

The finished example is in `examples/lumen`. Lumen is a made-up service, so you can install it and look around without an account.

## Before you start

Open the service's **official** API documentation. Check that it works this way:

1. You sign in with one key in a header.
2. You send a request and get a task number back.
3. You ask about that number until the clip is ready.
4. The answer holds a web address for the clip.

If it needs signed tokens, a file upload before the request, or a webhook, a plugin cannot do it yet.

## The worked example

Say Lumen's documentation shows this:

```
POST https://api.lumen.example.com/v1/videos        x-api-key: <your key>
{"model": "lumen-1", "text": "A lamp turns on", "length": 5, "height": 1080, "shape": "16:9"}
-> {"id": "v_81"}

GET https://api.lumen.example.com/v1/videos/v_81
-> {"status": "done", "video": {"url": "https://files.lumen.example.com/v_81.mp4"}}
```

### 1. Say who it is and where the key goes

```json
"api_hosts": ["api.lumen.example.com"],
"file_hosts": ["files.lumen.example.com"],
"sign_in": {"type": "header", "name": "x-api-key", "label": "API key"}
```

Only `api_hosts` get the key, and only those that a call uses. Clips come from `file_hosts`, without the key, so a download host belongs there and not in `api_hosts`. If the service uses `Authorization: Bearer`, write `{"type": "bearer", "label": "API key"}`. **Never put a key in the file.** Studio asks for it and adds it by itself.

Studio opens a finished clip only over HTTPS on a host in `file_hosts`, or on one that the person allowed. If the clips come from the API host, name it in both lists. Name only hosts that the documentation of the service states for finished clips. An address in an example answer is no such statement, because the next clip can be somewhere else. If the documentation does not say where clips are kept, leave `file_hosts` empty and write what you found in `unconfirmed`. When a clip is ready on a host that is not in the list, Studio holds it, shows the person the host, and downloads the clip after they allow it.

### 2. Copy the request, and mark the parts that change

```json
"body": {
  "model": "lumen-1",
  "text": {"$": "prompt"},
  "length": {"$": "seconds"},
  "height": {"$": "size", "map": {"720p": 720, "1080p": 1080}},
  "shape": {"$": "aspect"}
}
```

`{"$": "prompt"}` means "put the text here". Add a `map` when the service uses other words than Studio. Everything else is sent as written.

| Write | To send |
|---|---|
| `{"$": "prompt"}` | The text. Also `avoid`, `seconds`, `size`, `aspect`, `sound`, `seed`, `client_id` and `option.<id>` |
| `{"$picture": "first_frame"}` | A picture. Also `last_frame` |
| `{"$if": "last_frame", "then": {}}` | Something only when there is a last frame |
| `{"$each": "references", "item": {}}` | One item for each reference picture, with `{"$picture": "reference"}` inside |

### 3. Say what each way can do

A **mode** is one way to use the model, such as text to video or picture to video. Give each its own limits: the longest text, the lengths, the sizes, the shapes, and which pictures it takes.

If two things cannot be used together, such as a last frame and references, **make two modes**. Studio picks the one that fits the shot, so nobody can send a request the service will refuse.

Inside `pictures`, `min_side` and `max_side` are the smallest and largest side in pixels. Leave `max_side` out when the service gives no limit. Studio refuses a picture outside them before anything is sent.

### 4. Say how to check on a clip

```json
"submitted": {"task_id": "/id"},
"check": {
  "method": "GET", "path": "/v1/videos/{task_id}", "query": {}, "every_seconds": 5, "give_up_minutes": 60,
  "state": "/status",
  "states": {"queued": "waiting", "working": "running", "done": "finished", "failed": "failed"},
  "progress": null, "result": {"at": "/video", "url": "/url"},
  "charged": null, "failure": {"code": "/error/code", "message": "/error/message"}
}
```

`/video/url` means "the `url` inside `video`". Use `/list/0` for the first item of a list.

Two more things a service may do:

- **It deletes finished clips after a while.** Add `gone` inside `result`, with a sentence for the person. Studio shows it when a finished clip's place in the answer holds `null`.
- **It reports what a clip cost.** `charged` says where: `at` is the place, `amount` is inside it, and `currency` is where the currency stands. Point `at` at the whole list when there are several rows. Studio adds the rows up. A higher charge counts, a lower one never lowers what counts.

  When the service counts in something else, write `"unit": "credits"` in place of `currency`. Studio then shows the number, asks the person what it cost, and starts no other paid clip on this connection until they answer. The same happens with a row that has no currency, another currency or an odd number. Never turn units into money yourself.

  When only some rows are money, say which: `"where": {"charge_type": "cash"}` next to `currency`. Studio then takes every other row for units, even one that names a currency, and asks the person about it.

  When the bill can come after the clip has ended, add `"settles_later": true`. An empty amount then means that there is no bill yet. Without it, Studio asks the person about a finished clip whose amount is empty.

Studio looks for a cost in this place only. It limits what it starts by the prices in Models, and raises its figure for a model when a clip really cost more. The usage page of the service is the real bill.

### 5. Prices and errors

Write prices as text, such as `"0.10"`, with the page and the day you read them. **If a price is not published, leave `prices` empty.** Studio then asks the person for it and sends nothing until they answer. Never guess.

`when` says what a price is for: `size`, `sound`, `mode`, `seconds` or one of your options. Use `"seconds": 10` when a longer clip has another rate for each second. If prices are empty and the rate changes with length or size, add `"price_varies": ["seconds", "size"]` to the model. Studio then asks for a price for each length and size, and refuses a clip until its own price is known. It never uses one price for all.

List the service's error codes with a sentence that says what to do next. The kinds are `key_refused`, `no_access`, `no_credit`, `bad_request`, `content`, `busy`, `service_down` and `failed`. People see your sentence and the code. The service's own message is shown once, when it comes, and is never saved.

**Studio sends a paid request once.** After any answer, also "busy", trying again is a new approval at the price of that moment.

**Give Studio a way to look a clip up, if the service has one.** `find` is a call that takes Studio's own number, `{"$": "client_id"}`, which you also send with the request. Studio asks there when an answer was lost. Its `task_id` points into the list of clips that comes back, such as `/data/0/id`.

- Only an empty list means that the service has no such clip. An error, `null`, another shape or no answer never means that.
- A clip in the list must repeat Studio's number somewhere, under any name. Without it Studio cannot tell whose clip it is, and takes it for neither found nor missing.

Studio looks five times in ten minutes, again at each start, and when the key or the plugin comes back.

**An estimate counts for the day it was sent, from before the request leaves, for good.** No status, message or click gives it back. A higher bill raises it. Only a connection that was never made costs nothing.

**A clip without a cash bill also counts on every later day**, until the person answers what it cost. So name the place of the bill if the service has one. Without it, that is a step for the person after each clip.

**Set `give_up_minutes` to the longest time a clip can take.** Studio follows a clip for that long, and tells the person that a lost one can still be charged until then.

**When Studio is stopped while it asks about a clip, only the person ends the stop on new paid clips.** What the service said then may be lost, and no later bill shows whether it is the one that was lost.

### 6. Add a free test

`test` is a call that costs nothing, such as reading the account. It powers the Test button, which names the host that gets the key. Never use one that makes a clip. If there is none, write `null`.

## Try it

1. In Studio, open **Models**, choose **Add a plugin**, and pick your folder.
2. Studio checks the whole file. If something is wrong, it says what: a misspelled field, a header that is not allowed, a picture that is accepted but never sent.
3. Read the page as a stranger would. Are the hosts, limits and prices right?
4. Add your key and test it.
5. Make one short, small clip before you share the plugin. With a new key Studio makes one paid clip at a time, until you have compared the charge on the usage page with Studio's figure.

After you change the file, raise `version` and add the folder again. If you changed where the key goes, everyone who updates must enter their key again. That is on purpose.

## Rules that catch people out

- The folder may hold only `plugin.json`, `README.md` and ComfyUI workflows. No logos, scripts or subfolders.
- Keep `README.md` and `plugin.json` under 1 MB each.
- An unknown field is an error, so a typing mistake never passes silently.
- The plugin, not Studio, decides what is ordered. Studio does not judge what your settings mean. It shows every call when someone adds the plugin, and the complete request before each approval.
- Only the clip request itself may POST, PUT or DELETE to an address that makes clips. Other calls to it must be a GET.
- People see every host with what it gets, every call and every fixed header before they add your plugin.
- A header in `headers` replaces the one Studio would send under that name, such as `User-Agent`. Name each header once.
- Studio takes a task number of up to 128 letters, digits and `. _ : -`, and an error code of the same kind. Anything else is left out.
- Studio cannot protect anyone from a service that already has your key and misuses it on purpose.
- `*.example.com` is fine for file hosts. `*.amazonaws.com` and `*.cloudfront.net` are not, because anyone can put files there. Name the exact host.
- A plugin that claims to be made by LogicCut Studio, or whose name looks like another plugin's, gets a warning.
- List what you could not confirm in `unconfirmed`. People see it before they pay.
- Do not copy facts from blogs or from memory. Put the pages you read, and the day, in `README.md`.

## ComfyUI on your own computer

Set `"type": "comfyui"` and leave out hosts, sign-in, pricing, calls and errors. Save your workflow from ComfyUI with **Export (API)**, put it in the folder, and list which inputs Studio fills in:

```json
"workflow": {
  "file": "video.json", "output": "9",
  "set": [
    {"node": "6", "input": "text", "value": "prompt"},
    {"node": "3", "input": "seed", "value": "seed"},
    {"node": "12", "input": "length", "value": "frames", "fps": 16, "multiple": 4, "plus": 1}
  ]
}
```

`output` is the node that saves the clip. Studio does not run nodes that ComfyUI marks as going online. People see the whole workflow before they add your plugin, and again, filled in, before each clip.

Every field is described in `crates/media-generate/CONTRACT.md`, section 7.
