//! What the open screen narrates: the widgets Torch's shared draw helpers
//! record each frame, and vanilla `Screen`'s narration timing
//! (`init`'s immediate narration, `afterMouseMove`, `afterMouseAction`,
//! `afterKeyboardAction`, delayed narration).
//!
//! Torch's GUI is immediate mode: every frame redraws its buttons, sliders
//! and tabs. Those shared drawers call [`record_button`], [`record_slider`]
//! and friends while [`begin_frame`] has the recorder on, and [`end_frame`]
//! reads the recorded frame: a new screen id opens a screen, a new GUI size
//! resizes it, and the narration state schedules and says what changed.

use std::cell::RefCell;
use std::time::Instant;

use crate::gui::render::GuiInput;
use crate::gui::{Screen, ScreenCtx};
use crate::narrator::screen::{
    ElementType, Output, Priority, ScreenNarration, Trigger, find_narratable,
};

#[derive(Clone, Debug)]
pub enum Kind {
    Button { label: String },
    Slider { label: String },
    Tab { label: String },
    EditBox { label: String, value: String },
    Text { label: String },
}

#[derive(Clone, Debug)]
struct Item {
    id: u64,
    rect: [f32; 4],
    kind: Kind,
    active: bool,
    focused: bool,
}

#[derive(Clone, Debug)]
struct ScreenInfo {
    id: String,
    title: String,
    navigation: bool,
}

#[derive(Default)]
struct Recorder {
    recording: bool,
    generation: u64,
    screen: Option<ScreenInfo>,
    items: Vec<Item>,
    next_id: u64,
}

