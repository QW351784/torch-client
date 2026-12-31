use crate::gui::painter::Painter;
use crate::gui::tooltip::label;
use crate::gui::widgets::{Button, WIDGET_HEIGHT};
use crate::gui::{GuiState, Screen, ScreenCtx};
use azalea::loading::LevelLoadingReason;

const TEXT_ABOVE_CENTRE: f32 = 50.0;
const BUTTON_W: f32 = 98.0;
const BUTTON_GAP: f32 = 8.0;
const BUTTON_BOTTOM: f32 = 28.0;
const END_PORTAL_FILL: u32 = 0xFF00_0000;
const TICKS_PER_SECOND: f32 = 20.0;
const PROGRESS_BAR_W: f32 = 200.0;
const PROGRESS_BAR_H: f32 = 2.0;
const PROGRESS_BAR_GAP: f32 = 3.0;
const PROGRESS_KEPT_PER_TICK: f32 = 0.8;
const PROGRESS_BACK: u32 = 0xFF00_0000;
const PROGRESS_FILL: u32 = 0xFF00_FF00;
const OVERLAY_FILL: u32 = 0xFF00_0000;
const MAX_TRANSITION_MS: u32 = 5_000;

/// Bounded easing curves shared by the built-in reload transitions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Easing {
    Linear,
    #[default]
    EaseOut,
    EaseInOut,
}

impl Easing {
    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Easing::Linear => t,
            Easing::EaseOut => 1.0 - (1.0 - t).powi(3),
            Easing::EaseInOut => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
                }
            }
        }
    }
}

/// The shape of the reload reveal drawn while a level loads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransitionKind {
    Fade,
    #[default]
    Aperture,
    Portal,
}

/// Declarative, bounded timing for the reload overlay (`TransitionSpec`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransitionSpec {
    pub kind: TransitionKind,
    pub enter_ms: u32,
    pub exit_ms: u32,
    pub easing: Easing,
}

impl Default for TransitionSpec {
    fn default() -> Self {
        Self::default_animated()
    }
}

impl TransitionSpec {
    pub const fn static_vanilla() -> Self {
        Self {
            kind: TransitionKind::Fade,
            enter_ms: 0,
            exit_ms: 0,
            easing: Easing::Linear,
        }
    }

    pub const fn portal_passthrough() -> Self {
        Self {
            kind: TransitionKind::Portal,
            enter_ms: 320,
            exit_ms: 240,
            easing: Easing::EaseOut,
        }
    }

    /// Horizon's built-in animated reload transition.
    pub const fn default_animated() -> Self {
        Self {
            kind: TransitionKind::Aperture,
            enter_ms: 650,
            exit_ms: 350,
            easing: Easing::EaseOut,
        }
    }

    pub fn validated(mut self) -> Self {
        self.enter_ms = self.enter_ms.min(MAX_TRANSITION_MS);
        self.exit_ms = self.exit_ms.min(MAX_TRANSITION_MS);
        self
    }
}

/// A single frame of the reload overlay: the part of the screen the reveal has opened, 0..=1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayFrame {
    pub kind: TransitionKind,
    pub reveal: f32,
}

pub fn overlay_frame(spec: TransitionSpec, elapsed_ms: f32) -> Option<OverlayFrame> {
    if spec.enter_ms == 0 || elapsed_ms >= spec.enter_ms as f32 {
        return None;
    }
    let t = (elapsed_ms.max(0.0) / spec.enter_ms as f32).clamp(0.0, 1.0);
    Some(OverlayFrame {
        kind: spec.kind,
        reveal: spec.easing.apply(t),
    })
}

#[derive(Default)]
pub struct State {
    pub shown_id: u64,
    pub reason: LevelLoadingReason,
    pub opened_at: Option<crate::platform::time::Instant>,
    pub connecting: bool,
    pub transferring: bool,
    pub server_progress: Option<f32>,
    smoothed: f32,
    smoothed_at: Option<f32>,
    transition: TransitionSpec,
    transition_started: Option<crate::platform::time::Instant>,
}

pub const SHOWN_AT_MOST: std::time::Duration = std::time::Duration::from_secs(3);

