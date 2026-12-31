use crate::controls::{button, handle, primary, segments, slider, swatch, switch};
use crate::glass::{self, Tube};
use crate::motion::{self, spring, spring_from, FADE, GAUGE, TOUCH, TRAIL};
use crate::platform;
use crate::settings::{Colors, PowerMode, PowerSettings, Settings, Theme};
use crate::theme::{self, mix, number, title, Palette};
use crate::updater::{State as UpdateState, Updater};
use crate::worker::{Command, Handle, Snapshot, HISTORY_SECS};
use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontId, Id, Mesh, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui,
};
use omen_core::board::{BoardInfo, Support};
use omen_core::controller::{blocked, Status};
use omen_core::policy::{FanSettings, Profile};
use std::f32::consts::{PI, TAU};
use std::time::Duration;

const FANS: [&str; 2] = ["CPU fan", "GPU fan"];
/// Rotors turn at 1/240 of the measured speed. Faster, and a repeating blade
/// pattern appears to stand still or run backwards.
const SLOW_MOTION: f32 = 240.0;

/// The chart runs this far behind, so a new reading slides in from the edge
/// instead of popping up.
const LINUX: bool = cfg!(target_os = "linux");
const CHART_DELAY: f64 = 3.4;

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
    /// Worker time of the last snapshot and the moment it was first seen.
    clock: (f64, f64),
    animations: bool,
}

impl App {
    pub fn new(
        ctx: &egui::Context,
        gl: Option<&eframe::glow::Context>,
        handle: Handle,
        updater: Updater,
        board: BoardInfo,
        prefs: Settings,
        demo: bool,
    ) -> Self {
        theme::install(ctx);
        if let Some(gl) = gl {
            glass::install(gl);
        }
        theme::set(ctx, prefs.theme);
        #[cfg(target_os = "linux")]
        if let Some(dark) = platform::prefers_dark() {
            // winit does not know this on Linux.
            let theme = if dark { egui::Theme::Dark } else { egui::Theme::Light };
            ctx.options_mut(|o| o.fallback_theme = theme);
        }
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
            clock: (0.0, 0.0),
            animations: platform::system_animations(),
        }
    }

    fn degrees(&self, celsius: Option<f32>) -> String {
        match celsius {
            Some(c) if self.prefs.fahrenheit => format!("{:.0} °F", c * 1.8 + 32.0),
            Some(c) => format!("{c:.0} °C"),
            None => "No reading".into(),
        }
    }

    fn update_label(&self) -> &'static str {
        if self.updater.installs_itself() {
            "Update now"
        } else {
            "Open download page"
        }
    }

    fn send_prefs(&self) {
        self.handle.send(Command::Prefs(self.prefs.clone()));
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        #[cfg(windows)]
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            platform::show_window(false);
            return;
        }
        #[cfg(windows)]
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
        if s.now != self.clock.0 {
            self.clock = (s.now, ctx.input(|i| i.time));
        }
        motion::set_enabled(self.animations && self.prefs.animate);
        let p = theme::update(ctx, self.prefs.colors);
        self.paint_room(ctx, &s, p);

        let pad = |top, bottom| egui::Frame::NONE.inner_margin(egui::Margin { left: 22, right: 22, top, bottom });
        egui::TopBottomPanel::top("nav")
            .frame(pad(14, 8))
            .show_separator_line(false)
            .show(ctx, |ui| self.nav(ui, &s, p));
        if self.page == Page::Cooling {
            egui::TopBottomPanel::bottom("apply")
                .frame(pad(6, 16))
                .show_separator_line(false)
                .show(ctx, |ui| self.apply_row(ui, &s, p));
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            // The margin is inside the scroll area, so shadows are not cut off.
            egui::ScrollArea::vertical().id_salt(self.page as u8).auto_shrink(false).show(ui, |ui| {
                let arrive = spring(ctx, Id::new("page"), 1.0, FADE);
                let margin = egui::Margin { left: 22, right: 22, top: 8, bottom: 26 };
                egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_opacity(arrive.clamp(0.0, 1.0));
                    self.banners(ui, &s, p);
                    ui.add_space((1.0 - arrive).max(0.0) * 14.0);
                    match self.page {
                        Page::Cooling => self.cooling(ui, &s, p),
                        Page::Power => self.power_page(ui, &s, p),
                        Page::Settings => self.settings_page(ui, &s, p),
                    }
                });
            });
        });
        self.unlock_dialog(ctx);
    }
}

