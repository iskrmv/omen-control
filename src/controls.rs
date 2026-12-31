//! Glass controls: segments, switches, sliders and buttons. All of them work
//! with the keyboard and report themselves to screen readers.
use crate::glass::{self, stretched, Tube};
use crate::motion::{self, fade, spring, LEAD, TOUCH, TRAIL};
use crate::theme::{mix, title, Palette};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, CursorIcon, EventFilter, Id, Key, Rect, Response, Sense, Stroke, Ui, WidgetInfo,
    WidgetType,
};
use std::f32::consts::PI;

fn focus_ring(ui: &Ui, r: &Response, rect: Rect, radius: f32, p: Palette) {
    if r.has_focus() {
        let rect = rect.expand(3.0);
        ui.painter().rect_stroke(rect, (radius + 3.0) * p.round, Stroke::new(2.0_f32, p.ink), egui::StrokeKind::Inside);
    }
}

/// One choice out of a few. The selection is a drop of glass that stretches
/// towards the new choice. Returns the index that was clicked.
pub fn segments(ui: &mut Ui, id: Id, size: egui::Vec2, labels: &[&str], selected: usize, p: Palette) -> Option<usize> {
    let (bar, _) = ui.allocate_exact_size(size, Sense::hover());
    let radius = bar.height() / 2.0;
    glass::slab(ui.painter(), bar, radius, p.groove());
    let row = bar.shrink(4.0);
    let w = row.width() / labels.len() as f32;
    let cell = |i: usize| Rect::from_min_size(row.min + vec2(w * i as f32, 0.0), vec2(w, row.height()));

    let mut clicked = None;
    let mut held = false;
    let responses: Vec<Response> = labels
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let r = ui.interact(cell(i), id.with(i), Sense::click());
            r.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, ui.is_enabled(), i == selected, *label));
            if r.clicked() {
                clicked = Some(i);
            }
            held |= i == selected && r.is_pointer_button_down_on();
            r.on_hover_cursor(CursorIcon::PointingHand)
        })
        .collect();

    let ctx = ui.ctx().clone();
    // Offsets, not screen positions: resizing or scrolling must not animate.
    let goal = selected as f32;
    let last = ctx.data(|d| d.get_temp::<f32>(id.with("dir"))).unwrap_or(goal);
    let right = if goal != last {
        ctx.data_mut(|d| d.insert_temp(id.with("right"), goal > last));
        goal > last
    } else {
        ctx.data(|d| d.get_temp(id.with("right"))).unwrap_or(true)
    };
    ctx.data_mut(|d| d.insert_temp(id.with("dir"), goal));
    let (lf, rf) = if right { (TRAIL, LEAD) } else { (LEAD, TRAIL) };
    let a = spring(&ctx, id.with("l"), goal, lf).max(-0.04);
    let b = spring(&ctx, id.with("r"), goal + 1.0, rf).min(labels.len() as f32 + 0.04);
    let swell = spring(&ctx, id.with("held"), held as u8 as f32, TOUCH) * 2.5;
    let blob = stretched(row.left() + a * w, row.left() + b * w, row, w, p.round).expand(swell * p.round);
    glass::slab(ui.painter(), blob, blob.height() / 2.0, p.drop());

    for (i, (label, r)) in labels.iter().zip(&responses).enumerate() {
        let c = cell(i);
        let covered = ((blob.right().min(c.right()) - blob.left().max(c.left())) / w).clamp(0.0, 1.0);
        let hover = fade(&ctx, id.with(("hover", i)), r.hovered());
        let color = mix(mix(p.muted, p.ink, hover * 0.8), p.on_drop, covered);
        ui.painter().text(c.center(), Align2::CENTER_CENTER, *label, title(14.5), color);
        focus_ring(ui, r, c, c.height() / 2.0, p);
    }
    clicked
}

