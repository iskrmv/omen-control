use crate::platform::{self, PowerMode};
use crate::settings::{PowerSettings, Settings, Theme};
use crate::theme::{self, number, Palette};
use crate::updater::{State as UpdateState, Updater};
use crate::worker::{Command, Handle, Snapshot, HISTORY_SECS};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Mesh, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui};
use omen_core::board::{BoardInfo, Support};
use omen_core::controller::blocked;
use omen_core::policy::{FanSettings, Profile};
use std::f32::consts::{PI, TAU};
use std::time::Duration;

const FANS: [&str; 2] = ["CPU fan", "GPU fan"];
/// Rotors turn at 1/240 of the measured speed. Faster, and a repeating blade
/// pattern appears to stand still or run backwards.
const SLOW_MOTION: f32 = 240.0;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Cooling,
    Power,
    Settings,
}

pub struct App {
    handle: Handle,
    updater: Updater,
    board: BoardInfo,
    prefs: Settings,
    demo: bool,
    page: Page,
    draft: FanSettings,
    power: PowerSettings,
    accepted: u32,
    angle: [f32; 2],
    autostart: Option<bool>,
    notice: String,
    confirm_unlock: bool,
}

impl App {
    pub fn new(
        ctx: &egui::Context,
        handle: Handle,
        updater: Updater,
        board: BoardInfo,
        prefs: Settings,
        demo: bool,
    ) -> Self {
        theme::install(ctx);
        theme::set(ctx, prefs.theme);
        Self {
            handle,
            updater,
            board,
            demo,
            page: Page::Cooling,
            draft: prefs.fans.clone(),
            power: prefs.power.clone(),
            prefs,
            accepted: 0,
            angle: [0.0, 0.9],
            autostart: None,
            notice: String::new(),
            confirm_unlock: false,
        }
    }

    fn degrees(&self, celsius: Option<f32>) -> String {
        match celsius {
            Some(c) if self.prefs.fahrenheit => format!("{:.0} °F", c * 1.8 + 32.0),
            Some(c) => format!("{c:.0} °C"),
            None => "No reading".into(),
        }
    }

    fn send_prefs(&self) {
        self.handle.send(Command::Prefs(self.prefs.clone()));
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            platform::show_window(false);
            return;
        }
        if platform::window_hidden() {
            // eframe reveals its window after the first frame, also when the
            // app was started with --background. `settle_window` hides it again.
            return;
        }
        let s = self.handle.snapshot();
        if s.accepted != self.accepted {
            // A profile was accepted here, from the tray or by a power change.
            self.accepted = s.accepted;
            if let Some(a) = &s.status.active {
                self.draft = a.clone();
            }
        }
        let p = theme::palette(ctx);

        egui::TopBottomPanel::top("nav")
            .frame(egui::Frame::new().fill(p.base).inner_margin(egui::Margin {
                left: 20,
                right: 20,
                top: 12,
                bottom: 4,
            }))
            .show_separator_line(false)
            .show(ctx, |ui| self.nav(ui, &s, p));
        if self.page == Page::Cooling {
            egui::TopBottomPanel::bottom("apply")
                .frame(egui::Frame::new().fill(p.panel).inner_margin(egui::Margin::symmetric(20, 12)))
                .show(ctx, |ui| self.apply_row(ui, &s, p));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.base).inner_margin(egui::Margin::symmetric(20, 8)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.set_max_width(ui.available_width().min(1040.0));
                    self.banners(ui, &s, p);
                    match self.page {
                        Page::Cooling => self.cooling(ui, &s, p),
                        Page::Power => self.power_page(ui, &s, p),
                        Page::Settings => self.settings_page(ui, &s, p),
                    }
                });
            });
        self.unlock_dialog(ctx);
    }
}

// ---- Frame ----------------------------------------------------------------

