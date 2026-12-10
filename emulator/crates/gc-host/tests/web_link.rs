//! The emulated Web Link PC against the real Tiger Web Link cartridge.
//! Skipped when the BIOS or the cartridge is not in the ROM directory.

#[path = "../../gc-core/tests/common/roms.rs"]
mod roms;

use gc_host::link::web_link::{Command, Outcome, RECORD_SIZE, Record, WebLinkPc};
use gc_core::{Cart, StopReason, System};

const CART: &str = "Tiger Web Link (1997) (71-747).tgc";
/// The BIOS high-score table, where the cart's records live.
const TABLE: usize = 0xFC60 - 0xE000;

/// Power-on, launch Web Link from the BIOS menu and press Start, as the
/// `web-link-linking` fixture does; `None` when the ROMs are missing.
fn system_on_linking_screen() -> Option<System> {
    let mut system = system_with_web_link()?;
    launch_to_linking(&mut system, false);
    Some(system)
}

fn system_with_web_link() -> Option<System> {
    let bios = roms::known_bios()?;
    let path = roms::rom_dir().join(CART);
    let Ok(cart) = Cart::load(&path) else {
        roms::skip(&format!("missing {}", path.display()));
        return None;
    };
    let mut system = System::new(bios);
    system.insert_cart(0, cart);
    Some(system)
}

/// From power-on: tap the cartridge icon and press Start. A `warm` boot
/// (battery RAM signed) first shows "DATA FOUND.. PRESS A TO KEEP", answered
/// with A, which delays the rest by 100 frames.
fn launch_to_linking(system: &mut System, warm: bool) {
    let delay = if warm { 100 } else { 0 };
    for frame in 0..1900 + delay {
        let input = &mut system.bus_mut().input_mut();
        input.stylus = None;
        if (1200 + delay..1260 + delay).contains(&frame) {
            input.set_stylus_pixel(30, 40);
        }
        let pressed = |at: u64| (at..at + 5).contains(&frame);
        input.buttons = if (warm && pressed(100)) || pressed(1700 + delay) {
            gc_core::button::A
        } else {
            0
        };
        assert_eq!(system.run_frame(), StopReason::Done);
    }
}

fn record(id: u16, name: &[u8], fill: u8) -> Record {
    let mut bytes = [fill; RECORD_SIZE];
    bytes[..2].copy_from_slice(&id.to_be_bytes());
    bytes[2] = 0;
    bytes[3..3 + name.len()].copy_from_slice(name);
    bytes[3 + name.len()] = 0x01;
    Record(bytes)
}

/// Runs frames until the PC has nothing left to do.
fn exchange(system: &mut System, pc: &mut WebLinkPc) -> Vec<Outcome> {
    let mut outcomes = Vec::new();
    for _ in 0..1200 {
        assert_eq!(system.run_frame(), StopReason::Done);
        outcomes.extend(pc.exchange(system.link_mut()));
        if !pc.busy() {
            return outcomes;
        }
    }
    panic!("the exchange did not finish: {outcomes:?}");
}

#[test]
fn web_link_pc_lists_fetches_overwrites_and_messages() {
    let Some(mut system) = system_on_linking_screen() else {
        return;
    };
    let sonic = record(0x1234, b"SONIC JAM", 0x55);
    let slot = TABLE + 2 * RECORD_SIZE;
    system.bus_mut().ext_ram_mut()[slot..slot + RECORD_SIZE].copy_from_slice(&sonic.0);

    let mut pc = WebLinkPc::default();
    // No hello queued: the PC establishes the link itself.
    pc.queue(Command::List).unwrap();
    pc.queue(Command::Get(b"SONIC JAM".to_vec())).unwrap();
    pc.queue(Command::Get(b"NOPE".to_vec())).unwrap();
    let replacement = record(0x1234, b"SONIC JAM", 0xA7);
    pc.queue(Command::Overwrite(replacement)).unwrap();
    pc.queue(Command::Text(b"HELLO FROM THE PC".to_vec())).unwrap();
    pc.queue(Command::Hangup).unwrap();
    let outcomes = exchange(&mut system, &mut pc);

    let Outcome::Records(records) = &outcomes[1] else {
        panic!("expected the record list: {outcomes:?}");
    };
    assert_eq!(records.len(), 10);
    assert_eq!(records[2], sonic);
    assert_eq!(records.iter().filter(|r| r.in_use()).count(), 1);
    // A hello can be re-sent between commands, so compare without them.
    let rest: Vec<_> = outcomes[2..]
        .iter()
        .filter(|o| **o != Outcome::Connected)
        .cloned()
        .collect();
    assert_eq!(
        rest,
        [
            Outcome::Record(sonic),
            Outcome::NotFound,
            Outcome::Overwritten,
            Outcome::TextShown,
            Outcome::Disconnected,
        ],
        "{outcomes:?}"
    );
    assert_eq!(outcomes[0], Outcome::Connected);
    assert_eq!(
        system.bus().ext_ram()[slot..slot + RECORD_SIZE],
        replacement.0,
        "09 should replace the record in the BIOS table"
    );
    assert!(!pc.connected());
}

/// Fetches the record list over the link.
fn list_records(system: &mut System) -> Vec<Record> {
    let mut pc = WebLinkPc::default();
    pc.queue(Command::List).unwrap();
    match exchange(system, &mut pc).as_slice() {
        [Outcome::Connected, Outcome::Records(records)] => records.clone(),
        outcomes => panic!("expected the record list: {outcomes:?}"),
    }
}

#[test]
fn battery_ram_keeps_high_scores_through_power_on() {
    let Some(mut system) = system_with_web_link() else {
        return;
    };
    // First boot is cold: the BIOS clears its RAM and signs it.
    system.set_battery_ram(true);
    system.power_on();
    launch_to_linking(&mut system, false);
    let signature = 0xF3FC - 0xE000;
    assert_eq!(system.bus().ext_ram()[signature..signature + 4], [0xAA; 4]);
    let sonic = record(0x1234, b"SONIC JAM", 0x55);
    let slot = TABLE + 5 * RECORD_SIZE;
    system.bus_mut().ext_ram_mut()[slot..slot + RECORD_SIZE].copy_from_slice(&sonic.0);

    // Power-cycled with the batteries in: the BIOS finds its data, A keeps it.
    system.power_on();
    launch_to_linking(&mut system, true);
    let records = list_records(&mut system);
    assert_eq!(records[5], sonic);

    // Without them the table is empty again.
    system.set_battery_ram(false);
    system.power_on();
    launch_to_linking(&mut system, false);
    assert!(!list_records(&mut system).iter().any(Record::in_use));
}
