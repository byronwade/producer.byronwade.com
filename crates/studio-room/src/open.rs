//! The only way into the files. A room changes through `change`, `undo` and `redo`, and each asks who is calling.
//! That stops mistakes of the assistant. It does not stop foreign code inside the app.
use crate::{
    files::{Document, Saved, Stop, Store},
    person_only, Change, Id, Idea, Ms, Registry, Room, Said, Who,
};
use serde_json::Value as Json;
use std::path::Path;

impl Document for Room {
    const FORMAT: &'static str = "producer-room";
    const VERSION: u32 = 1;
    fn upgrade(from: u32, _old: Json) -> Result<Json, String> {
        Err(format!("Nobody knows how to read version {from} of a room."))
    }
    fn check(&self) -> Result<(), String> {
        self.check_all()
    }
}

impl Document for Registry {
    const FORMAT: &'static str = "producer-devices";
    const VERSION: u32 = 1;
    fn upgrade(from: u32, _old: Json) -> Result<Json, String> {
        Err(format!("Nobody knows how to read version {from} of the device list."))
    }
    fn check(&self) -> Result<(), String> {
        self.check_all()
    }
}

/// One saved room, open in this window.
pub struct OpenRoom {
    store: Store<Room>,
}

impl OpenRoom {
    /// Save a new room in an empty folder.
    pub fn create(folder: &Path, room: Room, when: Ms) -> Result<OpenRoom, Stop> {
        let mut store = match Store::open(folder, Some(room.id())) {
            Ok(store) if store.now().is_none() => store,
            Ok(_) | Err(Stop::Damaged | Stop::Foreign | Stop::Newer(_)) => return Err(Stop::Refused("Something is saved in this folder already.".into())),
            Err(stop) => return Err(stop),
        };
        store.save(room, (None, None), when)?;
        Ok(OpenRoom { store })
    }

    /// `id` says which room the caller expects. The app has it from the name of the folder.
    pub fn open(folder: &Path, id: Id) -> Result<OpenRoom, Stop> {
        let store = Store::open(folder, Some(id))?;
        if store.now().is_none() {
            return Err(Stop::Nothing);
        }
        Ok(OpenRoom { store })
    }

    /// The newest save that this Studio understands, as a new room in another folder. For a room that a newer
    /// Producer has written to. Also returns when that save was made: later limits are missing.
    pub fn copy(from: &Path, id: Id, to: &Path, when: Ms) -> Result<(OpenRoom, Ms), Stop> {
        let last = Store::<Room>::newest_understood(from, Some(id))?;
        Ok((OpenRoom::create(to, last.body.as_another(), when)?, last.saved))
    }

    fn saved(&self) -> &Saved<Room> {
        self.store.now().expect("an open room was saved at least once")
    }

    pub fn room(&self) -> &Room {
        &self.saved().body
    }

    pub fn notes(&self) -> &[String] {
        &self.store.notes
    }

    /// Read what another window has saved. The ideas that were dropped today stay dropped.
    pub fn reload(&mut self) -> Result<(), Stop> {
        let mut fresh = OpenRoom::open(self.store.folder(), self.room().id())?;
        fresh.store.remember(fresh.room().with_memory_of(self.room()));
        *self = fresh;
        Ok(())
    }

    /// `seen` is the count that the caller was looking at.
    pub fn change(&mut self, who: Who, seen: u64, change: Change, when: Ms) -> Result<(), Stop> {
        if seen != self.room().count() {
            return Err(Stop::Changed);
        }
        let next = self.room().change(who, seen, change, when).map_err(Stop::Refused)?;
        self.keep(next, when)
    }

    /// Only a change to the layout is a step of undo. Switches, locks, limits and doubts are not.
    fn keep(&mut self, next: Room, when: Ms) -> Result<(), Stop> {
        let now = self.saved();
        if next == now.body {
            self.store.remember(next);
            return Ok(());
        }
        let steps = if next.same_layout(&now.body) { (now.undo.clone(), now.redo.clone()) } else { (self.store.file(), None) };
        self.store.save(next, steps, when)
    }

    pub fn can_undo(&self) -> bool {
        self.target(&self.saved().undo).is_ok()
    }

    pub fn can_redo(&self) -> bool {
        self.target(&self.saved().redo).is_ok()
    }

    fn target(&self, file: &Option<String>) -> Result<Saved<Room>, Stop> {
        let file = file.as_ref().ok_or(Stop::Refused("There is nothing to go to.".into()))?;
        self.store.read(file).map_err(|stop| match stop {
            Stop::Damaged | Stop::Foreign | Stop::Nothing => Stop::Refused("The save that this needs is damaged or gone.".into()),
            other => other,
        })
    }