impl App {
    fn nav(&mut self, ui: &mut Ui, s: &Snapshot, p: Palette) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 22.0;
            for (page, name) in [(Page::Cooling, "Cooling"), (Page::Power, "Power"), (Page::Settings, "Settings")] {
                let on = self.page == page;
                let text = RichText::new(name).font(number(19.0)).color(if on { p.ink } else { p.muted });
                let r = ui.add(egui::Button::new(text).frame(false));
                if on {
                    let y = r.rect.bottom() - 1.0;
                    ui.painter()
                        .line_segment([pos2(r.rect.left(), y), pos2(r.rect.right(), y)], Stroke::new(2.0_f32, p.cpu));
                }
                if r.clicked() {
                    self.page = page;
                    if page == Page::Settings && !self.demo {
                        self.autostart = Some(platform::autostart_enabled());
                    }
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let source = match s.on_ac {
                    Some(true) => "Plugged in",
                    Some(false) => "On battery",
                    None => "",
                };
                ui.label(RichText::new(source).color(p.muted));
                ui.add(egui::Label::new(RichText::new(&self.board.product).color(p.muted)).truncate());
            });
        });
    }

    fn banners(&mut self, ui: &mut Ui, s: &Snapshot, p: Palette) {
        let note = |ui: &mut Ui, text: &str| {
            ui.horizontal_wrapped(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(8.0, 18.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 4.0, p.warn);
                ui.label(text);
            });
        };
        if self.demo {
            note(ui, "Demo with simulated readings. No hardware is read or changed.");
        }
        if let UpdateState::Available(u) = self.updater.state() {
            ui.horizontal(|ui| {
                note(ui, &format!("Version {} is available.", u.version));
                if ui.button("Update now").clicked() {
                    self.updater.install(u);
                    self.page = Page::Settings;
                }
            });
        }
        if let Some(app) = &s.conflict {
            note(
                ui,
                &format!(
                    "{app} is running and may override the fan speed. Close it before using a profile other than Auto."
                ),
            );
        }
        if !s.save_error.is_empty() {
            note(ui, &s.save_error);
        }
        if s.status.ready && !s.status.can_write && self.board.support() == Support::Unverified {
            ui.horizontal_wrapped(|ui| {
                note(
                    ui,
                    &format!("Board {} is not on the supported list, so fan speeds are read-only.", self.board.board),
                );
                if ui.button("Unlock control…").clicked() {
                    self.confirm_unlock = true;
                }
            });
        }
    }

    fn unlock_dialog(&mut self, ctx: &egui::Context) {
        if !self.confirm_unlock {
            return;
        }
        let r = egui::Modal::new("unlock".into()).show(ctx, |ui| {
            ui.set_width(430.0);
            ui.heading("Unlock fan control on this board?");
            ui.label(format!(
                "The firmware of board {} answers the fan commands, but nobody has confirmed that it obeys them. \
                 Stay at the laptop the first time and check that the measured speed follows your request. \
                 Auto hands the fans back at any moment.",
                self.board.board
            ));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if ui.button("Unlock control").clicked() {
                    self.handle.send(Command::Unlock(true));
                    self.confirm_unlock = false;
                }
                if ui.button("Keep read-only").clicked() {
                    self.confirm_unlock = false;
                }
            });
        });
        if r.should_close() {
            self.confirm_unlock = false;
        }
    }

    fn apply_row(&mut self, ui: &mut Ui, s: &Snapshot, p: Palette) {
        let same = s.status.active.as_ref().is_some_and(|a| a.same_request(&self.draft));
        let reason = if !s.service {
            Some("The fan service is off. Turn it on in Settings.")
        } else {
            blocked(&s.status, &self.draft).filter(|_| s.status.ready)
        };
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let enabled = reason.is_none() && s.status.ready && !same;
                let (fill, text) = if enabled { (p.ink, p.base) } else { (p.well, p.muted) };
                let button = egui::Button::new(RichText::new("Apply").font(number(17.0)).color(text))
                    .fill(fill)
                    .min_size(vec2(112.0, 38.0));
                if ui.add_enabled(enabled, button).clicked() {
                    self.handle.send(Command::Apply(self.draft.clone()));
                }
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let (text, warn) = match reason {
                        Some(r) => (r, !s.service),
                        None => (s.status.message.as_str(), s.status.error),
                    };
                    ui.add(egui::Label::new(RichText::new(text).color(if warn { p.warn } else { p.ink })).wrap());
                });
            });
        });
    }
}

