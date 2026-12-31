//! Reading a save state back: the envelope, then each part of the machine
//! in file order, each checked so a damaged state is refused rather than
//! loaded.

use super::*;

/// The undo log: addresses and the bytes they held.
type UndoLog = Option<Vec<(u16, u8)>>;

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], StateError> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&end| end <= self.data.len())
            .ok_or_else(|| invalid("payload is shorter than its contents"))?;
        let out = &self.data[self.pos..end];
        self.pos = end;
        Ok(out)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], StateError> {
        Ok(self.bytes(N)?.try_into().expect("length checked"))
    }
    fn input(&mut self) -> Result<InputState, StateError> {
        let buttons = self.u16()?;
        if buttons & !BUTTON_MASK != 0 {
            return Err(invalid(format!("button mask {buttons:04X} is invalid")));
        }
        let has_stylus = self.bool("stylus")?;
        let col = self.u8()?;
        let row = self.u8()?;
        if has_stylus && (col as usize >= GRID_COLUMNS || row as usize >= GRID_ROWS) {
            return Err(invalid(format!(
                "stylus cell ({col}, {row}) is off the grid"
            )));
        }
        Ok(InputState {
            buttons,
            stylus: has_stylus.then_some((col, row)),
        })
    }
    fn u8(&mut self) -> Result<u8, StateError> {
        Ok(self.bytes(1)?[0])
    }
    fn bool(&mut self, what: &str) -> Result<bool, StateError> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            v => Err(invalid(format!("{what} flag has value {v}"))),
        }
    }
    fn u16(&mut self) -> Result<u16, StateError> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    fn u32(&mut self) -> Result<u32, StateError> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    fn u64(&mut self) -> Result<u64, StateError> {
        Ok(u64::from_le_bytes(self.array()?))
    }
    fn boxed<const N: usize>(&mut self) -> Result<Box<[u8; N]>, StateError> {
        let mut b = Box::new([0u8; N]);
        b.copy_from_slice(self.bytes(N)?);
        Ok(b)
    }
}

/// Checks the envelope (magic, version, length, checksum) and returns the
/// version and payload.
fn payload(data: &[u8]) -> Result<(u32, &[u8]), StateError> {
    if data.len() < MAGIC.len() {
        return Err(if MAGIC.starts_with(data) && !data.is_empty() {
            StateError::Truncated
        } else {
            StateError::NotAState
        });
    }
    if data[..MAGIC.len()] != MAGIC {
        return Err(StateError::NotAState);
    }
    if data.len() < HEADER_LEN {
        return Err(StateError::Truncated);
    }
    let version = u32::from_le_bytes(data[8..12].try_into().unwrap());
    if !(MIN_VERSION..=VERSION).contains(&version) {
        return Err(StateError::UnsupportedVersion(version));
    }
    let len = u32::from_le_bytes(data[12..16].try_into().unwrap()) as u64;
    let total = HEADER_LEN as u64 + len + TRAILER_LEN as u64;
    if total > MAX_STATE_SIZE {
        return Err(StateError::TooLarge(total));
    }
    let total = total as usize;
    if data.len() < total {
        return Err(StateError::Truncated);
    }
    if data.len() > total {
        return Err(invalid(format!(
            "{} unexpected bytes after the checksum",
            data.len() - total
        )));
    }
    let body = &data[..total - TRAILER_LEN];
    let stored = u32::from_le_bytes(data[total - TRAILER_LEN..].try_into().unwrap());
    if crc32(body) != stored {
        return Err(StateError::Corrupt);
    }
    Ok((version, &body[HEADER_LEN..]))
}

