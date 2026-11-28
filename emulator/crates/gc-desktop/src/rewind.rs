//! Rewind: in-memory save states taken every couple of seconds of play,
//! keeping the last half minute. Each rewind steps back to an earlier one.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use eframe::egui;

/// Emulated frames between snapshots (about two seconds).
pub(crate) const SNAPSHOT_INTERVAL: u64 = 120;

/// Snapshots kept: 15 × 2 s = 30 s of history.
pub(crate) const SNAPSHOT_CAPACITY: usize = 15;

/// A snapshot taken less than this many frames ago is skipped when rewinding,
/// so a press just after a snapshot still goes back a noticeable distance.
pub(crate) const MIN_REWIND_FRAMES: u64 = 30;

/// While rewind is held, one snapshot is stepped back this often (each step
/// is [`SNAPSHOT_INTERVAL`] frames, so about six times real speed).
pub(crate) const HOLD_STEP: Duration = Duration::from_millis(350);

/// Rewind is being held down.
pub(crate) struct Hold {
    /// Emulated frame when the hold began, to show how far it has gone back.
    pub(crate) start_frame: u64,
    pub(crate) next_step: Instant,
}

pub(crate) struct Snapshot {
    pub(crate) frame: u64,
    pub(crate) state: Vec<u8>,
}

#[derive(Default)]
pub(crate) struct RewindBuffer {
    snapshots: VecDeque<Snapshot>,
}

impl RewindBuffer {
    pub(crate) fn clear(&mut self) {
        self.snapshots.clear();
    }

    pub(crate) fn len(&self) -> usize {
        self.snapshots.len()
    }

    /// Whether a snapshot is due at `frame`. A frame counter that went
    /// backwards (the machine was replaced or restored behind our back)
    /// invalidates the history.
    pub(crate) fn due(&mut self, frame: u64) -> bool {
        match self.snapshots.back() {
            Some(last) if frame < last.frame => {
                self.clear();
                true
            }
            Some(last) => frame - last.frame >= SNAPSHOT_INTERVAL,
            None => true,
        }
    }

    pub(crate) fn push(&mut self, frame: u64, state: Vec<u8>) {
        if self.snapshots.len() == SNAPSHOT_CAPACITY {
            self.snapshots.pop_front();
        }
        self.snapshots.push_back(Snapshot { frame, state });
    }

    /// The snapshot to rewind to from `frame`: the newest one at least
    /// [`MIN_REWIND_FRAMES`] older (or the oldest there is). Snapshots newer
    /// than it are discarded; it stays in the buffer so the next rewind goes
    /// further back.
    pub(crate) fn rewind(&mut self, frame: u64) -> Option<&Snapshot> {
        while self.snapshots.len() > 1
            && self
                .snapshots
                .back()
                .is_some_and(|last| last.frame + MIN_REWIND_FRAMES > frame)
        {
            self.snapshots.pop_back();
        }
        self.snapshots.back().filter(|last| last.frame <= frame)
    }

    /// Seconds of history available from `frame`.
    pub(crate) fn seconds_available(&self, frame: u64, fps: f64) -> f64 {
        self.snapshots.front().map_or(0.0, |oldest| {
            frame.saturating_sub(oldest.frame) as f64 / fps
        })
    }
}