// ---- Cooling --------------------------------------------------------------

impl App {
    fn cooling(&mut self, ui: &mut Ui, s: &Snapshot, p: Palette) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 236.0), Sense::hover());
        ui.painter().rect_filled(rect, 10.0, p.panel);
        let half = rect.width() / 2.0;
        for fan in 0..2 {
            let r =
                Rect::from_min_size(rect.min + vec2(half * fan as f32, 0.0), vec2(half, rect.height())).shrink(14.0);
            self.fan(ui, s, p, fan, r);
        }
        let spinning = s.status.rpm.is_some_and(|r| r != [0, 0]);
        let focused = ui.input(|i| i.viewport().focused.unwrap_or(true));
        if spinning && self.prefs.animate && focused && platform::window_visible() {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }

        ui.add_space(8.0);
        self.profiles(ui, p);
        ui.label(RichText::new(self.draft.profile.explanation()).color(p.muted));
        match self.draft.profile {
            Profile::Manual => self.sliders(ui, s, p),
            Profile::Curve => self.curve(ui, s, p),
            _ => {}
        }
        if self.draft.profile != Profile::Auto && s.status.boost {
            ui.label(
                RichText::new("Above 90 °C both fans run at full speed until it cools below 80 °C.").color(p.warn),
            );
        }
    }

    /// One rotor with its gauge on the left, figures on the right.
    fn fan(&mut self, ui: &mut Ui, s: &Snapshot, p: Palette, fan: usize, r: Rect) {
        let color = [p.cpu, p.gpu][fan];
        let rpm = s.status.rpm.map(|v| v[fan]);
        let target = s.status.target_rpm.map(|v| v[fan]).filter(|v| *v > 0);
        let max = s.status.limits.map_or(6000.0, |l| l.max[fan] as f32 * 100.0);
        let min = s.status.limits.map(|l| l.min[fan] as f32 * 100.0);

        let radius = (r.height() / 2.0).min(r.width() * 0.27);
        let center = pos2(r.left() + radius, r.center().y);
        if self.prefs.animate {
            let dt = ui.input(|i| i.stable_dt).min(0.1);
            self.angle[fan] = (self.angle[fan] - dt * rpm.unwrap_or(0) as f32 / 60.0 * TAU / SLOW_MOTION) % TAU;
        }
        let paint = ui.painter();

        // Gauge: 270 degrees, zero at lower left.
        let at = |v: f32| PI * 0.75 + PI * 1.5 * (v / max).clamp(0.0, 1.0);
        let ring = radius - 5.0;
        arc(paint, center, ring, at(0.0), at(max), Stroke::new(7.0_f32, p.well));
        if let Some(min) = min {
            // The stretch no manual request can reach.
            arc(paint, center, ring, at(0.0), at(min), Stroke::new(2.0_f32, p.line));
        }
        if let Some(v) = rpm.filter(|v| *v > 0) {
            arc(paint, center, ring, at(0.0), at(v as f32), Stroke::new(7.0_f32, color));
        }
        if let Some(t) = target {
            let d = direction(at(t as f32));
            paint.line_segment([center + d * (ring - 8.0), center + d * (ring + 5.0)], Stroke::new(3.0_f32, p.ink));
        }
        rotor(paint, center, radius - 19.0, self.angle[fan], p, color);

        let x = center.x + radius + 20.0;
        let right = r.right() - 6.0;
        let text =
            |y: f32, s: &str, font: FontId, c: Color32| paint.text(pos2(x, r.top() + y), Align2::LEFT_TOP, s, font, c);
        text(0.0, FANS[fan], FontId::proportional(14.0), p.muted);
        let big = text(
            21.0,
            &rpm.map_or("No reading".into(), |v| v.to_string()),
            number(if rpm.is_some() { 38.0 } else { 22.0 }),
            p.ink,
        );
        if rpm.is_some() {
            paint.text(big.right_bottom() + vec2(6.0, -7.0), Align2::LEFT_BOTTOM, "RPM", number(14.0), p.muted);
        }
        let mode = match target {
            Some(t) => format!("Target {t} RPM"),
            None if rpm.is_some() => "Set by firmware".into(),
            None => String::new(),
        };
        text(67.0, &mode, FontId::proportional(13.0), p.muted);

        let temp = [s.status.cpu_temp, s.status.gpu_temp][fan];
        text(95.0, ["CPU temperature", "GPU temperature"][fan], FontId::proportional(14.0), p.muted);
        text(116.0, &self.degrees(temp), number(24.0), p.ink);

        let chart = Rect::from_min_max(pos2(x, r.top() + 156.0), pos2(right, r.bottom() - 2.0));
        paint.line_segment([chart.left_bottom(), chart.right_bottom()], Stroke::new(1.0_f32, p.line));
        let mut run: Vec<Pos2> = vec![];
        for (t, v) in &s.history {
            match v {
                Some(v) if s.now - t <= HISTORY_SECS => run.push(pos2(
                    chart.right() - ((s.now - t) / HISTORY_SECS) as f32 * chart.width(),
                    chart.bottom() - 2.0 - (v[fan] as f32 / max).min(1.0) * (chart.height() - 4.0),
                )),
                Some(_) => {}
                None => {
                    paint.add(Shape::line(std::mem::take(&mut run), Stroke::new(2.0_f32, color)));
                }
            }
        }
        paint.add(Shape::line(run, Stroke::new(2.0_f32, color)));

        // Details on hover, so the figures stay uncluttered.
        let id = ui.id().with(("fan", fan));
        let response = ui.interact(r, id, Sense::hover());
        response.widget_info(|| {
            let speed = rpm.map_or("no reading".into(), |v| format!("{v} RPM"));
            egui::WidgetInfo::labeled(egui::WidgetType::Label, true, format!("{}: {speed}", FANS[fan]))
        });
        response.on_hover_ui_at_pointer(|ui| {
            if let Some(l) = s.status.limits {
                ui.label(format!("Firmware range {} to {} RPM", l.min[fan] as u32 * 100, l.max[fan] as u32 * 100));
            }
            ui.label("The chart shows the last minute in 100 RPM steps.");
            if fan == 0 {
                ui.label(&self.board.cpu);
                for r in &s.status.cpu_readings {
                    let note = if r.trusted { "" } else { " (has not changed yet)" };
                    ui.label(format!("{}: {}{note}", r.label, self.degrees(Some(r.celsius))));
                }
            } else if s.gpu_name.is_empty() {
                ui.label(&s.gpu_message);
            } else {
                ui.label(&s.gpu_name);
            }
        });
    }

    fn profiles(&mut self, ui: &mut Ui, p: Palette) {
        let n = Profile::ALL.len() as f32;
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
        ui.painter().rect_filled(bar, 7.0, p.well);
        for (i, profile) in Profile::ALL.into_iter().enumerate() {
            let w = bar.width() / n;
            let r = Rect::from_min_size(bar.min + vec2(w * i as f32, 0.0), vec2(w, bar.height())).shrink(4.0);
            let on = self.draft.profile == profile;
            let resp = ui.interact(r, ui.id().with(profile.label()), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, profile.label()));
            if on {
                ui.painter().rect_filled(r, 5.0, p.ink);
            }
            if resp.has_focus() || resp.hovered() {
                ui.painter().rect_stroke(r, 5.0, Stroke::new(1.5_f32, p.muted), egui::StrokeKind::Inside);
            }
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                profile.label(),
                number(15.5),
                if on { p.base } else { p.ink },
            );
            if resp.clicked() {
                self.draft.profile = profile;
            }
        }
    }

    fn sliders(&mut self, ui: &mut Ui, s: &Snapshot, p: Palette) {
        ui.add_space(6.0);
        for fan in 0..2 {
            ui.horizontal(|ui| {
                let value = if fan == 0 { &mut self.draft.cpu } else { &mut self.draft.gpu };
                ui.add_sized([64.0, 30.0], egui::Label::new(FANS[fan]));
                let color = [p.cpu, p.gpu][fan];
                ui.spacing_mut().slider_width = (ui.available_width() - 190.0).max(120.0);
                ui.visuals_mut().selection.bg_fill = color;
                ui.add(egui::Slider::new(value, 0..=100).show_value(false).trailing_fill(true))
                    .widget_info(|| egui::WidgetInfo::slider(true, *value as f64, FANS[fan]));
                let speed = s.status.limits.map(|l| l.target(fan, *value) as u32 * 100);
                let text = match (*value, speed) {
                    (0, _) => "Firmware Auto".to_string(),
                    (v, Some(rpm)) => format!("{v}%   {rpm} RPM"),
                    (v, None) => format!("{v}%"),
                };
                ui.label(RichText::new(text).font(number(15.0)));
            });
        }
    }

    fn curve(&mut self, ui: &mut Ui, s: &Snapshot, p: Palette) {
        const T: (f32, f32) = (35.0, 100.0);
        let (outer, _) = ui.allocate_exact_size(vec2(ui.available_width(), 200.0), Sense::hover());
        let plot = Rect::from_min_max(outer.min + vec2(46.0, 10.0), outer.max - vec2(14.0, 26.0));
        let at = |t: f32, v: f32| {
            pos2(
                egui::remap_clamp(t, T.0..=T.1, plot.left()..=plot.right()),
                egui::remap_clamp(v, 0.0..=100.0, plot.bottom()..=plot.top()),
            )
        };
        for v in [0.0, 50.0, 100.0] {
            ui.painter().line_segment([at(T.0, v), at(T.1, v)], Stroke::new(1.0_f32, p.line));
            ui.painter().text(
                at(T.0, v) - vec2(8.0, 0.0),
                Align2::RIGHT_CENTER,
                format!("{v:.0}%"),
                number(13.0),
                p.muted,
            );
        }
        for i in 0..4 {
            let pt = self.draft.points[i];
            let pos = at(pt.temp as f32, pt.percent as f32);
            let id = ui.id().with(("point", i));
            let resp = ui.interact(
                Rect::from_center_size(pos, vec2(34.0, 34.0)),
                id,
                if i < 3 { Sense::click_and_drag() } else { Sense::hover() },
            );
            if i < 3 {
                if let (true, Some(m)) = (resp.dragged(), resp.interact_pointer_pos()) {
                    let v = egui::remap_clamp(m.y, plot.bottom()..=plot.top(), 0.0..=100.0);
                    self.draft.set_point(i, (v / 5.0).round() as u8 * 5);
                }
                if resp.has_focus() {
                    ui.memory_mut(|m| {
                        m.set_focus_lock_filter(id, egui::EventFilter { vertical_arrows: true, ..Default::default() })
                    });
                    let step = ui.input(|k| {
                        k.num_presses(egui::Key::ArrowUp) as i32 - k.num_presses(egui::Key::ArrowDown) as i32
                    });
                    if step != 0 {
                        self.draft.set_point(i, (pt.percent as i32 + step * 5).clamp(0, 100) as u8);
                    }
                }
                let value = self.draft.points[i].percent;
                resp.widget_info(|| {
                    egui::WidgetInfo::slider(true, value as f64, format!("Fan percent at {} degrees", pt.temp))
                });
            }
            if resp.hovered() || resp.dragged() || resp.has_focus() {
                ui.painter().circle_filled(pos, 13.0, p.line);
                ui.ctx().set_cursor_icon(if i < 3 {
                    egui::CursorIcon::ResizeVertical
                } else {
                    egui::CursorIcon::Default
                });
            }
            if i == 3 {
                resp.on_hover_text("Fixed: 90 °C always runs both fans at full speed.");
            }
        }
        let pts = self.draft.points;
        let mut line = vec![at(T.0, pts[0].percent as f32)];
        line.extend(pts.iter().map(|c| at(c.temp as f32, c.percent as f32)));
        line.push(at(T.1, 100.0));
        ui.painter().add(Shape::line(line, Stroke::new(2.5_f32, p.ink)));
        for (i, c) in pts.iter().enumerate() {
            let pos = at(c.temp as f32, c.percent as f32);
            ui.painter().circle(pos, 7.0, if i < 3 { p.ink } else { p.panel }, Stroke::new(2.0_f32, p.ink));
            let (align, off) = if c.percent > 85 {
                (Align2::CENTER_TOP, vec2(0.0, 11.0))
            } else {
                (Align2::CENTER_BOTTOM, vec2(0.0, -11.0))
            };
            ui.painter().text(pos + off, align, format!("{}%", c.percent), number(14.0), p.ink);
            let label = self.degrees(Some(c.temp as f32));
            ui.painter().text(pos2(pos.x, plot.bottom() + 8.0), Align2::CENTER_TOP, label, number(13.0), p.muted);
        }
        if let (Some(c), Some(g)) = (s.status.cpu_temp, s.status.gpu_temp) {
            // Where the laptop sits on the curve right now.
            let (t, color) = if c >= g { (c, p.cpu) } else { (g, p.gpu) };
            let x = at(t, 0.0).x;
            ui.painter().line_segment([pos2(x, plot.top()), pos2(x, plot.bottom())], Stroke::new(2.0_f32, color));
            ui.painter().text(
                pos2(x + 6.0, plot.bottom() - 4.0),
                Align2::LEFT_BOTTOM,
                format!("{} now", self.degrees(Some(t))),
                number(13.0),
                color,
            );
        }
    }
}

