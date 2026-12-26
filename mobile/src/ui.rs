//! The launcher's screen, in the design system's type, colours and lists
//! (docs/design-system.md), for a finger: every control is at least 48 points tall.

use crate::files::{Progress, Step};
use crate::i18n::{tr, trf};
use crate::launcher::{Game, Launcher, SignIn, View};
use egui::{
    vec2, Align, Align2, Color32, FontData, FontDefinitions, FontFamily, FontId, Layout, Margin,
    Rect, RichText, Sense, Ui, UiBuilder,
};
use horizon_theme as theme;

/// The smallest control a finger hits reliably, in points.
const TOUCH: f32 = 48.0;
/// The widest a column gets, on a tablet.
const COLUMN: f32 = 440.0;

const MEDIUM: &str = "medium";

fn color(rgb: u32) -> Color32 {
    let [_, r, g, b] = rgb.to_be_bytes();
    Color32::from_rgb(r, g, b)
}

fn palette(ui: &Ui) -> theme::Palette {
    if ui.visuals().dark_mode {
        theme::DARK
    } else {
        theme::LIGHT
    }
}

/// How far a finger may roll and still press what it touched, in points. egui's own limits are a
/// mouse's: 6 points and 0.8 seconds, past which the press counts for nothing.
const FINGER: f32 = 16.0;

/// The design system's fonts, and a finger's touch. Call once, before the first frame.
pub fn setup(ctx: &egui::Context) {
    ctx.options_mut(|options| {
        options.input_options.max_click_dist = FINGER;
        options.input_options.max_click_duration = f64::INFINITY;
    });
    let mut fonts = FontDefinitions::empty();
    for (family, name, data) in [
        (
            FontFamily::Proportional,
            "geist",
            theme::fonts::GEIST_REGULAR,
        ),
        (FontFamily::Monospace, "mono", theme::fonts::GEIST_MONO),
        (
            FontFamily::Name(MEDIUM.into()),
            "geist-medium",
            theme::fonts::GEIST_MEDIUM,
        ),
    ] {
        fonts
            .font_data
            .insert(name.into(), FontData::from_static(data).into());
        fonts.families.insert(family, vec![name.into()]);
    }
    ctx.set_fonts(fonts);
}

fn font(step: theme::Step) -> FontId {
    let family = match (step.mono, step.weight) {
        (true, _) => FontFamily::Monospace,
        (_, 500..) => FontFamily::Name(MEDIUM.into()),
        _ => FontFamily::Proportional,
    };
    FontId::new(step.px, family)
}

fn text(value: impl Into<String>, step: theme::Step, rgb: u32) -> RichText {
    RichText::new(value).font(font(step)).color(color(rgb))
}

/// Draws the launcher over the whole of `ui`; `insets` is what the system covers (notch, bars).
pub fn show(ui: &mut Ui, launcher: &Launcher, insets: Margin) {
    let view = launcher.view();
    let p = palette(ui);
    let full = ui.max_rect();
    ui.painter().rect_filled(full, 0.0, color(p.page));
    let area = (full - insets).shrink(theme::GUTTER_NARROW);
    if let SignIn::Starting | SignIn::Code { .. } = view.sign_in {
        return column(ui, middle(area, COLUMN), "sign-in", |ui| {
            sign_in(ui, launcher, &view, &p);
        });
    }
    // A phone on its side has no height to stack everything in.
    if area.width() > area.height() && area.height() < 520.0 {
        let area = middle(area, 2.0 * COLUMN);
        let (left, right) = area.split_left_right_at_fraction(0.5);
        let gap = vec2(theme::GUTTER_NARROW, 0.0);
        let left = Rect::from_min_max(left.min, left.max - gap);
        let right = Rect::from_min_max(right.min + gap, right.max);
        column(ui, left, "left", |ui| {
            title(ui, &p);
            action(ui, launcher, &view, &p);
        });
        column(ui, right, "right", |ui| rows(ui, launcher, &view, &p));
    } else {
        column(ui, middle(area, COLUMN), "page", |ui| {
            title(ui, &p);
            rows(ui, launcher, &view, &p);
            ui.add_space(theme::SPACE[4]);
            action(ui, launcher, &view, &p);
        });
    }
}

