use eframe::egui::{Color32, ColorImage, Pos2, Rect};
use gc_core::System;

use super::MemoryRegion;

pub(crate) const COLUMNS: usize = 64;
pub(crate) const PAGE_BYTES: usize = COLUMNS * COLUMNS;
const DECAY_PER_SAMPLE: u8 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum HeatMapMode {
    #[default]
    Changes,
    Values,
}

#[derive(Default)]
pub(crate) struct HeatMap {
    region: Option<MemoryRegion>,
    start: usize,
    last_cycles: u64,
    values: Vec<u8>,
    heat: Vec<u8>,
}

impl HeatMap {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn sample(&mut self, system: &System, region: MemoryRegion, start: usize) {
        let count = region.len(system).saturating_sub(start).min(PAGE_BYTES);
        if self.region != Some(region)
            || self.start != start
            || self.values.len() != count
            || system.cycles() < self.last_cycles
        {
            self.region = Some(region);
            self.start = start;
            self.last_cycles = system.cycles();
            self.values = (start..start + count)
                .map(|offset| {
                    region
                        .read(system, offset)
                        .expect("heat map range is within the selected region")
                })
                .collect();
            self.heat = vec![0; count];
            return;
        }

        let advanced = system.cycles() != self.last_cycles;
        for (index, (previous, heat)) in self.values.iter_mut().zip(&mut self.heat).enumerate() {
            if advanced {
                *heat = heat.saturating_sub(DECAY_PER_SAMPLE);
            }
            let current = region
                .read(system, start + index)
                .expect("heat map range is within the selected region");
            if current != *previous {
                *heat = u8::MAX;
                *previous = current;
            }
        }
        self.last_cycles = system.cycles();
    }

    pub(crate) fn len(&self) -> usize {
        self.values.len()
    }

    pub(crate) fn active_count(&self) -> usize {
        self.heat.iter().filter(|&&heat| heat > 0).count()
    }

    pub(crate) fn value(&self, index: usize) -> Option<u8> {
        self.values.get(index).copied()
    }

    pub(crate) fn image(&self, mode: HeatMapMode) -> ColorImage {
        let rows = self.values.len().div_ceil(COLUMNS).max(1);
        let mut image = ColorImage::new([COLUMNS, rows], Color32::from_rgb(28, 30, 36));
        for (index, pixel) in image.pixels.iter_mut().enumerate().take(self.values.len()) {
            *pixel = match mode {
                HeatMapMode::Changes => activity_colour(self.heat[index]),
                HeatMapMode::Values => Color32::from_gray(self.values[index]),
            };
        }
        image
    }
}

fn activity_colour(heat: u8) -> Color32 {
    const STOPS: [[u8; 3]; 5] = [
        [16, 23, 34],
        [39, 81, 137],
        [141, 75, 156],
        [236, 112, 62],
        [255, 239, 140],
    ];
    let position = usize::from(heat) * (STOPS.len() - 1);
    let index = position / 255;
    let fraction = (position % 255) as u16;
    let next = (index + 1).min(STOPS.len() - 1);
    let blend = |channel: usize| {
        let a = u16::from(STOPS[index][channel]);
        let b = u16::from(STOPS[next][channel]);
        ((a * (255 - fraction) + b * fraction) / 255) as u8
    };
    Color32::from_rgb(blend(0), blend(1), blend(2))
}

