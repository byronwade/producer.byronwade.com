# Reality Engine: the foundation

Design of December 23, 2026, for the first part of [the request](Reality-engine-spec.md): one registry for every device (REAL-01), what each can really do (REAL-02), the saved room (REAL-03 to REAL-05) and the limits that REAL-22 needs. Two independent reviews followed. The first asked for 15 changes (section 11). The second attacked the library and found 19 problems (section 12). Both were settled on December 24, point by point, with the tests for each. The items are in `docs/Feature-tracker.md` in the main checkout. The copy on this branch is older.

- **Built:** the library `crates/studio-room`, with its tests and a small example.
- **Not built:** screens, light control, AI and the connection to the app. Section 8 shows how they fit in without a rewrite.
- **Not tried:** any real phone, camera, light, microphone or room. Every device, place and number in the tests is invented or comes from a fake camera. Section 10 lists what needs real equipment.

## The design in one minute

| Part | Answers | Kept |
|---|---|---|
| Registry | Which devices does this PC know, and what can each really do? | `reality/devices` in the library |
| Room | Where is everything, what may change, and what is impossible? | `reality/rooms/<id>` in the library, shared by many projects |
| Live state | Is it connected and healthy, and what is it set to now? | In memory only |
| Take file, later | What was the room like during this recording? | Beside the recording |

The library is plain data and rules. It has no window, network, thread or clock and starts no program, so nothing in it can control equipment, and nothing in it can pretend to. A room names a device only by our own id.

What this does to the code that exists (REAL-36):

- **Reused:** the device keys in `camera_hold.rs`, the camera and microphone lists, pairing and reports from `camera-link`, the saving rules of `productions.rs` and `settings_store.rs`, and the axes of the 3D tools.
- **To extend by a few lines, later:** `DIRECTORIES` in `storage.rs`, `exclude` in the root `Cargo.toml`, the assistant's `device` action, and a mark beside the pictures in Separate feeds.
- **Left alone:** scenes, sources and layer locks in `obs-bridge`, the recorder, the project format, `lighting.rs` and the media tools.

## 1. Devices

### Providers

A provider is the code that already knows a kind of device. It is not a trait. It hands over plain data, and screens draw from that alone, so a new kind of device needs a provider and no new screen.

- **`Look`**: what it sees now, and how the look ended. Only a `complete` look can call a device away. After a `partial` or `failed` one, a device that is not in it is unknown.
- **`Use`**: which OBS source uses which device.
- **`Ability`**: one thing a device can or cannot do, and who says so.
- **`Outcome`**: what happened after the provider set something. The sending stays in the provider.

### What the lasting identity is made from

The registry gives every device a random id and finds it again by provider and key, never by name. One entry has one link.

| Provider | Device | Key, and where the code has it today | Kind of key | Expect a new key when |
|---|---|---|---|---|
| `camera-link` | Phone, tablet | Pairing id, from `Devices::add` in `pairing.rs` | pairing | It pairs again: browser data cleared, another browser, 180 days unused, sometimes a new PC address |
| `windows-camera` | Webcam, capture card, virtual camera | Windows camera id, as in `identity` in `camera_hold.rs` | port | It moves to another USB port and has no serial number |
| `windows-sound` | Microphone, sound card | Windows sound device id, from `phase4_list_microphones` | port | The same |
| `droidcam` | Phone through DroidCam and USB | The phone's own id | serial | Never, as far as the code shows |
| `droidcam` | The same through Wi-Fi | Address and port, from the settings of its source | address | Its address changes |
| `screen` | A captured screen | Monitor id, from `display_monitors` | port | It is plugged in elsewhere |
| `app-sound` | Sound of one program | Its file name, as in `app_audio.rs` | name | The file is renamed |
| Later: `key-light`, `art-net`, `rdm`, `onvif` | Key Light, network controller (also home-made), fixture that can answer, network camera | Serial number (`identity` in `lighting/adapter.rs`), network hardware address, RDM id, the id it gives for itself | serial | Its network part is replaced |
| Later: `dmx` | Fixture that cannot answer | None. The person types its address as the place | address | The person changes the place on the same entry |
| Later: `ndi` | Video source on the network | Its name, "PC (source)" | name | The PC or the source is renamed |
| Later: `stream` | Network stream that nobody else lists | Its address, without user name, password and query | address | The address changes |

The last column and the *later* rows come from reading, not from trying it.

- **An OBS source** is one use of a device. The row of that device lists it, found by the key in its settings and never by its own id, which only counts inside one project (`ObsController::id`). A device that only a scene names is in the list too, as unknown. Pictures, text, web pages and media files use no equipment and stay out.
- **Sensors and motors** on a controller are parts of it, like the lenses of a phone.
- **Choices are no devices:** `default`, `DUMMY` and `dev_id_wifi` stay out.
- **Virtual cameras** come from Windows like real ones, so the OBS Virtual Camera is in the list as well. Whether to hide it is a question for the screen.

### When a device could be one that we know

1. **The same key twice in one look.** Two units can carry one serial number. Both stay, and as long as the list has both, only the place (port or address) tells them apart. A unit with that number at a new place is a question about those that are away.
2. **The same name or model, but different keys.** Two devices. Nothing is guessed.
3. **A new key that could be a known device.** One question: "New, or one of these?" The new device works at once, whatever the answer.
   - *At once*, when the person pairs a phone or types an address (`arrived`), and when a project names a phone by an address that nobody knows. It offers the known devices of that provider that are not here now, and needs no complete look. DroidCam knows a phone by its serial number on the cable and only by its address through Wi-Fi. So a phone known one way is also offered when one turns up the other way, even while it is still on the cable.
   - *In the 30 seconds after a pairing.* `camera-link` needs 20 to 25 seconds to notice that a phone is silent. So when the same phone pairs in another browser, its old pairing still looks connected. If that one goes within 30 seconds, it is offered too. One that goes later is another phone that was switched off.
   - *After a complete look*, about a new device that is here, if a known one is away.
   - The first list of a program is taken as it is. Nothing in it can be an old device seen again.
   - *Same* leads both ids to one device for good. *Another* ends the question. So does a complete look that finds both here, for a pairing only once both have been here for 30 seconds.
4. **One device through two providers**, such as an iPhone in `camera-link` and in DroidCam. Two entries until the person joins them with *same*. Studio does not ask, because it has nothing to go by.

`same` changes one field and merges nothing, so `split` can always take it back. When a camera and a microphone are joined, the camera leads the row, whichever was named first. Two devices that are plugged into each other are two boxes and cannot be joined. If two joined entries each have a cable, both cables count here. Studio warns (`twice`) only when one provider sees both joined entries in one look, because then they are two devices. A phone on the cable and on Wi-Fi at the same time is no such case.

### Cables

A camera and the capture card behind it are two boxes, so they are never *same*. A device has one field, `through`, for the box and the input that its signal goes through. The person sets it and changes it in one step (`plug`). One input holds one camera, so plugging in the next one unplugs the last. Name, role, calibration and controls stay with the camera, and its picture comes from the card. A camera that nobody can see on USB is added by hand (`add`). The same field takes a light to its DMX controller, where many lights share one box.

### Equal devices, and what nobody can notice

Two equal webcams without a serial number are known only by their ports. Their rows say that they should stay there (`stay_put`), and so do units with one serial number. **If the person swaps the two cables anyway, each gets the other's name and role, and no program can notice it.** Nor can Studio notice when another camera is plugged into a capture card, until the person says so.

An address is no lasting identity either. If the router gives the old Wi-Fi address of one phone to another one, that phone takes over its name, role and facts, because DroidCam shows nothing else to tell them apart. So a device that is known only by its address says `stay_put` too. A fixed address in the router or the USB cable solves it.

### A row

`Registry::list` gives one row for each device, with its entries. Each entry keeps its own link, live state and facts, so nobody has to guess whose facts count. A name or role typed in Studio wins for good and is never written back to the device. Until then the entry that is here now speaks. Cameras use the roles of `camera-link` (Main, Side, Overhead, Other), and the rest is free text. A role in a room wins over the one in the registry.

Connection and health are unknown until a look says otherwise, also after a start. The provider adds the reason in a sentence. A device that a take or a test uses right now is in use, and then Studio is careful with it (section 4). A phone with its own program says so in its look. No list of OBS says what Studio itself records, so the app calls `recording` with those devices when a take starts, and with none when it has ended. No look changes that. A camera that goes away during a take is still shown as away.

A screen gets the rows as JSON. That form has no key, no port and no address. The registry itself is the form for the file and never goes to a screen.

### Addresses and forgetting

- `address` gives an entry a new address. It stays the same device. It refuses the address of another entry and anything with a space, `@`, `?` or `#`, so no user name, password or key gets into the file.
- `forget` removes a device with everything joined to it. A thing in a room that used it keeps its place and says that the device is gone. **A phone that is still paired comes back at the next look.** So the app also ends its pairing, with the links that `forget` returns.

### What is saved

| Saved in the registry | Never saved |
|---|---|
| Our id, typed name and role, kind, provider, key and place, what the provider called it, when it was added and last seen, joined entries, the box it is plugged into, open questions, abilities with who and when | Connection, health, battery, temperature, free space, pairing secrets, certificates, passwords, stream keys, permission to change a light |

**Lights and their controllers are listed while Studio runs and never written,** because [Scene lighting](Scene-lighting.md) promises that a light's identity and address are not saved. Without them a saved light could never be found again. So REAL-01 stays open for lights until open question 1 is answered.

A key or place never goes into a room, a take file, the assistant or a connected app. [Connected-MCP.md](Connected-MCP.md) already promises the last one. *Last seen* is written when a device comes or goes, not at every look.

## 2. What a device can really do

One `Ability` row is one fact about one part of a device. No row means that nobody looked, which is unknown.

