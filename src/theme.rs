//! Colours, type and the glass recipes. The palette comes from a laptop cooler:
//! graphite housing, copper heat pipe for the CPU side, cool aluminium for the GPU side.
use crate::glass::Glass;
use crate::motion;
use crate::platform;
use crate::settings::{Colors, Theme};
use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq)]
pub struct Palette {
    pub base: Color32,
    pub base_low: Color32,
    pub panel: Color32,
    pub panel_low: Color32,
    pub well: Color32,
    pub raised: Color32,
    pub raised_low: Color32,
    pearl: Color32,
    pearl_low: Color32,
    pub on_pearl: Color32,
    pub line: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub on_drop: Color32,
    pub on_liquid: Color32,
    pub cpu: Color32,
    pub gpu: Color32,
    pub warn: Color32,
    /// How much of the coloured light the backdrop shows.
    pub glow: f32,
    shadow: f32,
    gloss: f32,
    /// Corner radii: 1 as designed, 0 square.
    pub round: f32,
    /// 1 replaces the glass with plain surfaces and thin outlines.
    flat: f32,
}

const fn c(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const DARK: Palette = Palette {
    base: c(0x1A1F26),
    base_low: c(0x14181D),
    panel: c(0x323A44),
    panel_low: c(0x272E36),
    well: c(0x171B20),
    raised: c(0x667482),
    raised_low: c(0x4C5864),
    pearl: c(0xF0F4F7),
    pearl_low: c(0xC2CCD5),
    on_pearl: c(0x1A1F26),
    line: c(0x48525D),
    ink: c(0xF1F4F6),
    muted: c(0xB0BBC5),
    on_drop: c(0xFFFFFF),
    on_liquid: c(0x24160A),
    cpu: c(0xEDA061),
    gpu: c(0x86BDEC),
    warn: c(0xF4C763),
    glow: 0.20,
    shadow: 0.42,
    gloss: 0.62,
    round: 1.0,
    flat: 0.0,
};
const LIGHT: Palette = Palette {
    base: c(0xD3DBE3),
    base_low: c(0xC3CCD6),
    panel: c(0xEDF1F5),
    panel_low: c(0xE1E7ED),
    well: c(0xB9C3CE),
    raised: c(0xFFFFFF),
    raised_low: c(0xF0F4F7),
    pearl: c(0xFFFFFF),
    pearl_low: c(0xF0F4F7),
    on_pearl: c(0x18202A),
    line: c(0xB4BFCA),
    ink: c(0x18202A),
    muted: c(0x4A5664),
    on_drop: c(0x18202A),
    on_liquid: c(0xFFFFFF),
    cpu: c(0xB35C1C),
    gpu: c(0x2B6CA6),
    warn: c(0x7A4E00),
    glow: 0.26,
    shadow: 0.20,
    gloss: 0.80,
    round: 1.0,
    flat: 0.0,
};
/// Tokyo Night, drawn flat and square like the desktops that use it.
const TOKYO_NIGHT: Palette = Palette {
    base: c(0x1A1B26),
    base_low: c(0x1A1B26),
    panel: c(0x20212E),
    panel_low: c(0x20212E),
    well: c(0x14151E),
    raised: c(0x0DB9D7),
    raised_low: c(0x0DB9D7),
    pearl: c(0xC0CAF5),
    pearl_low: c(0xC0CAF5),
    on_pearl: c(0x1A1B26),
    line: c(0x333750),
    ink: c(0xC0CAF5),
    muted: c(0x8B90B4),
    on_drop: c(0x1A1B26),
    on_liquid: c(0x1A1B26),
    cpu: c(0x0DB9D7),
    gpu: c(0xAD8EE6),
    warn: c(0xE0AF68),
    glow: 0.0,
    shadow: 0.0,
    gloss: 0.0,
    round: 0.0,
    flat: 1.0,
};
const TOKYO_DAY: Palette = Palette {
    base: c(0xD5D6DB),
    base_low: c(0xD5D6DB),
    panel: c(0xE6E7ED),
    panel_low: c(0xE6E7ED),
    well: c(0xC4C6D0),
    raised: c(0x006C86),
    raised_low: c(0x006C86),
    pearl: c(0xFFFFFF),
    pearl_low: c(0xFFFFFF),
    on_pearl: c(0x343B58),
    line: c(0xB4B7C6),
    ink: c(0x343B58),
    muted: c(0x4C505E),
    on_drop: c(0xFFFFFF),
    on_liquid: c(0xFFFFFF),
    cpu: c(0x006C86),
    gpu: c(0x65359D),
    warn: c(0x7A4E00),
    ..TOKYO_NIGHT
};

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t.clamp(0.0, 1.0))
}