fn direction(a: f32) -> egui::Vec2 {
    vec2(a.cos(), a.sin())
}

fn arc(paint: &egui::Painter, c: Pos2, r: f32, from: f32, to: f32, stroke: Stroke) {
    let n = ((to - from).abs() * r / 4.0).ceil().max(2.0) as usize;
    let pts = (0..=n).map(|i| c + direction(from + (to - from) * i as f32 / n as f32) * r).collect();
    paint.add(Shape::line(pts, stroke));
}

/// A blower wheel: many thin swept blades around a wide hub, like the radial
/// fans in a laptop rather than a desktop case fan.
fn rotor(paint: &egui::Painter, c: Pos2, r: f32, angle: f32, p: Palette, color: Color32) {
    const BLADES: usize = 23;
    paint.circle_filled(c, r, p.well);
    for b in 0..BLADES {
        let start = angle + TAU * b as f32 / BLADES as f32;
        let edge = |lag: f32| -> Vec<Pos2> {
            (0..=8)
                .map(|i| {
                    let t = i as f32 / 8.0;
                    c + direction(start + lag + t * t * 0.55) * (r * (0.36 + 0.58 * t))
                })
                .collect()
        };
        let (front, back) = (edge(0.0), edge(0.11));
        let mut m = Mesh::default();
        for (f, k) in front.iter().zip(&back) {
            m.colored_vertex(*f, p.muted);
            m.colored_vertex(*k, p.line);
        }
        for i in 0..8u32 {
            m.add_triangle(i * 2, i * 2 + 1, i * 2 + 2);
            m.add_triangle(i * 2 + 1, i * 2 + 2, i * 2 + 3);
        }
        paint.add(m);
        paint.add(Shape::line(front, Stroke::new(1.2_f32, p.muted))); // smooth edge
    }
    paint.circle(c, r * 0.37, p.panel, Stroke::new(2.0_f32, p.muted));
    // One marked spot makes slow rotation readable.
    paint.circle_filled(c + direction(angle) * r * 0.24, r * 0.045, color);
}

