use crate::diag::export;
use crate::gui::options::{COLUMN_STEP, COLUMN_W, GRID_LEFT_OFFSET, LAYOUT, draw_done, draw_title};
use crate::gui::painter::Painter;
use crate::gui::widgets::{Button, WIDGET_HEIGHT};
use crate::gui::{GuiState, Screen, ScreenCtx};
use crate::lang::Key;

// en: Export Log
const TITLE: Key = Key::of("log_export.title");
// en: Copy to Clipboard
const COPY: Key = Key::of("log_export.copy");
// en: Report a Bug on GitHub
const REPORT: Key = Key::of("log_export.report");
const ROW_SPACING: f32 = 4.0;
const LINE_H: f32 = 12.0;

#[derive(Default)]
pub struct State {
    pub line: Option<(String, bool)>,
}

pub fn draw(p: &mut Painter, state: &mut GuiState, ctx: &ScreenCtx) {
    draw_title(p, ctx, TITLE.get());

    let wide = COLUMN_STEP + COLUMN_W;
    let left = (ctx.vw / 2.0 - GRID_LEFT_OFFSET).floor();
    let block_h = LINE_H * 3.0 + 2.0 * WIDGET_HEIGHT + ROW_SPACING + LINE_H;
    let top = LAYOUT.content_y(ctx.vh, block_h);
    let cx = ctx.vw / 2.0;

    p.text_centered(
        // en: Copy it into a bug report, or send it to whoever is helping you.
        crate::lang::tr!("log_export.info_1"),
        cx,
        top,
        0xFFFFFF,
        true,
    );
    #[cfg(target_os = "android")]
    p.text_centered(
        // en: It is also in the Files app: Torch Client > logs.
        crate::lang::tr!("log_export.info_android"),
        cx,
        top + LINE_H,
        0xA0A0A0,
        true,
    );
    #[cfg(not(target_os = "android"))]
    p.text_centered(
        // en: Only this session: restarting the game starts a new log.
        crate::lang::tr!("log_export.info_session"),
        cx,
        top + LINE_H,
        0xA0A0A0,
        true,
    );

    let row1 = top + LINE_H * 3.0;
    let row2 = row1 + WIDGET_HEIGHT + ROW_SPACING;

    if Button::new(left, row1, COLUMN_W, WIDGET_HEIGHT, COPY.get()).draw(p, ctx) {
        let full = export::full();
        let (text, kept, total) = export::for_clipboard(&full);
        crate::platform::clipboard::set(&text);
        state.log_export.line = Some((copied(kept, total), false));
    }

    if Button::new(
        left + COLUMN_STEP,
        row1,
        COLUMN_W,
        WIDGET_HEIGHT,
        &save_label(),
    )
    .draw(p, ctx)
    {
        state.log_export.line = Some(save());
    }

    if Button::new(left, row2, wide, WIDGET_HEIGHT, REPORT.get()).draw(p, ctx) {
        let full = export::full();
        let (text, _, _) = export::for_clipboard(&full);
        crate::platform::clipboard::set(&text);
        crate::platform::url::open(&export::issue_url(&full));
        state.log_export.line = Some((
            // en: The log is copied too: paste it over the Logs box if it was cut
            crate::lang::tr!("log_export.report_opened").to_owned(),
            false,
        ));
    }

    if let Some((line, failed)) = &state.log_export.line {
        let rgb = if *failed { 0xFF5555 } else { 0x55FF55 };
        p.text_centered(
            line,
            cx,
            row2 + WIDGET_HEIGHT + ROW_SPACING + 2.0,
            rgb,
            true,
        );
    }

    if draw_done(p, ctx) {
        state.nav = Some(Screen::ManageStorage);
    }
}

fn copied(kept: usize, total: usize) -> String {
    if kept == total {
        // en: Copied %s line
        // en: Copied %s lines
        // en: Copied %s lines
        crate::lang::trn!("log_export.copied", total)
    } else {
        // en: Copied the newest %2$s of %1$s line
        // en: Copied the newest %2$s of %1$s lines
        // en: Copied the newest %2$s of %1$s lines
        crate::lang::trn!("log_export.copied_cut", total, kept)
    }
}

fn save_label() -> String {
    #[cfg(target_os = "android")]
    // en: Share...
    return crate::lang::tr!("log_export.share").to_owned();
    #[cfg(not(target_os = "android"))]
    // en: Save to File
    crate::lang::tr!("log_export.save").to_owned()
}

#[cfg(target_arch = "wasm32")]
fn save() -> (String, bool) {
    match crate::platform::download::save(
        export::FILE_NAME,
        export::full().as_bytes(),
        "text/plain",
    ) {
        // en: Saved to your downloads
        Ok(()) => (crate::lang::tr!("log_export.downloaded").to_owned(), false),
        // en: Could not save: %s
        Err(e) => (crate::lang::trf!("log_export.save_failed", e), true),
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
fn save() -> (String, bool) {
    match export::write_file(&export::full()) {
        Ok(path) => {
            if let Some(dir) = path.parent() {
                crate::platform::url::open_folder(dir);
            }
            // en: Saved %s
            (crate::lang::trf!("log_export.saved", path.display()), false)
        }
        // en: Could not save: %s
        Err(e) => (crate::lang::trf!("log_export.save_failed", e), true),
    }
}

#[cfg(target_os = "android")]
fn save() -> (String, bool) {
    let full = export::full();
    match export::write_file(&full) {
        Ok(path) if crate::platform::gamefiles::share(&path, "Torch Client log") => {
            // en: Opened the share menu
            (crate::lang::tr!("log_export.shared").to_owned(), false)
        }
        Ok(_) => {
            let (text, _, _) = export::for_clipboard(&full);
            crate::platform::clipboard::set(&text);
            // en: Nothing to share with, so the log is copied instead
            (crate::lang::tr!("log_export.share_failed").to_owned(), true)
        }
        // en: Could not save: %s
        Err(e) => (crate::lang::trf!("log_export.save_failed", e), true),
    }
}