impl Palette {
    /// Large panels.
    pub fn panel_glass(&self) -> Glass {
        Glass {
            top: self.panel,
            bottom: self.panel_low,
            accent: self.panel_low,
            accent_amount: 0.0,
            bevel: 13.0,
            shadow: self.shadow,
            gloss: self.gloss,
            sunken: false,
            round: self.round,
            outline: (self.flat > 0.98).then_some(self.line),
        }
    }
    /// Things that move or can be pressed.
    pub fn drop(&self) -> Glass {
        let g = self.panel_glass();
        Glass {
            top: self.raised,
            bottom: self.raised_low,
            bevel: 9.0,
            shadow: self.shadow * 0.8,
            outline: g.outline.map(|_| self.raised),
            ..g
        }
    }
    /// Ordinary buttons and the colour of their text. In a flat theme they stay
    /// in the background, so that the accent colour marks what is selected.
    pub fn key(&self) -> (Glass, Color32) {
        let quiet = mix(self.panel, self.ink, 0.08);
        let g = Glass {
            top: mix(self.raised, quiet, self.flat),
            bottom: mix(self.raised_low, quiet, self.flat),
            outline: self.panel_glass().outline,
            ..self.drop()
        };
        (g, mix(self.on_drop, self.ink, self.flat))
    }
    /// Small handles, bright enough to stand out on coloured liquid.
    pub fn pearl(&self) -> Glass {
        let g = self.drop();
        Glass { top: self.pearl, bottom: self.pearl_low, outline: g.outline.map(|_| self.pearl), ..g }
    }
    /// Tracks that a drop runs in.
    pub fn groove(&self) -> Glass {
        Glass {
            top: self.well,
            bottom: mix(self.well, self.panel, 0.18),
            bevel: 6.0,
            shadow: 0.0,
            gloss: self.gloss * 0.5,
            sunken: true,
            ..self.panel_glass()
        }
    }
    pub fn liquid(&self, color: Color32) -> Glass {
        let shade = 0.10 * (1.0 - self.flat);
        let g = self.drop();
        Glass {
            top: mix(color, Color32::WHITE, shade),
            bottom: mix(color, Color32::BLACK, shade),
            bevel: 8.0,
            shadow: 0.0,
            outline: g.outline.map(|_| color),
            ..g
        }
    }
}

/// What sets a theme apart: a cast over the neutral colours and the two liquids.
struct Tone {
    cast: [f32; 3],
    cpu: Color32,
    gpu: Color32,
}

fn tone(colors: Colors, dark: bool) -> Option<Tone> {
    let t = |cast, dark_pair: (u32, u32), light_pair: (u32, u32)| {
        let (cpu, gpu) = if dark { dark_pair } else { light_pair };
        Some(Tone { cast, cpu: c(cpu), gpu: c(gpu) })
    };
    match colors {
        Colors::Copper | Colors::TokyoNight => None,
        Colors::Ember => t([1.13, 0.96, 0.90], (0xF26B5E, 0xF3B562), (0xB8322B, 0x8F5A0C)),
        Colors::Glacier => t([0.90, 1.03, 1.07], (0x63D6CB, 0x9DB8FF), (0x0C746D, 0x3F58B8)),
        Colors::Orchid => t([1.08, 0.94, 1.10], (0xF28CC2, 0xB0A2FF), (0xA83378, 0x6247C2)),
        Colors::Moss => t([0.98, 1.04, 0.91], (0xBFD474, 0x74CDB4), (0x56700F, 0x17705C)),
        Colors::Graphite => t([1.04, 1.00, 0.955], (0xE4E8EB, 0x9FABB6), (0x39424C, 0x66727E)),
    }
}