pub(super) fn parse(data: &[u8]) -> Result<Snapshot, StateError> {
    let (version, data) = payload(data)?;
    let mut r = Reader { data, pos: 0 };

    let machine = machine(&mut r)?;
    let mut cpu = cpu(&mut r)?;

    let ram = r.array::<RAM_SIZE>()?;
    let vram = r.boxed::<VRAM_SIZE>()?;
    let ext_ram = r.boxed::<EXT_RAM_SIZE>()?;

    let (selected_cart, banks) = banks(&mut r)?;

    let timers = timers(&mut r, &ram)?;

    let input = r.input()?;

    let (irq_requests, clock_timer_period, clock_timer_count) = clock(&mut r)?;

    let audio = audio(&mut r)?;

    let dma_busy = if version >= 3 { r.u32()? } else { 0 };
    if dma_busy > crate::bus::MAX_DMA_BUSY {
        return Err(invalid(format!(
            "DMA transfer time {dma_busy} exceeds the longest transfer"
        )));
    }
    // Version 3 held the completion interrupt back until the time had passed.
    let mut irq_requests = irq_requests;
    if version == 3 && dma_busy != 0 {
        irq_requests |= 1 << crate::cpu::Irq::Dma as u8;
    }
    cpu.irq_depth = if version >= 5 { r.u8()? } else { 0 };

    let (cycles, frame, framebuffer) = frame(&mut r)?;
    let (launch, frame_owner) = launch(&mut r, version)?;
    let overclock = overclock(&mut r, version)?;
    let (undo, blit_shift) = undo_and_blit_shift(&mut r, version)?;
    let input_latch = if version >= 15 {
        Some((r.u16()?, r.input()?))
    } else {
        None
    };
    let blit_window = if version >= 16 {
        let window = (r.u32()?, r.u16()?, r.u16()?);
        crate::bus::BlitMask::check_window(window).map_err(invalid)?;
        window
    } else {
        (0, 0, 0)
    };
    let sections = sections(&mut r, version)?;
    if r.pos != r.data.len() {
        return Err(invalid(format!(
            "{} unexpected bytes after the framebuffer",
            r.data.len() - r.pos
        )));
    }

    Ok(Snapshot {
        version,
        audio,
        machine,
        cpu,
        ram,
        vram,
        ext_ram,
        selected_cart,
        banks,
        timers,
        input,
        irq_requests,
        clock_timer_period,
        clock_timer_count,
        dma_busy,
        cycles,
        frame,
        framebuffer,
        launch,
        frame_owner,
        overclock,
        undo,
        blit_shift,
        input_latch,
        blit_window,
        sections,
    })
}

/// The BIOS and cartridge identities.
fn machine(r: &mut Reader<'_>) -> Result<MachineId, StateError> {
    let internal_crc = r.u32()?;
    let kernel_crc = r.u32()?;
    let mut carts = [None; 2];
    for (slot, cart) in carts.iter_mut().enumerate() {
        let present = r.bool("cartridge present")?;
        let id = CartId {
            file_size: r.u32()?,
            crc: r.u32()?,
        };
        if present {
            if !crate::cart::VALID_SIZES.contains(&(id.file_size as usize)) {
                return Err(invalid(format!(
                    "slot {slot} cartridge size {} is not a valid image size",
                    id.file_size
                )));
            }
            *cart = Some(id);
        }
    }
    Ok(MachineId {
        internal_crc,
        kernel_crc,
        carts,
    })
}

/// The CPU registers.
fn cpu(r: &mut Reader<'_>) -> Result<Cpu, StateError> {
    let mut cpu = Cpu::new();
    cpu.pc = r.u16()?;
    cpu.sp = r.u16()?;
    cpu.sys = r.u8()?;
    cpu.ps0 = r.u8()?;
    cpu.ps1 = r.u8()?;
    cpu.reg_ram = r.array::<REGISTER_RAM_SIZE>()?;
    cpu.iflags = r.u16()?;
    if cpu.iflags >> 11 != 0 {
        return Err(invalid(format!(
            "pending interrupt mask {:04X} has undefined lines",
            cpu.iflags
        )));
    }
    cpu.halted = r.bool("halted")?;
    cpu.last_pc = r.u16()?;
    let has_mirror = r.bool("register mirror")?;
    let mirror = r.u8()?;
    if has_mirror && mirror & 7 != 0 {
        return Err(invalid(format!(
            "register bank base {mirror:02X} is unaligned"
        )));
    }
    cpu.mirror_base = has_mirror.then_some(mirror);
    Ok(cpu)
}

/// The cartridge selection and the MMU banks.
fn banks(r: &mut Reader<'_>) -> Result<(Option<usize>, [Bank; 4]), StateError> {
    // Selections and banks may name an empty slot (a cart ejected without a
    // reset); the bus reads 0 from it, so such states are still valid.
    let selected_cart = match r.u8()? {
        0xFF => None,
        s @ 0..=1 => Some(s as usize),
        s => return Err(invalid(format!("cartridge selection {s} is out of range"))),
    };
    let mut banks = [Bank {
        source: BankSource::Kernel,
        offset: 0,
    }; 4];
    for (i, bank) in banks.iter_mut().enumerate() {
        let source = match r.u8()? {
            0 => BankSource::Kernel,
            s @ 1..=2 => BankSource::Cart(s as usize - 1),
            s => return Err(invalid(format!("MMU bank {i} source {s} is unknown"))),
        };
        let offset = r.u32()?;
        let limit = match source {
            BankSource::Kernel => 0x1F << 13,
            BankSource::Cart(_) => 0xFF << 13,
        };
        if offset & 0x1FFF != 0 || offset > limit {
            return Err(invalid(format!(
                "MMU bank {i} offset {offset:X} is invalid"
            )));
        }
        *bank = Bank { source, offset };
    }
    Ok((selected_cart, banks))
}

