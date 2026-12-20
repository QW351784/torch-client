//! Dynamic Resolution, ported from Horizon's `horizon-client-render/src/dynamic_resolution.rs`
//! (LGPL-3.0-or-later, Horizon Team). The render resolution scale follows frame time toward a
//! target FPS, between the Resolution Scale setting (the floor) and 100%.
//!
//! Torch has no GPU timestamp readback here, so the whole-frame fallback path runs the gentle
//! pace and can only step down; the GPU-timestamp path is kept for parity and tests.

use std::sync::{Mutex, OnceLock};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// Shader packs restart their history on a scale change: long windows, big steps.
    Gentle,
    /// Torch / Horizon's own renderer.
    Quick,
}

impl Pace {
    fn window_ms(self) -> f64 {
        match self {
            Pace::Gentle => 3_000.0,
            Pace::Quick => 500.0,
        }
    }
    fn settle_ms(self) -> f64 {
        match self {
            Pace::Gentle => 8_000.0,
            Pace::Quick => 1_000.0,
        }
    }
    fn step(self) -> u32 {
        match self {
            Pace::Gentle => 10,
            Pace::Quick => 5,
        }
    }
}

const DOWN_ABOVE: f32 = 1.05;
const UP_BELOW: f32 = 0.95;
const MIN_TIMED: usize = 8;

#[derive(Clone, Debug, Default)]
pub struct DynamicResolution {
    gpu: Vec<f32>,
    frame_times: Vec<f32>,
    window_ms: f64,
    since_change_ms: f64,
    scale: Option<u32>,
}

impl DynamicResolution {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn scale(&self, floor: u32) -> u32 {
        self.scale.unwrap_or(floor).clamp(floor, floor.max(100))
    }

    pub fn observe(
        &mut self,
        gpu_ms: Option<f32>,
        frame_ms: f32,
        floor: u32,
        target_fps: u32,
        pace: Pace,
    ) -> Option<u32> {
        self.window_ms += f64::from(frame_ms);
        self.since_change_ms += f64::from(frame_ms);
        if let Some(gpu) = gpu_ms {
            self.gpu.push(gpu);
            self.frame_times.clear();
        } else if frame_ms.is_finite() && frame_ms > 0.0 {
            self.frame_times.push(frame_ms);
        }
        let has_gpu = self.gpu.len() >= MIN_TIMED;
        let has_frame_fallback = !has_gpu && self.frame_times.len() >= MIN_TIMED;
        let active_pace = if has_gpu { pace } else { Pace::Gentle };
        if self.window_ms < active_pace.window_ms() || (!has_gpu && !has_frame_fallback) {
            return None;
        }
        self.window_ms = 0.0;
        let timed = if has_gpu {
            self.frame_times.clear();
            std::mem::take(&mut self.gpu)
        } else {
            self.gpu.clear();
            std::mem::take(&mut self.frame_times)
        };
        if floor >= 100 || self.since_change_ms < active_pace.settle_ms() {
            return None;
        }
        let sample = median(timed);
        let target = 1000.0 / target_fps.max(1) as f32;
        let now = self.scale(floor);
        let next = if sample > target * DOWN_ABOVE && now > floor {
            now.saturating_sub(active_pace.step()).max(floor)
        } else if has_gpu && now < 100 {
            let up = (now + pace.step()).min(100);
            let grown = (up as f32 / now as f32).powi(2);
            if sample * grown < target * UP_BELOW {
                up
            } else {
                now
            }
        } else {
            now
        };
        if next == now {
            return None;
        }
        self.scale = Some(next);
        self.since_change_ms = 0.0;
        Some(next)
    }
}

fn median(mut values: Vec<f32>) -> f32 {
    values.sort_by(f32::total_cmp);
    values[values.len() / 2]
}

fn global() -> &'static Mutex<DynamicResolution> {
    static STATE: OnceLock<Mutex<DynamicResolution>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(DynamicResolution::new()))
}

/// Feeds one rendered frame into the process-wide resolver.
/// `active`: the player is in a settled world; `enabled`: the option is on.
pub fn observe(active: bool, enabled: bool, frame_ms: f32, floor: u32, target_fps: u32) {
    let mut state = global().lock().unwrap_or_else(|e| e.into_inner());
    if !enabled || !active {
        state.reset();
        return;
    }
    state.observe(None, frame_ms, floor, target_fps, Pace::Gentle);
}

