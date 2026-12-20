//! The unit tests of `midi_in` (a file of its own: the lock check of `tests/no_alloc.rs` skips
//! `tests.rs`, and the fake back end here uses a `Mutex`).

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;

/// A fake platform: the test sets the ports, and each open port's feed is kept so that the
/// test can deliver messages.
#[derive(Clone, Default)]
struct Fake(Arc<Mutex<FakeState>>);

#[derive(Default)]
struct FakeState {
    ports: Vec<Port>,
    refuse: BTreeSet<String>,
    feeds: Vec<(String, Arc<Mutex<Option<Feed>>>)>,
    connects: usize,
}

/// Closes its feed when dropped.
struct FakeConn(Arc<Mutex<Option<Feed>>>);

impl Drop for FakeConn {
    fn drop(&mut self) {
        *self.0.lock().unwrap() = None;
    }
}

impl Backend for Fake {
    fn ports(&mut self) -> Result<Vec<Port>, String> {
        Ok(self.0.lock().unwrap().ports.clone())
    }

    fn connect(&mut self, port: &Port, feed: Feed) -> Result<Connection, String> {
        let mut s = self.0.lock().unwrap();
        s.connects += 1;
        if s.refuse.contains(&port.name) {
            return Err("refused".into());
        }
        let slot = Arc::new(Mutex::new(Some(feed)));
        s.feeds.push((port.id.clone(), slot.clone()));
        Ok(Box::new(FakeConn(slot)))
    }
}

impl Fake {
    fn set_ports(&self, names: &[&str]) {
        self.0.lock().unwrap().ports = names
            .iter()
            .map(|n| Port {
                id: format!("id-{n}"),
                name: n.to_string(),
            })
            .collect();
    }

    /// Delivers `bytes` on the open port `name`; false when it is not open.
    fn send(&self, name: &str, bytes: &[u8]) -> bool {
        let s = self.0.lock().unwrap();
        for (id, slot) in &s.feeds {
            if *id == format!("id-{name}")
                && let Some(f) = slot.lock().unwrap().as_mut()
            {
                f.message(bytes);
                return true;
            }
        }
        false
    }
}

fn drained(m: &mut MidiIn) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    m.drain(&mut out);
    out.iter().map(|p| p.bytes().to_vec()).collect()
}

#[test]
fn any_opens_every_input_and_those_connected_later() {
    let fake = Fake::default();
    fake.set_ports(&["Keys", "Pads"]);
    let (mut m, ev) = MidiIn::new(Box::new(fake.clone()), Device::Any, None);
    assert!(ev.is_empty());
    assert_eq!(m.open_names(), ["Keys", "Pads"]);
    assert!(fake.send("Keys", &[0x90, 60, 100]));
    assert!(fake.send("Pads", &[0xB0, 7, 1]));
    assert_eq!(drained(&mut m), [vec![0x90, 60, 100], vec![0xB0, 7, 1]]);
    // a new input is opened at the next scan, not before
    fake.set_ports(&["Keys", "Pads", "Later"]);
    let t = m.last_scan.unwrap();
    assert!(m.poll(t + Duration::from_millis(500)).is_empty());
    assert_eq!(m.open_names().len(), 2);
    assert!(m.poll(t + SCAN).is_empty());
    assert_eq!(m.open_names(), ["Keys", "Pads", "Later"]);
    // a gone one is closed, with no warning
    fake.set_ports(&["Later"]);
    assert!(m.scan(Instant::now()).is_empty());
    assert_eq!(m.open_names(), ["Later"]);
    assert!(!fake.send("Keys", &[0x90, 1, 1]));
}

