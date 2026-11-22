use super::flags::{C, H, I, S, V, Z};
use super::*;

struct RamBus {
    mem: Vec<u8>,
}

impl RamBus {
    fn new() -> Self {
        RamBus {
            mem: vec![0; 0x10000],
        }
    }
}

impl Bus for RamBus {
    fn read(&mut self, addr: u16) -> u8 {
        self.mem[addr as usize]
    }
    fn write(&mut self, addr: u16, val: u8) {
        self.mem[addr as usize] = val;
    }
    fn peek(&self, addr: u16) -> u8 {
        self.mem[addr as usize]
    }
}

/// Loads `code` at the reset vector and resets the CPU.
fn setup(code: &[u8]) -> (Cpu, RamBus) {
    let mut bus = RamBus::new();
    bus.mem[RESET_PC as usize..RESET_PC as usize + code.len()].copy_from_slice(code);
    let mut cpu = Cpu::new();
    cpu.reset(&mut bus);
    (cpu, bus)
}

fn run(cpu: &mut Cpu, bus: &mut RamBus, steps: usize) {
    for _ in 0..steps {
        cpu.step(bus);
    }
}

#[test]
fn instruction_length_matches_executor() {
    for op in 0..=0xFFu8 {
        for b1 in [0x00u8, 0x01, 0x09, 0x41, 0x81, 0xC1] {
            let code = [op, b1, 0x02, 0x03];
            let (mut cpu, mut bus) = setup(&code);
            let instr = cpu.decode_at(&bus, RESET_PC);
            if instr.flow() != Flow::Next {
                continue;
            }
            cpu.step(&mut bus);
            if cpu.halted {
                continue;
            }
            assert_eq!(
                cpu.pc.wrapping_sub(RESET_PC),
                instr.len as u16,
                "opcode {op:02X} b1 {b1:02X}: decoder length {} disagrees with executor",
                instr.len
            );
        }
    }
}

#[test]
fn add_sets_overflow_sign_half() {
    // mov r0,#$7F ; add r0,#$01
    let (mut cpu, mut bus) = setup(&[0xC0, 0x7F, 0x51, 0x01, 0x00]);
    run(&mut cpu, &mut bus, 2);
    assert_eq!(cpu.r(0), 0x80);
    assert_eq!(cpu.ps1 & (C | Z | S | V | H), S | V | H);
}

#[test]
fn add_carry_and_zero() {
    // mov r0,#$FF ; add r0,#$01
    let (mut cpu, mut bus) = setup(&[0xC0, 0xFF, 0x51, 0x01, 0x00]);
    run(&mut cpu, &mut bus, 2);
    assert_eq!(cpu.r(0), 0x00);
    assert_eq!(cpu.ps1 & (C | Z | S | V), C | Z);
}

#[test]
fn sub_borrow_and_cmp_does_not_store() {
    // mov r1,#0 ; sub r1,#1 ; cmp r1,#$FF
    let (mut cpu, mut bus) = setup(&[0xC1, 0x00, 0x52, 0x01, 0x01, 0x50, 0xFF, 0x01]);
    run(&mut cpu, &mut bus, 2);
    assert_eq!(cpu.r(1), 0xFF);
    assert_eq!(cpu.ps1 & (C | Z | S), C | S);
    cpu.step(&mut bus);
    assert_eq!(cpu.r(1), 0xFF);
    assert_eq!(cpu.ps1 & (C | Z), Z);
}

#[test]
fn call_and_ret_with_8bit_stack() {
    let (mut cpu, mut bus) = setup(&[0x49, 0x10, 0x40]);
    bus.mem[0x1040] = 0xF8; // ret
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, 0x1040);
    assert_eq!(cpu.sp, 0xFE);
    assert_eq!(&bus.mem[0xFE..0x100], &[0x10, 0x23]);
    cpu.step(&mut bus);
    assert_eq!(cpu.pc, 0x1023);
    assert_eq!(cpu.sp, 0x00);
}