/// The scale in percent currently in use for the given Resolution Scale floor.
pub fn current_scale(floor: u32, enabled: bool) -> u32 {
    if !enabled {
        return floor;
    }
    let state = global().lock().unwrap_or_else(|e| e.into_inner());
    state.scale(floor)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(
        d: &mut DynamicResolution,
        ms: f64,
        gpu: f32,
        frame: f32,
        floor: u32,
        pace: Pace,
    ) -> Option<u32> {
        let mut answer = None;
        let mut t = 0.0;
        while t < ms {
            if let Some(scale) = d.observe(Some(gpu), frame, floor, 60, pace) {
                answer = Some(scale);
            }
            t += f64::from(frame);
        }
        answer
    }

    #[test]
    fn it_starts_at_the_floor_and_climbs_while_there_is_room() {
        let mut d = DynamicResolution::new();
        assert_eq!(d.scale(70), 70);
        assert_eq!(run(&mut d, 1_200.0, 8.0, 8.0, 70, Pace::Quick), Some(75));
        assert_eq!(run(&mut d, 30_000.0, 8.0, 8.0, 70, Pace::Quick), Some(100));
        assert_eq!(d.scale(70), 100);
    }

    #[test]
    fn a_slow_frame_steps_down_but_never_below_the_floor() {
        let mut d = DynamicResolution::new();
        run(&mut d, 30_000.0, 8.0, 8.0, 70, Pace::Quick);
        assert_eq!(d.scale(70), 100);
        run(&mut d, 60_000.0, 25.0, 25.0, 70, Pace::Quick);
        assert_eq!(d.scale(70), 70);
    }

    #[test]
    fn a_slow_scene_still_steps_down() {
        let mut d = DynamicResolution::new();
        run(&mut d, 30_000.0, 8.0, 8.0, 70, Pace::Quick);
        assert_eq!(d.scale(70), 100);
        run(&mut d, 60_000.0, 100.0, 100.0, 70, Pace::Quick);
        assert_eq!(d.scale(70), 70);
    }

    #[test]
    fn a_frame_near_the_target_stays_put() {
        let mut d = DynamicResolution::new();
        assert_eq!(run(&mut d, 60_000.0, 15.0, 16.0, 75, Pace::Quick), None);
        assert_eq!(d.scale(75), 75);
    }

    #[test]
    fn the_gentle_pace_takes_big_steps_and_long_rests() {
        let mut d = DynamicResolution::new();
        assert_eq!(run(&mut d, 7_000.0, 8.0, 8.0, 70, Pace::Gentle), None);
        assert_eq!(run(&mut d, 3_000.0, 8.0, 8.0, 70, Pace::Gentle), Some(80));
        assert_eq!(run(&mut d, 7_000.0, 8.0, 8.0, 70, Pace::Gentle), None);
        assert_eq!(d.scale(70), 80);
    }

    #[test]
    fn nothing_changes_at_or_above_100_or_without_gpu_times() {
        let mut d = DynamicResolution::new();
        assert_eq!(run(&mut d, 30_000.0, 30.0, 30.0, 100, Pace::Quick), None);
        assert_eq!(d.scale(120), 120);
        let mut d = DynamicResolution::new();
        for _ in 0..1_000 {
            assert_eq!(d.observe(None, 8.0, 70, 60, Pace::Quick), None);
        }
        assert_eq!(d.scale(70), 70);
    }

    #[test]
    fn reset_goes_back_to_the_floor() {
        let mut d = DynamicResolution::new();
        run(&mut d, 30_000.0, 8.0, 8.0, 70, Pace::Quick);
        d.reset();
        assert_eq!(d.scale(70), 70);
    }

    #[test]
    fn without_gpu_times_slow_frames_step_down_toward_floor() {
        let mut d = DynamicResolution::new();
        run(&mut d, 30_000.0, 8.0, 8.0, 70, Pace::Quick);
        assert_eq!(d.scale(70), 100);
        let mut t = 0.0;
        while t < 40_000.0 {
            d.observe(None, 25.0, 70, 60, Pace::Quick);
            t += 25.0;
        }
        assert!(d.scale(70) < 100);
        assert!(d.scale(70) >= 70);
    }

    #[test]
    fn whole_frame_fallback_steps_down_to_the_floor() {
        let mut d = DynamicResolution::new();
        // Without GPU timestamps the resolver starts at the floor and can only lower.
        let mut t = 0.0;
        while t < 120_000.0 {
            d.observe(None, 25.0, 70, 60, Pace::Quick);
            t += 25.0;
        }
        assert_eq!(d.scale(70), 70);
        let mut fast = DynamicResolution::new();
        for _ in 0..2_000 {
            assert_eq!(fast.observe(None, 8.0, 70, 60, Pace::Quick), None);
        }
        assert_eq!(fast.scale(70), 70);
    }
}