| `value` | Example | On screen |
|---|---|---|
| `range` | Level 1 to 100 %, step 1 | Slider |
| `choices` | Frame rates that a driver lists | Menu, marked as not checked |
| `tried` | Asked for 3840 × 2160 at 60, got 19.8, does not work | What works. The rest is under details |
| `switch` | Lamp on or off | Switch |
| `fact` | The recorded file held 16.5 frames a second | One line of text |

**Measured, documented or unknown.** The file saves only who said it. `Source::mark` works out the mark, so a claim cannot turn into a measurement.

| Mark | Who | Meaning |
|---|---|---|
| Measured | `file`, `frames` or `meter` | LogicCut saw the effect |
| Documented | `maker`, `standard`, `device`, `driver`, `browser` or `person` | A named party says so. Not checked yet |
| Unknown | `nobody` | Nobody looked, or the look failed |

- A promise about recording needs `file`. In one test with a fake camera the page counted 28.4 frames a second and the file held 16.5.
- A value that the same program repeats back is an echo and stays documented.
- Battery, zoom and power in the live state carry who said them too. How full a battery is belongs only there. As a fact it is refused, because it changes all the time.
- `no` needs a source. "This browser does not offer it" is unknown, because the phone may still have it.
- `Row::sheet` has a line for every usual word of that kind of device from the start, so a gap shows as not known and not as nothing.

**Who may say it.** `learn` gets who is calling and the time, and refuses everything else:

| Caller | May speak for |
|---|---|
| The person | Themselves, or a maker or a standard with the name of the document |
| A program | Everyone but the person |
| The assistant | Nobody |

What a person types is therefore never a measurement. A row without a date is refused, and a date that lies ahead of the clock is cut to now. If the clock was wrong when something was saved, that old date counts as older than any new one. Otherwise one wrong clock would keep a fact for good.

### One list of words, each with one unit

A limit on `level` must not be passed by calling it `brightness`, and 5600 K must not be compared with mired. So the crate has one list of words (`Word`). Each has one unit, and the provider converts before it hands anything over. A number that cannot be true in that unit is refused, which catches a provider that forgot to convert.

| Can be set, limited and locked | Unit |
|---|---|
| `level`, `saturation` | % |
| `color_temperature`, `white_balance` | K |
| `hue` | degrees |
| `exposure` | seconds |
| `iso` | ISO |
| `focus` | m |
| `zoom` | times |
| `gain` | dB |
| `torch`, `power` | on or off |
| `picture` | width, height and rate |
| `format` | its name |

Exposure, ISO, focus and white balance can also be `auto`, `manual`, `once` or `locked`. Facts that nobody can set are `recorded_picture`, `recorded_format`, `recorded_sound`, `storage` (bytes), `battery` (%) and `channels`.

A word that only the device knows can be shown. It can never be set, limited or locked, and it cannot be spelled like one of ours.

### What replaces what

A new row replaces only a row with the same part, word and source, and never with something older. Tries are kept one by one, so a camera test that stops early takes nothing away from the last full one. When several sources speak about the same thing, what was measured and what the person said come first, then the device, its driver and the browser, then paper. Between a measurement and the person the newer one counts. So a dead zone stays dead, whatever the light's profile says, until someone says or measures otherwise.

### Setting and reading back

`set` is there only when Studio can send a value today. It says what can answer: `never` (plain DMX), `echo` (the same program repeats the value) or `device` (the device is asked again). The provider then returns an `Outcome`:

| Outcome | What the control shows |
|---|---|
| `Sent` | The value asked for, marked as unknown, and that this device cannot answer |
| `Reads` | The value that came back, even if it is not the one asked for |
| `Seen` | The value found in a file, in frames or on a meter |
| `Refused` | The last known value, and the reason |
| `Silent` | Not known. Nothing is sent again by itself, as in [Scene lighting](Scene-lighting.md) |

**What the interface may show.** `Row::controls` gives a control only for a yes with `set`, from an entry that is connected now. Unknown and no never show a gray slider. An HDMI camera has a picture row and no focus row, so it shows a picture and no focus slider. If the camera also has a USB control, the focus slider shows while that cable is in. `Room::controls` gives them for one thing in the room: those of its own lens or zone first, then those of the whole device, and none while the thing is switched off. `judge` uses the same list. No phone shows a control today, because `camera-link` cannot send it a setting.

## 3. The room

**Axes.** Meters, right-handed: X right, Y away from the main camera toward the stage, Z up, as in the 3D tools ([Animation.md](Animation.md)). glTF is `[x, z, -y]`. The person picks the starting point, usually the floor under the middle of the bench. `turn` is a unit quaternion x, y, z, w. Without a turn a thing faces +Y with its top toward +Z. Feet and inches are typed and shown, and `as_typed` keeps them.

**Which point `at` means.** Camera: the middle of the front of the lens. Light: the middle of its lit face. Microphone: its tip. Wall: the middle of its lower front edge, facing into the room. Everything else: the middle of its base. `size` is width, depth and height in the thing's own directions. There is no scale, because a real thing has one size.

**Directions** in limits and ideas are level. In the `own` frame back, left and right run along the floor, turned with the thing, and up is always up. So a camera that looks down at the bench can be raised along the wall behind it. A camera that looks straight down has no forward and uses the `room` frame.

**Things.** Camera, light, light array, microphone, subject, bench, object, wall, obstacle, sensor and motor. Each has a place, a turn, a size, and:

| Field | Meaning |
|---|---|
| `parent` | What it stands or hangs on. `at` and `turn` then count from the parent, and the thing moves with it |
| `relations` | Aims at, lights, is powered by, belongs to. Always another thing in this room. A cable between two devices is `through` in the registry |
| `seen_by` | The cameras that can see it, and who says so |
| `calibration` | Results with errors. Each names the device, the part and the settings it is true for, such as this phone, its back camera and zoom 1. `Room::calibration` gives it back only while all of that holds, so another phone of the same model never inherits it |
| `state` | What it was set to when the setup was saved. What it is now comes live from the device |
| `device`, `part` | Our device id, and which part: a lens, the microphone, a zone. An empty part is the whole device, or nobody has said which |
| `doubts` | "It may have been bumped." Its place then no longer carries a yes. A doubt ends when the person says that it stands there, or when its place has been measured again since, and its turn too if that is known. The same number once more says nothing new, because every change of the thing sends its numbers along. What counts is the order of the changes and never the clock |

