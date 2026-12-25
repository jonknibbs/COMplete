//! Sound mixed in batches inside a run loop (`audio/deferred.rs`) is the
//! sound mixed after every step: `System::step` mixes each step before it
//! returns, `System::run_frame` only when it must.

use gc_core::audio::RenderOptions;
use gc_core::cpu::StepInfo;
use gc_core::enhance::{Enhancement, Registry, StepCtx};
use gc_core::{Bios, System, regs};

fn open_bios() -> Bios {
    Bios::from_bytes(
        include_bytes!("../../../demo/open-internal.bin"),
        include_bytes!("../../../demo/open-kernel.bin"),
    )
    .unwrap()
}

/// Plays notes by writing the sound registers through the enhancements'
/// view of RAM, which the CPU's bus never sees.
#[derive(Default)]
struct Notes {
    steps: usize,
}

impl Enhancement for Notes {
    fn id(&self) -> &'static str {
        "test/notes"
    }

    fn uses_cpu_hooks(&self) -> bool {
        true
    }

    fn after_step(&mut self, ctx: &mut StepCtx, _info: &StepInfo) {
        self.steps += 1;
        if self.steps.is_multiple_of(701) {
            let ram = ctx.game.ram_mut();
            ram[usize::from(regs::SGC)] = 0x81;
            ram[usize::from(regs::SG0L)] = 31;
            ram[usize::from(regs::SG0TL)] = 60 + (self.steps / 701 % 150) as u8;
            ram[usize::from(regs::SG0W0) + self.steps % 16] = self.steps as u8;
        }
    }
}

const NOTES: Registry = Registry {
    create: |_| Some(Box::new(Notes::default())),
    always_on: &["test/notes"],
    ids: &["test/notes"],
};

/// Runs `frames` frames both ways; the raw mix, the enhanced speaker signal
/// and the machine must match in every frame.
fn assert_batches_match_steps(registry: Registry, frames: u64) {
    for enhanced in [false, true] {
        let start = || {
            let mut system = System::with_registry(open_bios(), registry);
            let audio = system.audio_mut();
            audio.set_capture(true);
            if enhanced {
                audio.set_render_options(RenderOptions {
                    band_limited: true,
                    interpolate_samples: true,
                    smooth_waves: true,
                    stereo_width: 60,
                });
            }
            system
        };
        let drain = |system: &mut System| -> Vec<[i32; 2]> {
            let audio = system.audio_mut();
            if enhanced {
                audio.drain_speaker_frames().collect()
            } else {
                audio.drain_samples().map(|s| [i32::from(s); 2]).collect()
            }
        };
        let (mut batched, mut stepped) = (start(), start());
        let mut heard = false;
        for frame in 1..=frames {
            batched.run_frame();
            while stepped.frame() < frame {
                stepped.step();
            }
            let sound = drain(&mut batched);
            assert!(sound == drain(&mut stepped), "frame {frame}, enhanced {enhanced}");
            heard |= sound.iter().any(|&[left, _]| left != 0);
        }
        assert!(heard, "nothing was played");
        assert_eq!(batched.save_state(), stepped.save_state());
    }
}

#[test]
fn the_cpus_sound_writes_land_where_they_were_made() {
    assert_batches_match_steps(Registry::NONE, 300);
}

#[test]
fn an_enhancements_sound_writes_land_where_they_were_made() {
    assert_batches_match_steps(NOTES, 60);
}