fn middle(area: Rect, width: f32) -> Rect {
    Rect::from_center_size(area.center(), vec2(area.width().min(width), area.height()))
}

/// A column that scrolls when large text or a small phone makes it taller than the screen.
fn column(ui: &mut Ui, area: Rect, id: &str, add: impl FnOnce(&mut Ui)) {
    let builder = UiBuilder::new()
        .id_salt(id)
        .max_rect(area)
        .layout(Layout::top_down(Align::Min));
    ui.scope_builder(builder, |ui| {
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = vec2(theme::SPACE[1], theme::SPACE[1]);
                ui.add_space(theme::SPACE[4]);
                add(ui);
            });
    });
}

fn title(ui: &mut Ui, p: &theme::Palette) {
    ui.label(text("Horizon", theme::DISPLAY, p.ink));
    ui.add_space(theme::SPACE[4]);
}

fn rows(ui: &mut Ui, launcher: &Launcher, view: &View, p: &theme::Palette) {
    let (state, tint) = match &view.game {
        Game::Unavailable => (tr("Not available"), p.muted),
        Game::Missing => (tr("Not downloaded"), p.muted),
        Game::Installing(progress) => (percent(progress), p.ink_soft),
        Game::Ready | Game::Starting => (tr("Ready"), p.success),
    };
    row(ui, p, "01", &format!("Minecraft {}", view.version), |ui| {
        ui.label(text(state, theme::MICRO, tint));
    });
    let name = view.player.clone().unwrap_or_else(|| tr("No account"));
    row(ui, p, "02", &name, |ui| {
        let busy = matches!(view.game, Game::Installing(_) | Game::Starting);
        if view.player.is_some() && !busy && quiet_button(ui, p, &tr("Sign out")) {
            launcher.sign_out();
        }
    });
}

/// One row of the index list: its number, its name, a detail on the right and a rule below.
fn row(ui: &mut Ui, p: &theme::Palette, index: &str, name: &str, detail: impl FnOnce(&mut Ui)) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), theme::ROW), Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.bottom(), (theme::RULE, color(p.rule)));
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.label(text(index, theme::MICRO, p.muted));
            ui.add_space(theme::SPACE[1]);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                detail(ui);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Label::new(text(name, theme::HEADING, p.ink)).truncate());
                });
            });
        },
    );
}

/// The screen's one main action, what it is doing, and what went wrong.
fn action(ui: &mut Ui, launcher: &Launcher, view: &View, p: &theme::Palette) {
    match &view.game {
        Game::Installing(progress) => {
            let step = match progress.step {
                Step::Checking => tr("Checking your account"),
                Step::Game => tr("Downloading the game from Mojang"),
                Step::Sounds => tr("Downloading sounds and languages from Mojang"),
                Step::Preparing => tr("Getting the game ready"),
            };
            ui.label(text(step, theme::UI, p.ink_soft));
            bar(ui, p, progress.fraction);
            ui.add_space(theme::SPACE[1]);
            if button(ui, p, &tr("Cancel"), false) {
                launcher.cancel_install();
            }
        }
        Game::Starting => {
            button(ui, p, &tr("Starting…"), false);
        }
        _ if view.player.is_none() => {
            if button(ui, p, &tr("Sign in with Microsoft"), true) {
                launcher.sign_in();
            }
            note(
                ui,
                p,
                &tr("You need an account that owns Minecraft: Java Edition."),
            );
        }
        Game::Ready => {
            if button(ui, p, &tr("Play"), true) {
                launcher.play();
            }
        }
        Game::Missing => {
            if button(ui, p, &tr("Download"), true) {
                launcher.install();
            }
            note(ui, p, &tr("The game's files come straight from Mojang. Use Wi-Fi: it is a large download."));
        }
        Game::Unavailable => {
            note(ui, p, &trf(
                "This build can't get Minecraft {version} ready yet: its prepared tables are missing.",
                &[("version", &view.version)],
            ));
        }
    }
    error(ui, view, p);
}

