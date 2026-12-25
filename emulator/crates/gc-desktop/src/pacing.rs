//! When emulated frames run against the display's refresh.
//!
//! The console makes 59.73 frames a second. By default each frame has a
//! deadline one period after the last and runs on the refresh nearest it, so
//! game speed follows real time whatever the display. On a 60, 120 or 240 Hz
//! display that still holds one frame for an extra refresh every few seconds,
//! a visible hitch in scrolling games. Video > Frame pacing > Sync to display
//! instead runs exactly one frame every whole number of refreshes when the
//! refresh rate is within [`SYNC_TOLERANCE`] of a multiple of the frame rate;
//! the game then runs that much off real time, and [`FramePacer::speed`] tells
//! the audio output to play its samples at the same rate.
//!
//! Fast-forward and slow motion ([`FramePacer::set_rate`]) shorten or
//! lengthen the period between frames; display sync waits while they are on.

use std::time::{Duration, Instant};

use crate::ui::{MAX_FRAMES_PER_UPDATE, TARGET_FPS};

/// Shortest and longest display refresh interval [`PresentClock`] will track.
const PRESENT_INTERVAL_RANGE: (f64, f64) = (1.0 / 400.0, 1.0 / 20.0);

/// How far off real time display sync may run the game: 1% covers 60 Hz
/// (0.45% fast), 59.94 Hz, 120 Hz and 240 Hz, but not 75 or 144 Hz.
pub(crate) const SYNC_TOLERANCE: f64 = 0.01;

/// The most refreshes one synced frame may span (four: a 240 Hz display).
const MAX_SYNC_MULTIPLE: f64 = 4.0;

/// The length of one emulated frame at normal speed.
fn frame_period() -> Duration {
    Duration::from_secs_f64(1.0 / TARGET_FPS)
}

/// The most frames one update may run at game speed `rate`: twice what a
/// 60 Hz display needs, so a late update catches up, and never under
/// [`MAX_FRAMES_PER_UPDATE`].
pub(crate) fn max_frames_per_update(rate: f64) -> u32 {
    ((rate * 2.0).ceil() as u32).max(MAX_FRAMES_PER_UPDATE)
}

/// Smooths the times at which vsync-paced updates arrive onto a regular
/// refresh grid.
///
/// Updates arrive a millisecond or two either side of the display refresh, and
/// on a 120 Hz display the 59.73 Hz frame deadlines sit close to a refresh
/// boundary for long stretches; deciding against the raw clock then flips
/// frames between one and three refreshes on screen (visible judder). Deciding
/// against this filtered clock keeps the cadence steady while the long-term
/// rate still follows real time. Irregular updates (paused, vsync off, window
/// blocked) unlock it and it returns the raw time.
pub(crate) struct PresentClock {
    last: Option<Instant>,
    interval: f64,
    locked: bool,
    /// Refreshes since the previous update, while locked; otherwise 0.
    steps: u32,
}

impl PresentClock {
    pub(crate) fn new() -> Self {
        Self {
            last: None,
            interval: 1.0 / 60.0,
            locked: false,
            steps: 0,
        }
    }

    /// Records an update at `now` and returns its time snapped to the refresh grid.
    pub(crate) fn tick(&mut self, now: Instant) -> Instant {
        let (min, max) = PRESENT_INTERVAL_RANGE;
        let Some(last) = self.last else {
            self.last = Some(now);
            return now;
        };
        let dt = if now >= last {
            (now - last).as_secs_f64()
        } else {
            -(last - now).as_secs_f64()
        };
        let steps = (dt / self.interval).round();
        let error = dt - steps * self.interval;
        if (1.0..=4.0).contains(&steps) && error.abs() < 0.4 * self.interval {
            self.interval = (self.interval + 0.002 * error / steps).clamp(min, max);
            let filtered = last + Duration::from_secs_f64(steps * self.interval + 0.05 * error);
            self.locked = true;
            self.steps = steps as u32;
            self.last = Some(filtered);
            filtered
        } else {
            if dt > 0.0 {
                self.interval = (0.8 * self.interval + 0.2 * dt).clamp(min, max);
            }
            self.locked = false;
            self.steps = 0;
            self.last = Some(now);
            now
        }
    }

