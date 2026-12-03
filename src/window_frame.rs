//! The app's own title bar and window edges, used on Linux.
//!
//! Under Wayland (including WSL), winit's built-in window frame looks dated
//! and, in WSL, leaves stale outlines behind after maximizing. Drawing the
//! frame ourselves avoids both. Windows and macOS keep their native frames.

use eframe::egui::{
    self, viewport::ResizeDirection, Color32, CursorIcon, Id, Order, Pos2, Rect, Sense, Stroke,
    ViewportCommand,
};

use crate::theme::Palette;

/// Whether this platform uses the custom frame instead of the system one.
pub const ENABLED: bool = cfg!(target_os = "linux");

/// Width of the invisible grab zone along each window edge.
const EDGE: f32 = 6.0;

pub fn is_maximized(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().maximized.unwrap_or(false))
}

/// Lets the user drag `rect` to move the window and double-click it to
/// maximize. Call before adding the widgets on top of it, so they keep
/// their own clicks.
pub fn title_bar_drag(ui: &egui::Ui, rect: Rect) {
    let response = ui.interact(rect, Id::new("title_bar_drag"), Sense::click_and_drag());
    if response.double_clicked() {
        let max = is_maximized(ui.ctx());
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
    } else if response.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

/// Minimize, maximize/restore and close buttons, laid out right to left.
pub fn window_controls(ui: &mut egui::Ui, p: &Palette) {
    let ctx = ui.ctx().clone();
    let maximized = is_maximized(&ctx);
    if control(ui, p, Glyph::Close, "Close").clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }
    let (glyph, tip) = if maximized {
        (Glyph::Restore, "Restore")
    } else {
        (Glyph::Maximize, "Maximize")
    };
    if control(ui, p, glyph, tip).clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    }
    if control(ui, p, Glyph::Minimize, "Minimize").clicked() {
        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
    }
}

/// Resize from the window edges, and draw a thin outline while not maximized.
/// Call once per frame, before the panels.
pub fn edges(ctx: &egui::Context, p: &Palette) {
    if is_maximized(ctx) {
        return;
    }
    let screen = ctx.screen_rect();
    ctx.layer_painter(egui::LayerId::new(
        Order::Foreground,
        Id::new("window_outline"),
    ))
    .rect_stroke(
        screen.shrink(0.5),
        0.0,
        Stroke::new(1.0_f32, p.border_strong),
        egui::StrokeKind::Inside,
    );

    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let Some(dir) = edge_at(screen, pos) else {
        return;
    };
    ctx.set_cursor_icon(cursor_for(dir));
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
    }
}

fn edge_at(screen: Rect, pos: Pos2) -> Option<ResizeDirection> {
    let left = pos.x - screen.left() < EDGE;
    let right = screen.right() - pos.x < EDGE;
    let top = pos.y - screen.top() < EDGE;
    let bottom = screen.bottom() - pos.y < EDGE;
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => ResizeDirection::NorthWest,
        (_, true, true, _) => ResizeDirection::NorthEast,
        (true, _, _, true) => ResizeDirection::SouthWest,
        (_, true, _, true) => ResizeDirection::SouthEast,
        (true, ..) => ResizeDirection::West,
        (_, true, ..) => ResizeDirection::East,
        (_, _, true, _) => ResizeDirection::North,
        (_, _, _, true) => ResizeDirection::South,
        _ => return None,
    })
}

fn cursor_for(dir: ResizeDirection) -> CursorIcon {
    match dir {
        ResizeDirection::North | ResizeDirection::South => CursorIcon::ResizeVertical,
        ResizeDirection::East | ResizeDirection::West => CursorIcon::ResizeHorizontal,
        ResizeDirection::NorthWest | ResizeDirection::SouthEast => CursorIcon::ResizeNwSe,
        ResizeDirection::NorthEast | ResizeDirection::SouthWest => CursorIcon::ResizeNeSw,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Glyph {
    Minimize,
    Maximize,
    Restore,
    Close,
}

/// One title-bar button, with its icon drawn as crisp lines.
fn control(ui: &mut egui::Ui, p: &Palette, glyph: Glyph, tip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(40.0, 30.0), Sense::click());
    let response = response.on_hover_text(tip);
    let hovered = response.hovered();
    let (bg, fg) = match (glyph, hovered) {
        (Glyph::Close, true) => (Color32::from_rgb(0xC4, 0x2B, 0x1C), Color32::WHITE),
        (_, true) => (p.surface_alt, p.text),
        _ => (Color32::TRANSPARENT, p.text_weak),
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, bg);

    let c = rect.center();
    let s = 5.0;
    let stroke = Stroke::new(1.2_f32, fg);
    match glyph {
        Glyph::Minimize => {
            painter.line_segment([c + egui::vec2(-s, 0.0), c + egui::vec2(s, 0.0)], stroke);
        }
        Glyph::Maximize => {
            let r = Rect::from_center_size(c, egui::vec2(2.0 * s, 2.0 * s));
            painter.rect_stroke(r, 1.0, stroke, egui::StrokeKind::Middle);
        }
        Glyph::Restore => {
            let back = Rect::from_min_size(c + egui::vec2(-s + 2.5, -s), egui::vec2(7.5, 7.5));
            let front = Rect::from_min_size(c + egui::vec2(-s, -s + 2.5), egui::vec2(7.5, 7.5));
            painter.rect_stroke(back, 1.0, stroke, egui::StrokeKind::Middle);
            painter.rect_filled(front, 1.0, if hovered { bg } else { p.surface });
            painter.rect_stroke(front, 1.0, stroke, egui::StrokeKind::Middle);
        }
        Glyph::Close => {
            painter.line_segment([c + egui::vec2(-s, -s), c + egui::vec2(s, s)], stroke);
            painter.line_segment([c + egui::vec2(-s, s), c + egui::vec2(s, -s)], stroke);
        }
    }
    response
}