/// The two timers, checked against their control registers in `ram`.
fn timers(r: &mut Reader<'_>, ram: &[u8; RAM_SIZE]) -> Result<[Timer; 2], StateError> {
    let mut timers = [Timer::default(); 2];
    for (i, t) in timers.iter_mut().enumerate() {
        t.enabled = r.bool("timer enabled")?;
        t.prescale_max = r.u32()?;
        t.prescale_count = r.u32()?;
        t.upcounter_max = r.u8()?;
        let control_reg = if i == 0 {
            crate::regs::TM0C
        } else {
            crate::regs::TM1C
        };
        let limit = TIMER_LIMIT[(ram[control_reg as usize] & 7) as usize];
        let current_max = limit * crate::bus::TIMER_UNITS_PER_PERIPHERAL_CYCLE;
        let valid = if t.prescale_max == 0 {
            !t.enabled && t.prescale_count == 0
        } else if t.prescale_max == current_max && t.prescale_count < current_max {
            true
        } else if [limit, limit * 2, limit / 2].contains(&t.prescale_max)
            && t.prescale_count < t.prescale_max
        {
            // Earlier states counted whole CPU cycles: selection 0 once took
            // two cycles, and selections 1-7 half their current periods.
            // Preserve fractional progress when converting to the fitted
            // peripheral clock.
            t.prescale_count =
                (t.prescale_count as u64 * current_max as u64 / t.prescale_max as u64) as u32;
            t.prescale_max = current_max;
            true
        } else {
            false
        };
        if !valid {
            return Err(invalid(format!("timer {i} prescaler state is invalid")));
        }
    }
    Ok(timers)
}

/// The interrupt requests and the clock timer.
fn clock(r: &mut Reader<'_>) -> Result<(u16, Option<u64>, u64), StateError> {
    let irq_requests = r.u16()?;
    if irq_requests >> 11 != 0 {
        return Err(invalid(format!(
            "interrupt request mask {irq_requests:04X} has undefined lines"
        )));
    }
    let has_clock = r.bool("clock timer")?;
    let period = r.u64()?;
    let clock_timer_count = r.u64()?;
    let clock_timer_period = has_clock.then_some(period);
    let max_period = 60 * CPU_HZ;
    let clock_valid = match clock_timer_period {
        Some(p) => (p == CPU_HZ || p == max_period) && clock_timer_count < p,
        None => clock_timer_count < max_period,
    };
    if !clock_valid {
        return Err(invalid("clock timer state is invalid"));
    }
    Ok((irq_requests, clock_timer_period, clock_timer_count))
}

/// The sound generators and the sample accumulator.
fn audio(r: &mut Reader<'_>) -> Result<crate::audio::AudioState, StateError> {
    let audio = crate::audio::AudioState {
        phase: [r.u64()?, r.u64()?, r.u64()?],
        position: r.array()?,
        noise: r.u16()?,
        sample_phase: r.u64()?,
        integral: i64::from_le_bytes(r.array()?),
    };
    if audio.phase.iter().any(|&p| p >= crate::audio::MAX_PHASE)
        || audio.position.iter().any(|&p| p >= 32)
        || audio.noise == 0
        || audio.noise > 0x7fff
        || audio.sample_phase >= crate::audio::MASTER_HZ
        || audio.integral.unsigned_abs() > crate::audio::MAX_LEVEL * audio.sample_phase
    {
        return Err(invalid(
            "audio phase, noise sequence or sample accumulator is invalid",
        ));
    }
    Ok(audio)
}

/// The highest frame number a state may hold: about 580 years of play. Near
/// the end of the 64-bit cycle range the machine could not run on.
pub(super) const MAX_FRAME: u64 = 1 << 40;

/// The cycle and frame counters and the last framebuffer.
fn frame(r: &mut Reader<'_>) -> Result<(u64, u64, Box<[u8; FRAMEBUFFER_LEN]>), StateError> {
    let cycles = r.u64()?;
    let frame = r.u64()?;
    let frame_ok = match (checked_vblank_cycle(frame), frame.checked_add(1)) {
        (Some(start), Some(next)) => {
            checked_vblank_cycle(next).is_some_and(|end| start <= cycles && cycles < end)
        }
        _ => false,
    };
    if frame > MAX_FRAME {
        return Err(invalid(format!("frame number {frame} is too large")));
    }
    if !frame_ok {
        return Err(invalid(format!(
            "cycle count {cycles} does not belong to frame {frame}"
        )));
    }
    let framebuffer = r.boxed::<FRAMEBUFFER_LEN>()?;
    if framebuffer.iter().any(|&p| p as usize >= PENS.len()) {
        return Err(invalid("framebuffer contains an unknown pen"));
    }
    Ok((cycles, frame, framebuffer))
}