    /// The display refresh interval, while updates are arriving on a steady grid.
    pub(crate) fn interval(&self) -> Option<Duration> {
        self.locked.then(|| Duration::from_secs_f64(self.interval))
    }

    /// Refreshes since the previous update, while updates arrive on a steady grid.
    fn steps(&self) -> u32 {
        self.steps
    }
}

/// Display sync in effect: one frame every `per_frame` refreshes.
#[derive(Clone, Copy, Debug)]
struct DisplaySync {
    per_frame: u32,
    /// The display's refresh interval in seconds.
    interval: f64,
    /// Refreshes counted toward frames not yet run.
    owed: u32,
    /// When sync took effect, on the refresh grid, and refreshes since: their
    /// ratio is a steadier refresh interval than the clock's, for
    /// [`FramePacer::speed`], which audio must follow for minutes on end.
    since: Instant,
    refreshes: u64,
}

impl DisplaySync {
    /// The whole number of refreshes per frame for a refresh `interval`, when
    /// that runs the game within [`SYNC_TOLERANCE`] of real time.
    fn multiple(interval: Duration) -> Option<u32> {
        let ratio = frame_period().as_secs_f64() / interval.as_secs_f64();
        let whole = ratio.round();
        ((1.0..=MAX_SYNC_MULTIPLE).contains(&whole)
            && ((ratio - whole) / whole).abs() < SYNC_TOLERANCE)
            .then_some(whole as u32)
    }

    /// The long-run length of a synced frame in seconds.
    fn frame_seconds(&self, present: Instant) -> f64 {
        // Under a few seconds the clock's own estimate is the better one.
        let interval = if self.refreshes >= 240 {
            present.saturating_duration_since(self.since).as_secs_f64() / self.refreshes as f64
        } else {
            self.interval
        };
        f64::from(self.per_frame) * interval
    }
}

/// Decides, each update, whether the next emulated frame is due.
///
/// Each update calls [`Self::begin`], then [`Self::due`] and
/// [`Self::frame_done`] for each frame it runs, then [`Self::end`].
pub(crate) struct FramePacer {
    next_frame_at: Instant,
    clock: PresentClock,
    /// This update's time on the refresh grid.
    present: Instant,
    /// When this update began, on the raw clock.
    began: Instant,
    sync: Option<DisplaySync>,
    /// Game speed against real time: above 1 fast-forwards, below is slow motion.
    rate: f64,
}