impl State {
    pub fn starting(connecting: bool) -> Self {
        State {
            connecting,
            ..Default::default()
        }
    }

    pub fn open(&mut self, id: u64, reason: LevelLoadingReason) {
        self.shown_id = id;
        self.reason = reason;
        let now = crate::platform::time::Instant::now();
        self.opened_at = Some(now);
        self.connecting = false;
        self.transition = match reason {
            LevelLoadingReason::NetherPortal | LevelLoadingReason::EndPortal => {
                TransitionSpec::portal_passthrough()
            }
            LevelLoadingReason::Other => TransitionSpec::default_animated(),
        }
        .validated();
        self.transition_started = Some(now);
    }

    pub fn begin_connect(&mut self) {
        self.connecting = true;
        self.transferring = false;
        self.reason = LevelLoadingReason::Other;
        self.opened_at = None;
        self.smoothed = 0.0;
        self.smoothed_at = None;
        self.transition = TransitionSpec::default_animated().validated();
        self.transition_started = Some(crate::platform::time::Instant::now());
    }

    pub fn begin_transfer(&mut self) {
        self.begin_connect();
        self.transferring = true;
    }

    pub fn overdue(&self) -> bool {
        self.opened_at
            .is_some_and(|at| at.elapsed() >= SHOWN_AT_MOST)
    }
}

pub fn draw(p: &mut Painter, state: &mut GuiState, ctx: &ScreenCtx) -> Option<Screen> {
    match state.level_loading.reason {
        LevelLoadingReason::NetherPortal => {
            let frame = (ctx.input.time * TICKS_PER_SECOND) as u64;
            crate::gui::screen_effects::portal_sprite(p, frame, 0xFFFF_FFFF, ctx.vw, ctx.vh);
        }
        LevelLoadingReason::EndPortal => p.fill(0.0, 0.0, ctx.vw, ctx.vh, END_PORTAL_FILL),
        LevelLoadingReason::Other => crate::gui::menu::background(p, ctx.vw, ctx.vh),
    }

    draw_transition(p, state, ctx);

    let x_center = (ctx.vw / 2.0).floor();
    let text_top = (ctx.vh / 2.0).floor() - TEXT_ABOVE_CENTRE;
    let local = state.level_loading.server_progress.is_some();
    let text = if !state.level_loading.connecting || local {
        label!("multiplayer.downloadingTerrain")
    } else if state.level_loading.transferring {
        label!("connect.transferring")
    } else {
        label!("connect.connecting")
    };
    p.text_centered(text, x_center, text_top, 0xFFFFFF, true);
    if let Some(target) = state.level_loading.server_progress {
        let progress = smooth(&mut state.level_loading, target, ctx.input.time);
        progress_bar(
            p,
            x_center,
            text_top + crate::text::LINE_HEIGHT + PROGRESS_BAR_GAP,
            progress,
        );
    }

    let y = ctx.vh - BUTTON_BOTTOM;
    if local && state.level_loading.connecting {
        let cancel = Button::new(
            (x_center - BUTTON_W / 2.0).floor(),
            y,
            BUTTON_W,
            WIDGET_HEIGHT,
            label!("gui.cancel"),
        )
        .draw(p, ctx);
        if cancel || ctx.input.escape {
            state.disconnect = true;
            state.level_loading.connecting = false;
            return Some(Screen::Title);
        }
        return None;
    }
    let left = (x_center - BUTTON_W - BUTTON_GAP / 2.0).floor();
    let hide = Button::new(
        left,
        y,
        BUTTON_W,
        WIDGET_HEIGHT,
        label!("menu.returnToGame"),
    )
    .draw(p, ctx);
    let disconnect = Button::new(
        left + BUTTON_W + BUTTON_GAP,
        y,
        BUTTON_W,
        WIDGET_HEIGHT,
        if local {
            label!("menu.returnToMenu")
        } else {
            label!("menu.disconnect")
        },
    )
    .draw(p, ctx);

    if disconnect {
        state.disconnect = true;
        state.level_loading.connecting = false;
        return Some(Screen::Multiplayer);
    }
    let hidden = hide || ctx.input.escape;
    if hidden {
        state.level_loading.connecting = false;
    }
    hidden.then_some(Screen::None)
}