/// Switch with its label. Returns true when the value changed.
pub fn switch(ui: &mut Ui, on: &mut bool, label: &str, p: Palette) -> bool {
    const SIZE: egui::Vec2 = vec2(46.0, 26.0);
    let font = egui::FontId::proportional(14.0);
    let text = ui.painter().layout_no_wrap(label.into(), font, p.ink);
    let (rect, mut r) = ui.allocate_exact_size(vec2(SIZE.x + 12.0 + text.size().x, 32.0), Sense::click());
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    r.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *on, label));
    let ctx = ui.ctx();
    let track = Rect::from_min_size(pos2(rect.left(), rect.center().y - SIZE.y / 2.0), SIZE);
    let lit = fade(ctx, r.id.with("lit"), *on);
    let mut groove = p.groove();
    groove.top = mix(groove.top, p.cpu, lit);
    groove.bottom = mix(groove.bottom, p.cpu, lit);
    glass::slab(ui.painter(), track, SIZE.y / 2.0, groove);

    const KNOB: f32 = 25.0;
    let goal = if *on { SIZE.x - KNOB - 3.0 } else { 3.0 };
    let (lf, rf) = if *on { (TRAIL, LEAD) } else { (LEAD, TRAIL) };
    let grow = spring(ctx, r.id.with("held"), r.is_pointer_button_down_on() as u8 as f32, TOUCH) * 5.0;
    let left = spring(ctx, r.id.with("l"), goal, lf) - if *on { grow } else { 0.0 };
    let right = spring(ctx, r.id.with("r"), goal + KNOB, rf) + if *on { 0.0 } else { grow };
    let knob = stretched(track.left() + left, track.left() + right, track.shrink(3.0), KNOB + grow, p.round);
    glass::slab(ui.painter(), knob, knob.height() / 2.0, p.pearl());

    let at = pos2(track.right() + 12.0, rect.center().y - text.size().y / 2.0);
    ui.painter().galley(at, text, p.ink);
    focus_ring(ui, &r, track, SIZE.y / 2.0, p);
    let changed = r.changed();
    r.on_hover_cursor(CursorIcon::PointingHand);
    changed
}

/// Horizontal slider from 0 to 100, filled with coloured liquid.
pub fn slider(ui: &mut Ui, value: &mut u8, width: f32, color: Color32, label: &str, p: Palette) {
    let (rect, r) = ui.allocate_exact_size(vec2(width, 34.0), Sense::click_and_drag());
    const THUMB: f32 = 30.0;
    let track = Rect::from_center_size(rect.center(), vec2(rect.width(), 12.0));
    let span = (track.left() + THUMB / 2.0 - 2.0)..=(track.right() - THUMB / 2.0 + 2.0);
    if let Some(m) = r.interact_pointer_pos() {
        *value = egui::remap_clamp(m.x, span.clone(), 0.0..=100.0).round() as u8;
    }
    if r.has_focus() {
        let filter = EventFilter { horizontal_arrows: true, ..Default::default() };
        ui.memory_mut(|m| m.set_focus_lock_filter(r.id, filter));
        let step = ui.input(|k| k.num_presses(Key::ArrowRight) as i32 - k.num_presses(Key::ArrowLeft) as i32);
        *value = (*value as i32 + step).clamp(0, 100) as u8;
    }
    r.widget_info(|| WidgetInfo::slider(ui.is_enabled(), *value as f64, label));
    let ctx = ui.ctx();
    // Follows the hand exactly while dragged, glides after a click or a key.
    let feel = if r.dragged() { motion::Feel(70.0, 1.0) } else { motion::FADE };
    let x = egui::lerp(span, spring(ctx, r.id.with("x"), *value as f32 / 100.0, feel));
    let touch = spring(ctx, r.id.with("touch"), if r.dragged() { 1.0 } else { r.hovered() as u8 as f32 * 0.35 }, TOUCH);

    glass::slab(ui.painter(), track, 6.0, p.groove());
    let fill = Rect::from_min_max(track.min, pos2(x, track.bottom())).shrink(1.5);
    if *value > 0 {
        glass::slab(ui.painter(), fill, 6.0, p.liquid(color));
    }
    let thumb = Rect::from_center_size(pos2(x, track.center().y), vec2(THUMB + 8.0 * touch, 22.0 + 5.0 * touch));
    glass::slab(ui.painter(), thumb, thumb.height() / 2.0, p.pearl());
    focus_ring(ui, &r, thumb, thumb.height() / 2.0, p);
    r.on_hover_cursor(CursorIcon::PointingHand);
}

/// A drop that can be pulled along the curve. `touch` runs from 0 to 1.
pub fn handle(ui: &Ui, at: egui::Pos2, touch: f32, fixed: bool, p: Palette) {
    let size = if fixed { 14.0 } else { 20.0 + 9.0 * touch };
    let rect = Rect::from_center_size(at, vec2(size, size));
    glass::slab(ui.painter(), rect, size / 2.0, if fixed { p.drop() } else { p.pearl() });
}