/// The cartridge launch state and frame owner (version 6 on).
fn launch(r: &mut Reader<'_>, version: u32) -> Result<(LaunchState, FrameOwner), StateError> {
    let (launch, frame_owner) = if version >= 6 {
        let launch = match r.u8()? {
            0 => LaunchState::Bios,
            1 => LaunchState::Launched,
            2 => LaunchState::Unknown,
            v => return Err(invalid(format!("cartridge launch state {v} is invalid"))),
        };
        let owner = match r.u8()? {
            0 => FrameOwner::Bios,
            1 => FrameOwner::Cartridge,
            2 => FrameOwner::Unknown,
            v => return Err(invalid(format!("frame owner {v} is invalid"))),
        };
        (launch, owner)
    } else {
        (LaunchState::Unknown, FrameOwner::Unknown)
    };
    Ok((launch, frame_owner))
}

/// The CPU overclock and its remainder (version 13 on).
fn overclock(r: &mut Reader<'_>, version: u32) -> Result<(u32, u32), StateError> {
    let overclock = if version >= 13 {
        let percent = u32::from(r.u16()?);
        let remainder = u32::from(r.u16()?);
        let range = crate::system::OVERCLOCK_MIN..=crate::system::OVERCLOCK_MAX;
        if !range.contains(&percent) || remainder >= percent {
            return Err(invalid(format!(
                "overclock {percent}% with remainder {remainder} is invalid"
            )));
        }
        (percent, remainder)
    } else {
        (crate::system::OVERCLOCK_STOCK, 0)
    };
    Ok(overclock)
}

/// The undo log and the blit shift (version 14 on).
fn undo_and_blit_shift(
    r: &mut Reader<'_>,
    version: u32,
) -> Result<(UndoLog, Option<(i32, i32)>), StateError> {
    let (undo, blit_shift) = if version >= 14 {
        let undo = if r.bool("undo log")? {
            let count = usize::from(r.u16()?);
            if count > MAX_UNDO_ENTRIES {
                return Err(invalid(format!("undo log of {count} entries is too long")));
            }
            let mut log = Vec::with_capacity(count);
            for _ in 0..count {
                let addr = r.u16()?;
                let old = r.u8()?;
                let general = matches!(addr, 0x0080..=0x03FF | 0xE000..=0xFFFF);
                if !general || log.last().is_some_and(|&(last, _)| last >= addr) {
                    return Err(invalid(format!("undo log address {addr:04X} is invalid")));
                }
                log.push((addr, old));
            }
            Some(log)
        } else {
            None
        };
        let blit_shift = if r.bool("blit shift")? {
            let x = i32::from(r.u16()? as i16);
            let y = i32::from(r.u16()? as i16);
            if x.abs() > MAX_BLIT_SHIFT || y.abs() > MAX_BLIT_SHIFT {
                return Err(invalid(format!("blit shift ({x}, {y}) is out of range")));
            }
            Some((x, y))
        } else {
            None
        };
        (undo, blit_shift)
    } else {
        (None, None)
    };
    Ok((undo, blit_shift))
}

/// The enhancement sections, which run to the end of the payload.
fn sections(r: &mut Reader<'_>, version: u32) -> Result<Vec<StateSection>, StateError> {
    // Versions 7-11 stored Sonic Jam state after the machine fields; it is
    // handed on, uninterpreted, to whichever enhancement wrote it.
    let mut sections = Vec::new();
    if (7..12).contains(&version) {
        sections.push(StateSection {
            tag: LEGACY_TAG.to_owned(),
            state_version: version,
            data: r.bytes(r.data.len() - r.pos)?.to_vec(),
        });
    } else if version >= 12 {
        for _ in 0..r.u8()? {
            let tag_len = r.u8()?;
            let tag = std::str::from_utf8(r.bytes(usize::from(tag_len))?)
                .map_err(|_| invalid("enhancement section tag is not UTF-8"))?
                .to_owned();
            if tag.is_empty()
                || tag == LEGACY_TAG
                || sections.iter().any(|s: &StateSection| s.tag == tag)
            {
                return Err(invalid(format!(
                    "enhancement section tag {tag:?} is invalid"
                )));
            }
            let len = r.u32()? as usize;
            sections.push(StateSection {
                tag,
                state_version: version,
                data: r.bytes(len)?.to_vec(),
            });
        }
    }
    Ok(sections)
}
