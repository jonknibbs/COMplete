//! Cheat tests for `System` (split from `system.rs` to keep it within the
//! size limit).

use super::*;

fn cheat_test_system() -> (System, Cheat) {
    let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
    let mut system = System::with_registry(bios, STUB_REGISTRY);
    let cart = Cart::from_bytes(&[0; 0x8000]).unwrap();
    let cheat = Cheat {
        id: "test".into(),
        name: "Test".into(),
        cart_crc: cart.original_crc,
        cart_size: cart.file_size,
        address: 0xe123,
        bytes: vec![42],
    };
    system.insert_cart(1, cart);
    system.machine.cpu.pc = 0x2000;
    system.machine.bus.banks[0] = Bank {
        source: BankSource::Cart(1),
        offset: 0,
    };
    (system, cheat)
}

#[test]
fn cheats_and_the_auto_power_off_override_share_the_freeze_list() {
    let (mut system, cheat) = cheat_test_system();
    system.auto_power_off.bios = Some(auto_power_off::IdleBios::ORIGINAL);
    system.set_auto_power_off_disabled(true);
    system.set_cheats(vec![cheat]).unwrap();
    assert_eq!(system.freezes.len(), 2);
    // Replacing the cheats keeps the override, and the reverse.
    system.set_cheats(Vec::new()).unwrap();
    assert_eq!(system.freezes.len(), 1);
    assert_eq!(system.freezes[0].at, FreezeAt::Kernel(auto_power_off::COUNTER_READ));
    system.set_auto_power_off_disabled(false);
    assert!(system.freezes.is_empty());
}

#[test]
fn cheats_follow_cartridge_execution_and_survive_state_loads() {
    let (mut system, cheat) = cheat_test_system();
    system.set_cheats(vec![cheat.clone()]).unwrap();
    let state = system.save_state();
    system.step();
    assert_eq!(system.machine.bus.ext_ram[0x123], 42);
    system.machine.bus.ext_ram[0x123] = 3;
    system.load_state(&state).unwrap();
    system.step();
    assert_eq!(system.machine.bus.ext_ram[0x123], 42);

    system.machine.cpu.pc = 0x1000;
    system.machine.bus.ext_ram[0x123] = 3;
    system.step();
    assert_eq!(system.machine.bus.ext_ram[0x123], 3);
    system.machine.cpu.pc = 0x2000;
    system.machine.bus.banks[0].source = BankSource::Kernel;
    system.step();
    assert_eq!(system.machine.bus.ext_ram[0x123], 3);
    system.machine.bus.banks[0].source = BankSource::Cart(0);
    system.step();
    assert_eq!(system.machine.bus.ext_ram[0x123], 3);
    system.machine.bus.banks[0].source = BankSource::Cart(1);
    system.set_cheats(Vec::new()).unwrap();
    system.step();
    assert_eq!(system.machine.bus.ext_ram[0x123], 3);
}

#[test]
fn invalid_or_conflicting_cheats_do_not_replace_active_cheats() {
    let (mut system, cheat) = cheat_test_system();
    system.set_cheats(vec![cheat.clone()]).unwrap();
    let mut invalid = cheat.clone();
    invalid.address = 0x20;
    assert!(system.set_cheats(vec![invalid]).is_err());
    assert!(system.set_cheats(vec![cheat.clone(), cheat]).is_err());
    system.step();
    assert_eq!(system.machine.bus.ext_ram[0x123], 42);
}

#[test]
fn multi_byte_cheats_freeze_each_byte_and_conflict_on_overlap() {
    let (mut system, mut cheat) = cheat_test_system();
    cheat.bytes = vec![1, 2, 3];
    let mut overlap = cheat.clone();
    overlap.address = 0xe125;
    overlap.bytes = vec![9];
    assert!(system.set_cheats(vec![cheat.clone(), overlap]).is_err());
    system.set_cheats(vec![cheat]).unwrap();
    system.step();
    assert_eq!(system.machine.bus.ext_ram[0x123..0x126], [1, 2, 3]);
}

#[test]
fn cheats_match_original_cart_identity_and_can_target_on_chip_ram() {
    let (mut system, mut cheat) = cheat_test_system();
    cheat.address = 0x80;
    system.set_cheats(vec![cheat]).unwrap();
    system.machine.bus.carts[1].as_mut().unwrap().file_crc ^= 1;
    system.step();
    assert_eq!(system.machine.bus.ram[0x80], 42);

    system.machine.bus.ram[0x80] = 3;
    system.insert_cart(1, Cart::from_bytes(&[1; 0x8000]).unwrap());
    system.machine.cpu.pc = 0x2000;
    system.step();
    assert_eq!(system.machine.bus.ram[0x80], 3);
}

#[test]
fn cheats_survive_resets_but_not_cartridge_ejection() {
    let (mut system, cheat) = cheat_test_system();
    system.set_cheats(vec![cheat]).unwrap();
    for cold in [false, true] {
        if cold {
            system.power_on();
        } else {
            system.reset();
        }
        system.machine.cpu.pc = 0x2000;
        system.machine.bus.banks[0].source = BankSource::Cart(1);
        system.step();
        assert_eq!(system.machine.bus.ext_ram[0x123], 42);
        system.machine.bus.ext_ram[0x123] = 3;
    }
    system.eject_cart(1);
    system.machine.cpu.pc = 0x2000;
    system.step();
    assert_eq!(system.machine.bus.ext_ram[0x123], 3);
}