// ---- Frame ----------------------------------------------------------------

impl App {
    /// Background and light. The light leans towards the pointer.
    fn paint_room(&self, ctx: &egui::Context, s: &Snapshot, p: Palette) {
        let screen = ctx.content_rect();
        let aim = ctx.input(|i| i.pointer.latest_pos()).map_or(egui::Vec2::ZERO, |m| {
            ((m - screen.center()) / screen.size() * 2.0).clamp(vec2(-1.0, -1.0), vec2(1.0, 1.0))
        });
        let soft = motion::Feel(7.0, 1.0);
        glass::set_light(vec2(
            spring(ctx, Id::new("light-x"), aim.x, soft),
            spring(ctx, Id::new("light-y"), aim.y, soft),
        ));
        // Each side glows stronger as its chip gets hotter. Steps of 10 degrees,
        // or the window would be redrawn for changes nobody can see.
        let heat = |t: Option<f32>| 0.55 + 0.45 * ((t.unwrap_or(45.0) / 10.0).round() / 4.5 - 1.0).clamp(0.0, 1.0);
        let warm = spring(ctx, Id::new("warm"), heat(s.status.cpu_temp), GAUGE) * p.glow;
        let cool = spring(ctx, Id::new("cool"), heat(s.status.gpu_temp), GAUGE) * p.glow;
        let paint = ctx.layer_painter(egui::LayerId::background());
        glass::backdrop(&paint, screen, (p.base, p.base_low), (p.cpu, warm), (p.gpu, cool));
    }

    fn open(&mut self, ctx: &egui::Context, page: Page) {
        if self.page == page {
            return;
        }
        self.page = page;
        motion::restart(ctx, Id::new("page"), 0.0);
        if page == Page::Settings && !self.demo {
            self.autostart = Some(platform::autostart_enabled());
        }
    }

    fn nav(&mut self, ui: &mut Ui, s: &Snapshot, p: Palette) {
        ui.set_clip_rect(ui.ctx().content_rect()); // shadows reach past the panel
        const PAGES: [Page; 3] = [Page::Cooling, Page::Power, Page::Settings];
        ui.horizontal(|ui| {
            let labels = ["Cooling", "Power", "Settings"];
            if let Some(i) = segments(ui, Id::new("nav"), vec2(330.0, 42.0), &labels, self.page as usize, p) {
                self.open(ui.ctx(), PAGES[i]);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let source = match s.on_ac {
                    Some(true) => "Plugged in",
                    Some(false) => "On battery",
                    None => "",
                };
                ui.label(RichText::new(source).color(p.ink));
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
                if button(ui, self.update_label(), p).clicked() {
                    self.updater.install(u);
                    if self.updater.installs_itself() {
                        self.open(ui.ctx(), Page::Settings);
                    }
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
                if button(ui, "Unlock control…", p).clicked() {
                    self.confirm_unlock = true;
                }
            });
        }
    }

    fn unlock_dialog(&mut self, ctx: &egui::Context) {
        let p = theme::palette(ctx);
        if !self.confirm_unlock {
            return;
        }
        let r = egui::Modal::new("unlock".into()).frame(egui::Frame::window(&ctx.style()).inner_margin(24)).show(
            ctx,
            |ui| {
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
                    if button(ui, "Unlock control", p).clicked() {
                        self.handle.send(Command::Unlock(true));
                        self.confirm_unlock = false;
                    }
                    if button(ui, "Keep read-only", p).clicked() {
                        self.confirm_unlock = false;
                    }
                });
            },
        );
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
        ui.set_clip_rect(ui.ctx().content_rect());
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
        glass::slab(ui.painter(), bar, 30.0, p.panel_glass());
        let inner = Rect::from_min_max(bar.min + vec2(26.0, 9.0), bar.max - vec2(9.0, 9.0));
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner).layout(layout), |ui| {
            let enabled = reason.is_none() && s.status.ready && !same;
            if ui.add_enabled_ui(enabled, |ui| primary(ui, "Apply", p)).inner.clicked() {
                self.handle.send(Command::Apply(self.draft.clone()));
            }
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let (text, warn) = match reason {
                    Some(r) => (r, !s.service),
                    None => (s.status.message.as_str(), s.status.error),
                };
                // New messages fade in, so a change is noticed.
                let id = Id::new("message");
                if ui.data_mut(|d| d.get_temp::<String>(id)).is_none_or(|old| old != text) {
                    ui.data_mut(|d| d.insert_temp(id, text.to_string()));
                    motion::restart(ui.ctx(), id.with("fade"), 0.0);
                }
                ui.multiply_opacity(spring(ui.ctx(), id.with("fade"), 1.0, FADE).clamp(0.0, 1.0));
                ui.add(egui::Label::new(RichText::new(text).color(if warn { p.warn } else { p.ink })).wrap());
            });
        });
    }
}