/// Draws the rewind indicator over the screen: a dimmed picture, a badge
/// with how far play has gone back, and a bar of the history still left.
pub(crate) fn paint_overlay(
    painter: &egui::Painter,
    screen: egui::Rect,
    rewound_seconds: f64,
    seconds_left: f64,
) {
    use egui::{Align2, Color32, FontId, Pos2, Rect, Shape, Stroke, Vec2, pos2, vec2};
    let unit = (screen.height() / 160.0).max(1.0);
    let accent = Color32::from_rgb(255, 196, 64);
    painter.rect_filled(screen, 0.0, Color32::from_black_alpha(70));

    // Badge: two left-pointing triangles and the distance rewound.
    let margin = 6.0 * unit;
    let text = if seconds_left < 0.05 {
        format!("REWIND  -{rewound_seconds:.1} s  (start of history)")
    } else {
        format!("REWIND  -{rewound_seconds:.1} s")
    };
    let font = FontId::proportional(10.0 * unit);
    let galley = painter.layout_no_wrap(text, font, accent);
    let icon = 8.0 * unit;
    let badge = Rect::from_min_size(
        screen.min + Vec2::splat(margin),
        vec2(
            icon * 2.0 + galley.size().x + 12.0 * unit,
            galley.size().y + 6.0 * unit,
        ),
    );
    painter.rect_filled(badge, 3.0 * unit, Color32::from_black_alpha(180));
    let mid = badge.center().y;
    for i in 0..2 {
        let right = badge.left() + 4.0 * unit + icon * (i + 1) as f32;
        painter.add(Shape::convex_polygon(
            vec![
                pos2(right, mid - icon / 2.0),
                pos2(right, mid + icon / 2.0),
                pos2(right - icon, mid),
            ],
            accent,
            Stroke::NONE,
        ));
    }
    painter.galley(
        Pos2::new(
            badge.left() + icon * 2.0 + 8.0 * unit,
            mid - galley.size().y / 2.0,
        ),
        galley,
        accent,
    );

    // History bar along the bottom edge.
    let capacity = (SNAPSHOT_CAPACITY as u64 * SNAPSHOT_INTERVAL) as f64 / crate::ui::TARGET_FPS;
    let fraction = (seconds_left / capacity).clamp(0.0, 1.0) as f32;
    let track = Rect::from_min_max(
        pos2(
            screen.left() + margin,
            screen.bottom() - margin - 4.0 * unit,
        ),
        pos2(screen.right() - margin, screen.bottom() - margin),
    );
    painter.rect_filled(track, 2.0 * unit, Color32::from_black_alpha(180));
    let mut filled = track;
    filled.set_width(track.width() * fraction);
    painter.rect_filled(filled, 2.0 * unit, accent);
    painter.text(
        pos2(track.right(), track.top() - 2.0 * unit),
        Align2::RIGHT_BOTTOM,
        format!("{seconds_left:.0} s left"),
        FontId::proportional(8.0 * unit),
        Color32::WHITE,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(frames: impl IntoIterator<Item = u64>) -> RewindBuffer {
        let mut buffer = RewindBuffer::default();
        for frame in frames {
            assert!(buffer.due(frame));
            buffer.push(frame, frame.to_le_bytes().to_vec());
        }
        buffer
    }

    #[test]
    fn snapshots_every_interval_and_keeps_thirty_seconds() {
        let mut buffer = RewindBuffer::default();
        for frame in 0..=40 * 60 {
            if buffer.due(frame) {
                buffer.push(frame, Vec::new());
            }
        }
        assert_eq!(buffer.len(), SNAPSHOT_CAPACITY);
        let history = buffer.seconds_available(40 * 60, 60.0);
        assert!((28.0..=30.0).contains(&history), "{history}");
    }

    #[test]
    fn each_rewind_steps_back_one_snapshot() {
        let mut buffer = filled([0, 120, 240, 360]);
        // Just after a snapshot: skip it and go to the one before.
        assert_eq!(buffer.rewind(365).unwrap().frame, 240);
        // Now at frame 240: the next press goes further back.
        assert_eq!(buffer.rewind(240).unwrap().frame, 120);
        assert_eq!(buffer.rewind(120).unwrap().frame, 0);
        // The oldest snapshot stays available.
        assert_eq!(buffer.rewind(0).unwrap().frame, 0);
        assert_eq!(buffer.len(), 1);
    }

    #[test]
    fn rewinds_to_the_latest_snapshot_when_it_is_old_enough() {
        let mut buffer = filled([0, 120]);
        assert_eq!(buffer.rewind(200).unwrap().frame, 120);
    }

    #[test]
    fn a_frame_counter_going_backwards_clears_the_history() {
        let mut buffer = filled([500, 620]);
        assert!(buffer.due(10));
        assert_eq!(buffer.len(), 0);
        assert!(RewindBuffer::default().rewind(10).is_none());
    }
}
