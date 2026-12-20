//! MIDI input ports of the standalone app (task-373): which inputs are open, and the messages
//! they deliver, for the Standard Mapping layer ([`crate::midi`]).
//!
//! # The choice
//!
//! [`Device`]: [`Device::Any`] listens to every input, also to one connected later;
//! [`Device::Off`] to none (the original's Remote MIDI Control off); [`Device::Named`] to the
//! input of that name. [`MidiIn::poll`] lists the inputs again once a [`SCAN`] period: with
//! Any it opens the new ones and closes the gone ones; a named input that is gone switches the
//! choice to Any ([`Event::Switched`], with a warning), as an input that cannot be opened gives
//! a warning ([`Event::Warning`]). Nothing here panics or blocks on a device.
//!
//! # Threads
//!
//! The ports are a [`Backend`] (midir's in the app, [`midir_backend`]; a fake in the tests).
//! Each open input calls its [`Feed`] on the driver's thread: the message goes into a
//! lock-free ring of its own ([`RING`] messages, `rtrb`), dropped when the ring is full, and the
//! owner's wake function is called (the app: a repaint). The UI thread drains the rings
//! ([`MidiIn::drain`]) and sends what the mapping makes of them through the player's command
//! queue, as the panel's own changes. Nothing of this runs on the audio thread, which only sees
//! the commands.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How often the inputs are listed again: a new input with Any, a gone one.
pub const SCAN: Duration = Duration::from_secs(1);
/// The messages each open input's ring holds until the UI thread drains it.
pub const RING: usize = 1024;
/// The least time between two wakes for system real-time bytes (MIDI clock comes 24 times a
/// beat): the next frame takes them anyway.
pub const REALTIME_WAKE: Duration = Duration::from_millis(50);

/// The input the user chose (Options > MIDI Input..., docs/ui_spec.md section 18).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Device {
    /// Every input, also those connected later (the default).
    #[default]
    Any,
    /// No input: MIDI is off.
    Off,
    /// The input of this name.
    Named(String),
}

/// One input the backend lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    /// The backend's identifier of the port (unique while it exists).
    pub id: String,
    /// The name the user sees and the choice keeps.
    pub name: String,
}

/// A message an input delivered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Packet {
    /// When the driver's callback ran.
    pub at: Instant,
    /// The message's bytes, `len` of them; a longer message (system exclusive) has `len` 0:
    /// it still counts as input (the MIDI LED), it maps to nothing.
    pub bytes: [u8; 3],
    pub len: u8,
}

impl Packet {
    /// The message's bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.len as usize]
    }
}

/// What the owner is told.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A problem for the status line: an input that cannot be opened, MIDI that cannot start.
    Warning(String),
    /// The choice changed by itself (a named input is gone: Any) and should be saved; the
    /// warning says why.
    Switched(Device, String),
}

/// The wake function an input calls after each message it queued.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// The sending end an open input calls on the driver's thread. It never blocks.
pub struct Feed {
    tx: rtrb::Producer<Packet>,
    wake: Option<Wake>,
    /// The time of the last real-time wake, in microseconds since `epoch`.
    last_rt_wake: u64,
    epoch: Instant,
}

impl Feed {
    /// Queues one message (the driver delivers whole messages) and wakes the owner. A full ring
    /// drops it.
    pub fn message(&mut self, bytes: &[u8]) {
        let at = Instant::now();
        let mut p = Packet {
            at,
            bytes: [0; 3],
            len: 0,
        };
        if bytes.len() <= 3 {
            p.bytes[..bytes.len()].copy_from_slice(bytes);
            p.len = bytes.len() as u8;
        }
        let _ = self.tx.push(p);
        let realtime = bytes.len() == 1 && bytes[0] >= 0xF8;
        if realtime {
            let now = at.saturating_duration_since(self.epoch).as_micros() as u64;
            let last = self.last_rt_wake;
            if last != 0 && now.saturating_sub(last) < REALTIME_WAKE.as_micros() as u64 {
                return;
            }
            self.last_rt_wake = now.max(1);
        }
        if let Some(w) = &self.wake {
            w();
        }
    }
}

/// An open input; dropping it closes the input.
pub type Connection = Box<dyn Send>;