fn draw_transition(p: &mut Painter, state: &mut GuiState, ctx: &ScreenCtx) {
    let Some(started) = state.level_loading.transition_started else {
        state.level_loading.transition_started = Some(crate::platform::time::Instant::now());
        return;
    };
    let elapsed_ms = started.elapsed().as_secs_f32() * 1000.0;
    let Some(frame) = overlay_frame(state.level_loading.transition, elapsed_ms) else {
        return;
    };
    let reveal = frame.reveal.clamp(0.0, 1.0);
    match frame.kind {
        TransitionKind::Fade | TransitionKind::Portal => {
            let alpha = ((1.0 - reveal) * 255.0).round().clamp(0.0, 255.0) as u32;
            p.fill(0.0, 0.0, ctx.vw, ctx.vh, alpha << 24);
        }
        TransitionKind::Aperture => {
            let w = ctx.vw * reveal;
            let h = ctx.vh * reveal;
            let x = (ctx.vw - w) / 2.0;
            let y = (ctx.vh - h) / 2.0;
            p.fill(0.0, 0.0, ctx.vw, y, OVERLAY_FILL);
            p.fill(0.0, y + h, ctx.vw, ctx.vh - (y + h), OVERLAY_FILL);
            p.fill(0.0, y, x, h, OVERLAY_FILL);
            p.fill(x + w, y, ctx.vw - (x + w), h, OVERLAY_FILL);
        }
    }
}

pub(super) fn progress_bar(p: &mut Painter, x_center: f32, top: f32, progress: f32) {
    let left = x_center - PROGRESS_BAR_W / 2.0;
    p.fill(left, top, PROGRESS_BAR_W, PROGRESS_BAR_H, PROGRESS_BACK);
    p.fill(
        left,
        top,
        (progress * PROGRESS_BAR_W).round(),
        PROGRESS_BAR_H,
        PROGRESS_FILL,
    );
}

fn smooth(state: &mut State, target: f32, now: f32) -> f32 {
    let ticks = state
        .smoothed_at
        .map_or(0.0, |at| (now - at).max(0.0) * TICKS_PER_SECOND);
    state.smoothed_at = Some(now);
    state.smoothed = target - (target - state.smoothed) * PROGRESS_KEPT_PER_TICK.powf(ticks);
    state.smoothed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transition_spec_clamps_timings() {
        let spec = TransitionSpec {
            enter_ms: u32::MAX,
            exit_ms: u32::MAX,
            ..TransitionSpec::default_animated()
        }
        .validated();
        assert_eq!(spec.enter_ms, MAX_TRANSITION_MS);
        assert_eq!(spec.exit_ms, MAX_TRANSITION_MS);
    }

    #[test]
    fn static_vanilla_has_no_overlay_frames() {
        assert_eq!(overlay_frame(TransitionSpec::static_vanilla(), 0.0), None);
        assert_eq!(overlay_frame(TransitionSpec::static_vanilla(), 10.0), None);
    }

    #[test]
    fn animated_transition_reveals_and_finishes() {
        let spec = TransitionSpec::default_animated();
        let first = overlay_frame(spec, 0.0).unwrap();
        assert_eq!(first.kind, TransitionKind::Aperture);
        assert_eq!(first.reveal, 0.0);
        let middle = overlay_frame(spec, spec.enter_ms as f32 / 2.0).unwrap();
        assert!(middle.reveal > 0.0 && middle.reveal < 1.0);
        assert_eq!(overlay_frame(spec, spec.enter_ms as f32), None);
    }

    #[test]
    fn portal_transition_uses_its_own_spec_and_easing_is_bounded() {
        assert_eq!(
            TransitionSpec::portal_passthrough().kind,
            TransitionKind::Portal
        );
        for easing in [Easing::Linear, Easing::EaseOut, Easing::EaseInOut] {
            assert_eq!(easing.apply(0.0), 0.0);
            assert_eq!(easing.apply(1.0), 1.0);
            assert_eq!(easing.apply(-1.0), 0.0);
            assert_eq!(easing.apply(2.0), 1.0);
        }
    }
}