**Every measure says how it is known:** measured (a tape, a laser or a printed marker, always with a likely error), typed (the person's number), estimated (from a picture, a calculation or by eye) or unknown, with the reason. The type itself keeps picture depth out of `measured`, and an estimate never replaces a measured or typed number. Only the person holds a tape. A program replaces the number of the person only with one that is at least as exact. If the thing was moved, the program says that first (`Moved`). If the person gave no error, any measurement may replace the number, because nobody knows how exact theirs is.

The likely error is a bound: the real value is almost always within it. For a place it is the distance from the true point, not a number for each axis. For a turn it is in degrees, for a size the largest of the three. Errors add up through everything a thing stands on.

### A tape against the saved places

A taped distance has two ends. Each is a thing and one point of a fixed list: the point of `at`, or the middle of the front, back, left, right, top or bottom of its size. `Room::compare` works out the same distance from the places and puts it beside the tape:

| Answer | When | What follows |
|---|---|---|
| Agrees | They differ by less than both errors together | Nothing |
| Differs | They differ by more | The less well known place is in doubt, with both numbers in the sentence. If both are known equally well, both are, and the person has to say which one is right |
| Cannot tell | A place, a size or an error is not known | It says so |

This is worked out again after every change, so the doubt goes when the numbers agree and not before. If only a guess makes them agree, or hides that they differ, the doubt is written down. Only the person or a measurement ends it. Nothing is ever averaged. The example in this crate had its bench turned the wrong way at first, and this check found it: the tape said 1.49 m and the places 2.20 m.

## 4. Five switches, and locks

| Switch | What it decides | What it never touches |
|---|---|---|
| `shown` | Whether the editor draws it | The source, the layer or a recording. Never tie it to OBS visibility: that means on air, and `route_device` makes webcams that switch off when nothing shows them |
| `records` | Whether the next take proposes it. The person confirms every take | A take that is running. [Separate feeds](Separate-feeds.md) starts each take with nothing selected, so there it only marks a picture |
| `ai` | Whether the assistant may change it or suggest a change to it | The person. It still stands in the way of other things |
| `enabled` | Whether Studio uses the device. Off asks first during a take | The power |
| `power` | A wish: on, off or leave alone. It is sent only to a device with a power control. Otherwise the person is asked to do it. Off asks first during a take | The other four |

`Thing::wishes` says what a change of switches asks of the app. Hiding a camera asks for nothing, so there is nothing that could touch its recording. A wall has no `records` and no `power`.

`locks` names single properties: `at`, `turn`, `size`, or a word such as `zoom`. A lock stops everyone but the person.

**A thing is reached in more than one way.** So locks, limits, `ai` and a running take count for all of this:

| Reached through | What follows |
|---|---|
| What carries it | A stand cannot be moved if the camera on it is locked |
| The same device under another name, such as a phone that is the camera and the microphone of a room | A setting of the whole device counts for both. For a move or a turn Studio asks: "Do they move together?" If the room says that they stand on different things, as a clip-on microphone on the person, nothing is asked |
| What gives it power | Switching off a plug switches off everything that is `powered_by` it, also through a second plug |
| A mode that moves another value | Automatic exposure also moves the ISO, and automatic ISO the exposure time. So *auto* on one is a no if the other is locked, and a question if the other has a limit |

**During a take.** `Room::in_use` says whether a take or a test is using a thing, or anything that gets its power from it. Then every setting that would reach it is a question first. For the person that holds only for what would end or change the recording: power, picture and format. `wishes` asks before it stops using the device or cuts its power (`AskBeforeStopping`). After a yes the app calls it again without the take.

### Who may change what

A caller cannot name itself. `change` fills in who, when and all counts, whatever the caller sent.

| Change | Person | Assistant | Measuring program |
|---|---|---|---|
| Place, turn, size | Yes | Only an estimate, where nobody else has said anything | A measurement without a tape, and no less exact than the number of the person. Or an estimate where nothing is measured or typed |
| Calibration, `seen_by`, `state`, a taped distance | Yes | No | Yes, never in the person's name |
| Things, names, roles, parents, devices, relations, switches, locks | Yes | No | No |
| Add a limit | Yes | Yes. It quotes the person, is signed by the assistant, and is shown at once with a way to take it back | No |
| Change, switch off or remove a limit. Say what is in the way | Yes | No | No |
| Say that a thing was moved | Yes | No | Yes |
| Raise a doubt | Yes | Yes | Yes |
| Clear a doubt | Yes | No | By measuring the place and the turn again |
| Drop an idea for today | Yes | Yes | Yes |
| Undo, redo | Yes | No | No |

Anyone may make Studio more careful. Only the person may make it less careful.

**The way in.** Today a click and the assistant's camera action both end in `device_route`, so the Rust side cannot tell them apart. The app therefore gets two commands, `reality_change` for the person and `reality_change_assistant` for the assistant. Connected apps, if they are ever let in, use the second. Files are written only through `OpenRoom`: `change`, `refuse`, `undo` and `redo`, each with who is asking. Several changes that belong together, such as five things moved at once, are one change (`Several`), and all of them count or none. **This stops mistakes of the assistant. It does not stop foreign code inside the page**, which could call the first command.

## 5. Limits

A limit is a rule on one thing, with the person's reason in their own words.

| Rule | Example | No | No limit against it | Ask |
|---|---|---|---|---|
| `blocked` | "There's a wall behind it" | More of the move goes that way than there is room. Without a distance there is no room | It fits even with every error against it, or goes along or away | The errors decide, or nobody knows how one of the two was moved or turned since |
| `height` | "The tripod goes from 60 to 160 cm" | It surely goes past one end | It surely stays inside, or comes back toward it | The errors decide, or the height is unknown |
| `range` | "Not above 80 %" | Outside | Inside | The value is `auto` or another mode |
| `fixed` | "It cannot be moved" | It changes this property | It does not | It may change it, as when a thing moves on something that is fixed |
| `not_this` | "That value flickers" | The same value or turn again, or at least as much of the same way | Another value | Another turn. A mode where a number was refused, or the other way round |

- **`clear` is how far the thing can still go** when the limit is made, at the part of it that touches first. So 40 cm behind the lens are not 40 cm if the rear leg of the tripod is closer.
- **"The cable is too short"** is `blocked` in that direction, with the length that is left. The sentence stays in `because`.
- `blocked` takes the wall as square to its direction. A slanted wall needs a wall with a place (REAL-21).
- **A height is a wall above and a wall below,** so one calculation answers both rules.
- An estimate, or a number without its likely error, can speak for a no. It never carries a yes.

**What counts is the room between the two.** A limit can name what is in the way (`in_the_way`), and then it goes along with that thing. The bench is 45 cm behind the camera. If the bench comes 30 cm closer, 15 cm are left. If one idea moves both, both moves count.

- It counts from where both stood when the person spoke. If one was moved and measured since, Studio works out what is left. If nobody measured it, or what is in the way was turned and its front is somewhere else, the answer is ask. Finding out where a thing stands is not moving it. Then the person confirms the limit once.
- If a step takes both along, nothing changes between them. If it *may* take one along, because that one carries the thing or is the same device, each possibility is tested, and the worst one counts.
- What carries a thing stays where it is when the thing moves on it. So "the bench is in the way" also works for a microphone that stands on the bench. What goes along with a thing can never be in its way.
- A height that names something in the way has one end. A lamp above the camera that comes down makes no room below, so the lowest and the highest place are two limits.
- **A limit that was said after a turn keeps that turn** (`after`). "Turn 20 degrees, then back 30 cm" and "There's a wall behind it" is a wall as the turned camera sees it. After a quarter turn it says nothing about the way straight back.
- **A limit waits for a thing that is taken out.** It counts again when the thing is put back, with a question if nobody has measured its place. If the same device is put in as a new thing, Studio asks whether the old limit still counts for it.

**1 cm counts as standing still, once.** For a wall without a distance it counts from where the thing stood when the limit was made, over all steps and all later moves. For a height it counts at each end of the range. It is never counted for each step, or a motor could walk through a wall in steps of 1 cm.

### How an idea is tested

An idea is data, never a sentence: one or more steps, each with a thing and a `move`, `turn` or `set`. `judge` gets the room, the registry and who is asking.

| Answer | Meaning | What the director does |
|---|---|---|
| **No limit against it** | Nothing saved speaks against it. A setting can also be made on this device now. For a move it lists what nobody has compared | Suggests it, and shows what was not checked |
| **Ask** | A fact is missing, and the answer says which | Asks for that fact |
| **No** | A limit, a lock, the `ai` switch or the device itself. Or the idea makes no sense | Looks for another idea |

- **It never says "it fits".** The words are "No limit against it. Not checked: Workbench, Wall behind the camera". Moves are not compared with walls that have a place yet. So `Verdict::enough_for_a_machine` is never true for a move or a turn, and no motor and no search may act on one.
- **"Not checked" lists everything that no limit has compared.** A `blocked` limit has compared two things if both surely stay on their own side of it and neither is turned. A limit on the zoom, a doubt or a guess compares nothing. What only the assistant wrote down can stop a move, but it takes nothing off the list. Two things that move in one idea are in the list too.
- **For a setting:** a word the device does not have, a value outside its range or one that was tried and does not work is a no. An ability that nobody knows is ask. So is a device that is not connected, one that Studio cannot send this to, and a thing without a part if only a part has the setting.
- Steps are tested one after another, each in the room that the earlier ones would leave. Otherwise two moves of 20 cm would pass a wall that is 30 cm away.
- A step counts for the thing and for everything it reaches (section 4). A limit on the stand below can only ask, because the thing may move without its stand. A limit on a light array holds for each of its zones.
- A turn is judged as it was asked, and once more as somebody would do it by hand, not quite as asked. The worse answer counts.
- **A doubt turns a yes into ask, and never a no.** Every limit is tested as if everything stood as saved, and once more without that trust. The worse answer counts. A step that touches neither the thing nor what is in its way raises no question.
- The person is never blocked. For them the app turns a no into a question: "You said there is a wall behind it. Is that still so?"

`free` answers what is still possible: the longest move without a limit against it in each of six directions, in whole centimeters. Less than 2 cm is no offer.

### When the person says no

The person chooses what a no means. The answer is one of these:

| The person says | Saved | Studio asks |
|---|---|---|
| "I can't move it back. There's a wall." | `blocked` in that direction, without a distance | Nothing |
| "The wall is 40 cm behind it" | That limit alone, with that number. If the idea still fits, it is also dropped until Studio closes | If the idea still fits: why it is still not possible |
| "That value doesn't work" | Exactly that value (`not_this`) | Which values do work |
| "It can't be turned like that" | Exactly that turn (`not_this`). Every other turn is a question | Whether it can be turned at all. *No* makes it `fixed` |
| "I don't want it" | Nothing. The idea is dropped until Studio closes | Nothing |
| "Leave that alone" | A lock on that one property, which only the person can set | Nothing |
| Just "no" | Nothing. The idea is dropped until Studio closes | "Is it not possible, or do you not want it?" |

- **Never a stronger limit in silence.** One answer makes at most one limit, and it never says more than the person did.
- **Only the refused step is refused.** Nobody said no to the steps before it, so what they need is neither ruled out nor dropped.
- **A move that was not possible never comes back:** not in other words, with another distance, at an angle, in smaller steps, after the same turn, or after a restart. The one exception is a number of the person that leaves room for it. Then the number counts, and the move is only dropped until Studio closes. A turn or a value is remembered exactly, because nobody can know from one no what else is impossible. So Studio asks.
- **Practically the same idea is the same idea:** 30 cm after 12 inches, 59.94 after 60 frames a second, the same picture upright, or 5587 K after 5600 K because the light counts in whole mired. The bounds are 1 cm, 1 degree, and what a device makes of a value when it rounds. A no to 1 cm is a no to that one centimeter for an idea that was dropped, and a wall for one that was not possible.
- A dropped idea is a matter of taste, so it stops everyone but the person, and only today. 5 cm back is still free after a no to 30 cm. When the device says its present value, a no to 80 % from 60 % leaves 65 % free, and 90 % is out as well. Studio recognizes the same move with a detour and under the other name of the same device. If somebody knows where the thing points, it also recognizes it in room directions and with the tripod.
- Dropped ideas live in the memory of the room (`NotToday`) and never in its file, because a room serves many projects. Every copy of the room that is not saved, such as one in an editor, knows them too.
- There is no log of ideas. It would decide nothing, keep what the person said, and be copied into every file. It comes with the director, in a file of its own.

### When a wall turns out to be a door

A limit can name what is in the way (`in_the_way`). "That is a door" is then one answer: `Change::InTheWay` switches off every limit that names it. They stay in the list and can be switched on again when the door is closed. Only the person can switch, change or remove a limit.

### The conversation from the request

This is the test `the_conversation_from_the_request`:

| Step | Result |
|---|---|
| The director's idea: front camera, move back 12 inches | No limit against it, so it is shown |
| "I can't move it back. There's a wall behind it." | New limit: `blocked`, back, distance unknown. No question |
| Studio is closed and opened | The limit is there |
| Move back 12 inches, 20 cm, or 3 m | No, with the person's sentence as the reason |
| Move back and left 30 cm, at an angle | No |
| Up 20 cm. Left 30 cm. Forward 30 cm | No limit against it |
| Toward the bench in room directions, while nobody knows where the camera points | Ask |
| Undo the last change to the layout | Still no |
| The person switches the limit off, then on | No limit against it, then no |

### How the rules were checked

`tests/random_rooms.rs` invents rooms with a hidden true position and compares every answer with it. Things stand on each other, are moved, bumped, turned, joined as one device and named as what is in the way, all in random order. The numbers are in section 10.

Do these rooms notice a mistake? Their first form found 1,524 wrong answers in 40,000 rooms in the rules from before the second review, and a wall was passed in the fourth room. Nobody has tried this in a real room.

### What Studio says about a limit

`tell` never prints an old number as if it still counted. After the camera was moved 20 cm back and measured: "Front camera can go back at most 20 cm (8 in) from where it stands now, within 3 cm." If nobody measured it: "Front camera can go back but nobody knows how far." With a doubt it adds "if everything still stands as saved". If perhaps nothing is left, it says that too: "at most 20 cm (8 in) from where it stands now, and perhaps not at all". Each limit says whose words it has: "You said" or "The assistant noted". `what_is_told_is_what_is_judged` compares these sentences with the answers of `judge` in random rooms.

## 6. Saving

```
reality/devices/000045-9f3c61d20b7ae418.json
reality/rooms/<room id>/000008-41ab07c9d2e65f13.json
```

**One save is one new file.** Its name is a number and the first 16 characters of the content's SHA-256. The newest whole file is the document. No file is ever changed, and there is no index that could disagree with it after the PC stops.

- **Save.** Take `writer.lock`, check that nobody else has saved, read the finished bytes once as if they were a file, write beside, flush to the drive, rename. So what this Studio could not read again never becomes the newest file. The file on the drive is not read back, because that would come from the memory of Windows. Each opening checks the hash, and the file before is still there.
- **Another window has saved.** This save is refused. `reload` then reads what the other one saved, and the ideas dropped today stay dropped. If that save is damaged, this window may go on, and it names the damaged file.
- **Power cut.** The file beside already has its final number and hash, and `.part` at the end. If it is whole, the next opening or save gives it its name and nothing is lost. Otherwise it is deleted, and Studio says that the last change may be missing.
- **Another program holds the file beside,** as a virus scanner or a backup may do. If it can be neither renamed nor deleted, it counts as saved, because it is whole and gets its name later. After an error nothing was saved, so trying again does not add a camera twice.
- **Damaged.** Name and content do not match. The file stays, Studio opens the one before and names the damaged one, and numbers go on above it. If no file is whole, Studio says so and deletes nothing.
- **From another room.** The folder of a room is named by its id, and `open` asks for that id. A whole file of another room, as after a restore into the wrong folder, is left alone and named. It is never opened as this room. If nothing else is there, Studio says that the folder belongs to something else.
- **Two PCs in one folder,** such as a synchronized one, can save the same number. Both files stay. Studio shows the later one by its date, names both, and says that what one of them changed may be missing.
- **In use or denied.** Studio says so and tries again, and never falls back to an older file for this.
- **Older file.** `upgrade` changes the body in memory, one version at a time.
- **Newer file.** An older Studio writes nothing in that folder and says that a newer LogicCut saved it. `OpenRoom::copy` opens the newest file it understands as a new room, and says from when that is, because later limits are missing there.
- **Nothing is dropped silently.** Unknown fields, repeated fields and numbers that are not finite are refused. **So a new field, word or kind raises `version`**, and adds one step to `upgrade` and one stored example. Otherwise an older Studio would call the file damaged.
- **Size.** 4 MB for a file. When a folder has more than 220 files, the oldest go until 200 are left, except those that the newest file needs for undo and redo, 20 steps far, and those that Studio cannot read or that belong to something else. A take that refers to a room therefore keeps its own copy.
- **Numbers** need serde_json's `float_roundtrip`. Without it one length in six changed its last digit when saved and loaded. Cargo then turns it on for the whole app.

**What is refused.** Every save and every opening goes through one check, so the rest of the code can rely on it:

- Room: equal ids. A `parent` that does not exist, or a circle, such as a stand that hangs on the camera it carries. Relations, distances and `seen_by` that lead nowhere. Places over 10 km, turns and directions that are not of length 1. A measurement without an error, an estimate as a tape. Things, reasons and doubts without words. `records` or `power` on a wall. A light with a device id, for now. Words that cannot be set as a lock, a limit or a state. A limit on a thing that is not in the room, unless it says that it waits for it. A limit without a bound, with its bounds the wrong way round, or a height with two ends and something in the way. A tape in the hand of a program. A count above the room's own, or a room's count that cannot go up any more.
- Devices: equal ids. A light. One link in two entries, or one that leads nowhere. Circles or missing ends in `same_as` and `through`. Two rows of one source about one part and word. A document without its name, and a device's own word that is spelled like one of ours. A question about a device that is not there.

### Undo and redo

They work after a restart, because every file names the file to go back to and the file to go forward to. It uses the whole name, because two files can have one number:

| Save | `undo` | `redo` |
|---|---|---|
| A change to the layout | The file before | None |
| Any other change | As before | As before |
| Undo | Where the older file pointed | The file just left |
| Redo | Where the later file pointed | Where the later file pointed |

The layout is things, names, places, relations, distances and calibration. Undo leaves switches, locks, limits, state and other doubts as they are now, so no wall ever disappears by undo. If undo turns a camera back into an object, only the switches go that an object cannot have, and redo brings them back.

**The real camera does not move back.** When undo brings back another place, turn or parent, the file marks it with the doubt "Is it really back there?". A move that fitted before is then ask, and a no stays a no. One click by the person (*Sure*) or a new measurement clears it. So does redo, unless the person said in between that it really is back there. Then redo asks the same about the later place. If the file to go back to is damaged or gone, undo is not offered. Opening, undo and redo never send anything to a device.

### The device list

Cameras have to work whatever happens to this file. A damaged file is passed over as for a room. If no file is whole, or a newer LogicCut has written one, `OpenDevices` works in memory with the newest list it can read, or an empty one. It says so once and saves nothing. If two windows learn something at the same time, the change is made again on top of the other one.

**After an error nothing has changed,** on the drive and in this window, so the same call can simply be made again. There is one exception, because cameras must work: if the list cannot be saved at all, as on a full drive, the change counts in this window. One note says that new devices are kept only in memory. The next change tries to save again, and the note goes when that works. The list has no id, so Studio cannot notice a list that comes from another PC.

### Places that keep changing

A marker tracker can find a camera ten times a second, and a person drags a thing across the editor. Both work on a copy of the room that is not saved: `room.change` gives the next one, and `judge`, `free` and `compare` answer from it at once. When the thing stands still, or the person lets go, the last place is saved once, with `OpenRoom::change`. For many things it is one `Several`. So a take of an hour adds a few files and not thousands, and undo still goes back to what the person did. The copy counts its own changes. So `seen` is the count of the saved room when the last place is saved, and the next copy starts from there.

### How this fits what is there

- **Protection.** Projects (`write_files` in `productions.rs`) and settings (`Guard::store` in `settings_store.rs`) already have one folder, one writer, a stale writer refused, write beside and rename, damaged files kept and links refused. Two things differ. Every save is a version, so undo and recovery are one mechanism. And these files are plain, while projects are encrypted: a room has no address, serial number or secret, and the registry has the kind of data that settings already keep in plain form (`lastCamera`).
- **Moving the library.** Add `reality` to `DIRECTORIES` in `storage.rs`, or a move leaves rooms and devices behind. That code also skips a JSON file with a filled field called `token`, `secret` or `password`, so no field here has such a name. It does not carry a `.part` file, so open Studio once after a power cut before moving the library.
- **A room is not part of a project.** `snapshot` in `projects.js` saves a fixed list of fields, so an older Studio would drop it. Which room is open is a setting, like `lastProduction`.

### Two files

A room after the conversation in section 5. A test compares both examples with the stored files of version 1.

```json
{
  "format": "logiccut-room", "version": 1, "number": 5, "saved": 1798087800000, "undo": "000002-828afd0777e63178.json",
  "body": {
    "id": "61ebb16c-d402-4c8e-bdbe-85635fd99454", "name": "Workshop", "count": 4,
    "things": [
      {
        "id": "1b3ced96-1235-4ce9-846d-b008e06bab8f", "kind": "wall", "name": "Back wall",
        "at": {"how": "unknown", "why": "Not measured yet"}, "turn": {"how": "unknown", "why": "Not measured yet"},
        "size": {"how": "unknown", "why": "Not measured yet"}, "switches": {"shown": true, "ai": true, "enabled": true}, "moved": 0,
        "turned": 0
      },
      {
        "id": "16ff8d3c-33fe-4fcc-a133-80c0f9f34dc4", "kind": "camera", "name": "Front camera", "role": "Main",
        "device": "5bb83065-7a7a-4fd4-bca5-8ec7b2c71895",
        "at": {"how": "measured", "value": [0.0, -1.2, 1.45], "error": 0.01, "with": "tape", "by": "person", "when": 1798087320000},
        "turn": {"how": "unknown", "why": "Not measured yet"}, "size": {"how": "unknown", "why": "Not measured yet"},
        "switches": {"shown": false, "records": true, "ai": true, "enabled": true, "power": "leave"},
        "locks": ["zoom"], "moved": 2, "turned": 0
      }
    ],
    "limits": [
      {
        "id": "54c386d4-5a9d-43f4-a0ce-369e7f6b1633", "on": "16ff8d3c-33fe-4fcc-a133-80c0f9f34dc4",
        "rule": {
          "kind": "blocked", "toward": {"frame": "own", "dir": [0.0, -1.0, 0.0], "words": "back"},
          "clear": {"how": "unknown", "why": "Nobody said how far it is"}
        },
        "because": "I can't move it back. There's a wall behind it.", "in_the_way": "1b3ced96-1235-4ce9-846d-b008e06bab8f",
        "by": "person", "when": 1798087800000, "active": true,
        "stood": {"count": 4, "on": {"at": {"value": [0.0, -1.2, 1.45], "error": 0.01}}}
      }
    ]
  }
}
```

The registry after one camera test. The numbers are from a stored report of a fake camera.

```json
{
  "format": "logiccut-devices", "version": 1, "number": 2, "saved": 1798085300000,
  "body": {
    "devices": [
      {
        "id": "5bb83065-7a7a-4fd4-bca5-8ec7b2c71895", "kind": "camera", "settled": true,
        "link": {
          "provider": "camera-link", "key": "d2d522c84f520238", "key_is": "pairing", "says": {"name": "Front phone", "role": "Main"}
        },
        "abilities": [
          {
            "what": "recorded_picture", "part": "fake_device_0", "answer": "yes",
            "value": {"shape": "fact", "value": {"width": 1920, "height": 1080, "fps": 16.502044003177666}},
            "known": {"by": "file", "name": "Camera test", "when": 1798085210701, "report": "ef66e32af7b2cb45a84aa36f4f17f6ab"}
          },
          {
            "what": "picture", "part": "fake_device_0", "answer": "yes",
            "value": {
              "shape": "tried",
              "list": [
                {
                  "asked": {"width": 3840, "height": 2160, "fps": 60.0}, "got": {"width": 3840, "height": 2160, "fps": 19.8},
                  "works": false, "when": 1798085210701
                },
                {
                  "asked": {"width": 1280, "height": 720, "fps": 30.0}, "got": {"width": 1280, "height": 720, "fps": 24.1},
                  "works": false, "when": 1798085210701
                }
              ]
            },
            "known": {"by": "frames", "name": "Camera test", "when": 1798085210701, "report": "ef66e32af7b2cb45a84aa36f4f17f6ab"}
          },
          {
            "what": "zoom", "part": "fake_device_0", "answer": "unknown",
            "known": {
              "by": "nobody", "name": "This browser does not offer it", "when": 1798085210701,
              "report": "ef66e32af7b2cb45a84aa36f4f17f6ab"
            }
          }
        ],
        "added": 1798085160532, "last_seen": 1798085160532
      }
    ]
  }
}
```

## 7. Types and calls

The source is the full list: `crates/studio-room/src`. These are the calls that the app needs. In the files, names are snake_case, and empty texts, empty lists and `None` are not written. What a screen shows turns into JSON as it is (`Row`, `Control`, `Line`, `Verdict`, `Free`, `Settled`, `Wish`, `Shown`, `Compared` and `Stop`), and what it answers can be read from JSON (`Idea`, `Said` and `Change`).

```rust
pub enum Who { Person, Assistant, Program } // from the way in, never from the data

// ---------------------------------------------------------------- devices
impl Registry {
    pub fn look(&mut self, look: Look) -> Result<(), String>;
    pub fn arrived(&mut self, provider: &str, seen: Seen, when: Ms) -> Result<(Id, Vec<Id>), String>; // "New, or one of these?"
    pub fn uses(&mut self, uses: Vec<Use>, when: Ms);
    pub fn recording(&mut self, devices: Vec<Id>);                 // what Studio itself records now, through OBS
    pub fn learn(&mut self, who: Who, id: Id, rows: Vec<Ability>, now: Ms) -> Result<(), String>;
    pub fn list(&self) -> Vec<Row>;
    pub fn row(&self, id: Id) -> Option<Row>;
    pub fn find(&self, provider: &str, key: &str) -> Option<Id>;
    // For the person only: add, rename, same, another, split, plug, address, forget
}
impl Row {
    pub fn connection(&self) -> Connection;
    pub fn controls(&self) -> Vec<Control>;                       // what a screen may show, and where to send it
    pub fn sheet(&self) -> Vec<Line>;                             // every fact with its mark, and every gap
    pub fn fact(&self, part: &str, what: Word) -> Option<(&Entry, &Ability)>;
}
impl Outcome { pub fn shown(&self, asked: &Setting, reply: Reply, last: Option<&Kept>) -> Shown; }

// ---------------------------------------------------------------- room
impl Room {
    pub fn change(&self, who: Who, seen: u64, change: Change, when: Ms) -> Result<Room, String>; // seen: the count the caller saw
    pub fn judge(&self, devices: &Registry, who: Who, idea: &Idea) -> Verdict;                    // also of a copy that is not saved
    pub fn refuse(&self, devices: &Registry, idea: &Idea, step: usize, said: &Said) -> Result<Settled, String>; // the changes and one question
    pub fn free(&self, devices: &Registry, who: Who, on: Id, far: f64) -> Vec<Free>;
    pub fn in_use(&self, devices: &Registry, thing: Id) -> bool;                                  // a take is using it, or what it gives power to
    pub fn controls(&self, devices: &Registry, thing: Id) -> Vec<Control>;                        // of its own part, none while it is off
    pub fn pose(&self, id: Id) -> (Option<Fix<V3>>, Option<Fix<Quat>>);                           // in the room, errors added up
    pub fn compare(&self) -> Vec<Compared>;                                                       // tapes against places
    pub fn calibration(&self, devices: &Registry, thing: Id, of: &str, now: &BTreeMap<Word, Setting>) -> Option<&Calibration>;
}
impl Thing { pub fn wishes(&self, next: &Switches, device: Option<&Row>, recording: bool) -> Vec<Wish>; }
impl Limit { pub fn new(on: Id, rule: Rule, because: &str) -> Limit; } // the room fills in who, when and how everything stood
pub enum Change { Name, Put, Remove, Moved, Doubt, Sure, PutDistance, RemoveDistance, PutLimit, SwitchLimit, InTheWay, RemoveLimit, NotToday, Several } // fields left out
pub enum Said { NotPossible { rule: Option<Rule>, because: String, in_the_way: Option<Id> }, DontWant, Lock, No }
pub fn tell(room: &Room, devices: &Registry) -> String;           // the room in plain words

// ---------------------------------------------------------------- files, the only way to write
impl OpenRoom {
    pub fn create(folder: &Path, room: Room, when: Ms) -> Result<OpenRoom, Stop>;
    pub fn open(folder: &Path, id: Id) -> Result<OpenRoom, Stop>;  // the id is the name of the folder
    pub fn room(&self) -> &Room;                                   // judge, free and refuse are there
    pub fn notes(&self) -> &[String];                              // what the person should know about the files
    pub fn reload(&mut self) -> Result<(), Stop>;                  // after another window has saved
    pub fn copy(from: &Path, id: Id, to: &Path, when: Ms) -> Result<(OpenRoom, Ms), Stop>;
    pub fn change(&mut self, who: Who, seen: u64, change: Change, when: Ms) -> Result<(), Stop>;
    pub fn refuse(&mut self, devices: &Registry, who: Who, idea: &Idea, step: usize, said: Said, when: Ms) -> Result<Option<String>, Stop>;
    pub fn undo(&mut self, who: Who, when: Ms) -> Result<(), Stop>; // and redo, can_undo, can_redo
}
impl OpenDevices {
    pub fn open(folder: &Path) -> Result<OpenDevices, Stop>;
    pub fn edit<R>(&mut self, when: Ms, change: impl Fn(&mut Registry) -> Result<R, String>) -> Result<R, Stop>; // an error means that nothing changed
}
pub enum Stop { Busy, Changed, Newer(u32), Damaged, Foreign, Nothing, Denied, TooBig, Refused(String), Other(String) } // each with a sentence to show

// ---------------------------------------------------------------- readers of plain JSON
pub mod readers::camera_link { look, seen, abilities }
pub mod readers::obs { cameras, phones, microphones, sources }
```

## 8. How the later parts use this

Each part below adds code beside this library. Where the files need something new, it is one more optional field with one step in `upgrade`, and nothing that is saved today changes its meaning.

**Screens (REAL-06, REAL-07, REAL-33).** The list draws `Registry::list`, the inspector `Row::sheet` and `Room::controls`, and the 3D view the things with `pose`, `point` and their errors. Every click is one `Change`. Dragging a thing works on a copy that is not saved (section 6), and letting go is one `Change`, or one `Several` for five things at once. Automatic, Guided, Professional and Developer decide which of these lines a screen shows. They are not in the room, so nothing is lost when switching.

**Finding cameras and things (REAL-12, REAL-13, REAL-16).** A marker tracker is a measuring program. It hands over places measured with a marker, and the lens as a `Calibration`. While a thing moves, its places stay on a copy that is not saved. A bumped camera is a doubt. What is worked out from picture depth comes in as an estimate, and the type allows nothing else.

**Lights (REAL-17 to REAL-20).** A fixture and its controller are two devices, joined by `through`. `level` and `color_temperature` are ranges, with `set: never` on plain DMX and `set: device` on a Key Light. The provider turns % and K into channels. A light array is a thing with one child for each zone, and `part` names the zone. Rows, columns, emitters and the channel map become one new field on `Thing`. What a light does to a camera is a `Calibration` on that light, true for one camera with locked exposure, with its pictures beside the room. That needs a light that is known again after a restart, so it waits for open question 1. Permission to change lights stays in memory in `lighting.rs`, and no saved file can grant it.

The list of words has no tint, effect, aperture, pan or tilt yet. Each needs one unit and one meaning, so it comes with the tool that sets it. All of them together raise the file version once. An older Studio then says that a newer LogicCut saved the room and offers a copy. The other way, saving unknown words as text, would let a value pass its limit under another name. Until open question 1 is answered, a light in a room names no device. So it has no control, and `judge` asks about its settings.

**The best setup (REAL-21).** The search reads controls, places with their errors, and limits. Every candidate is an `Idea`. It tries a setting only if `enough_for_a_machine` is true, sends it through the provider and reads the `Outcome`. Places are only suggested, because a person moves them. If the measured picture is not better, the search puts the old values back. To add: `judge` compares moves with walls and things that have a place and a size. The list "Not checked" then gets shorter, and only then may a motor act on a yes (REAL-31).

**The director (REAL-22, REAL-23).** The language model chooses the goal and the words. The numbers come from `free`, the search and the room. An idea is shown only if `judge` finds no limit against it, always with what was not checked. The answer goes to `refuse`. *Changed* is a new idea with the person's number. To add: the chat that turns a sentence into a `Said` and asks when it is not clear, a list of what was suggested, and one button that stops every change. That button belongs to the providers, because only they send anything.

**Blocks (REAL-25).** An action names a thing or a role, a word and a value. Before a rule runs, each step goes through `judge` as a program, and Studio names every step that is not a clear yes. A rule can make settings. It can never touch switches, locks or limits, or anything that is locked.

**The timeline and takes (REAL-28, REAL-29).** The movie timeline stays the only one. A light cue or camera change is an entry with our thing id, a word and a value, so a project opened in another room can say what is missing. The take file is a copy of the room at the start, plus later changes with the time on the recording clock. It leaves out what the person said in `because`, unless they want it there.

**New devices (REAL-34).** A provider only hands over data. Names from outside are cut to one short line, impossible values are refused, and a key is kept exactly or not at all.

## 9. How it connects, and in which order

### `camera-link`

As read on December 24, 2026. It is not committed and still changes. Neither crate depends on the other. The app calls both and passes plain JSON between them, so either one can change without the other.

Three small public calls are missing in `server.rs`. `state`, `pc` and `takes` already have what they need. The names are a proposal:

```rust
/// The device rows of the PC page, with `online` and `stage`.
pub fn devices(&self) -> Value { self.state()["devices"].take() }
/// Everything the PC page hears: "state", "paired", "stage".
pub fn changes(&self) -> broadcast::Receiver<String> { self.pc.subscribe() }
/// The full report of every finished test, as in its `report.json`.
pub fn reports(&self) -> Vec<Value> {
    lock(&self.takes).all().into_iter().map(|mut take| take["report"].take()).filter(Value::is_object).collect()
}
```

| Moment | What the app does, inside `OpenDevices::edit` |
|---|---|
| Studio starts, after every "state" or "stage", and when the channel says that messages were missed | `look(camera_link::look(&link.devices(), now)?)`. A phone in the stage `sizes`, `formats`, `recording`, `sending` or `checking` is in use, and so is one in a stage that this reader does not know |
| "paired", with the new pairing id | Take the row with that id, then `arrived("camera-link", camera_link::seen(row)?, now)`. If it returns other ids, ask "New, or one of these?" and answer with `same` or `another`. A question can also come with a look up to 30 seconds later (section 1), so the app shows every open question (`maybe` in each row). The page always offers the other phones too |
| Studio starts, and after a "stage" with `done` | For each of `link.reports()`: `camera_link::abilities(&report)`, find the device by the pairing id that it returns, then `learn(Who::Program, id, rows, now)`. Reading a report twice changes nothing. Without that call the app can read the files: `Results/<date, name and start of the test's number>/report.json` in the data folder of `camera-link` |
| The person puts a phone into the room | Set `device` and `part` of the thing. The part is the camera that the last test names, which is the `part` of its rows. Before the first test it stays empty: no lens shows a control, `judge` asks which lens it is, and a lock counts for the whole phone |
| The person forgets a phone | `forget`, then `link.revoke(key)` for every returned link of `camera-link`. Otherwise the phone comes back at the next look |
| The person removes a phone on the camera page | Nothing. The next look calls it away, and its name and place stay until the person forgets it |
| The phone program does not run | A look that ended with `End::Failed` and the reason, so phones are unknown and not away |

`Link::devices` must not be replaced by turning a whole `pairing::Device` into JSON. That would include the hash of its secret.

What the reader makes of a report:

| In `report.json`, version 1 | Row |
|---|---|
| `measured_in_file` | `recorded_picture`, `recorded_format` and `recorded_sound`, by `file`. If the size changed during the recording, there is no one size to state, and the row for problems says so. If pictures are missing, no rate is stated, because the file then has fewer than the phone made |
| `complete` and `why`, and `damage` in the file | "problems in the recording", by `file`. `yes` is "none found" and `no` is the reason. `unsure`, or no answer at all, is unknown |
| `reported_by_browser.modes` | `picture`, tried, by `frames`. It works if the size matches and at least 90 % of the rate arrived, as in `report.rs`. A rate of 0 means not counted |
| `reported_by_browser.formats`, `.controls` | Tried, by `browser`, without `set`. `offered: false` is unknown, because it can also mean that the browser has no such list |
| `reported_by_browser.camera`, `.storage` | The label becomes `part`. The largest listed size is a choice, by `browser`. The storage is what the browser allows, never free space |

It refuses a report from a newer LogicCut, and one that does not say when it was made. An interrupted test says so in its rows. It read all reports of the fake camera that are stored with the tests, two older and three new ones, and no row is a control.

**A field that goes, or that changes its meaning, needs a new `version` in the report.** On December 24 `missing` went and `complete` came, and the version stayed 1. A reader of the first format would have said "none found" about a recording that lacks 26 seconds. This one repeats what `camera-link` says itself, and says that it does not know when nothing is there.

Still missing in `camera-link` before a phone can have a control: messages that set something (`phone_says` closes the link on a message it does not know, and the PC has to understand them before a phone sends them), raw ranges, battery, and a lens key that lasts.

### `obs-bridge`

It needs no change. The app passes on the JSON that it already makes:

- `device_inventory` goes to `obs::cameras` and `obs::microphones`, and the sources of all scenes go to `obs::sources`. A list whose module did not load is a `failed` look and calls nobody away.
- DroidCam is always `partial`. Studio renews its list only when the person searches, so a phone in it is unknown until then. The answer of `phone_discovery` goes to `obs::phones`, and only that says that a USB phone is here. The Wi-Fi phones come from the sources in the scenes.
- When a take starts, the app calls `recording` with the devices of its feeds, and with an empty list when the take has ended. `find` gives the device for the provider and key of each source. Without this step `judge` answers as if no take were running, because it cannot know.
- `capture.json` names a feed by the source's counter, which means nothing after the project is opened again. So the take file also says which feed number is which device and thing. It is a file of its own, because `Receipt` in `journal.rs` refuses unknown fields.

### The order

1. Done: the crate with its tests, its own `[workspace]` and its own lock file, like the other engine crates. It needs `serde`, `serde_json`, `uuid` and `sha2`, plus `tempfile` for tests.
2. Done: the readers for `camera-link` and the lists, tested on stored and invented examples.
3. In the app, read only. The lists fill the registry, and one list shows it. The root `Cargo.toml` needs `exclude = ["crates/studio-room"]`, or Cargo refuses the second workspace. The three calls above go into `camera-link`, by whoever writes it.
4. The take file with feed numbers and the call of `recording`, together with the recording work.
5. The assistant asks `judge` before it changes a camera, a microphone or a light.
6. Lights, after the person decides what may be saved.

Commands are called `reality_…`. In the code, `room` already means the eight work areas (`appearance.room`, `showRoom`), so no command, setting or style may use that word.

## 10. Decided, open, tested, and what needs real hardware

**Decided.** Everything above that is not listed as open. Expensive to change later, because saved files depend on it: random ids found by a key, meters and axes, one list of words with one unit each, who said it instead of a mark, the five rules, and one strict file for each save.

**Open, for the person.** None of these stops version 1. What happens until then comes first.

1. **May Studio remember a light?** Now it does not, as [Scene lighting](Scene-lighting.md) promises, and REAL-01 stays open for lights. The other ways are to save the serial number and address of every light in this one file, or a button *Remember this light* that does it only for the lights the person chooses. Both change that promise. Both files then go to version 2.
2. **May a connected app see the room at all?** Until this is decided, it may not.
3. One room serves many projects. The other way is a copy in each project.
4. `records` only marks a picture in Separate feeds. The other way is to tick it, which changes the promise that each take starts with nothing selected.
5. The assistant writes a limit down at once and shows it. The other way is to ask first.
6. The word on screen. "Room" is taken inside the app, and "Studio" is its name. The proposal is "My studio".

**Open, for the next developer**

- Whether a webcam and its microphone can be joined without asking.
- 1 cm, 90 %, 200 files, 20 steps and 4 MB are choices, not findings.

**Tested** on December 24, 2026, on this Windows 11 PC with Rust 1.91.1, without any device:

| Check | Result |
|---|---|
| All tests. One of them compares the two examples in section 6 with the stored files, so it needs this document | 198 of 198 pass |
| Clippy with warnings as errors | Nothing found |
| 40,000 random rooms, every answer compared with the hidden true positions | No limit 23,026, ask 13,855, no 3,119. Wrong: 0 |
| 13,910 small steps in 1,500 random rooms, measured again after each step | No wall was passed. In 1,427 rooms the answer stopped the steps |
| 8,000 random ideas answered with "not possible", among them 461 moves after a turn and 3,226 turns. Then other distances, small steps and other turns | Each made exactly one limit, and none got "No limit against it" again |
| 13,928 guesses, notes and doubts of the assistant and of programs in random rooms | None made a yes out of a no or a question, and none shortened "Not checked" |
| 8,000 random rooms, what `tell` says about a limit compared with what `judge` answers | They fit. It named a distance 2,908 times |
| 100,000 random steps of finding, joining, plugging and forgetting devices | Whatever a call allowed could also be saved |
| The 71 tests of the second reviewer, adapted to the changed calls. One control now expects a yes, because a camera that is put back with a measured place is compared again | 70 pass. Before the repairs it was 28. The last one saves every place of a moving marker, which section 6 rules out |
| Rules of the library broken on purpose, one at a time, in a copy | About 20 on earlier versions of this code, all noticed by a test. The whole list has not run on the last version |
| The five stored reports of the fake camera | All read, no control |
| One question to `judge` in a room with 100 things and 100 limits | 0.6 ms |
| `cargo run --example my_studio -- <empty folder>`, twice | The move back through the wall is a no, also after reopening. Free: forward, left, right and down 30 cm, up 20 cm |

What each item asks for, and the test that stands for it:

| Item | Tests | Still open |
|---|---|---|
| REAL-01 | `one_list_for_every_kind`, `each_one_keeps_its_identity`, `an_obs_source_is_a_use_and_never_a_device`, `a_new_kind_of_device_is_only_a_new_provider` | Lights after a restart (open question 1). The list on a screen. Real devices. The item also wants OBS sources in the list with an identity of their own. Here each is a use of its device, and text, pictures and media files stay out |
| REAL-02 | `every_word_of_the_request_has_a_line_from_the_start`, `the_mark_comes_from_who_said_it`, `an_hdmi_camera_shows_a_picture_and_no_focus_slider`, `setting_something_shows_what_came_back` | Real devices. Nothing sends a setting yet, so nothing was read back |
| REAL-03 | `a_whole_studio_comes_back_without_loss`, `undo_goes_step_by_step_and_a_new_change_ends_redo`, `files_of_version_1_open_in_every_later_version` | No later version exists, so the third test only guards the future. A unit test in `files.rs` takes invented old files through every step. No camera, light, director or timeline reads the room yet |
| REAL-04 | `each_switch_alone_and_in_pairs_changes_nothing_else`, `hiding_a_camera_asks_nothing_of_it`, `a_locked_property_is_safe_from_the_assistant_and_from_programs` | A real take. The library only shows that nothing is asked of the camera |
| REAL-05 | `every_place_and_size_says_how_it_is_known`, `an_estimate_never_takes_the_place_of_a_measurement`, `ten_taped_distances_are_compared_at_once` | Ten distances with a tape in the real studio. The ten in the test are invented |
| REAL-22, only the limits | `the_conversation_from_the_request`, `what_is_still_free_is_offered` | The director, its chat and its numbers |
| Damaged files | `every_single_byte_counts`, `a_damaged_file_is_kept_and_the_one_before_is_used`, `a_power_cut_leaves_either_the_change_or_a_word_about_it`, `a_newer_logiccut_is_respected` | A full drive, a network drive and a real power cut. The tests only make the files that one would leave behind |

**Needs real hardware**

| To prove | Needs |
|---|---|
| A device keeps its identity after a restart, an update, another port, a new address and cleared browser data | The iPhone 18 Pro Max, the Galaxy S21 Ultra, the iPad Air 5, a webcam, a capture card, and two webcams of one model |
| Reports are true | The camera test on those three phones and tablets |
| Positions and errors are right | Ten distances with a tape in the real studio |
| Hiding a camera never stops its recording | A real take with two cameras, changing each switch alone and in pairs |
| A light reads back, or honestly does not | A Key Light, and a DMX controller with a fixture |
| Power can be switched | A device with a documented power control |
| The conversation in section 5 | The real studio, with its real wall |

## 11. The first review, point by point

All 15 points are settled, most of them the way the review asks. The second review then found gaps in some of these answers, and section 12 closes them. Where the library does something else, the row says so. The names are tests in `crates/studio-room/tests`.

| # | Point | What changed | Tests |
|---|---|---|---|
| 1 | Every refusal became a lasting limit | The person chooses: not possible, don't want it, or lock. A plain no asks once. One answer makes at most one limit, with their number | `the_conversation_from_the_request`, `a_matter_of_taste_saves_nothing_and_leaves_the_rest_free`, `no_to_one_value_leaves_the_others_free`, `a_number_from_the_person_makes_one_limit_and_never_a_second`, `just_no_asks_once_and_a_lock_locks`, `almost_the_same_idea_is_the_same_idea`, `a_move_nobody_wanted_does_not_come_back_in_other_directions`, `reading_what_another_window_saved_keeps_the_ideas_dropped_today`, `a_refused_idea_never_comes_back` |
| 2 | 1 cm for each step let a motor through | Counted once, from where the thing stood, over all steps. For a height, at the ends of the range | `many_small_steps_do_not_pass_a_wall`, `small_steps_with_a_new_measurement_after_each_do_not_pass_a_wall`, `a_tripod_that_ends_at_160_never_reaches_175`, `step_by_step_with_a_measurement_after_each_never_passes_a_wall`, `never_a_yes_to_what_does_not_fit_and_never_a_no_to_what_surely_fits` |
| 3 | Undo made an old place a fact | It raises "Is it really back there?". A doubt turns a yes into ask and never a no | `undo_does_not_turn_an_old_place_into_a_fact`, `undo_twice_and_redo_once_is_still_in_doubt`, `a_doubt_turns_a_yes_into_a_question_and_never_a_no` |
| 4 | A yes sounded like "it fits" | "No limit against it", with what was not checked. `judge` knows the abilities. No machine may act on a move. `clear` is how far it can still go | `the_answer_covers_what_the_device_can_do`, `the_answer_says_what_nobody_has_compared`, `a_thing_shows_the_controls_of_its_part_and_none_while_it_is_switched_off`, `a_camera_without_its_lens_asks_which_one_it_is` |
| 5 | Free words without units | One list of words, each with one unit. An unknown word is shown and nothing else | `another_word_or_unit_cannot_slip_past_a_limit`, `a_provider_that_forgot_to_convert_is_refused`, `a_word_that_studio_does_not_know_is_shown_and_never_a_control` |
| 6 | Facts and calibrations on the wrong device | One entry has one link and its own facts. A control needs an entry that is connected now. A calibration names device and part. Equal webcams are asked to stay in their ports. Swapped cables still cannot be noticed | `after_pairing_again_the_link_that_is_there_now_counts`, `a_control_needs_a_yes_a_way_to_set_it_and_a_link_that_is_there_now`, `a_calibration_belongs_to_one_device_and_its_settings`, `two_of_one_model_stay_two`, `two_units_with_one_serial_number_are_told_apart_by_their_place` |
| 7 | A capture card joined with its camera | `through` names the box and the input, also for a light on its controller. Devices can be added by hand. The warning needs one provider that sees both. `plugged_into` is gone from the room | `a_camera_behind_a_capture_card_keeps_its_role_when_the_cable_moves`, `joined_entries_warn_only_when_one_provider_sees_both` |
| 8 | A second entry in silence | `arrived` asks when a phone pairs or an address is typed. DroidCam is always partial, its choice is left out, and its Wi-Fi phones come from the scenes. A phone that is known on the cable and turns up on Wi-Fi is one question. `address` changes an address | `a_phone_that_pairs_again_goes_the_whole_way`, `a_phone_that_pairs_again_is_asked_about_at_once`, `a_typed_address_is_asked_about_and_can_change_later`, `a_project_with_another_phone_address_asks_at_once`, `a_phone_on_the_cable_and_on_wifi_is_one_question`, `a_phone_that_is_only_in_a_scene_is_found_there`, `the_lists_of_obs_become_devices_without_the_made_up_ones` |
| 9 | `learn` deleted too much | It replaces only the same part, word and source. Measurements and the person come before paper. Tries are kept one by one | `a_short_test_keeps_the_numbers_of_the_full_one`, `a_dead_zone_stays_dead_until_someone_says_or_measures_otherwise` |
| 10 | A tape that disagrees with the places | `compare` says agrees, differs or cannot tell, and puts the weaker place in doubt. Never an average. A fixed list of points | `a_tape_that_disagrees_with_the_saved_places_is_noticed`, `ten_taped_distances_are_compared_at_once` |
| 11 | A wall that is really a door | `in_the_way` names it, and one answer switches every limit that does | `a_wall_that_is_a_door_is_one_answer` |
| 12 | The way in does not say who asks | Every call that writes takes `who`, and only the person can undo. Two commands in the app, which are not built yet. What this does not stop is said in section 4. Connected apps are open question 2 | `who_may_change_what`, `nobody_can_sign_for_somebody_else`, `who_may_add_and_change_a_limit`, `only_the_person_names_joins_and_forgets` |
| 13 | Lights without a key, and no way to forget | No light is written, and REAL-01 stays open for them. *Remember this light* is offered in open question 1. `forget` removes a device | `the_list_survives_a_restart_and_lights_are_never_written`, `a_forgotten_device_leaves_nothing_behind`, `a_room_never_holds_a_key_or_an_address` |
| 14 | Gaps in saving | The file beside has its final name and is finished or reported. Section 6 lists what is refused, and circles are first. Undo files stay for 20 steps, not without end, or a folder would never stop growing | `a_power_cut_leaves_either_the_change_or_a_word_about_it`, `undo_still_works_after_hundreds_of_other_saves`, `a_room_that_makes_no_sense_is_refused`, `nothing_can_run_in_a_circle` |
| 15 | `within` and the log of ideas | Both are gone. A short cable is a direction with the length that is left. A log comes with the director | `a_short_cable_is_a_direction_with_the_length_that_is_left` |

What the review wanted to keep is kept. Found while building, and not in the review:

- The first list of a program asks nothing.
- Nearly equal ideas count as one idea.
- A limit that was made while the place was in doubt does not trust that place later.
- A value is tested against the lens that is meant. The first version took the range of the whole camera.
- A lock or limit on a setting also holds when the same device is asked under another name in the room (`a_setting_of_a_whole_device_counts_for_everything_that_it_is`).

## 12. The second review, point by point

The second reviewer wrote 71 tests against the library. On the library as it was, 43 of them failed, and all 19 points were confirmed. Points 1 to 18 then got tests of their own, which failed on the old code before the cause was repaired. Point 16 needed a rule and no repair, and point 19 is a decision without a test.

| # | Point | What changed | Tests |
|---|---|---|---|
| 1 | The thing in the way moves | A limit goes along with what it names. What counts is the room between the two, whichever of them moves | `a_bench_that_moves_is_compared_again`, `a_bench_that_went_somewhere_is_a_question`, `what_stands_on_one_cart_goes_together`, `what_carries_a_thing_can_be_in_its_way`, `what_goes_along_with_a_thing_is_never_in_its_way`, `a_guess_about_the_bench_softens_nothing`, `a_lamp_above_it_may_come_down`, `two_things_that_move_in_one_idea_are_not_compared` |
| 2 | One phone as two things | A move or turn of one name asks whether the other comes along. Different stands settle it | `one_phone_that_is_two_things_moves_as_one`, `a_stand_of_its_own_settles_it` |
| 3 | A refused idea with a turn | The wall is saved as the turned camera sees it (`after`), so every distance that way is a no. A refused turn leaves a question about every other turn | `a_refused_move_after_a_turn_never_comes_back`, `a_number_after_a_turn_counts_from_the_turned_camera`, `a_move_after_a_turn_is_judged_as_asked_and_as_done_by_hand`, `a_refused_turn_leaves_a_question`, `the_steps_before_the_refused_one_were_not_refused` |
| 4 | Around a lock on a setting | One list of everything that a setting reaches: the same device, whatever gets its power there, and the value that a mode moves | `the_plug_is_no_way_around_a_lock_on_the_power`, `what_is_switched_off_in_studio_is_not_reached_by_its_other_name`, `an_automatic_exposure_meets_what_was_said_about_the_iso` |
| 5 | Smaller ways | A thing that comes back without a measured place asks, also after undo. Its device as a new thing meets the old limits as questions. Nearly the same value is the same value, and an upright picture too. A refused centimeter is a wall | `a_thing_that_comes_back_without_a_place_asks`, `undo_brings_a_thing_back_with_a_question`, `the_same_device_put_in_again_meets_its_old_limits`, `practically_the_same_value_is_the_same_value`, `a_refused_centimeter_is_a_wall` |
| 6 | Old numbers in `tell` | It prints what is left now, how exactly that is known, or that nobody knows | `a_limit_says_what_is_left_now`, `what_is_left_is_told_no_more_exactly_than_it_is_known`, `a_height_says_what_is_left_under_a_lamp_that_was_moved`, `the_words_about_a_direction_stay_true_when_things_move`, `what_is_told_is_what_is_judged` |
| 7 | A running take | Every setting that reaches a device in use is a question first, `wishes` asks before the power goes, and the working stages of `camera-link` are `in_use`. What Studio records through OBS is told by the app, with one call | `a_running_take_is_asked_about_first`, `a_take_that_studio_records_itself_is_asked_about_too`, `a_camera_behind_a_card_is_in_use_when_the_card_is`, `a_switch_during_a_take_asks_once_and_then_does_it`, `a_phone_that_is_working_is_in_use` |
| 8 | "Not checked" was too short | Only a wall that surely keeps two things apart takes them off the list | `only_a_wall_that_was_compared_leaves_the_list` |
| 9 | Who said it, and when | "The assistant noted", not "You said". Only the person has a tape, and no program makes their number worse. What a person types is no measurement. A document has a name. No date lies ahead of the clock, and a doubt does not go by it | `who_said_it_reaches_the_person`, `a_program_has_no_tape_and_makes_no_number_of_a_person_worse`, `what_somebody_types_is_never_a_measurement`, `a_wrong_clock_does_not_freeze_a_fact`, `a_doubt_does_not_go_by_the_clock`, `a_doubt_goes_away_by_measuring_everything_again` |
| 10 | Identity | A camera leads a joined row. The question about a pairing stays open for 30 seconds. An address says `stay_put`. **A Wi-Fi address that goes to another phone still cannot be noticed** | `a_camera_that_is_joined_to_a_microphone_stays_a_camera`, `an_old_pairing_that_only_seems_to_be_here_is_asked_about`, `an_address_is_no_lasting_identity` |
| 11 | "Try again" after the change had counted | After an error nothing has changed, also when another program holds the new file. A list that cannot be saved at all goes on in memory and says so | `an_error_means_that_nothing_has_changed`, `a_change_that_another_program_holds_up_counts_once`, `a_change_that_another_program_deletes_is_not_called_saved`, `a_list_that_cannot_be_saved_goes_on_in_memory_and_says_so` |
| 12 | A broken list in memory | The same check runs before a change counts, and a camera cannot be joined with its own card | `an_error_means_that_nothing_has_changed` |
| 13 | Undo stuck after a change of kind | The switches follow the kind | `a_camera_that_was_an_object_for_a_while_keeps_its_switches`, `whatever_was_changed_can_be_undone` |
| 14 | Files of another room, and two with one number | `open` asks for the id of the room. Undo goes by the name of the file. Both cases are named in a note | `files_of_another_room_are_left_alone_and_named`, `two_saves_with_one_number_are_named_and_undo_keeps_to_its_own`, `the_later_of_two_saves_with_one_number_is_shown` |
| 15 | A damaged save of another window, and a word like ours | The next save names the damaged file. What this Studio could not read again is not saved | `a_damaged_save_of_another_window_is_named`, `a_word_of_ours_cannot_come_back_as_a_word_of_the_device`, `what_could_not_be_read_again_is_not_saved` |
| 16 | A tracker fills the folder | Places that keep changing stay on a copy until they are still (section 6). The library does not enforce it | `places_that_keep_changing_stay_on_a_copy_until_they_are_still` |
| 17 | A copy forgot dropped ideas, and nothing moved five things at once | Dropped ideas live in the room, so every copy knows them, and `judge` and `free` are asked in one place. `Several` is one save and one step of undo | `a_copy_that_nobody_has_saved_knows_what_was_dropped_today`, `several_changes_are_one_step_or_none_at_all` |
| 18 | No JSON for the camera page | Everything that a screen shows or answers has a JSON form, without keys, ports and addresses | `a_screen_gets_devices_without_keys_ports_and_addresses`, `a_screen_gets_answers_about_the_room`, `an_answer_and_a_change_come_from_a_page`, `every_error_has_a_kind_and_words` |
| 19 | New words for lights need a new file version | Kept on purpose, and section 8 says why. They come together, in one version | None. This is a decision |

**Where the library does something else than the review asked**

- **Point 1.** The review asked for a question as soon as the named thing has moved. Here the limit goes along with it. So after both were measured again, Studio still gives a clear yes or no.
- **Point 3.** After a turn of 20 degrees straight back 30 cm is still a no, because it leads 28 cm toward the same wall. After a quarter turn it is free.
- **Point 7.** The person is asked only about what would end or change the recording. Everyone else is asked about every setting.

**Found on the way, and not in the review**

- A dropped idea came back with a detour, such as 10 cm forward and then 40 cm back (`an_idea_nobody_wanted_does_not_come_back_with_a_detour`).
- A no to a move of 1 cm was a no to everything (`a_no_to_one_centimeter_is_no_no_to_everything`).
- `camera-link` had changed its report without a new version (section 9, `a_recording_that_lacks_something_says_so`).
- After one webcam was known alone, two with its serial number at new places could become one link. From then on every look of that program was refused (`one_of_two_units_with_one_serial_number_is_never_taken_for_the_other`). Random sequences of finding, joining, plugging and forgetting found this and the next one (`what_a_call_allows_can_always_be_saved`).
- A joined device with two cables could close a circle, and then a *forget* was refused (`every_cable_of_a_joined_device_counts`).
- A wall that only the assistant had written down took the thing off the "Not checked" list (`only_a_wall_that_was_compared_leaves_the_list`). Random rooms, changed by everybody at random, found this and the next two.
- The assistant could end a doubt with a guess that fits the tape, or with the same guess without an error (`only_the_person_or_a_measurement_ends_a_doubt`).
- When a camera was in doubt, turning a lamp asked whether the camera still stands where it was (`a_doubt_about_one_thing_is_no_question_about_another`).
- "Cannot go back any more" was said as certain when the place was only known to within 20 cm (`what_is_left_is_told_no_more_exactly_than_it_is_known`). Comparing the words with the answers found this.
- "The wall is 40 cm behind it" left a refused move of 30 cm free at once, although the question why was still open (`a_reason_that_leaves_room_drops_the_idea_for_today_as_well`). Strange JSON in the place of every field found this and the next one.
- A room with a limit on a thing that is not in it passed the check, and the next question stopped the program. No Studio writes such a file (`a_limit_belongs_to_a_thing_that_is_there_or_waits_for_one`).
- After a no to the second of two steps back, the first one was dropped as well (`the_steps_before_the_one_that_nobody_wanted_are_not_dropped`).
- When Studio knew only roughly where a camera points, a move that nobody wanted was remembered too short, so 20 cm the same way was still a no after a no to 30 cm (`a_move_nobody_wanted_does_not_come_back_in_other_directions`). Reading the code once more found this and the next one.
- A file with the highest number there is, or a room with such a count, stopped the window at the next change (`a_file_with_the_highest_number_stops_the_saving_and_not_the_window`, `content_that_no_studio_wrote_is_not_taken_in`). Studio never gets that far by itself.