    /// Takes the layout back in the file. It never moves anything, so what it takes back is marked as in doubt.
    pub fn undo(&mut self, who: Who, when: Ms) -> Result<(), Stop> {
        person_only(who, "undo a change to the room").map_err(Stop::Refused)?;
        let to = self.target(&self.saved().undo)?;
        let next = self.room().with_layout(&to.body, false, when);
        self.store.save(next, (to.undo, self.store.file()), when)
    }

    pub fn redo(&mut self, who: Who, when: Ms) -> Result<(), Stop> {
        person_only(who, "redo a change to the room").map_err(Stop::Refused)?;
        let to = self.target(&self.saved().redo)?;
        let next = self.room().with_layout(&to.body, true, when);
        self.store.save(next, (to.undo, to.redo), when)
    }

    /// Take in the person's answer to an idea. Returns a question to ask once, if there is one.
    pub fn refuse(&mut self, devices: &Registry, who: Who, idea: &Idea, step: usize, said: Said, when: Ms) -> Result<Option<String>, Stop> {
        let settled = self.room().refuse(devices, idea, step, &said).map_err(Stop::Refused)?;
        self.change(who, self.room().count(), Change::Several { changes: settled.changes }, when)?;
        Ok(settled.ask)
    }
}

/// The device list, open in this window. It has no id, so a list from another PC cannot be noticed.
pub struct OpenDevices {
    registry: Registry,
    /// None: the files are damaged, from a newer Producer or something else, so nothing is saved.
    store: Option<Store<Registry>>,
    notes: Vec<String>,
}

const IN_MEMORY: &str = "Until that is solved, Studio keeps new devices and changes to them only in memory.";

impl OpenDevices {
    /// Cameras must work whatever happened to this file, so a damaged or newer one is only a note.
    pub fn open(folder: &Path) -> Result<OpenDevices, Stop> {
        let stop = match Store::open(folder, None) {
            Ok(mut store) => {
                let registry = store.now().map(|s: &Saved<Registry>| s.body.clone()).unwrap_or_default();
                return Ok(OpenDevices { registry, notes: std::mem::take(&mut store.notes), store: Some(store) });
            }
            Err(stop @ (Stop::Newer(_) | Stop::Damaged | Stop::Foreign)) => stop,
            Err(stop) => return Err(stop),
        };
        let registry = Store::newest_understood(folder, None).map(|s: Saved<Registry>| s.body).unwrap_or_default();
        Ok(OpenDevices { registry, store: None, notes: vec![format!("{stop} {IN_MEMORY}")] })
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// Change the list, and save it if something that is saved has changed. If another window has saved in the
    /// meantime, the change is made again on top of that. After an error nothing has changed, so it can simply be
    /// tried again.
    pub fn edit<R>(&mut self, when: Ms, change: impl Fn(&mut Registry) -> Result<R, String>) -> Result<R, Stop> {
        for _ in 0..2 {
            let mut next = self.registry.clone();
            let result = change(&mut next).map_err(Stop::Refused)?;
            match self.keep(next, when) {
                Err(Stop::Changed | Stop::Newer(_)) => self.catch_up()?,
                kept => return kept.map(|()| result),
            }
        }
        Err(Stop::Changed)
    }

    fn unsaved(&self, list: &Registry) -> bool {
        let empty = Registry::default();
        self.store.as_ref().is_some_and(|s| !s.now().map_or(&empty, |n| &n.body).same_file(list))
    }

    /// All or nothing. Only when it cannot be saved at all, as on a full drive, it goes on in memory with a note,
    /// because cameras must work all the same. The next change tries to save it again.
    fn keep(&mut self, next: Registry, when: Ms) -> Result<(), Stop> {
        next.check_all().map_err(Stop::Refused)?;
        if self.unsaved(&next) {
            let Some(store) = &mut self.store else { return Ok(()) };
            match store.save(next.clone(), (None, None), when) {
                Ok(()) => {
                    self.notes.retain(|note| !note.ends_with(IN_MEMORY));
                    self.notes.append(&mut store.notes);
                }
                Err(stop @ (Stop::Busy | Stop::Changed | Stop::Newer(_) | Stop::Refused(_))) => return Err(stop),
                Err(stop) => {
                    let note = format!("{stop} {IN_MEMORY}");
                    if !self.notes.contains(&note) {
                        self.notes.push(note);
                    }
                }
            }
        }
        self.registry = next;
        Ok(())
    }

    /// Take over what another window has saved.
    fn catch_up(&mut self) -> Result<(), Stop> {
        let Some(store) = &self.store else { return Ok(()) };
        let fresh = OpenDevices::open(store.folder())?;
        if self.unsaved(&self.registry) {
            self.notes.push("Another window changed the list of devices first. An earlier change in this window was not saved.".into());
        }
        self.registry = fresh.registry.with_memory_of(&self.registry);
        self.store = fresh.store;
        self.notes.extend(fresh.notes);
        Ok(())
    }
}