impl Recorder {
    fn push(&mut self, rect: [f32; 4], kind: Kind, active: bool, focused: bool) {
        if !self.recording {
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.items.push(Item {
            id,
            rect,
            kind,
            active,
            focused,
        });
    }
}

thread_local! {
    static REC: RefCell<Recorder> = RefCell::new(Recorder::default());
    static DRIVER: RefCell<Driver> = RefCell::new(Driver::new());
}

pub fn recording() -> bool {
    REC.with(|r| r.borrow().recording)
}

/// Records a button drawn at `[x, y, w, h]`. `label` is the text the screen
/// shows on it, `active` whether it can be pressed, `focused` whether the
/// keyboard focus ring is on it this frame.
pub fn record_button(rect: [f32; 4], label: &str, active: bool, focused: bool) {
    REC.with(|r| {
        r.borrow_mut().push(
            rect,
            Kind::Button {
                label: label.to_owned(),
            },
            active,
            focused,
        )
    });
}

pub fn record_slider(rect: [f32; 4], label: &str, focused: bool) {
    REC.with(|r| {
        r.borrow_mut().push(
            rect,
            Kind::Slider {
                label: label.to_owned(),
            },
            true,
            focused,
        )
    });
}

pub fn record_tab(rect: [f32; 4], label: &str, selected: bool) {
    REC.with(|r| {
        r.borrow_mut().push(
            rect,
            Kind::Tab {
                label: label.to_owned(),
            },
            true,
            selected,
        )
    });
}

pub fn record_edit_box(rect: [f32; 4], label: &str, value: &str, focused: bool) {
    REC.with(|r| {
        r.borrow_mut().push(
            rect,
            Kind::EditBox {
                label: label.to_owned(),
                value: value.to_owned(),
            },
            true,
            focused,
        )
    });
}

#[allow(dead_code)]
pub fn record_text(rect: [f32; 4], label: &str) {
    REC.with(|r| {
        r.borrow_mut()
            .push(rect, Kind::Text { label: label.to_owned() }, true, false)
    });
}

/// Starts a frame's narration records for `screen`. Nothing is recorded when
/// the narrator has no working speech (vanilla's `shouldRunNarration` asks
/// `GameNarrator.isActive`; the status may still be Off, in which case the
/// screen is marked narrated so turning it on says only what changed).
pub fn begin_frame(screen: Screen, vw: f32, vh: f32) {
    let active = screen != Screen::None && crate::narrator::is_active();
    REC.with(|r| {
        let mut r = r.borrow_mut();
        r.recording = active;
        r.items.clear();
        r.next_id = 1;
        if !active {
            r.screen = None;
            return;
        }
        r.generation += 1;
        let id = screen_id(screen);
        r.screen = Some(ScreenInfo {
            title: screen_title(screen),
            id: id.clone(),
            navigation: true,
        });
        let _ = (vw, vh);
    });
}

fn translate(key: &str, args: &[String]) -> String {
    crate::narrator::translate(key, args)
}

fn screen_title(screen: Screen) -> String {
    let key = match screen {
        Screen::Title => Some("narrator.screen.title"),
        Screen::Options => Some("options.title"),
        Screen::VideoSettings => Some("narrator.screen.video"),
        Screen::Controls => Some("controls.title"),
        Screen::MouseSettings => Some("options.mouse_settings.title"),
        Screen::GameSettings => Some("narrator.screen.game"),
        #[cfg(feature = "audio")]
        Screen::AudioSettings => Some("narrator.screen.audio"),
        #[cfg(feature = "audio")]
        Screen::Music => Some("narrator.screen.music"),
        Screen::ManageStorage => Some("narrator.screen.storage"),
        Screen::Accessibility => Some("options.accessibility.title"),
        Screen::Pause => Some("menu.game"),
        Screen::Multiplayer => Some("multiplayer.title"),
        Screen::DirectConnect => Some("narrator.screen.direct_connect"),
        Screen::Accounts => Some("narrator.screen.accounts"),
        Screen::EditProfile => Some("narrator.screen.edit_profile"),
        Screen::Credits => Some("narrator.screen.credits"),
        #[cfg(feature = "asset_download")]
        Screen::Language => Some("narrator.screen.language"),
        Screen::Disconnected => Some("gui.disconnected.title"),
        Screen::Death => Some("deathScreen.title"),
        Screen::Chat => Some("chat_screen.title"),
        Screen::Advancements => Some("advancements.toast.task"),
        Screen::Statistics => Some("narrator.screen.statistics"),
        Screen::Inventory => Some("narrator.screen.inventory"),
        Screen::Creative => Some("narrator.screen.creative"),
        Screen::Container(_) => Some("narrator.screen.container"),
        Screen::SignEdit => Some("narrator.screen.sign_edit"),
        Screen::BookView | Screen::BookEdit | Screen::BookSign => Some("narrator.screen.book"),
        Screen::CommandBlock => Some("narrator.screen.command_block"),
        Screen::LevelLoading => Some("narrator.screen.loading"),
        Screen::Dialog => Some("narrator.screen.dialog"),
        #[cfg(singleplayer)]
        Screen::SelectWorld => Some("narrator.screen.select_world"),
        #[cfg(singleplayer)]
        Screen::CreateWorld => Some("narrator.screen.create_world"),
        #[cfg(singleplayer)]
        Screen::EditWorld => Some("narrator.screen.edit_world"),
        Screen::WorldOptions => Some("narrator.screen.world_options"),
        #[cfg(singleplayer)]
        Screen::WorldDataPacks => Some("narrator.screen.data_packs"),
        #[cfg(resource_packs)]
        Screen::ResourcePacks => Some("narrator.screen.resource_packs"),
        Screen::ServerPackPrompt => Some("narrator.screen.server_pack"),
        Screen::SignedChatPrompt => Some("narrator.screen.signed_chat"),
        #[cfg(feature = "click_gui")]
        Screen::ClickGui => Some("narrator.screen.clickgui"),
        #[cfg(feature = "hud_editor")]
        Screen::HudEditor => Some("narrator.screen.hud_editor"),
        #[cfg(feature = "replay")]
        Screen::Replays => Some("narrator.screen.replays"),
        #[cfg(feature = "gamepad")]
        Screen::GamepadSettings => Some("narrator.screen.gamepad"),
        #[cfg(feature = "gamepad")]
        Screen::RadialMenuEditor => Some("narrator.screen.radial_menu"),
        #[cfg(feature = "mobile_ui")]
        Screen::TouchLayout => Some("narrator.screen.touch_layout"),
        #[cfg(feature = "shader_support")]
        Screen::ShaderPacks | Screen::ShaderOptions => Some("narrator.screen.shader_packs"),
        #[cfg(explore_modrinth)]
        Screen::ExplorePacks => Some("narrator.screen.explore_packs"),
        #[cfg(lua_mods)]
        Screen::LuaList => Some("narrator.screen.lua_list"),
        _ => None,
    };
    match key {
        Some(key) => {
            let text = translate(key, &[]);
            if text == key {
                format!("{screen:?}")
            } else {
                text
            }
        }
        None => format!("{screen:?}"),
    }
}

fn screen_id(screen: Screen) -> String {
    match screen {
        Screen::Container(kind) => format!("container/{kind:?}"),
        _ => format!("{screen:?}"),
    }
}

fn contains([x, y, w, h]: [f32; 4], cursor: (f32, f32)) -> bool {
    cursor.0 >= x && cursor.0 < x + w && cursor.1 >= y && cursor.1 < y + h
}

fn num(n: usize) -> String {
    n.to_string()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum InputType {
    #[default]
    None,
    Mouse,
    KeyboardArrow,
    KeyboardTab,
}

impl InputType {
    fn is_keyboard(self) -> bool {
        matches!(self, InputType::KeyboardArrow | InputType::KeyboardTab)
    }
}

struct Open {
    id: String,
    gui: (f32, f32),
    state: ScreenNarration,
}

struct Driver {
    epoch: Instant,
    open: Option<Open>,
    click_focus: Option<u64>,
    input: InputType,
    last_cursor: Option<(f32, f32)>,
}

impl Driver {
    fn new() -> Driver {
        Driver {
            epoch: Instant::now(),
            open: None,
            click_focus: None,
            input: InputType::None,
            last_cursor: None,
        }
    }

    fn now(&self) -> i64 {
        self.epoch.elapsed().as_millis() as i64
    }
}

/// Returns `(title text, count, item, priority)` for the active item the
/// screen should narrate, or `None`.
fn pick<'a>(
    items: &'a [Item],
    cursor: Option<(f32, f32)>,
    click_focus: Option<u64>,
    last: Option<u64>,
) -> Option<(usize, &'a Item, Priority, usize)> {
    let active: Vec<&Item> = items.iter().filter(|i| i.active).collect();
    let entries: Vec<(u64, Priority)> = active
        .iter()
        .map(|i| {
            let focused = i.focused || click_focus == Some(i.id);
            let priority = if focused {
                Priority::Focused
            } else if cursor.is_some_and(|c| contains(i.rect, c)) {
                Priority::Hovered
            } else {
                Priority::None
            };
            (i.id, priority)
        })
        .collect();
    let (index, priority) = find_narratable(&entries, last)?;
    Some((index, active[index], priority, active.len()))
}

fn update_narration(
    out: &mut Output<'_>,
    screen: &ScreenInfo,
    items: &[Item],
    cursor: Option<(f32, f32)>,
    click_focus: Option<u64>,
    input: InputType,
    last: &mut Option<u64>,
) {
    out.add(ElementType::Title, screen.title.clone());
    let Some((index, item, priority, total)) = pick(items, cursor, click_focus, *last) else {
        if screen.navigation {
            out.add(ElementType::Usage, translate("narrator.screen.usage", &[]));
        }
        return;
    };
    let focused = priority == Priority::Focused;
    if priority.is_terminal() {
        *last = Some(item.id);
    }
    if total > 1 {
        out.add(
            ElementType::Position,
            translate("narrator.position.screen", &[num(index + 1), num(total)]),
        );
    }
    if focused {
        out.add(
            ElementType::Usage,
            translate("narration.component_list.usage", &[]),
        );
    }
    let mut widget = out.nest();
    match &item.kind {
        Kind::Button { label } => {
            widget.add(
                ElementType::Title,
                translate("gui.narrate.button", &[label.clone()]),
            );
            widget.add(
                ElementType::Usage,
                translate(
                    if focused {
                        "narration.button.usage.focused"
                    } else {
                        "narration.button.usage.hovered"
                    },
                    &[],
                ),
            );
        }
        Kind::Slider { label } => {
            widget.add(
                ElementType::Title,
                translate("gui.narrate.slider", &[label.clone()]),
            );
            let key = if !focused {
                "narration.slider.usage.hovered"
            } else if matches!(input, InputType::Mouse | InputType::KeyboardTab) {
                "narration.slider.usage.focused"
            } else {
                "narration.slider.usage.focused.keyboard_cannot_change_value"
            };
            widget.add(ElementType::Usage, translate(key, &[]));
        }
        Kind::Tab { label } => {
            widget.add(
                ElementType::Title,
                translate("gui.narrate.tab", &[label.clone()]),
            );
            widget.add(
                ElementType::Usage,
                translate(
                    if focused {
                        "narration.button.usage.focused"
                    } else {
                        "narration.button.usage.hovered"
                    },
                    &[],
                ),
            );
        }
        Kind::EditBox { label, value } => {
            widget.add(
                ElementType::Title,
                translate("gui.narrate.editBox", &[label.clone(), value.clone()]),
            );
        }
        Kind::Text { label } => {
            widget.add(ElementType::Title, label.clone());
        }
    }
}

fn run(
    open: &mut Open,
    screen: &ScreenInfo,
    items: &[Item],
    cursor: Option<(f32, f32)>,
    click_focus: Option<u64>,
    input: InputType,
    only_changed: bool,
    trigger: Trigger,
) -> String {
    let mut last = open.state.last_narratable;
    let said = open.state.run(only_changed, trigger, |out| {
        update_narration(out, screen, items, cursor, click_focus, input, &mut last);
    });
    open.state.last_narratable = last;
    said
}

/// Finishes the frame's records and runs the screen narration due now.
pub fn end_frame(ctx: &ScreenCtx) {
    let input: &GuiInput = ctx.input;
    let cursor = ctx.mouse().map(|m| (m.x, m.y));
    let gui = (ctx.vw, ctx.vh);
    let (frame, _gen, recording) = REC.with(|r| {
        let r = r.borrow();
        (
            r.screen.clone().map(|s| (s, r.items.clone())),
            r.generation,
            r.recording,
        )
    });
    if !recording {
        DRIVER.with(|d| {
            let mut d = d.borrow_mut();
            d.open = None;
            d.click_focus = None;
            d.last_cursor = cursor;
        });
        return;
    }
    let Some((screen, items)) = frame else {
        DRIVER.with(|d| {
            let mut d = d.borrow_mut();
            d.open = None;
            d.click_focus = None;
            d.last_cursor = cursor;
        });
        return;
    };
    let keyboard_key = input.tab
        || input.up_arrow
        || input.down_arrow
        || input.left_arrow
        || input.right_arrow
        || input.select
        || input.enter;
    let clicked = input.left_click || input.right_click;
    let moved = DRIVER.with(|d| {
        let d = d.borrow();
        d.last_cursor != cursor
    });
    let mut said = Vec::new();
    DRIVER.with(|d| {
        let mut d = d.borrow_mut();
        let now = d.now();
        let mut click_focus = d.click_focus;
        let mut input_type = d.input;
        let opened = d.open.as_ref().is_none_or(|o| o.id != screen.id);
        let resized = !opened && d.open.as_ref().is_some_and(|o| o.gui != gui);
        if opened {
            if d.open.is_none() {
                input_type = InputType::None;
            }
            click_focus = None;
            d.open = Some(Open {
                id: screen.id.clone(),
                gui,
                state: ScreenNarration::default(),
            });
        } else if resized {
            if let Some(open) = &mut d.open {
                open.gui = gui;
                open.state.last_narratable = None;
            }
            click_focus = None;
        }
        let Some(open) = d.open.as_mut() else {
            d.click_focus = click_focus;
            d.input = input_type;
            return;
        };
        if opened || resized {
            let text = run(
                open,
                &screen,
                &items,
                cursor,
                click_focus,
                input_type,
                false,
                Trigger::System,
            );
            said.push(text);
            open.state.after_init(now, input_type.is_keyboard());
        } else {
            if keyboard_key {
                input_type = if input.tab {
                    InputType::KeyboardTab
                } else {
                    InputType::KeyboardArrow
                };
                click_focus = None;
                open.state.after_keyboard_action(now);
            } else if clicked {
                input_type = InputType::Mouse;
                if let Some(c) = cursor
                    && let Some(item) = items
                        .iter()
                        .find(|i| i.active && contains(i.rect, c))
                {
                    click_focus = Some(item.id);
                }
                open.state.after_mouse_action(now);
            } else if moved {
                open.state.after_mouse_move(now);
            }
            if let Some(trigger) = open.state.due(now) {
                let text = run(
                    open,
                    &screen,
                    &items,
                    cursor,
                    click_focus,
                    input_type,
                    true,
                    trigger,
                );
                said.push(text);
            }
        }
        d.click_focus = click_focus;
        d.input = input_type;
        d.last_cursor = cursor;
    });
    said.retain(|s| !s.is_empty());
    for text in said {
        crate::narrator::say_system_now(&text);
    }
}

/// `Screen.updateNarratorStatus`: once the narrator is turned on, the open
/// screen is narrated two seconds later.
pub fn status_changed(was_disabled: bool) {
    DRIVER.with(|d| {
        let mut d = d.borrow_mut();
        let now = d.now();
        if let Some(open) = &mut d.open {
            open.state
                .after_status_change(now, was_disabled, Trigger::System);
        }
    });
}

/// Clears the open-screen narration state (disconnect, new session).
#[allow(dead_code)]
pub fn reset() {
    DRIVER.with(|d| {
        let mut d = d.borrow_mut();
        d.open = None;
        d.click_focus = None;
        d.input = InputType::None;
        d.last_cursor = None;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: u64, rect: [f32; 4], focused: bool) -> Item {
        Item {
            id,
            rect,
            kind: Kind::Button {
                label: format!("B{id}"),
            },
            active: true,
            focused,
        }
    }

    #[test]
    fn focused_wins_over_hovered_and_inactive_items_are_skipped() {
        let items = [
            Item {
                active: false,
                ..item(1, [0.0, 0.0, 10.0, 10.0], false)
            },
            item(2, [0.0, 20.0, 10.0, 10.0], false),
            item(3, [0.0, 40.0, 10.0, 10.0], true),
        ];
        let (index, chosen, priority, total) =
            pick(&items, Some((5.0, 25.0)), None, None).unwrap();
        assert_eq!(total, 2);
        assert_eq!((index, chosen.id, priority), (2, 3, Priority::Focused));
    }

    #[test]
    fn hovering_picks_the_hovered_item_and_click_focus_focuses() {
        let items = [item(1, [0.0, 0.0, 10.0, 10.0], false), item(2, [0.0, 20.0, 10.0, 10.0], false)];
        let (index, chosen, priority, _) = pick(&items, Some((5.0, 25.0)), None, None).unwrap();
        assert_eq!((index, chosen.id, priority), (1, 2, Priority::Hovered));
        let (_, chosen, priority, _) = pick(&items, Some((5.0, 25.0)), Some(1), None).unwrap();
        assert_eq!((chosen.id, priority), (1, Priority::Focused));
    }
}