#[test]
fn call_with_16bit_stack() {
    // mov SYS,#$40 ; movw SP,#$8000 ; call $1040
    let (mut cpu, mut bus) = setup(&[0x58, 0x40, 0x19, 0x4B, 0x1C, 0x80, 0x00, 0x49, 0x10, 0x40]);
    run(&mut cpu, &mut bus, 3);
    assert_eq!(cpu.pc, 0x1040);
    assert_eq!(cpu.sp, 0x7FFE);
    assert_eq!(&bus.mem[0x7FFE..0x8000], &[0x10, 0x2A]);
    assert_eq!((bus.mem[0x1C], bus.mem[0x1D]), (0x7F, 0xFE));
}

#[test]
fn dbnz_loops() {
    // mov r2,#3 ; dbnz r2,$1022
    let (mut cpu, mut bus) = setup(&[0xC2, 0x03, 0x72, 0xFE]);
    let mut steps = 0;
    while cpu.pc != 0x1024 {
        cpu.step(&mut bus);
        steps += 1;
        assert!(steps < 10);
    }
    assert_eq!(steps, 4);
    assert_eq!(cpu.r(2), 0);
}

#[test]
fn register_bank_switch_mirrors_to_bus() {
    // mov PS0,#$08 ; mov r0,#$55 ; mov PS0,#$00
    let (mut cpu, mut bus) = setup(&[0x2E, 0x08, 0xC0, 0x55, 0x2E, 0x00]);
    run(&mut cpu, &mut bus, 2);
    assert_eq!(cpu.reg_ram[8], 0x55);
    assert_eq!(cpu.r(0), 0x55);
    assert_eq!(bus.mem[0], 0x55);
    cpu.step(&mut bus);
    assert_eq!(cpu.r(0), 0x00);
    assert_eq!(bus.mem[0], 0x00);
}

#[test]
fn mult_and_div() {
    // mov r3,#7 ; mult rr2,#$10 ; div rr2,#$03
    let (mut cpu, mut bus) = setup(&[0xC3, 0x07, 0x4D, 0x10, 0x02, 0x5D, 0x03, 0x02]);
    run(&mut cpu, &mut bus, 2);
    assert_eq!(cpu.rr(2), 0x70);
    cpu.step(&mut bus);
    assert_eq!(cpu.rr(2), 0x70 / 3);
    assert_eq!(cpu.ps1 & (Z | V), 0);
}

#[test]
fn div_by_zero_sets_v() {
    let (mut cpu, mut bus) = setup(&[0xC3, 0x07, 0x5D, 0x00, 0x02]);
    run(&mut cpu, &mut bus, 2);
    assert_eq!(cpu.rr(2), 0x07);
    assert_ne!(cpu.ps1 & V, 0);
}

#[test]
fn interrupt_and_iret() {
    // ei ; nop ; nop
    let (mut cpu, mut bus) = setup(&[0xFD, 0xFF, 0xFF]);
    bus.mem[regs::IE0 as usize] = 0x01; // LCDC enable
    bus.mem[0x100E] = 0x11;
    bus.mem[0x100F] = 0x00;
    bus.mem[0x1100] = 0xF9; // iret
    cpu.step(&mut bus);
    assert_ne!(cpu.ps1 & I, 0);
    cpu.set_irq(&mut bus, Irq::Lcdc, true);
    assert_eq!(bus.mem[regs::IR0 as usize] & 0x01, 0x01);
    let info = cpu.step(&mut bus);
    assert_eq!(info.took_interrupt, Some(0x100E));
    assert_eq!(cpu.pc, 0x1021);
    assert_ne!(cpu.ps1 & I, 0);
    assert_eq!(cpu.sp, 0x00);
}