pub fn colors(colors: Colors, dark: bool) -> Palette {
    if colors == Colors::TokyoNight {
        return if dark { TOKYO_NIGHT } else { TOKYO_DAY };
    }
    let mut p = if dark { DARK } else { LIGHT };
    let Some(t) = tone(colors, dark) else { return p };
    // Light surfaces are close to white, where a full cast looks dirty.
    let strength = if dark { 1.0 } else { 0.45 };
    let cast = |c: Color32| {
        let f = |v: u8, k: f32| (v as f32 * (1.0 + (k - 1.0) * strength)).round().clamp(0.0, 255.0) as u8;
        Color32::from_rgb(f(c.r(), t.cast[0]), f(c.g(), t.cast[1]), f(c.b(), t.cast[2]))
    };
    for c in [
        &mut p.base,
        &mut p.base_low,
        &mut p.panel,
        &mut p.panel_low,
        &mut p.well,
        &mut p.raised,
        &mut p.raised_low,
        &mut p.line,
        &mut p.muted,
    ] {
        *c = cast(*c);
    }
    (p.cpu, p.gpu) = (t.cpu, t.gpu);
    p
}

impl Palette {
    fn blend(a: &Self, b: &Self, t: f32) -> Self {
        let m = |x, y| mix(x, y, t);
        let f = |x: f32, y: f32| x + (y - x) * t;
        Self {
            base: m(a.base, b.base),
            base_low: m(a.base_low, b.base_low),
            panel: m(a.panel, b.panel),
            panel_low: m(a.panel_low, b.panel_low),
            well: m(a.well, b.well),
            raised: m(a.raised, b.raised),
            raised_low: m(a.raised_low, b.raised_low),
            pearl: m(a.pearl, b.pearl),
            pearl_low: m(a.pearl_low, b.pearl_low),
            on_pearl: m(a.on_pearl, b.on_pearl),
            line: m(a.line, b.line),
            ink: m(a.ink, b.ink),
            muted: m(a.muted, b.muted),
            on_drop: m(a.on_drop, b.on_drop),
            on_liquid: m(a.on_liquid, b.on_liquid),
            cpu: m(a.cpu, b.cpu),
            gpu: m(a.gpu, b.gpu),
            warn: m(a.warn, b.warn),
            glow: f(a.glow, b.glow),
            shadow: f(a.shadow, b.shadow),
            gloss: f(a.gloss, b.gloss),
            round: f(a.round, b.round),
            flat: f(a.flat, b.flat),
        }
    }
}

#[derive(Clone, Copy)]
struct Shown {
    wanted: (Colors, bool),
    from: Palette,
    now: Palette,
}

fn shown_id() -> egui::Id {
    egui::Id::new("palette")
}

/// Work out this frame's colours. A new theme, or a switch between light and
/// dark, flows in from whatever is on screen at that moment.
pub fn update(ctx: &egui::Context, chosen: Colors) -> Palette {
    let wanted = (chosen, ctx.theme() == egui::Theme::Dark);
    let goal = colors(wanted.0, wanted.1);
    let old: Option<Shown> = ctx.data(|d| d.get_temp(shown_id()));
    let mut s = old.unwrap_or(Shown { wanted, from: goal, now: goal });
    if s.wanted != wanted {
        (s.wanted, s.from) = (wanted, s.now);
        motion::restart(ctx, shown_id().with("t"), 0.0);
    }
    let t = motion::spring(ctx, shown_id().with("t"), 1.0, motion::Feel(11.0, 1.0));
    s.now = if t >= 1.0 { goal } else { Palette::blend(&s.from, &goal, t) };
    if old.is_none_or(|o| o.now != s.now || o.wanted != wanted) {
        apply_style(ctx, &s.now);
    }
    ctx.data_mut(|d| d.insert_temp(shown_id(), s));
    s.now
}

/// The colours `update` settled on for this frame.
pub fn palette(ctx: &egui::Context) -> Palette {
    ctx.data(|d| d.get_temp::<Shown>(shown_id())).map_or(DARK, |s| s.now)
}

pub fn number(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("number".into()))
}

pub fn title(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("title".into()))
}

