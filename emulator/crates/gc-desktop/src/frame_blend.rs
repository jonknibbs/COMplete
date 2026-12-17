//! Video > Frame pacing > Frame blending.
//!
//! On a display whose refresh is no whole multiple of the console's 59.73 Hz
//! (144 Hz, say), frames stay on screen for two refreshes, then three, and
//! motion judders. With blending on, each refresh shows a mix of the last two
//! frames weighted by how far it lies between their deadlines (see
//! [`crate::pacing::FramePacer::phase`]), so motion moves evenly at the cost of
//! one frame of delay.

/// The last two frames and the picture mixed from them.
#[derive(Default)]
pub(crate) struct FrameBlend {
    previous: Vec<u8>,
    current: Vec<u8>,
    /// The emulated frame number `current` came from.
    frame: Option<u64>,
    mixed: Vec<u8>,
}

impl FrameBlend {
    /// The picture to show for `rgba`, emulated frame `frame`: `rgba` itself
    /// without a `phase`, else the mix from the frame before toward it.
    pub(crate) fn apply<'a>(
        &'a mut self,
        rgba: &'a [u8],
        frame: u64,
        phase: Option<f32>,
    ) -> &'a [u8] {
        let Some(phase) = phase else {
            self.frame = None;
            return rgba;
        };
        match self.frame {
            Some(last) if last == frame => copy(&mut self.current, rgba),
            // The next frame: the one shown becomes the one to blend from.
            Some(last) if last + 1 == frame && self.current.len() == rgba.len() => {
                std::mem::swap(&mut self.previous, &mut self.current);
                copy(&mut self.current, rgba);
            }
            // A first frame, or a jump (state load, reset, rewind): no blend.
            _ => {
                copy(&mut self.previous, rgba);
                copy(&mut self.current, rgba);
            }
        }
        self.frame = Some(frame);
        let weight = (phase.clamp(0.0, 1.0) * 256.0).round() as u16;
        self.mixed.clear();
        self.mixed
            .extend(self.previous.iter().zip(&self.current).map(|(&from, &to)| {
                let mixed = (u16::from(from) * (256 - weight) + u16::from(to) * weight + 128) >> 8;
                mixed as u8
            }));
        &self.mixed
    }
}

/// Makes `to` a copy of `from`, reusing its allocation.
fn copy(to: &mut Vec<u8>, from: &[u8]) {
    to.clear();
    to.extend_from_slice(from);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blends_from_the_last_frame_by_phase() {
        let mut blend = FrameBlend::default();
        assert_eq!(
            blend.apply(&[0, 200], 1, Some(0.5)),
            &[0, 200],
            "first frame as is"
        );
        assert_eq!(
            blend.apply(&[100, 0], 2, Some(0.0)),
            &[0, 200],
            "phase 0 is the last frame"
        );
        assert_eq!(blend.apply(&[100, 0], 2, Some(0.5)), &[50, 100]);
        assert_eq!(blend.apply(&[100, 0], 2, Some(1.0)), &[100, 0]);
    }

    #[test]
    fn jumps_and_no_phase_show_the_frame_as_is() {
        let mut blend = FrameBlend::default();
        blend.apply(&[0], 1, Some(0.5));
        assert_eq!(
            blend.apply(&[200], 9, Some(0.5)),
            &[200],
            "a state load does not blend"
        );
        assert_eq!(blend.apply(&[100], 10, None), &[100]);
        assert_eq!(
            blend.apply(&[50], 11, Some(0.5)),
            &[50],
            "blending starts afresh"
        );
    }
}
