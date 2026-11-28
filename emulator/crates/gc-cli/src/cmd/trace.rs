//! `trace`: one line per executed instruction, for diffing against MAME.

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;

use gc_core::System;
use gc_core::cpu::{decode, format_instr};

use crate::args::{
    AnyResult, LinkSend, Press, StateArgs, Tap, parse_hex, parse_link_send, parse_press, parse_range,
    parse_tap,
};
use crate::harness::{apply_input, apply_link, finish_state, start_system_with_carts};

#[derive(clap::Args)]
pub struct TraceArgs {
    #[arg(long)]
    pub cart: Option<PathBuf>,
    /// Cartridge for slot 2, as for `run`.
    #[arg(long)]
    pub cart2: Option<PathBuf>,
    /// Maximum number of steps to execute.
    #[arg(long, default_value_t = 100_000)]
    pub steps: u64,
    /// Execute this many steps silently before printing.
    #[arg(long, default_value_t = 0)]
    pub skip: u64,
    /// Start printing when this PC is first executed (hex); combines with --skip.
    #[arg(long, value_parser = parse_hex)]
    pub from_pc: Option<u32>,
    /// Start printing at this frame, counted from the start like `run --frames`.
    #[arg(long, default_value_t = 0)]
    pub from_frame: u64,
    /// Stop after the first write to an address or range, e.g. `30` or `A000-DFFF`.
    #[arg(long, value_parser = parse_range)]
    pub until_write: Vec<(u16, u16)>,
    /// Stop when this PC is reached (hex, repeatable).
    #[arg(long = "break", value_parser = parse_hex)]
    pub breakpoints: Vec<u32>,
    /// Also print halted steps.
    #[arg(long)]
    pub show_halt: bool,
    /// Only print watched writes (see --until-write) and keep running.
    #[arg(long)]
    pub log_writes: bool,
    /// Scripted input, as for `run`.
    #[arg(long, value_parser = parse_press)]
    pub press: Vec<Press>,
    /// Scripted stylus taps, as for `run`.
    #[arg(long, value_parser = parse_tap)]
    pub tap: Vec<Tap>,
    /// Bytes the link-port host sends at a frame, as for `run`.
    #[arg(long = "link-send", value_parser = parse_link_send)]
    pub link_send: Vec<LinkSend>,
    /// Write the trace to a file instead of stdout.
    #[arg(long, short)]
    pub out: Option<PathBuf>,
    #[command(flatten)]
    pub state: StateArgs,
}

pub fn run(roms: &Option<PathBuf>, args: TraceArgs) -> AnyResult<()> {
    let TraceArgs {
        cart,
        cart2,
        steps,
        skip,
        from_pc,
        from_frame,
        until_write,
        breakpoints,
        show_halt,
        log_writes,
        press,
        tap,
        link_send,
        out,
        state,
    } = args;
    let (mut sys, start) = start_system_with_carts(roms, [cart, cart2], &state)?;
    sys.set_write_watches(until_write);
    let breakpoints: Vec<u16> = breakpoints.iter().map(|&b| b as u16).collect();
    let mut w: Box<dyn Write> = match out {
        Some(p) => Box::new(BufWriter::new(File::create(p)?)),
        None => Box::new(BufWriter::new(io::stdout().lock())),
    };
    let mut started = from_pc.is_none();
    let mut link_frame = None;
    for n in 0..steps {
        let cycles_before = sys.cycles();
        apply_input(&mut sys, start, &press, &tap);
        if link_frame != Some(sys.frame()) {
            link_frame = Some(sys.frame());
            apply_link(&mut sys, start, &link_send);
        }
        if !started && Some(sys.cpu().pc as u32) == from_pc {
            started = true;
        }
        let info = sys.step();
        if log_writes {
            if let Some(hit) = sys.take_watch_hit() {
                writeln!(
                    w,
                    "{cycles_before:>10} frame {:>5} pc {:04X}  [{:04X}] <- {:02X}",
                    sys.frame(),
                    sys.cpu().last_pc,
                    hit.addr,
                    hit.value
                )?;
            }
            continue;
        }
        if started && n >= skip && sys.frame() - start >= from_frame {
            if let Some(v) = info.took_interrupt {
                writeln!(w, "{cycles_before:>10}  ---- interrupt via vector {v:04X}")?;
            }
            if !info.halted || show_halt {
                write_trace_line(&mut w, &sys, cycles_before, info.halted)?;
            }
        }
        if let Some(hit) = sys.take_watch_hit() {
            writeln!(
                w,
                "write watch: [{:04X}] <- {:02X} at pc {:04X}",
                hit.addr,
                hit.value,
                sys.cpu().last_pc
            )?;
            break;
        }
        if !sys.cpu().halted && breakpoints.contains(&sys.cpu().pc) {
            writeln!(w, "breakpoint at {:04X}", sys.cpu().pc)?;
            break;
        }
    }
    w.flush()?;
    drop(w);
    finish_state(&sys, &state)?;
    Ok(())
}

fn write_trace_line(w: &mut dyn Write, sys: &System, cycles: u64, halted: bool) -> io::Result<()> {
    let cpu = &sys.cpu();
    if halted {
        return writeln!(w, "{cycles:>10}  {:04X}: (halted)", cpu.pc);
    }
    let instr = decode(cpu.last_pc, |a| cpu.peek_byte(sys.bus(), a));
    let regs: String = (0..16).map(|i| format!("{:02X}", cpu.r(i))).collect();
    writeln!(
        w,
        "{cycles:>10}  {:<44} PS0={:02X} PS1={} SP={:04X} R={regs}",
        format_instr(&instr),
        cpu.ps0,
        cpu.flags_string(),
        cpu.sp,
    )
}