pub fn set(ctx: &egui::Context, theme: Theme) {
    ctx.set_theme(match theme {
        Theme::System => egui::ThemePreference::System,
        Theme::Dark => egui::ThemePreference::Dark,
        Theme::Light => egui::ThemePreference::Light,
    });
}

pub fn install(ctx: &egui::Context) {
    // The fonts of the system; egui's own fonts remain as fallback.
    let mut fonts = FontDefinitions::default();
    let base = fonts.families[&FontFamily::Proportional].clone();
    fonts.families.insert(FontFamily::Name("number".into()), base.clone());
    fonts.families.insert(FontFamily::Name("title".into()), base);
    let families = [FontFamily::Proportional, FontFamily::Name("title".into()), FontFamily::Name("number".into())];
    for (family, (file, index)) in families.into_iter().zip(platform::fonts()) {
        if let Ok(data) = std::fs::read(&file) {
            let name = format!("{}#{index}", file.display());
            fonts.font_data.insert(name.clone(), Arc::new(FontData { index, ..FontData::from_owned(data) }));
            fonts.families.get_mut(&family).unwrap().insert(0, name);
        }
    }
    ctx.set_fonts(fonts);
}

/// Pass the colours on to the parts that egui draws itself.
fn apply_style(ctx: &egui::Context, p: &Palette) {
    let corner = |r: f32| CornerRadius::same((r * p.round) as u8);
    {
        ctx.style_mut_of(ctx.theme(), |s| {
            s.text_styles = [
                (TextStyle::Heading, title(17.0)),
                (TextStyle::Body, FontId::proportional(14.0)),
                (TextStyle::Button, FontId::proportional(14.0)),
                (TextStyle::Small, FontId::proportional(12.5)),
                (TextStyle::Monospace, FontId::monospace(13.0)),
            ]
            .into();
            s.spacing.item_spacing = egui::vec2(10.0, 8.0);
            s.spacing.button_padding = egui::vec2(14.0, 7.0);
            s.spacing.interact_size.y = 30.0;
            let v = &mut s.visuals;
            v.window_corner_radius = corner(22.0);
            v.menu_corner_radius = corner(14.0);
            v.panel_fill = p.base;
            v.window_fill = p.panel;
            v.window_stroke = Stroke::new(1.0_f32, p.line);
            v.extreme_bg_color = p.well;
            v.faint_bg_color = p.panel;
            v.override_text_color = None;
            v.selection.bg_fill = p.ink;
            v.selection.stroke = Stroke::new(1.0_f32, p.base);
            v.hyperlink_color = p.gpu;
            let w = &mut v.widgets;
            for (state, fill, stroke) in [
                (&mut w.noninteractive, p.panel, p.line),
                (&mut w.inactive, p.well, p.line),
                (&mut w.hovered, p.well, p.muted),
                (&mut w.active, p.well, p.ink),
                (&mut w.open, p.well, p.muted),
            ] {
                state.bg_fill = fill;
                state.weak_bg_fill = fill;
                state.bg_stroke = Stroke::new(1.0_f32, stroke);
                state.fg_stroke = Stroke::new(1.5_f32, p.ink);
                state.corner_radius = corner(10.0);
                state.expansion = 0.0;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color32, b: Color32) -> f32 {
        let l = |c: Color32| {
            let [r, g, b, _] = egui::Rgba::from(c).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b + 0.05
        };
        let (a, b) = (l(a), l(b));
        a.max(b) / a.min(b)
    }

    #[test]
    fn text_is_readable_in_every_theme() {
        for name in Colors::ALL {
            for dark in [true, false] {
                let p = colors(name, dark);
                for (what, text, under) in [
                    ("text", p.ink, p.panel),
                    ("muted", p.muted, p.panel),
                    ("muted on background", p.muted, p.base),
                    ("tabs", p.muted, p.well),
                    ("selected", p.on_drop, p.raised),
                    ("button", p.key().1, p.key().0.top),
                    ("apply", p.on_liquid, p.cpu),
                ] {
                    let c = contrast(text, under);
                    assert!(c >= 4.0, "{name:?} dark={dark} {what}: {c:.2}");
                }
            }
        }
    }
}