// ---- Power and settings ---------------------------------------------------

fn section(ui: &mut Ui, p: Palette, title: &str, add: impl FnOnce(&mut Ui)) {
    ui.add_space(10.0);
    egui::Frame::new().fill(p.panel).corner_radius(10).inner_margin(egui::Margin::symmetric(18, 14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.heading(title);
        add(ui);
    });
}

fn choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    label: &str,
    id: &str,
    value: &mut T,
    all: &[T],
    name: fn(T) -> &'static str,
) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(vec2(130.0, 30.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(130.0);
            ui.label(label);
        });
        egui::ComboBox::from_id_salt(id).width(210.0).selected_text(name(*value)).show_ui(ui, |ui| {
            for v in all {
                ui.selectable_value(value, *v, name(*v));
            }
        });
    });
}

impl App {
    fn power_page(&mut self, ui: &mut Ui, s: &Snapshot, p: Palette) {
        let before = self.power.clone();
        section(ui, p, "Fan profile", |ui| {
            ui.checkbox(&mut self.power.switch_profiles, "Switch profile when the power source changes");
            ui.add_enabled_ui(self.power.switch_profiles, |ui| {
                choice(ui, "Plugged in", "acp", &mut self.power.ac_profile, &Profile::ALL, Profile::label);
                choice(ui, "On battery", "batp", &mut self.power.battery_profile, &Profile::ALL, Profile::label);
            });
            ui.label(RichText::new("Manual and Curve use the values you last applied.").color(p.muted));
        });
        section(ui, p, "Windows power mode", |ui| {
            choice(ui, "Plugged in", "acm", &mut self.power.ac_mode, &PowerMode::ALL, PowerMode::label);
            choice(ui, "On battery", "batm", &mut self.power.battery_mode, &PowerMode::ALL, PowerMode::label);
            ui.label(
                RichText::new(
                    "The same setting as System > Power in Windows. It changes how hard the CPU works, not the fans.",
                )
                .color(p.muted),
            );
            if !s.power_message.is_empty() {
                ui.label(RichText::new(&s.power_message).color(p.warn));
            }
        });
        if self.power != before {
            self.handle.send(Command::Power(self.power.clone()));
        }
    }