#[test]
fn masked_interrupt_is_dropped_in_mame_mode() {
    let (mut cpu, mut bus) = setup(&[0xFF, 0xFF]);
    cpu.irq_latch = false;
    bus.mem[regs::IE0 as usize] = 0x01;
    cpu.set_irq(&mut bus, Irq::Lcdc, true); // interrupts disabled (I clear)
    let info = cpu.step(&mut bus);
    assert_eq!(info.took_interrupt, None);
    assert_eq!(cpu.iflags, 0);
    assert_eq!(cpu.pc, 0x1021);
}

#[test]
fn masked_interrupt_is_latched_until_enabled() {
    // nop ; ei ; nop
    let (mut cpu, mut bus) = setup(&[0xFF, 0xFD, 0xFF]);
    assert!(cpu.irq_latch);
    bus.mem[regs::IE0 as usize] = 0x01;
    bus.mem[0x100E] = 0x11;
    bus.mem[0x1100] = 0xF9; // iret
    cpu.set_irq(&mut bus, Irq::Lcdc, true); // interrupts disabled (I clear)
    assert_eq!(cpu.step(&mut bus).took_interrupt, None);
    assert_eq!(bus.mem[regs::IR0 as usize] & 0x01, 0x01);
    cpu.step(&mut bus); // ei
    let info = cpu.step(&mut bus);
    assert_eq!(info.took_interrupt, Some(0x100E));
    assert_eq!(
        bus.mem[regs::IR0 as usize] & 0x01,
        0,
        "acceptance clears IR"
    );
    cpu.step(&mut bus); // iret
    assert_eq!(cpu.step(&mut bus).took_interrupt, None, "taken once");
}

#[test]
fn latched_request_wakes_halt_without_ei() {
    // halt ; nop
    let (mut cpu, mut bus) = setup(&[0xF1, 0xFF]);
    bus.mem[regs::IE0 as usize] = 0x01;
    cpu.step(&mut bus);
    assert!(cpu.halted);
    cpu.set_irq(&mut bus, Irq::Lcdc, true);
    let info = cpu.step(&mut bus);
    assert!(!cpu.halted);
    assert_eq!(info.took_interrupt, None);
    assert_eq!(bus.mem[regs::IR0 as usize] & 0x01, 0x01, "still pending");
}

#[test]
fn halt_wakes_on_interrupt() {
    // ei ; halt
    let (mut cpu, mut bus) = setup(&[0xFD, 0xF1, 0xFF]);
    bus.mem[regs::IE0 as usize] = 0x01;
    bus.mem[0x100E] = 0x11;
    bus.mem[0x1100] = 0xF9;
    run(&mut cpu, &mut bus, 2);
    assert!(cpu.halted);
    let info = cpu.step(&mut bus);
    assert!(info.halted);
    assert_eq!(info.cycles, 4);
    cpu.set_irq(&mut bus, Irq::Lcdc, true);
    cpu.step(&mut bus);
    assert!(!cpu.halted);
}

#[test]
fn disassembler_smoke() {
    let d = |addr: u16, bytes: &[u8]| {
        let mut b = [0u8; 4];
        b[..bytes.len()].copy_from_slice(bytes);
        disasm(&decode(addr, |a| b[(a - addr) as usize]))
    };
    assert_eq!(d(0x1000, &[0x49, 0x12, 0x34]), "call $1234");
    assert_eq!(d(0x1000, &[0x51, 0x01, 0x00]), "add r0, #$01");
    assert_eq!(d(0x1000, &[0xD8, 0xFE]), "br $1000");
    assert_eq!(d(0x1000, &[0xC8, 0x40]), "mov IE0, #$40");
    assert_eq!(d(0x1000, &[0xFF]), "nop");
    assert!(d(0x1000, &[0x2D]).contains("unknown"));
}

#[test]
fn every_opcode_disassembles() {
    for op in 0..=0xFFu8 {
        let text = disasm(&decode(0x2000, |a| if a == 0x2000 { op } else { 0x01 }));
        assert!(!text.is_empty(), "opcode {op:02X}");
    }
}