// ---- Cooling --------------------------------------------------------------

impl App {
    fn cooling(&mut self, ui: &mut Ui, s: &Snapshot, p: Palette) {
        const GAP: f32 = 16.0;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 238.0), Sense::hover());
        let width = (rect.width() - GAP) / 2.0;
        for fan in 0..2 {
            let at = rect.min + vec2((width + GAP) * fan as f32, 0.0);
            let r = Rect::from_min_size(at, vec2(width, rect.height()));
            let mut slab = p.panel_glass();
            slab.accent = [p.cpu, p.gpu][fan];
            slab.accent_amount = 0.45;
            glass::slab(ui.painter(), r, 30.0, slab);
            self.fan(ui, s, p, fan, r.shrink(16.0));
        }
        let spinning = s.status.rpm.is_some_and(|r| r != [0, 0]);
        let focused = ui.input(|i| i.viewport().focused.unwrap_or(true));
        if spinning && self.prefs.animate && focused && platform::window_visible() {
            // Enough for a slow rotation; half of it on battery.
            let ms = if s.on_ac == Some(false) { 33 } else { 16 };
            ui.ctx().request_repaint_after(Duration::from_millis(ms));
        }

        ui.add_space(12.0);
        let labels = Profile::ALL.map(Profile::label);
        let selected = Profile::ALL.iter().position(|x| *x == self.draft.profile).unwrap_or(0);
        let size = vec2(ui.available_width(), 50.0);
        if let Some(i) = segments(ui, Id::new("profiles"), size, &labels, selected, p) {
            self.draft.profile = Profile::ALL[i];
        }
        // Whatever belongs to the profile settles into place after a switch,
        // also when the switch came from the tray.
        let id = Id::new("details");
        let now = self.draft.profile as u8;
        if ui.data(|d| d.get_temp::<u8>(id)).is_some_and(|old| old != now) {
            motion::restart(ui.ctx(), id.with("fade"), 0.0);
        }
        ui.data_mut(|d| d.insert_temp(id, now));
        let arrive = spring(ui.ctx(), id.with("fade"), 1.0, TRAIL);
        ui.add_space(2.0 + (1.0 - arrive) * 12.0);
        ui.scope(|ui| {
            ui.multiply_opacity(arrive.clamp(0.0, 1.0));
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(RichText::new(explanation(self.draft.profile, &s.status)).color(p.muted));
            });
            match self.draft.profile {
                Profile::Manual => self.sliders(ui, s, p),
                Profile::Curve => self.curve(ui, s, p),
                _ => {}
            }
        });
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

        let radius = (r.height() / 2.0).min(r.width() * 0.28);
        let center = pos2(r.left() + radius, r.center().y);
        let ctx = ui.ctx().clone();
        let shown = spring_from(&ctx, Id::new(("rpm", fan)), 0.0, rpm.unwrap_or(0) as f32, GAUGE).max(0.0);
        if self.prefs.animate {
            let dt = ui.input(|i| i.stable_dt).min(0.1);
            self.angle[fan] = (self.angle[fan] - dt * shown / 60.0 * TAU / SLOW_MOTION) % TAU;
        }
        let paint = ui.painter();

        // Gauge: 270 degrees, zero at lower left.
        let at = |v: f32| PI * 0.75 + PI * 1.5 * (v / max).clamp(0.0, 1.0);
        const WIDTH: f32 = 15.0;
        let ring = radius - WIDTH / 2.0;
        let mut wall = p.groove();
        wall.gloss = p.drop().gloss;
        let fill = (shown / max).clamp(0.0, 1.0);
        let t = Tube { center, radius: ring, width: WIDTH, from: at(0.0), sweep: PI * 1.5, fill, liquid: color };
        glass::tube(paint, t, wall);
        if let Some(min) = min {
            // Below this mark no manual request can go.
            let d = direction(at(min));
            paint.line_segment([center + d * (ring - 11.0), center + d * (ring - 15.0)], Stroke::new(2.0_f32, p.muted));
        }
        let id = Id::new(("target", fan));
        let seen = spring(&ctx, id, target.is_some() as u8 as f32, FADE).clamp(0.0, 1.0);
        let goal = target.map_or_else(|| ctx.data(|d| d.get_temp(id.with("v"))).unwrap_or(shown), |t| t as f32);
        ctx.data_mut(|d| d.insert_temp(id.with("v"), goal));
        let mark = spring(&ctx, id.with("at"), goal, motion::Feel(9.0, 0.85));
        if seen > 0.01 {
            let d = center + direction(at(mark)) * ring;
            glass::slab(paint, Rect::from_center_size(d, vec2(21.0, 21.0) * seen), 11.0, round(p.pearl()));
            paint.circle_filled(d, 3.5 * seen, p.on_pearl);
        }
        rotor(paint, center, radius - WIDTH - 9.0, self.angle[fan], p, color);

        let x = center.x + radius + 24.0;
        let right = r.right() - 6.0;
        let text =
            |y: f32, s: &str, font: FontId, c: Color32| paint.text(pos2(x, r.top() + y), Align2::LEFT_TOP, s, font, c);
        text(0.0, FANS[fan], FontId::proportional(14.0), p.muted);
        let big = text(
            21.0,
            &rpm.map_or("No reading".into(), |_| {
                format!("{:.0}", shown / 10.0 + 0.001).parse::<u32>().map_or(String::new(), |v| (v * 10).to_string())
            }),
            number(if rpm.is_some() { 38.0 } else { 22.0 }),
            p.ink,
        );
        if rpm.is_some() {
            paint.text(big.right_bottom() + vec2(6.0, -7.0), Align2::LEFT_BOTTOM, "RPM", number(14.0), p.muted);
        }
        let mode = match target {
            Some(_) if !s.status.features.manual => "Full speed requested".into(),
            Some(t) => format!("Target {t} RPM"),
            None if rpm.is_some() => "Set by firmware".into(),
            None => String::new(),
        };
        text(67.0, &mode, FontId::proportional(13.0), p.muted);

        let temp = [s.status.cpu_temp, s.status.gpu_temp][fan];
        text(95.0, ["CPU temperature", "GPU temperature"][fan], FontId::proportional(14.0), p.muted);
        let smooth = temp.map(|t| spring(&ctx, Id::new(("temp", fan)), t, GAUGE));
        let value = match smooth {
            None if fan == 1 && s.status.gpu_asleep => "Asleep".into(),
            t => self.degrees(t),
        };
        text(116.0, &value, number(24.0), p.ink);

        let chart = Rect::from_min_max(pos2(x, r.top() + 156.0), pos2(right, r.bottom() - 2.0));
        paint.line_segment([chart.left_bottom(), chart.right_bottom()], Stroke::new(1.0_f32, p.line));
        let live = self.clock.0 + (ctx.input(|i| i.time) - self.clock.1).min(4.0) - CHART_DELAY;
        let mut run: Vec<Pos2> = vec![];
        let clipped = paint.with_clip_rect(chart.expand2(vec2(0.0, 3.0)).intersect(paint.clip_rect()));
        for (t, v) in &s.history {
            match v {
                Some(v) => run.push(pos2(
                    chart.right() - ((live - t) / HISTORY_SECS) as f32 * chart.width(),
                    chart.bottom() - 2.0 - (v[fan] as f32 / max).min(1.0) * (chart.height() - 4.0),
                )),
                None => trace(&clipped, std::mem::take(&mut run), chart.bottom(), color),
            }
        }
        trace(&clipped, run, chart.bottom(), color);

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

    fn sliders(&mut self, ui: &mut Ui, s: &Snapshot, p: Palette) {
        ui.add_space(6.0);
        for fan in 0..2 {
            ui.horizontal(|ui| {
                let value = if fan == 0 { &mut self.draft.cpu } else { &mut self.draft.gpu };
                ui.add_space(8.0);
                ui.add_sized([60.0, 34.0], egui::Label::new(FANS[fan]));
                let width = (ui.available_width() - 170.0).max(120.0);
                slider(ui, value, width, [p.cpu, p.gpu][fan], FANS[fan], p);
                ui.add_space(4.0);
                let split = s.status.features.single_auto;
                let percent = if split { *value } else { (*value).max(1) };
                let speed = s.status.limits.map(|l| l.target(fan, percent) as u32 * 100);
                let text = match (*value, speed) {
                    (0, _) => if split { "Firmware Auto" } else { "Minimum" }.to_string(),
                    (v, Some(rpm)) => format!("{v}%   {rpm} RPM"),
                    (v, None) => format!("{v}%"),
                };
                ui.label(RichText::new(text).font(number(15.0)));
            });
        }
    }

    fn curve(&mut self, ui: &mut Ui, s: &Snapshot, p: Palette) {
        const T: (f32, f32) = (35.0, 100.0);
        let (outer, _) = ui.allocate_exact_size(vec2(ui.available_width(), 198.0), Sense::hover());
        let plot = Rect::from_min_max(outer.min + vec2(52.0, 16.0), outer.max - vec2(20.0, 26.0));
        let ctx = ui.ctx().clone();
        let mut touch = [0.0f32; 4];
        let mut level = [0.0f32; 4];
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
            let reach = if resp.dragged() || resp.has_focus() { 1.0 } else { resp.hovered() as u8 as f32 * 0.45 };
            touch[i] = spring(&ctx, id.with("touch"), if i < 3 { reach } else { 0.0 }, TOUCH);
            // The held point stays under the pointer; pushed neighbours follow.
            let feel = if resp.dragged() { motion::Feel(60.0, 1.0) } else { motion::Feel(20.0, 0.8) };
            level[i] = spring(&ctx, id.with("level"), self.draft.points[i].percent as f32, feel).clamp(0.0, 100.0);
            if i < 3 && (resp.hovered() || resp.dragged()) {
                ctx.set_cursor_icon(egui::CursorIcon::ResizeVertical);
            }
            if i == 3 {
                resp.on_hover_text("Fixed: 90 °C always runs both fans at full speed.");
            }
        }
        let pts = self.draft.points;
        let mut line = vec![at(T.0, level[0])];
        line.extend(pts.iter().zip(level).map(|(c, v)| at(c.temp as f32, v)));
        line.push(at(T.1, 100.0));
        fill_under(ui.painter(), &line, plot.bottom(), p.muted, 0.22);
        ui.painter().add(Shape::line(line, Stroke::new(3.0_f32, p.ink)));
        for (i, c) in pts.iter().enumerate() {
            let pos = at(c.temp as f32, level[i]);
            handle(ui, pos, touch[i], i == 3, p);
            let gap = 13.0 + touch[i] * 5.0;
            let (align, off) = if c.percent > 85 {
                (Align2::CENTER_TOP, vec2(0.0, gap))
            } else {
                (Align2::CENTER_BOTTOM, vec2(0.0, -gap))
            };
            ui.painter().text(pos + off, align, format!("{}%", c.percent), number(14.0), p.ink);
            let label = self.degrees(Some(c.temp as f32));
            ui.painter().text(pos2(pos.x, plot.bottom() + 8.0), Align2::CENTER_TOP, label, number(13.0), p.muted);
        }
        let gpu = s.status.gpu_temp.or(s.status.gpu_asleep.then_some(0.0));
        if let (Some(c), Some(g)) = (s.status.cpu_temp, gpu) {
            // Where the laptop sits on the curve right now.
            let (t, color) = if c >= g { (c, p.cpu) } else { (g, p.gpu) };
            let t = spring(&ctx, Id::new("curve-now"), t, GAUGE);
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

/// Same as the profile's own text, unless this system can do less.
fn explanation(profile: Profile, s: &Status) -> &'static str {
    match profile {
        Profile::Eco if !s.features.separate => "Requests 30% on both fans. The laptop's minimum still applies.",
        Profile::Manual if !s.features.separate => {
            "This kernel sets both fans together, so the higher of the two values counts."
        }
        Profile::Manual if !s.features.single_auto => {
            "Set each fan yourself. 0% is the lowest speed the laptop allows."
        }
        p => p.explanation(),
    }
}

