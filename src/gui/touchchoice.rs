use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use crate::gui::confirmlink::{WARNING_COLOR, draw_box_spans};
use crate::gui::options::COLUMN_W;
use crate::gui::painter::Painter;
use crate::gui::{GuiState, Screen, ScreenCtx, TouchAim, TouchMovement};
use crate::lang::Key;
use crate::platform::storage::TOUCH_CHOICE;
use crate::text::Span;

// en: Choose your touch controls
const TITLE: Key = Key::of("mobile.choice.title");
// en: Crosshair: taps act on what the crosshair points at.
const CROSSHAIR: Key = Key::of("mobile.choice.crosshair");
// en: Bedrock: taps act where your finger is, with the Bedrock D-Pad. Its button art is downloaded from Mojang.
const BEDROCK: Key = Key::of("mobile.choice.bedrock");
// en: On multiplayer servers an anticheat may flag Bedrock taps, because they click blocks the crosshair is not on.
const WARNING: Key = Key::of("mobile.choice.warning");
// en: Both can be changed in Options, Controls.
const LATER: Key = Key::of("mobile.choice.later");

static OWED: LazyLock<AtomicBool> =
    LazyLock::new(|| AtomicBool::new(TOUCH_CHOICE.load().is_none_or(|s| s.trim().is_empty())));

pub fn owed() -> bool {
    OWED.load(Relaxed)
}

pub fn draw(p: &mut Painter, state: &mut GuiState, ctx: &ScreenCtx) {
    let message = [
        vec![Span::new(CROSSHAIR.get())],
        vec![Span::new(BEDROCK.get())],
        vec![Span::colored(WARNING.get(), WARNING_COLOR)],
        vec![Span::new(LATER.get())],
    ];
    let buttons = [
        TouchAim::Crosshair.caption().to_owned(),
        // en: Bedrock
        crate::lang::tr!("mobile.choice.pick_bedrock").to_owned(),
    ];
    match draw_box_spans(p, ctx, TITLE.get(), &message, None, &buttons, COLUMN_W) {
        Some(picked) => {
            if picked == 1 {
                state.options.touch_aim = TouchAim::Tap;
                state.options.touch_movement = TouchMovement::BedrockDpad;
            } else {
                state.options.touch_aim = TouchAim::Crosshair;
            }
            crate::gui::save_options(&state.options);
            TOUCH_CHOICE.store("1");
        }
        None if ctx.input.escape => {}
        None => return,
    }
    OWED.store(false, Relaxed);
    state.nav = Some(Screen::Title);
}