fn sign_in(ui: &mut Ui, launcher: &Launcher, view: &View, p: &theme::Palette) {
    ui.label(text(tr("Sign in"), theme::TITLE, p.ink));
    ui.add_space(theme::SPACE[1]);
    if let SignIn::Code { code, url } = &view.sign_in {
        note(
            ui,
            p,
            &tr("Open the Microsoft page and enter this code. Then come back here."),
        );
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 88.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, theme::RADIUS_PLATE, color(p.plate));
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            code,
            FontId::new(32.0, FontFamily::Monospace),
            color(p.ink),
        );
        ui.add_space(theme::SPACE[1]);
        if button(ui, p, &tr("Open the Microsoft page"), true) {
            launcher.open(url);
        }
        note(ui, p, url.trim_start_matches("https://"));
    } else {
        note(ui, p, &tr("Asking Microsoft for a code…"));
    }
    if button(ui, p, &tr("Cancel"), false) {
        launcher.cancel_sign_in();
    }
    error(ui, view, p);
}

fn note(ui: &mut Ui, p: &theme::Palette, value: &str) {
    ui.label(text(value, theme::UI, p.muted));
}

fn error(ui: &mut Ui, view: &View, p: &theme::Palette) {
    if let Some(e) = &view.error {
        ui.add_space(theme::SPACE[1]);
        ui.label(text(e, theme::UI, p.danger));
    }
}

/// A full-width button; `main` for the screen's one accented action.
fn button(ui: &mut Ui, p: &theme::Palette, label: &str, main: bool) -> bool {
    let (fill, ink) = if main {
        (p.accent, p.on_accent)
    } else {
        (p.plate, p.ink)
    };
    let label = RichText::new(label)
        .font(FontId::new(theme::BODY.px, FontFamily::Name(MEDIUM.into())))
        .color(color(ink));
    let button = egui::Button::new(label)
        .fill(color(fill))
        .stroke(egui::Stroke::NONE)
        .corner_radius(TOUCH / 2.0)
        .min_size(vec2(0.0, TOUCH));
    // Justified: the button fills the column and its label sits in the middle.
    let pressed = ui.vertical_centered_justified(|ui| ui.add(button)).inner;
    show_press(ui, p, &pressed, TOUCH / 2.0);
    pressed.clicked()
}

/// Dims a control while a finger is on it, so the player sees that it answers.
fn show_press(ui: &Ui, p: &theme::Palette, control: &egui::Response, radius: f32) {
    if control.is_pointer_button_down_on() {
        let veil = color(p.page).gamma_multiply(0.35);
        ui.painter().rect_filled(control.rect, radius, veil);
    }
}

fn quiet_button(ui: &mut Ui, p: &theme::Palette, label: &str) -> bool {
    let button = egui::Button::new(text(label, theme::UI, p.ink_soft))
        .frame(false)
        .min_size(vec2(TOUCH, TOUCH));
    let pressed = ui.add(button);
    show_press(ui, p, &pressed, theme::RADIUS);
    pressed.clicked()
}

fn percent(progress: &Progress) -> String {
    progress
        .fraction
        .map_or_else(|| "…".into(), |f| format!("{:.0} %", f * 100.0))
}

fn bar(ui: &mut Ui, p: &theme::Palette, fraction: Option<f32>) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
    ui.painter().rect_filled(rect, 2.0, color(p.rule));
    let mut done = rect;
    done.set_width(rect.width() * fraction.unwrap_or(0.0).clamp(0.0, 1.0));
    ui.painter().rect_filled(done, 2.0, color(p.accent));
}
