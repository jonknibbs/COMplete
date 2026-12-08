//! The three games' specs: hooks, render blocks, overlays and where each reads object positions.

use super::*;

/// Defender and Defender II: bank 81, main loop at `81:60FA`. The gate
/// (`81:6224`, timer handle `$034E`) sets `$D0` bit 0; `81:6155` loops back
/// when it is clear. The update renders at `81:61A4 call $6B63`; the render
/// flips at `6B8D` and then clears the back page.
pub static DEFENDER: Spec = Spec {
    id: DEFENDER_ID,
    state_tag: "williams-defender",
    bank: 0x81,
    hook: 0x6155,
    update_flag: (0xD0, 0x01),
    flag_extras: false,
    render: Block {
        start: 0x61A4,
        end: 0x61A7,
    },
    overlays: &[],
    flip_call: 0x6B8D,
    // 735B: enemy-vs-ship and laser collisions (6839); 776F: shot-vs-ship
    // (6977, starts sounds); 7829: humanoid collision (7844); 6B7B: pickup
    // test (777F); 6B90: flash counter (713F).
    skip_calls: &[0x735B, 0x776F, 0x7829, 0x6B7B, 0x6B90],
    gate_slot: 0x034E,
    update_soon: 2,
    overclock: 400,
    max_step: 12,
    positions: defender_positions,
    period: None,
    pacing: Some(Pacing {
        loop_top: 0x60FA,
        // Wave clear ($D0 bit 4), explosion ($FA bit 2), hyperspace ($FA bit
        // 4), the $D1 bit 1 sequence.
        ungated: |ram| ram[0xD0] & 0x10 != 0 || ram[0xFA] & 0x14 != 0 || ram[0xD1] & 0x02 != 0,
    }),
};

/// Camera `$D4:$D5` (world X, wraps at `0x600`), ship `$FB`/`$FC`, and the
/// enemy shots (15 records of X, Y, active at `02BC`).
pub(super) fn defender_positions(ram: &[u8], items: &mut Vec<Item>) {
    items.push(Item::word(ram, 0x00D4, 0x600));
    items.push(Item::byte(ram, 0x00FB));
    items.push(Item::byte(ram, 0x00FC));
    for record in (0x02BC..0x02E9).step_by(3) {
        if ram[record + 2] != 0 {
            items.push(Item::byte(ram, record as u16));
            items.push(Item::byte(ram, record as u16 + 1));
        }
    }
}

/// Joust: bank 82, gameplay state `82:642E`. The gate (`82:666E`, timer
/// handle `$D5`, two units: about 11.5 updates a second) sets `$D1` bit 0;
/// idle passes end at `82:64A4 jmp $6024`. The update renders at `647A`,
/// flips at `648F`, clears the new back page and draws the HUD (`723F`
/// draws the stage banner only on update passes); the block ends before the
/// score bookkeeping at `649E`. The player logic draws the `$EB` animation
/// (`7976 call $7A91`) while `$D2` bit 7 is set.
pub static JOUST: Spec = Spec {
    id: JOUST_ID,
    state_tag: "williams-joust",
    bank: 0x82,
    hook: 0x64A4,
    update_flag: (0xD1, 0x01),
    flag_extras: true,
    render: Block {
        start: 0x647A,
        end: 0x649E,
    },
    overlays: &[Overlay {
        block: Block {
            start: 0x7976,
            end: 0x7979,
        },
        when: |ram| ram[0xEB] != 0 && ram[0xD2] & 0x80 != 0,
    }],
    flip_call: 0x648F,
    skip_calls: &[],
    gate_slot: 0x00D5,
    update_soon: 2,
    overclock: 300,
    max_step: 8,
    positions: joust_positions,
    period: None,
    pacing: None,
};