/// The ports of a platform (or of a test).
pub trait Backend: Send {
    /// The inputs there are now.
    fn ports(&mut self) -> Result<Vec<Port>, String>;
    /// Opens `port`: each message it delivers goes to `feed` ([`Feed::message`]).
    fn connect(&mut self, port: &Port, feed: Feed) -> Result<Connection, String>;
}

struct Open {
    port: Port,
    rx: rtrb::Consumer<Packet>,
    _conn: Connection,
}

/// The open inputs of a [`Device`] choice.
pub struct MidiIn {
    backend: Box<dyn Backend>,
    device: Device,
    open: Vec<Open>,
    /// The inputs as last listed.
    ports: Vec<Port>,
    /// The ports that failed to open, by id: not tried again while they stay listed.
    failed: BTreeSet<String>,
    /// The last listing's error, so that it is told once.
    list_error: Option<String>,
    last_scan: Option<Instant>,
    wake: Option<Wake>,
    epoch: Instant,
}

impl MidiIn {
    /// The inputs of `device` opened on `backend`; `wake` is called after each message.
    pub fn new(
        backend: Box<dyn Backend>,
        device: Device,
        wake: Option<Wake>,
    ) -> (Self, Vec<Event>) {
        let mut m = MidiIn {
            backend,
            device,
            open: Vec::new(),
            ports: Vec::new(),
            failed: BTreeSet::new(),
            list_error: None,
            last_scan: None,
            wake,
            epoch: Instant::now(),
        };
        let events = m.scan(Instant::now());
        (m, events)
    }

    /// The choice now (it can change by itself: [`Event::Switched`]).
    pub fn device(&self) -> &Device {
        &self.device
    }

    /// The inputs as last listed.
    pub fn ports(&self) -> &[Port] {
        &self.ports
    }

    /// The names of the open inputs.
    pub fn open_names(&self) -> Vec<&str> {
        self.open_iter().collect()
    }

    /// The names of the open inputs, without a list (a per-frame comparison).
    pub fn open_iter(&self) -> impl Iterator<Item = &str> {
        self.open.iter().map(|o| o.port.name.as_str())
    }

    /// The time the timestamps of [`MidiIn::time_of`] count from.
    pub fn epoch(&self) -> Instant {
        self.epoch
    }

    /// A packet's time in microseconds since [`MidiIn::epoch`], the time the mapping gets.
    pub fn time_of(&self, p: &Packet) -> u64 {
        p.at.saturating_duration_since(self.epoch).as_micros() as u64
    }

    /// Lists the inputs without opening or closing any (the window, while MIDI is off).
    pub fn list(&mut self) -> Result<Vec<Port>, String> {
        self.backend.ports()
    }

    /// Changes the choice: the inputs it names are opened at once, the others closed.
    pub fn choose(&mut self, device: Device) -> Vec<Event> {
        if device != self.device {
            self.device = device;
            // a new choice tries again what failed before
            self.failed.clear();
        }
        self.scan(Instant::now())
    }

    /// Lists the inputs again when [`SCAN`] has passed since the last listing.
    pub fn poll(&mut self, now: Instant) -> Vec<Event> {
        match self.last_scan {
            Some(t) if now.saturating_duration_since(t) < SCAN => Vec::new(),
            _ => self.scan(now),
        }
    }

