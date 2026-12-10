use super::*;

fn item(addr: u16, wide: bool, modulus: u16, value: u16) -> Item {
    Item {
        addr,
        wide,
        modulus,
        value,
    }
}

#[test]
fn ahead_carries_on_and_wraps() {
    let a = item(0xFB, false, 0, 0x20);
    let b = item(0xFB, false, 0, 0x28);
    assert_eq!(ahead(&a, &b, 0.0, 12), Some(0x28));
    assert_eq!(ahead(&a, &b, 0.5, 12), Some(0x2C));
    assert_eq!(ahead(&b, &a, 0.25, 12), Some(0x1E));
    // Too far, or unmoved: drawn where it is.
    assert_eq!(ahead(&a, &item(0xFB, false, 0, 0x40), 0.5, 12), None);
    assert_eq!(ahead(&a, &a, 0.5, 12), None);
    // The camera wraps at 0x600 in both directions.
    let c = item(0xD4, true, 0x600, 0x5FC);
    let d = item(0xD4, true, 0x600, 0x5FE);
    assert_eq!(ahead(&c, &d, 1.0, 12), Some(0x000));
    assert_eq!(ahead(&d, &c, 1.0, 12), Some(0x5FA));
    let e = item(0xD4, true, 0x600, 0x002);
    assert_eq!(ahead(&e, &d, 0.5, 12), Some(0x5FC));
}

#[test]
fn pace_holds_to_stock_length() {
    // 4x: 100,000 work cycles took 25,000 machine cycles plus interrupts
    // taking a fifth of the time: 125,000 cycles at stock.
    let pace = Pace {
        start: Some(1_000),
        ungated: true,
        work: 100_000,
        irq: 6_250,
        halted: 0,
        hold_until: None,
    };
    assert_eq!(pace.stock_end(1_000 + 31_250, 400), Some(1_000 + 125_000));
    // Halted (DMA) time counts four times over.
    let dma = Pace {
        work: 0,
        irq: 0,
        halted: 1_000,
        ..pace
    };
    assert_eq!(dma.stock_end(2_000, 400), Some(5_000));
    // Not a pass: the game left the loop.
    assert_eq!(pace.stock_end(1_000 + MAX_PASS + 1, 400), None);
}

#[test]
fn plans_run_chosen_overlays_then_the_render() {
    assert_eq!(JOUST.next_stage(0b1, 0), 0);
    assert_eq!(JOUST.next_stage(FLAG_SET, 0), 1);
    assert_eq!(JOUST.next_stage(0b1, 1), 1);
    assert_eq!(JOUST.block(0), JOUST.overlays[0].block);
    assert_eq!(JOUST.block(1), JOUST.render);
}

#[test]
fn period_actors_lag_their_own_motion_and_carry_the_scroll() {
    let period = SINISTAR.period.as_ref().unwrap();
    // Two stars scrolled -6 in X; object 0220 moved -6 + its own -4.
    let previous = [
        item(0x345, false, 0, 50),
        item(0x347, false, 0, 90),
        item(0x222, true, 0, 0x300),
    ];
    let current = [
        item(0x345, false, 0, 44),
        item(0x347, false, 0, 84),
        item(0x222, true, 0, 0x300 - 10),
    ];
    let at = |phase| period_values(period, &previous, &current, phase, 16);
    // Just after the move: the stars as they are; the object back by its
    // own step (-4), i.e. where it was plus the scroll.
    assert_eq!(at(0.0), vec![(current[2], 0x300 - 6)]);
    // Half way: stars -3 on, the object -3 on from there, its own step
    // half drawn.
    assert_eq!(
        at(0.5),
        vec![(current[0], 41), (current[1], 81), (current[2], 0x300 - 11)]
    );
    // Just before the next move: the stars a whole scroll on, the object
    // where the next move (if it scrolls the same) will put it, less its
    // new own step.
    assert_eq!(
        at(1.0),
        vec![(current[0], 38), (current[1], 78), (current[2], 0x300 - 16)]
    );
}

#[test]
fn state_with_impossible_pace_is_rejected() {
    let mut hr = WilliamsHighRefresh::new(&DEFENDER, 0);
    hr.pace.start = Some(400);
    hr.pace.work = u64::MAX;
    assert!(hr.decode(&hr.encode(), 20, 1_000).is_err());
    hr.pace.work = 77;
    hr.pace.hold_until = Some(u64::MAX);
    assert!(hr.decode(&hr.encode(), 20, 1_000).is_err());
    hr.pace.hold_until = Some(5_000);
    assert!(hr.decode(&hr.encode(), 20, 1_000).is_ok());
}

#[test]
fn state_round_trips() {
    let mut hr = WilliamsHighRefresh::new(&JOUST, 0);
    hr.last_flip = Some(10);
    hr.last_page = 1;
    hr.clock.tick(500);
    hr.gate.last_count = Some(4);
    hr.gate.irq_period = Some(27_000);
    hr.pace.start = Some(400);
    hr.pace.work = 77;
    hr.current = Some(vec![
        item(0xD4, true, 0x600, 0x123),
        item(0xFB, false, 0, 9),
    ]);
    for phase in [Phase::Drawing, Phase::Flipping(0x3F5), Phase::After] {
        hr.render = Some(Render {
            call: DrawOnlyCall {
                entry_sp: 0x3FB,
                start_frame: 11,
                start_cycle: 600,
                draw_only: true,
            },
            truth: vec![item(0xFC, false, 0, 3)],
            drawn: vec![(0xFC, 4)],
            extra: Some(Extra {
                registers: Registers {
                    base: 0x10,
                    file: [7; 16],
                    ps1: 0x40,
                },
                resume: 0x64A4,
                plan: 0x81,
                stage: 1,
                phase,
            }),
        });
        let data = hr.encode();
        let back = hr.decode(&data, 20, 1_000).unwrap();
        assert_eq!(back.encode(), data);
        assert_eq!(back.render, hr.render);
        assert_eq!(
            back.resumes_draw_only(),
            !matches!(phase, Phase::Flipping(_))
        );
        assert!(hr.decode(&data, 10, 1_000).is_err(), "render after the state");
        assert!(hr.decode(&data[..data.len() - 1], 20, 1_000).is_err());
        assert!(hr.decode(&[data.as_slice(), &[0]].concat(), 20, 1_000).is_err());
    }
    // A native render has no extra.
    if let Some(render) = &mut hr.render {
        render.extra = None;
        render.call.draw_only = false;
    }
    let data = hr.encode();
    assert_eq!(hr.decode(&data, 20, 1_000).unwrap().render, hr.render);
}