impl FramePacer {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            next_frame_at: now,
            clock: PresentClock::new(),
            present: now,
            began: now,
            sync: None,
            rate: 1.0,
        }
    }

    /// The time between frames at the current game speed.
    fn period(&self) -> Duration {
        frame_period().div_f64(self.rate)
    }

    /// Sets the game speed against real time (1 is normal). A change takes
    /// effect within one new period, not when a slow-motion frame was due.
    pub(crate) fn set_rate(&mut self, rate: f64, now: Instant) {
        if rate != self.rate {
            self.rate = rate;
            self.next_frame_at = self.next_frame_at.min(now + self.period());
        }
    }

    /// The next frame is due at once, as after a pause, reset or state load.
    pub(crate) fn restart(&mut self, now: Instant) {
        self.next_frame_at = now;
        if let Some(sync) = &mut self.sync {
            // The next update's refresh makes it due.
            sync.owed = sync.per_frame.saturating_sub(1);
        }
    }

    /// Starts an update at `now`; with `sync_to_display`, locks frames to
    /// the refresh when its rate allows.
    pub(crate) fn begin(&mut self, now: Instant, sync_to_display: bool) {
        self.present = self.clock.tick(now);
        self.began = now;
        let interval = self.clock.interval();
        let multiple = interval
            .filter(|_| sync_to_display && self.rate == 1.0)
            .and_then(DisplaySync::multiple);
        let (Some(interval), Some(per_frame)) = (interval, multiple) else {
            self.sync = None;
            return;
        };
        let interval = interval.as_secs_f64();
        match &mut self.sync {
            Some(sync) if sync.per_frame == per_frame => {
                sync.interval = interval;
                sync.owed += self.clock.steps();
                sync.refreshes += u64::from(self.clock.steps());
            }
            _ => {
                // Carry on from the deadline: a frame that just ran is not
                // followed by another on the next refresh.
                let ahead = self
                    .next_frame_at
                    .saturating_duration_since(self.present)
                    .as_secs_f64();
                let wait = (ahead / interval).round() as u32;
                self.sync = Some(DisplaySync {
                    per_frame,
                    interval,
                    owed: per_frame.saturating_sub(wait),
                    since: self.present,
                    refreshes: 0,
                });
            }
        }
    }

    /// Whether the next frame should run in this update.
    pub(crate) fn due(&self) -> bool {
        match self.sync {
            Some(sync) => sync.owed >= sync.per_frame,
            None => {
                // A frame runs on the refresh nearest its deadline (up to half
                // a refresh early), judged on the smoothed refresh clock so
                // jitter cannot flip it.
                let lead = self.clock.interval().map_or(Duration::ZERO, |interval| {
                    (interval / 2).min(self.period() / 2)
                });
                self.present + lead >= self.next_frame_at
            }
        }
    }

    /// Records that a frame ran.
    pub(crate) fn frame_done(&mut self) {
        match &mut self.sync {
            Some(sync) => {
                sync.owed = sync.owed.saturating_sub(sync.per_frame);
                let left = sync.per_frame.saturating_sub(sync.owed);
                self.next_frame_at =
                    self.present + Duration::from_secs_f64(f64::from(left) * sync.interval);
            }
            None => self.next_frame_at += self.period(),
        }
    }

    /// Ends an update at `now`. Frames more than `slack` overdue (the window
    /// was blocked, or the game paused) are dropped rather than run in a burst.
    /// Fast-forward judges overdue from when the update began: its frames are
    /// due every few milliseconds, so the time spent running this update's
    /// would otherwise count as lateness and hold it under its speed.
    pub(crate) fn end(&mut self, now: Instant, slack: Duration) {
        let now = if self.rate > 1.0 { self.began } else { now };
        if now >= self.next_frame_at + slack {
            self.next_frame_at = now;
        }
        if let Some(sync) = &mut self.sync {
            let catch_up = (slack.as_secs_f64() / sync.interval).round() as u32;
            // A refresh short of due: the next update's makes it due, so a
            // stall ends with one frame, not a burst.
            sync.owed = sync.owed.min(sync.per_frame - 1 + catch_up);
        }
    }

    /// How fast the game runs against real time: the game speed, unless
    /// display sync has moved it to the display's rate.
    pub(crate) fn speed(&self) -> f64 {
        self.sync.map_or(self.rate, |sync| {
            frame_period().as_secs_f64() / sync.frame_seconds(self.present)
        })
    }

    /// Display sync is in effect, with this many refreshes per frame.
    pub(crate) fn synced(&self) -> Option<u32> {
        self.sync.map(|sync| sync.per_frame)
    }

    /// How far this update lies between the last frame's deadline and the
    /// next one's, from 0 to 1, for frame blending; `None` when frames are
    /// synced to the display (nothing to blend), fast-forwarding (frames
    /// pass faster than refreshes) or updates are irregular.
    pub(crate) fn phase(&self) -> Option<f32> {
        if self.sync.is_some() || self.rate > 1.0 || self.clock.interval().is_none() {
            return None;
        }
        let period = self.period().as_secs_f64();
        let ahead = if self.next_frame_at >= self.present {
            (self.next_frame_at - self.present).as_secs_f64()
        } else {
            -(self.present - self.next_frame_at).as_secs_f64()
        };
        Some((1.0 - ahead / period).clamp(0.0, 1.0) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `seconds` of updates at `hz` with jitter and
    /// returns how many refreshes each frame stayed on screen.
    fn holds(hz: f64, sync: bool, seconds: f64) -> (Vec<u32>, FramePacer) {
        let start = Instant::now();
        let mut pacer = FramePacer::new(start);
        let mut seed = 99u32;
        let mut holds = Vec::new();
        let mut since = 0;
        for k in 0..(seconds * hz) as u32 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            // Up to ±1.5 ms, or a fifth of a refresh on a fast display.
            let spread = 0.0015f64.min(0.2 / hz);
            let jitter = (f64::from((seed >> 16) % 3001) / 1500.0 - 1.0) * spread;
            let now = start + Duration::from_secs_f64(0.01 + f64::from(k) / hz + jitter);
            pacer.begin(now, sync);
            since += 1;
            let mut frames = 0;
            while pacer.due() && frames < 4 {
                pacer.frame_done();
                frames += 1;
            }
            pacer.end(now, Duration::ZERO);
            if frames > 0 {
                // Skip the settling second.
                if k as f64 > hz {
                    holds.push(since);
                }
                since = 0;
            }
        }
        (holds, pacer)
    }

    #[test]
    fn sync_holds_every_frame_for_the_same_refreshes() {
        for (hz, per_frame) in [(60.0, 1), (59.94, 1), (120.0, 2), (240.0, 4)] {
            let (holds, pacer) = holds(hz, true, 20.0);
            assert_eq!(pacer.synced(), Some(per_frame), "{hz} Hz");
            assert!(
                holds.iter().all(|&hold| hold == per_frame),
                "{hz} Hz: {holds:?}"
            );
            let speed = hz / f64::from(per_frame) / TARGET_FPS;
            // Within 0.01%: audio drifts under 5 samples a second.
            assert!(
                (pacer.speed() - speed).abs() < 1e-4,
                "{hz} Hz: {}",
                pacer.speed()
            );
        }
    }

    #[test]
    fn without_sync_frames_follow_real_time() {
        // At 120 Hz a frame is held a third refresh about every 3.7 s.
        let (holds, pacer) = holds(120.0, false, 20.0);
        assert_eq!(pacer.synced(), None);
        assert_eq!(pacer.speed(), 1.0);
        let frames = holds.len() as f64;
        let refreshes: u32 = holds.iter().sum();
        let rate = frames / f64::from(refreshes) * 120.0;
        assert!((rate - TARGET_FPS).abs() < 0.05, "{rate}");
        assert!(holds.contains(&3), "{holds:?}");
    }

    #[test]
    fn sync_stays_off_where_no_multiple_is_close() {
        for hz in [75.0, 100.0, 144.0, 165.0] {
            let (holds, pacer) = holds(hz, true, 10.0);
            assert_eq!(pacer.synced(), None, "{hz} Hz");
            let rate = holds.len() as f64 / f64::from(holds.iter().sum::<u32>()) * hz;
            assert!((rate - TARGET_FPS).abs() < 0.1, "{hz} Hz: {rate}");
        }
    }

    /// Frames run in `seconds` of 60 Hz updates at game speed `rate`, each
    /// frame taking a millisecond to emulate.
    fn frames_at_rate(rate: f64, seconds: f64) -> (u32, FramePacer) {
        let start = Instant::now();
        let mut pacer = FramePacer::new(start);
        pacer.set_rate(rate, start);
        let mut frames = 0;
        for k in 0..(seconds * 60.0) as u32 {
            let now = start + Duration::from_secs_f64(f64::from(k) / 60.0);
            pacer.begin(now, true);
            let mut run = 0;
            while pacer.due() && run < max_frames_per_update(rate) {
                pacer.frame_done();
                run += 1;
            }
            pacer.end(now + Duration::from_millis(1) * run, Duration::ZERO);
            frames += run;
        }
        (frames, pacer)
    }

    #[test]
    fn game_speed_scales_the_frame_rate_and_waives_sync() {
        for rate in [0.25, 0.5, 2.0, 3.0, 4.0, 8.0] {
            let (frames, pacer) = frames_at_rate(rate, 10.0);
            let expected = 10.0 * TARGET_FPS * rate;
            assert!(
                (f64::from(frames) - expected).abs() < expected * 0.01 + 2.0,
                "{rate}×: {frames} frames, expected {expected}"
            );
            assert_eq!(pacer.synced(), None, "{rate}×");
            assert_eq!(pacer.speed(), rate);
        }
        let (_, pacer) = frames_at_rate(1.0, 2.0);
        assert_eq!(pacer.synced(), Some(1));
    }

    #[test]
    fn leaving_slow_motion_does_not_wait_out_the_slow_frame() {
        let start = Instant::now();
        let mut pacer = FramePacer::new(start);
        pacer.set_rate(0.25, start);
        pacer.begin(start, false);
        assert!(pacer.due());
        pacer.frame_done();
        pacer.end(start, Duration::ZERO);
        // The next slow frame is four periods away; back at full speed it
        // comes within one.
        let now = start + Duration::from_millis(1);
        pacer.set_rate(1.0, now);
        let soon = now + frame_period();
        pacer.begin(soon, false);
        assert!(pacer.due());
    }

    #[test]
    fn phase_runs_from_zero_to_one_between_deadlines() {
        let (_, pacer) = holds(144.0, true, 2.0);
        let phase = pacer.phase().expect("locked at 144 Hz");
        assert!((0.0..=1.0).contains(&phase));
        let (_, synced) = holds(120.0, true, 2.0);
        assert_eq!(synced.phase(), None, "nothing to blend when synced");
    }

    #[test]
    fn a_stall_ends_with_one_frame_then_the_usual_hold() {
        for (hz, per_frame) in [(60.0, 1), (120.0, 2), (240.0, 4)] {
            for restart in [false, true] {
                let start = Instant::now();
                let mut pacer = FramePacer::new(start);
                let mut frames_per_update = Vec::new();
                for k in 0..(3.0 * hz) as u32 {
                    let now = start + Duration::from_secs_f64(f64::from(k) / hz);
                    // Running for a second, stalled for a second, running
                    // again; the app restarts before the update's `begin`.
                    let stalled = (hz as u32..2 * hz as u32).contains(&k);
                    if restart && k == 2 * hz as u32 {
                        pacer.restart(now);
                    }
                    pacer.begin(now, true);
                    let mut frames = 0;
                    while !stalled && pacer.due() && frames < 4 {
                        pacer.frame_done();
                        frames += 1;
                    }
                    pacer.end(now, Duration::ZERO);
                    if k >= 2 * hz as u32 {
                        frames_per_update.push(frames);
                    }
                }
                let first = frames_per_update.iter().position(|&n| n > 0).unwrap();
                assert_eq!(first, 0, "{hz} Hz: a frame runs at once");
                assert!(frames_per_update.iter().all(|&n| n <= 1), "{hz} Hz: no burst");
                let second = frames_per_update[1..].iter().position(|&n| n > 0).unwrap() + 1;
                assert_eq!(second, per_frame as usize, "{hz} Hz, restart {restart}");
            }
        }
    }

    #[test]
    fn present_clock_filters_jitter_onto_the_refresh_grid() {
        let start = Instant::now();
        let refresh = 1.0 / 120.0;
        let mut clock = PresentClock::new();
        let mut seed = 12345u32;
        let mut worst: f64 = 0.0;
        for k in 0..600u32 {
            // Deterministic jitter of up to ±2 ms around each refresh.
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let jitter = ((seed >> 16) % 4001) as f64 / 1e6 - 0.002;
            let ideal = k as f64 * refresh;
            let filtered = clock.tick(start + Duration::from_secs_f64(0.01 + ideal + jitter));
            if k >= 300 {
                let offset = filtered.duration_since(start).as_secs_f64() - 0.01 - ideal;
                worst = worst.max(offset.abs());
            }
        }
        let interval = clock.interval().expect("locked onto the refresh grid");
        assert!(
            (interval.as_secs_f64() - refresh).abs() < 1e-4,
            "{interval:?}"
        );
        assert!(
            worst < 0.0008,
            "filtered time strays {worst} s from the grid"
        );
    }

    #[test]
    fn present_clock_unlocks_on_irregular_updates() {
        let start = Instant::now();
        let mut clock = PresentClock::new();
        for k in 0..100u64 {
            clock.tick(start + Duration::from_micros(k * 16_667));
        }
        assert!(clock.interval().is_some());
        let late = start + Duration::from_millis(5000);
        assert_eq!(clock.tick(late), late, "a long gap returns the raw time");
        assert!(clock.interval().is_none());
    }
}
