//! Colours and type. The palette comes from a laptop cooler: graphite housing,
//! copper heat pipe for the CPU side, cool aluminium for the GPU side.
use crate::settings::Theme;
use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Palette {
    pub base: Color32,
    pub panel: Color32,
    pub well: Color32,
    pub line: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub cpu: Color32,
    pub gpu: Color32,
    pub warn: Color32,
}

const fn c(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const DARK: Palette = Palette {
    base: c(0x23282E),
    panel: c(0x2D333A),
    well: c(0x1B1F24),
    line: c(0x434B54),
    ink: c(0xEDF0F2),
    muted: c(0xA6B0BA),
    cpu: c(0xE39A5B),
    gpu: c(0x8DBBE3),
    warn: c(0xF0C05A),
};
const LIGHT: Palette = Palette {
    base: c(0xDFE3E7),
    panel: c(0xF1F3F5),
    well: c(0xD0D6DC),
    line: c(0xB9C1C9),
    ink: c(0x1E242A),
    muted: c(0x515C67),
    cpu: c(0xA8561A),
    gpu: c(0x2A6699),
    warn: c(0x7A5200),
};

pub fn palette(ctx: &egui::Context) -> Palette {
    if ctx.theme() == egui::Theme::Dark {
        DARK
    } else {
        LIGHT
    }
}

pub fn number(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("number".into()))
}

pub fn set(ctx: &egui::Context, theme: Theme) {
    ctx.set_theme(match theme {
        Theme::System => egui::ThemePreference::System,
        Theme::Dark => egui::ThemePreference::Dark,
        Theme::Light => egui::ThemePreference::Light,
    });
}

pub fn install(ctx: &egui::Context) {
    // Fonts that ship with Windows; egui's own fonts remain as fallback.
    let mut fonts = FontDefinitions::default();
    let dir =
        std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
    let base = fonts.families[&FontFamily::Proportional].clone();
    fonts.families.insert(FontFamily::Name("number".into()), base);
    for (file, family) in
        [("segoeui.ttf", FontFamily::Proportional), ("bahnschrift.ttf", FontFamily::Name("number".into()))]
    {
        if let Ok(data) = std::fs::read(dir.join(file)) {
            fonts.font_data.insert(file.into(), Arc::new(FontData::from_owned(data)));
            fonts.families.get_mut(&family).unwrap().insert(0, file.into());
        }
    }
    ctx.set_fonts(fonts);

    for (theme, p) in [(egui::Theme::Dark, DARK), (egui::Theme::Light, LIGHT)] {
        ctx.style_mut_of(theme, |s| {
            s.text_styles = [
                (TextStyle::Heading, number(19.0)),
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
                state.corner_radius = CornerRadius::same(5);
                state.expansion = 0.0;
            }
        });
    }
}