/// Every live object record (7 bytes from `0220` to `02B9`, `FF` = empty):
/// X at +1, Y at +2. Players are the last two, `02AC` and `02B3`.
pub(super) fn joust_positions(ram: &[u8], items: &mut Vec<Item>) {
    for record in (0x0220..0x02BA).step_by(7) {
        if ram[record] != 0xFF {
            items.push(Item::byte(ram, record as u16 + 1));
            items.push(Item::byte(ram, record as u16 + 2));
        }
    }
}

/// Sinistar: bank 84, main loop at `84:6170`. The gate (`84:7E35`, timer
/// handle `$0342`) sets `$D0` bit 0; `84:6190` loops back when it is clear.
/// The update clears the back page at `61A0` (before the logic), and renders
/// and flips at `61CD call $6DF1` (which draws only while `$D0` bit 0 is
/// set). Stars, scrolling and the AI move only on every second update, when
/// `$035D` bit 6 is set (the renderer adds `$40` to it at `7112`). After the
/// render, `61D0 jmp $7E63` goes back to the loop unless `$D2` bit 4 is set.
pub static SINISTAR: Spec = Spec {
    id: SINISTAR_ID,
    state_tag: "williams-sinistar",
    bank: 0x84,
    hook: 0x6190,
    update_flag: (0xD0, 0x01),
    flag_extras: true,
    render: Block {
        start: 0x61CD,
        end: 0x61D0,
    },
    overlays: &[Overlay {
        block: Block {
            start: 0x61A0,
            end: 0x61A3,
        },
        when: |_| true,
    }],
    flip_call: 0x6E0F,
    // 6F40: object collisions (6F52); 6E57: ship collisions (7063); 7471:
    // crystal pickup (74BE: score and a sound); 7474: crystals against
    // objects (74F1). Sounds started there could not be taken back.
    skip_calls: &[0x6F40, 0x6E57, 0x7471, 0x7474],
    gate_slot: 0x0342,
    update_soon: 1,
    overclock: 500,
    max_step: 16,
    positions: sinistar_positions,
    period: Some(Period {
        moved: |ram| ram[0x035D] & 0x40 != 0,
        hide: |ram| ram[0xD2] & 0x10 == 0,
        kind: sinistar_kind,
    }),
    pacing: None,
};

/// Stars (10 X,Y screen bytes at `0345`); objects (15 records of 6 bytes at
/// `0220`) and planetoids (20 at `027A`), live when the type nibble is set,
/// with X and Y words at +2 and +4; crystals (10 records of 5 bytes at
/// `0310`, live when the type is not 0, X and Y words at +1 and +3); and
/// Sinistar's position (`$0365`, `$0367`), which its pieces are drawn from.
pub(super) fn sinistar_positions(ram: &[u8], items: &mut Vec<Item>) {
    for star in 0x0345u16..0x0359 {
        items.push(Item::byte(ram, star));
    }
    for record in (0x0220..0x027A)
        .step_by(6)
        .chain((0x027A..0x02F2).step_by(6))
    {
        if ram[record] & 0xF0 != 0 {
            items.push(Item::word(ram, record as u16 + 2, 0));
            items.push(Item::word(ram, record as u16 + 4, 0));
        }
    }
    for record in (0x0310..0x0342).step_by(5) {
        if ram[record] != 0 {
            items.push(Item::word(ram, record as u16 + 1, 0));
            items.push(Item::word(ram, record as u16 + 3, 0));
        }
    }
    items.push(Item::word(ram, 0x0365, 0));
    items.push(Item::word(ram, 0x0367, 0));
}

/// Objects, crystals and Sinistar are actors; stars and planetoids (which
/// only scroll and drift) are background.
pub(super) fn sinistar_kind(addr: u16) -> (bool, bool) {
    match addr {
        0x0345..=0x0358 => (false, (addr - 0x0345) % 2 == 1),
        0x0220..=0x0279 => (true, (addr - 0x0220) % 6 == 4),
        0x027A..=0x02F1 => (false, (addr - 0x027A) % 6 == 4),
        0x0310..=0x0341 => (true, (addr - 0x0310) % 5 == 3),
        _ => (true, addr == 0x0367),
    }
}