fn direction(a: f32) -> egui::Vec2 {
    vec2(a.cos(), a.sin())
}

/// Curve through the readings that never overshoots them, with a soft fill.
fn trace(paint: &egui::Painter, pts: Vec<Pos2>, floor: f32, color: Color32) {
    if pts.len() < 2 {
        return;
    }
    let rise = |i: usize| (pts[i + 1].y - pts[i].y) / (pts[i + 1].x - pts[i].x).max(0.01);
    let slope = |i: usize| {
        if i == 0 || i + 1 == pts.len() {
            return 0.0;
        }
        let (a, b) = (rise(i - 1), rise(i));
        if a * b <= 0.0 {
            0.0
        } else {
            2.0 * a * b / (a + b)
        }
    };
    const STEPS: usize = 6;
    let mut line = vec![pts[0]];
    for i in 0..pts.len() - 1 {
        let (a, b, h) = (pts[i], pts[i + 1], pts[i + 1].x - pts[i].x);
        let (m, n) = (slope(i) * h, slope(i + 1) * h);
        line.extend((1..=STEPS).map(|k| {
            let t = k as f32 / STEPS as f32;
            let (t2, t3) = (t * t, t * t * t);
            let y = (2.0 * t3 - 3.0 * t2 + 1.0) * a.y
                + (t3 - 2.0 * t2 + t) * m
                + (3.0 * t2 - 2.0 * t3) * b.y
                + (t3 - t2) * n;
            pos2(a.x + h * t, y)
        }));
    }
    fill_under(paint, &line, floor, color, 0.30);
    paint.add(Shape::line(line, Stroke::new(2.0_f32, color)));
}