    fn settings_page(&mut self, ui: &mut Ui, s: &Snapshot, p: Palette) {
        let before = self.prefs.clone();
        section(ui, p, "Running in the background", |ui| {
            let mut service = s.service;
            if ui.checkbox(&mut service, "Fan service").changed() {
                self.handle.send(Command::Service(service));
            }
            ui.label(RichText::new("Off means no readings and no control; the firmware runs the fans.").color(p.muted));
            let mut auto = self.autostart.unwrap_or(false);
            if ui.add_enabled(!self.demo, egui::Checkbox::new(&mut auto, "Start when I sign in")).changed() {
                match platform::set_autostart(auto) {
                    Ok(()) => self.notice.clear(),
                    Err(e) => self.notice = format!("Sign-in start was not changed: {e}"),
                }
                self.autostart = Some(platform::autostart_enabled());
            }
            ui.label(RichText::new("Copies the app to Program Files and starts it in the notification area, without an administrator prompt.").color(p.muted));
            ui.checkbox(&mut self.prefs.omen_key, "Open this window with the OMEN key");
            ui.label(
                RichText::new("Closing the window keeps the app in the notification area. Quit from its icon there.")
                    .color(p.muted),
            );
        });
        section(ui, p, "Display", |ui| {
            choice(
                ui,
                "Theme",
                "theme",
                &mut self.prefs.theme,
                &[Theme::System, Theme::Dark, Theme::Light],
                |t| match t {
                    Theme::System => "Follow Windows",
                    Theme::Dark => "Dark",
                    Theme::Light => "Light",
                },
            );
            choice(ui, "Temperature", "unit", &mut self.prefs.fahrenheit, &[false, true], |f| {
                if f {
                    "Fahrenheit"
                } else {
                    "Celsius"
                }
            });
            ui.checkbox(&mut self.prefs.animate, "Turn the fans with their measured speed");
        });
        section(ui, p, "Updates", |ui| {
            ui.checkbox(&mut self.prefs.check_updates, "Check for updates once a day");
            ui.horizontal(|ui| {
                let state = self.updater.state();
                let busy =
                    matches!(state, UpdateState::Checking | UpdateState::Downloading(_) | UpdateState::Installing);
                if let UpdateState::Available(u) = &state {
                    if ui.button("Update now").clicked() {
                        self.updater.install(u.clone());
                    }
                } else if ui.add_enabled(!busy && !self.demo, egui::Button::new("Check now")).clicked() {
                    self.updater.check_now();
                }
                let current = env!("CARGO_PKG_VERSION");
                let (text, color) = match state {
                    UpdateState::Idle => (format!("Version {current}"), p.muted),
                    UpdateState::Checking => ("Checking…".into(), p.muted),
                    UpdateState::Current => (format!("Version {current} is the latest."), p.muted),
                    UpdateState::Available(u) => {
                        (format!("Version {} is available. You have {current}.", u.version), p.ink)
                    }
                    UpdateState::Downloading(n) => (format!("Downloading, {n}%"), p.ink),
                    UpdateState::Installing => ("Installing. The app restarts by itself.".into(), p.ink),
                    UpdateState::Failed(e) => (e, p.warn),
                };
                ui.add(egui::Label::new(RichText::new(text).color(color)).wrap());
            });
        });
        section(ui, p, "This laptop", |ui| {
            let support = match self.board.support() {
                Support::Reference => "Same board the original project was tested on",
                Support::Known => "Uses fan commands known from the Linux driver",
                Support::Unverified if s.status.can_write => "Not on the supported list, unlocked by you",
                Support::Unverified => "Not on the supported list, read-only",
                Support::NotHp => "Not an HP laptop",
            };
            egui::Grid::new("board").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                for (k, v) in [("Board", self.board.board.as_str()), ("BIOS", &self.board.bios), ("Support", support)] {
                    ui.label(RichText::new(k).color(p.muted));
                    ui.label(v);
                    ui.end_row();
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Save diagnostics…").clicked() {
                    if let Some(path) = platform::save_dialog("omen-control-diagnostics.txt") {
                        self.notice = match std::fs::write(path, self.diagnostics(s)) {
                            Ok(()) => "Diagnostics saved.".into(),
                            Err(e) => format!("Diagnostics were not saved: {e}"),
                        };
                    }
                }
                if self.board.support() == Support::Unverified
                    && s.status.can_write
                    && ui.button("Lock fan control again").clicked()
                {
                    self.handle.send(Command::Unlock(false));
                }
            });
            if !self.notice.is_empty() {
                ui.label(&self.notice);
            }
        });
        if self.prefs != before {
            theme::set(ui.ctx(), self.prefs.theme);
            self.send_prefs();
        }
    }

    /// Contains no serial numbers or user names.
    fn diagnostics(&self, s: &Snapshot) -> String {
        let st = &s.status;
        let mut out = format!(
            "Omen Control {}\nModel: {}\nBoard: {} ({:?})\nBIOS: {}\nCPU: {}\nGPU: {} {}\n\
             Fan interface ready: {}\nControl allowed: {}\nLimits (x100 RPM): {:?}\nSpeed: {:?}\nTarget: {:?}\n\
             Profile: {:?}\nBoost: {}\nGPU temperature: {:?}\nPlugged in: {:?}\nOther fan software: {:?}\nMessage: {}\n",
            env!("CARGO_PKG_VERSION"),
            self.board.product,
            self.board.board,
            self.board.support(),
            self.board.bios,
            self.board.cpu,
            s.gpu_name,
            s.gpu_message,
            st.ready,
            st.can_write,
            st.limits,
            st.rpm,
            st.target_rpm,
            st.active,
            st.boost,
            st.gpu_temp,
            s.on_ac,
            s.conflict,
            st.message,
        );
        out += "\nRaw firmware replies:\n";
        for (kind, reply) in &s.raw {
            out += &format!("0x{kind:02X}: {reply}\n");
        }
        out += "\n";
        for r in &st.cpu_readings {
            out += &format!("{}: {:.1} C, trusted: {}\n", r.label, r.celsius, r.trusted);
        }
        out
    }
}