/// Sample of a colour theme: a small panel with both liquids in it.
pub fn swatch(ui: &mut Ui, size: egui::Vec2, name: &str, t: Palette, selected: bool, p: Palette) -> bool {
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, ui.is_enabled(), selected, name));
    let ctx = ui.ctx();
    let down = r.is_pointer_button_down_on();
    let touch = spring(ctx, r.id.with("touch"), if down { -1.0 } else { r.hovered() as u8 as f32 }, TOUCH);
    let on = spring(ctx, r.id.with("on"), selected as u8 as f32, TRAIL);
    let body = rect.shrink(6.0).expand(2.0 * touch);
    let paint = ui.painter();
    if on > 0.01 {
        // A ring of the theme's own liquid closes around the chosen sample.
        let ring = body.expand(5.0 * on);
        paint.rect_filled(ring, 25.0 * t.round, t.cpu.gamma_multiply(on.clamp(0.0, 1.0)));
    }
    glass::slab(paint, body, 20.0, t.panel_glass());
    let level = 0.62 + 0.26 * on + 0.06 * touch;
    let radius = (body.width() * 0.17).min(20.0);
    for (side, liquid, fill) in [(-1.0, t.cpu, level), (1.0, t.gpu, level - 0.18)] {
        let center = pos2(body.center().x + side * (radius + 7.0), body.top() + radius + 17.0);
        let (from, sweep) = (PI * 0.75, PI * 1.5);
        glass::tube(paint, Tube { center, radius, width: 9.0, from, sweep, fill, liquid }, t.groove());
    }
    let at = pos2(body.center().x, body.bottom() - 17.0);
    paint.text(at, Align2::CENTER_CENTER, name, title(13.5), t.ink);
    focus_ring(ui, &r, body.expand(4.0), 23.0, p);
    let clicked = r.clicked();
    r.on_hover_cursor(CursorIcon::PointingHand);
    clicked
}

pub fn button(ui: &mut Ui, label: &str, p: Palette) -> Response {
    raised(ui, label, vec2(0.0, 34.0), 0.0, p)
}

/// The main action of the window. Colour drains out while there is nothing to
/// apply.
pub fn primary(ui: &mut Ui, label: &str, p: Palette) -> Response {
    let id = ui.id().with("primary");
    let lit = fade(ui.ctx(), id, ui.is_enabled());
    raised(ui, label, vec2(124.0, 42.0), lit, p)
}

fn raised(ui: &mut Ui, label: &str, min: egui::Vec2, lit: f32, p: Palette) -> Response {
    let font = title(if min.y > 40.0 { 16.0 } else { 14.0 });
    let text = ui.painter().layout_no_wrap(label.into(), font, Color32::PLACEHOLDER);
    let size = vec2((text.size().x + 34.0).max(min.x), min.y);
    let (rect, r) = ui.allocate_exact_size(size, Sense::click());
    r.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), label));
    let ctx = ui.ctx();
    let down = r.is_pointer_button_down_on();
    let touch = spring(ctx, r.id.with("touch"), if down { -1.0 } else { r.hovered() as u8 as f32 * 0.5 }, TOUCH);
    let body = rect.expand2(vec2(2.4, 1.6) * touch);
    let (g, on_key) = p.key();
    let t = p.liquid(p.cpu);
    let off = if min.y > 40.0 { p.groove() } else { g };
    let g = glass::Glass {
        top: mix(off.top, t.top, lit),
        bottom: mix(off.bottom, t.bottom, lit),
        shadow: if min.y > 40.0 { g.shadow * lit } else { g.shadow },
        outline: g.outline.map(|o| mix(o, t.top, lit)),
        ..g
    };
    glass::slab(ui.painter(), body, body.height() / 2.0, g);
    let idle = if min.y > 40.0 { p.muted } else { on_key };
    let color = mix(idle, p.on_liquid, lit);
    ui.painter().galley(body.center() - text.size() / 2.0, text, color);
    focus_ring(ui, &r, body, body.height() / 2.0, p);
    r.on_hover_cursor(if ui.is_enabled() { CursorIcon::PointingHand } else { CursorIcon::Default })
}