fn fill_under(paint: &egui::Painter, line: &[Pos2], floor: f32, color: Color32, strength: f32) {
    let top = line.iter().map(|p| p.y).fold(floor - 1.0, f32::min);
    let mut m = Mesh::default();
    for (i, p) in line.iter().enumerate() {
        m.colored_vertex(*p, color.gamma_multiply(strength * (floor - p.y) / (floor - top)));
        m.colored_vertex(pos2(p.x, floor), Color32::TRANSPARENT);
        if i > 0 {
            let k = i as u32 * 2;
            m.add_triangle(k - 2, k - 1, k);
            m.add_triangle(k - 1, k, k + 1);
        }
    }
    paint.add(m);
}

/// Things that turn or run along a gauge stay round in every theme.
fn round(g: glass::Glass) -> glass::Glass {
    glass::Glass { round: 1.0, ..g }
}

/// A blower wheel: many thin swept blades around a wide hub, like the radial
/// fans in a laptop rather than a desktop case fan.
fn rotor(paint: &egui::Painter, c: Pos2, r: f32, angle: f32, p: Palette, color: Color32) {
    const BLADES: usize = 23;
    glass::slab(paint, Rect::from_center_size(c, vec2(r, r) * 2.0), r, round(p.groove()));
    // Blades catch the light from above as they pass under it.
    let tone = |a: f32, part: f32| mix(p.line, p.muted, part * (0.62 - 0.38 * (a + 0.4).sin()));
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
            m.colored_vertex(*f, tone(start, 1.0));
            m.colored_vertex(*k, tone(start, 0.25));
        }
        for i in 0..8u32 {
            m.add_triangle(i * 2, i * 2 + 1, i * 2 + 2);
            m.add_triangle(i * 2 + 1, i * 2 + 2, i * 2 + 3);
        }
        paint.add(m);
        paint.add(Shape::line(front, Stroke::new(1.2_f32, tone(start, 1.0)))); // smooth edge
    }
    glass::slab(paint, Rect::from_center_size(c, vec2(r, r) * 0.80), r, round(p.key().0));
    // One marked spot makes slow rotation readable.
    paint.circle_filled(c + direction(angle) * r * 0.24, r * 0.045, color);
}