    /// Lists the inputs and opens and closes them to match the choice.
    pub fn scan(&mut self, now: Instant) -> Vec<Event> {
        self.last_scan = Some(now);
        let mut events = Vec::new();
        if self.device == Device::Off {
            self.open.clear();
            // nothing is listed while MIDI is off; the window lists on its own
            return events;
        }
        match self.backend.ports() {
            Ok(p) => {
                self.ports = p;
                self.list_error = None;
            }
            Err(e) => {
                if self.list_error.as_ref() != Some(&e) {
                    events.push(Event::Warning(format!(
                        "MIDI input: the inputs cannot be listed: {e}"
                    )));
                    self.list_error = Some(e);
                }
                return events;
            }
        }
        let listed = |id: &str, ports: &[Port]| ports.iter().any(|p| p.id == id);
        self.failed.retain(|id| listed(id, &self.ports));
        if let Device::Named(name) = &self.device
            && !self.ports.iter().any(|p| p.name == *name)
        {
            let why = format!("MIDI input: {name} is not available; listening to any input");
            self.device = Device::Any;
            self.failed.clear();
            events.push(Event::Switched(Device::Any, why));
        }
        // close what is gone or not chosen
        let device = self.device.clone();
        let ports = self.ports.clone();
        self.open.retain(|o| {
            listed(&o.port.id, &ports)
                && match &device {
                    Device::Any => true,
                    Device::Off => false,
                    Device::Named(n) => o.port.name == *n,
                }
        });
        // open what is chosen and not open yet
        let wanted: Vec<Port> = match &device {
            Device::Any => ports,
            Device::Off => Vec::new(),
            // the first of that name
            Device::Named(n) => ports.into_iter().filter(|p| p.name == *n).take(1).collect(),
        };
        for p in wanted {
            if self.open.iter().any(|o| o.port.id == p.id) || self.failed.contains(&p.id) {
                continue;
            }
            let (tx, rx) = rtrb::RingBuffer::new(RING);
            let feed = Feed {
                tx,
                wake: self.wake.clone(),
                last_rt_wake: 0,
                epoch: self.epoch,
            };
            match self.backend.connect(&p, feed) {
                Ok(conn) => self.open.push(Open {
                    port: p,
                    rx,
                    _conn: conn,
                }),
                Err(e) => {
                    events.push(Event::Warning(format!(
                        "MIDI input: {} cannot be opened: {e}",
                        p.name
                    )));
                    self.failed.insert(p.id);
                }
            }
        }
        events
    }

    /// Appends every queued message of the open inputs to `out`, oldest first per input.
    pub fn drain(&mut self, out: &mut Vec<Packet>) {
        for o in &mut self.open {
            while let Ok(p) = o.rx.pop() {
                out.push(p);
            }
        }
    }
}

/// The MIDI LED's time (task-373, docs/midi.md section 6): the original lights it while
/// `now > last && now < last + 300` in milliseconds of `timeGetTime` (`sub_4091FE`), `last`
/// the time of the last message the port delivered (`sub_4091E5`, from the input callback
/// `sub_408FD4` before any test).
pub const LED_TIME: Duration = Duration::from_millis(300);

/// Whether the MIDI LED is lit at `now` after a message at `last`.
pub fn led_lit(last: Option<Instant>, now: Instant) -> bool {
    last.is_some_and(|t| now >= t && now.saturating_duration_since(t) < LED_TIME)
}

#[cfg(not(any(target_arch = "wasm32", target_os = "ios")))]
pub mod midir_backend {
    //! The platform's MIDI inputs through midir (CoreMIDI, WinMM, ALSA).

    use super::{Backend, Connection, Feed, Port};

    /// The client name the system shows.
    pub const CLIENT: &str = "OpenRB-338";

    /// midir's inputs: one client lists them, each connection has its own client (midir's
    /// connect takes the client).
    pub struct Midir {
        list: midir::MidiInput,
    }

    impl Midir {
        pub fn new() -> Result<Self, String> {
            let list = midir::MidiInput::new(CLIENT).map_err(|e| e.to_string())?;
            Ok(Midir { list })
        }
    }

    impl Backend for Midir {
        fn ports(&mut self) -> Result<Vec<Port>, String> {
            let mut out = Vec::new();
            for p in self.list.ports() {
                // a port gone between the listing and the name is left out
                if let Ok(name) = self.list.port_name(&p) {
                    out.push(Port { id: p.id(), name });
                }
            }
            Ok(out)
        }

        fn connect(&mut self, port: &Port, mut feed: Feed) -> Result<Connection, String> {
            let input = midir::MidiInput::new(CLIENT).map_err(|e| e.to_string())?;
            let p = input
                .find_port_by_id(&port.id)
                .ok_or_else(|| "the input is gone".to_string())?;
            let conn = input
                .connect(
                    &p,
                    "OpenRB-338 input",
                    move |_, bytes, _| feed.message(bytes),
                    (),
                )
                .map_err(|e| e.kind().to_string())?;
            Ok(Box::new(conn))
        }
    }
}

#[cfg(test)]
mod tests;