#[test]
fn off_opens_nothing_and_a_named_device_only_itself() {
    let fake = Fake::default();
    fake.set_ports(&["Keys", "Pads"]);
    let (mut m, _) = MidiIn::new(Box::new(fake.clone()), Device::Off, None);
    assert!(m.open_names().is_empty());
    assert!(!fake.send("Keys", &[0x90, 1, 1]));
    assert!(m.choose(Device::Named("Pads".into())).is_empty());
    assert_eq!(m.open_names(), ["Pads"]);
    assert!(!fake.send("Keys", &[0x90, 1, 1]));
    assert!(fake.send("Pads", &[0x90, 2, 1]));
    assert_eq!(drained(&mut m), [vec![0x90, 2, 1]]);
    // back to off: closed
    m.choose(Device::Off);
    assert!(m.open_names().is_empty());
    assert!(!fake.send("Pads", &[0x90, 2, 1]));
    assert_eq!(m.device(), &Device::Off);
}

#[test]
fn a_named_device_that_disappears_switches_to_any() {
    let fake = Fake::default();
    fake.set_ports(&["Keys", "Pads"]);
    let (mut m, _) = MidiIn::new(Box::new(fake.clone()), Device::Named("Keys".into()), None);
    assert_eq!(m.open_names(), ["Keys"]);
    fake.set_ports(&["Pads"]);
    let ev = m.scan(Instant::now());
    assert_eq!(
        ev,
        [Event::Switched(
            Device::Any,
            "MIDI input: Keys is not available; listening to any input".into()
        )]
    );
    assert_eq!(m.device(), &Device::Any);
    assert_eq!(m.open_names(), ["Pads"]);
    // at the start too
    let (m, ev) = MidiIn::new(Box::new(fake.clone()), Device::Named("Gone".into()), None);
    assert!(matches!(&ev[..], [Event::Switched(Device::Any, _)]));
    assert_eq!(m.open_names(), ["Pads"]);
}

#[test]
fn an_input_that_cannot_be_opened_warns_once() {
    let fake = Fake::default();
    fake.set_ports(&["Keys", "Busy"]);
    fake.0.lock().unwrap().refuse.insert("Busy".into());
    let (mut m, ev) = MidiIn::new(Box::new(fake.clone()), Device::Any, None);
    assert_eq!(
        ev,
        [Event::Warning(
            "MIDI input: Busy cannot be opened: refused".into()
        )]
    );
    assert_eq!(m.open_names(), ["Keys"]);
    // not tried again while it stays listed
    let n = fake.0.lock().unwrap().connects;
    assert!(m.scan(Instant::now()).is_empty());
    assert_eq!(fake.0.lock().unwrap().connects, n);
    // unplugged and plugged again: tried again
    fake.set_ports(&["Keys"]);
    m.scan(Instant::now());
    fake.set_ports(&["Keys", "Busy"]);
    fake.0.lock().unwrap().refuse.clear();
    assert!(m.scan(Instant::now()).is_empty());
    assert_eq!(m.open_names(), ["Keys", "Busy"]);
}

#[test]
fn a_long_message_counts_but_carries_no_bytes_and_a_full_ring_drops() {
    let fake = Fake::default();
    fake.set_ports(&["Keys"]);
    let wakes = Arc::new(AtomicU64::new(0));
    let w = wakes.clone();
    let wake: Wake = Arc::new(move || {
        w.fetch_add(1, Ordering::Relaxed);
    });
    let (mut m, _) = MidiIn::new(Box::new(fake.clone()), Device::Any, Some(wake));
    fake.send("Keys", &[0xF0, 1, 2, 3, 0xF7]);
    let mut out = Vec::new();
    m.drain(&mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].len, 0);
    assert_eq!(wakes.load(Ordering::Relaxed), 1);
    // clock bytes wake at most once a REALTIME_WAKE
    for _ in 0..10 {
        fake.send("Keys", &[0xF8]);
    }
    assert_eq!(wakes.load(Ordering::Relaxed), 2);
    for _ in 0..RING + 5 {
        fake.send("Keys", &[0x90, 1, 1]);
    }
    out.clear();
    m.drain(&mut out);
    assert_eq!(out.len(), RING);
}

#[test]
fn the_led_is_lit_for_300_ms() {
    let t = Instant::now();
    let ms = Duration::from_millis;
    assert!(!led_lit(None, t));
    assert!(led_lit(Some(t), t));
    assert!(led_lit(Some(t), t + ms(299)));
    assert!(!led_lit(Some(t), t + ms(300)));
}