// ---- Power and settings ---------------------------------------------------

fn section(ui: &mut Ui, p: Palette, name: &str, add: impl FnOnce(&mut Ui)) {
    let under = ui.painter().add(Shape::Noop);
    let r = egui::Frame::NONE.inner_margin(egui::Margin::symmetric(24, 18)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(name).font(title(17.0)).color(p.ink));
        ui.add_space(2.0);
        add(ui);
    });
    // The size is known only now, but the slab belongs below the content.
    let opacity = ui.painter().opacity();
    ui.painter().set(under, glass::slab_shape(r.response.rect, 26.0, p.panel_glass(), opacity));
    ui.add_space(8.0);
}

fn choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    p: Palette,
    label: &str,
    id: &str,
    value: &mut T,
    all: &[T],
    name: fn(T) -> &'static str,
) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(vec2(100.0, 40.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(100.0);
            ui.label(label);
        });
        let labels: Vec<_> = all.iter().map(|v| name(*v)).collect();
        let selected = all.iter().position(|v| v == value).unwrap_or(0);
        let width = (all.len() as f32 * 128.0).min(ui.available_width());
        if let Some(i) = segments(ui, Id::new(id), vec2(width, 40.0), &labels, selected, p) {
            *value = all[i];
        }
    });
}

impl App {
    fn power_page(&mut self, ui: &mut Ui, s: &Snapshot, p: Palette) {
        let before = self.power.clone();
        section(ui, p, "Fan profile", |ui| {
            switch(ui, &mut self.power.switch_profiles, "Switch profile when the power source changes", p);
            ui.add_enabled_ui(self.power.switch_profiles, |ui| {
                choice(ui, p, "Plugged in", "acp", &mut self.power.ac_profile, &Profile::ALL, Profile::label);
                choice(ui, p, "On battery", "batp", &mut self.power.battery_profile, &Profile::ALL, Profile::label);
            });
            ui.label(RichText::new("Manual and Curve use the values you last applied.").color(p.muted));
        });
        section(ui, p, if LINUX { "System power mode" } else { "Windows power mode" }, |ui| {
            choice(ui, p, "Plugged in", "acm", &mut self.power.ac_mode, &PowerMode::ALL, PowerMode::label);
            choice(ui, p, "On battery", "batm", &mut self.power.battery_mode, &PowerMode::ALL, PowerMode::label);
            ui.label(
                RichText::new(if LINUX {
                    "Set through power-profiles-daemon. It changes how hard the CPU works, not the fans."
                } else {
                    "The same setting as System > Power in Windows. It changes how hard the CPU works, not the fans."
                })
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
        section(ui, p, "Theme", |ui| {
            let dark = ui.ctx().theme() == egui::Theme::Dark;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let width = (ui.available_width() / Colors::ALL.len() as f32).min(150.0);
                for c in Colors::ALL {
                    let sample = theme::colors(c, dark);
                    if swatch(ui, vec2(width, 112.0), c.label(), sample, self.prefs.colors == c, p) {
                        self.prefs.colors = c;
                    }
                }
            });
            ui.add_space(4.0);
            choice(
                ui,
                p,
                "Brightness",
                "theme",
                &mut self.prefs.theme,
                &[Theme::System, Theme::Dark, Theme::Light],
                |t| match t {
                    Theme::System if LINUX => "Follow system",
                    Theme::System => "Follow Windows",
                    Theme::Dark => "Dark",
                    Theme::Light => "Light",
                },
            );
        });
        section(ui, p, "Running in the background", |ui| {
            let mut service = s.service;
            if switch(ui, &mut service, "Fan service", p) {
                self.handle.send(Command::Service(service));
            }
            ui.label(RichText::new("Off means no readings and no control; the firmware runs the fans.").color(p.muted));
            let mut auto = self.autostart.unwrap_or(false);
            if ui.add_enabled_ui(!self.demo, |ui| switch(ui, &mut auto, "Start when I sign in", p)).inner {
                match platform::set_autostart(auto) {
                    Ok(()) => self.notice.clear(),
                    Err(e) => self.notice = format!("Sign-in start was not changed: {e}"),
                }
                self.autostart = Some(platform::autostart_enabled());
            }
            ui.label(RichText::new(if LINUX {
                "Adds an autostart entry. Hyprland, Sway and i3 ignore it: start omen-control --background from their config."
            } else {
                "Copies the app to Program Files and starts it in the notification area, without an administrator prompt."
            }).color(p.muted));
            if !LINUX {
                switch(ui, &mut self.prefs.omen_key, "Open this window with the OMEN key", p);
            }
            ui.label(
                RichText::new(if LINUX {
                    "Closing the window keeps the app running. Start it again, or click its tray icon, to open the window."
                } else {
                    "Closing the window keeps the app in the notification area. Quit from its icon there."
                })
                    .color(p.muted),
            );
            if LINUX && button(ui, "Quit and return fans to Auto", p).clicked() {
                std::thread::spawn(crate::tray::quit);
            }
        });
        section(ui, p, "Display", |ui| {
            choice(ui, p, "Temperature", "unit", &mut self.prefs.fahrenheit, &[false, true], |f| {
                if f {
                    "Fahrenheit"
                } else {
                    "Celsius"
                }
            });
            switch(ui, &mut self.prefs.animate, "Animations", p);
        });
        section(ui, p, "Updates", |ui| {
            switch(ui, &mut self.prefs.check_updates, "Check for updates once a day", p);
            ui.horizontal(|ui| {
                let state = self.updater.state();
                let busy =
                    matches!(state, UpdateState::Checking | UpdateState::Downloading(_) | UpdateState::Installing);
                if let UpdateState::Available(u) = &state {
                    if button(ui, self.update_label(), p).clicked() {
                        self.updater.install(u.clone());
                    }
                } else if ui.add_enabled_ui(!busy && !self.demo, |ui| button(ui, "Check now", p)).inner.clicked() {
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
                board if LINUX && board != Support::NotHp => match (s.status.ready, s.status.features.manual) {
                    (false, _) => "The kernel offers no fan control for it",
                    (_, false) => "The kernel offers Auto and Performance",
                    (_, true) => "Full fan control through the kernel",
                },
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
                if button(ui, "Save diagnostics…", p).clicked() {
                    match platform::save_diagnostics(&self.diagnostics(s)) {
                        Ok(Some(path)) => self.notice = format!("Diagnostics saved to {path}"),
                        Ok(None) => {}
                        Err(e) => self.notice = format!("Diagnostics were not saved: {e}"),
                    }
                }
                if self.board.support() == Support::Unverified
                    && s.status.can_write
                    && button(ui, "Lock fan control again", p).clicked()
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
        out += &platform::system_details();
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