pub(crate) fn index_at(rect: Rect, pos: Pos2, count: usize) -> Option<usize> {
    if !rect.contains(pos) || rect.width() <= 0.0 || rect.height() <= 0.0 || count == 0 {
        return None;
    }
    let rows = count.div_ceil(COLUMNS);
    let column = ((pos.x - rect.left()) * COLUMNS as f32 / rect.width()) as usize;
    let row = ((pos.y - rect.top()) * rows as f32 / rect.height()) as usize;
    if column >= COLUMNS || row >= rows {
        return None;
    }
    let index = row * COLUMNS + column;
    (index < count).then_some(index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gc_core::Bios;
    use gc_core::bios::{INTERNAL_SIZE, KERNEL_SIZE};

    fn system() -> System {
        let bios = Bios::from_bytes(&[0; INTERNAL_SIZE], &[0; KERNEL_SIZE]).unwrap();
        System::with_registry(bios, gc_enhance::REGISTRY)
    }

    #[test]
    fn changes_are_sampled_without_mutating_the_machine_or_fading_when_paused() {
        let mut system = system();
        let framebuffer = system.framebuffer().to_vec();
        let mut map = HeatMap::default();
        map.sample(&system, MemoryRegion::Ram, 0);
        assert_eq!(map.len(), 0x400);
        assert_eq!(map.active_count(), 0);

        system.bus_mut().ram_mut()[0x90] = 0x5A;
        map.sample(&system, MemoryRegion::Ram, 0);
        assert_eq!(map.value(0x90), Some(0x5A));
        assert_eq!(map.heat[0x90], 255);
        assert_eq!(map.active_count(), 1);
        map.sample(&system, MemoryRegion::Ram, 0);
        assert_eq!(map.heat[0x90], 255);
        system.test_set_cycles(system.cycles() + 1);
        map.sample(&system, MemoryRegion::Ram, 0);
        assert_eq!(map.heat[0x90], 251);
        for _ in 0..64 {
            system.test_set_cycles(system.cycles() + 1);
            map.sample(&system, MemoryRegion::Ram, 0);
        }
        assert_eq!(map.active_count(), 0);
        assert_eq!(system.bus().ram()[0x90], 0x5A);
        assert_eq!(system.framebuffer().as_slice(), framebuffer);
        assert_eq!(system.watch_hit(), None);
    }

    #[test]
    fn changing_regions_pages_or_rewinding_restarts_the_baseline() {
        let mut system = system();
        let mut map = HeatMap::default();
        system.bus_mut().vram_mut()[0] = 0x10;
        system.bus_mut().vram_mut()[PAGE_BYTES] = 0x20;
        map.sample(&system, MemoryRegion::Vram, 0);
        system.bus_mut().vram_mut()[0] = 0x11;
        system.test_set_cycles(10);
        map.sample(&system, MemoryRegion::Vram, 0);
        assert_eq!(map.active_count(), 1);

        map.sample(&system, MemoryRegion::Vram, PAGE_BYTES);
        assert_eq!(map.value(0), Some(0x20));
        assert_eq!(map.active_count(), 0);
        map.sample(&system, MemoryRegion::Ram, 0);
        assert_eq!(map.active_count(), 0);
        system.bus_mut().ram_mut()[0] = 0x44;
        system.test_set_cycles(5);
        map.sample(&system, MemoryRegion::Ram, 0);
        assert_eq!(map.value(0), Some(0x44));
        assert_eq!(map.active_count(), 0);
    }

    #[test]
    fn maps_values_and_activity_to_distinct_colours() {
        let mut system = system();
        let mut map = HeatMap::default();
        system.bus_mut().ram_mut()[0] = 0;
        system.bus_mut().ram_mut()[1] = 255;
        map.sample(&system, MemoryRegion::Ram, 0);
        let values = map.image(HeatMapMode::Values);
        assert_eq!(values.size, [64, 16]);
        assert_eq!(values.pixels[0], Color32::BLACK);
        assert_eq!(values.pixels[1], Color32::WHITE);

        system.bus_mut().ram_mut()[0] = 1;
        map.sample(&system, MemoryRegion::Ram, 0);
        let activity = map.image(HeatMapMode::Changes);
        assert_eq!(activity.pixels[0], Color32::from_rgb(255, 239, 140));
        assert_eq!(activity.pixels[1], Color32::from_rgb(16, 23, 34));
    }

    #[test]
    fn hit_testing_covers_edges_and_rejects_padding() {
        let rect = Rect::from_min_size(Pos2::new(10.0, 20.0), eframe::egui::vec2(640.0, 20.0));
        assert_eq!(index_at(rect, Pos2::new(15.0, 25.0), 65), Some(0));
        assert_eq!(index_at(rect, Pos2::new(645.0, 25.0), 65), Some(63));
        assert_eq!(index_at(rect, Pos2::new(15.0, 35.0), 65), Some(64));
        assert_eq!(index_at(rect, Pos2::new(25.0, 35.0), 65), None);
        assert_eq!(index_at(rect, Pos2::new(650.0, 25.0), 65), None);
        assert_eq!(index_at(rect, Pos2::new(15.0, 40.0), 65), None);
        assert_eq!(index_at(rect, Pos2::new(9.0, 20.0), 65), None);
        assert_eq!(index_at(rect, Pos2::new(15.0, 25.0), 0), None);
    }
}
