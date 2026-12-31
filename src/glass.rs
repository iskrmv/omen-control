//! Opaque glass. A fragment shader treats every control as a thick slab with
//! rounded edges and works out how light bends and reflects along them. Nothing
//! is see-through, so text keeps its contrast whatever lies behind.
//!
//! Without a usable OpenGL version the same calls draw flat shapes.
use eframe::egui::epaint::{PaintCallback, RectShape, StrokeKind};
use eframe::egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2};
use eframe::egui_glow::{CallbackFn, ShaderVersion};
use eframe::glow::{self, HasContext};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, RwLock};

struct Program {
    program: glow::Program,
    vertices: glow::VertexArray,
    uniforms: glow::UniformLocation,
}

static PROGRAM: RwLock<Option<Program>> = RwLock::new(None);
/// Direction of the light, as two f32 bit patterns.
static LIGHT: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];

const VERTEX: &str = r#"
void main() {
    vec2 corner = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    gl_Position = vec4(corner * 2.0 - 1.0, 0.0, 1.0);
}
"#;

const FRAGMENT: &str = r#"
uniform vec4 u[9];
out vec4 color;

#define MODE    u[0].x
#define PX      u[0].y
#define OPACITY u[0].z
#define RAISE   u[0].w
#define CENTER  u[1].xy
#define HALF    u[1].zw
#define RADIUS  u[2].x
#define BEVEL   u[2].y
#define SHADOW  u[2].z
#define GLOSS   u[2].w
#define TOP     u[3].rgb
#define BOTTOM  u[4].rgb
#define ACCENT  u[5]
#define LIGHT   u[6].xy
#define SCREEN  u[6].z
#define TUBE    u[7]
#define LIQUID  u[8]

float box(vec2 p, vec2 b, float r) {
    // Corners follow a superellipse, which flows into the straight edges.
    // A capsule needs true circles.
    float n = r > min(b.x, b.y) - 0.6 ? 2.0 : 2.5;
    vec2 q = abs(p) - b + r;
    vec2 m = max(q, 0.0001);
    return pow(pow(m.x, n) + pow(m.y, n), 1.0 / n) + min(max(q.x, q.y), 0.0) - r;
}

float arc(vec2 p, float from, float sweep, float radius, float width) {
    float half_sweep = max(sweep, 0.0) * 0.5;
    float a = -(from + half_sweep);
    p = vec2(cos(a) * p.x - sin(a) * p.y, sin(a) * p.x + cos(a) * p.y);
    p.y = abs(p.y);
    vec2 end = vec2(cos(half_sweep), sin(half_sweep));
    float d = atan(p.y, p.x) < half_sweep ? abs(length(p) - radius) : length(p - end * radius);
    return d - width * 0.5;
}

float shape(vec2 p) {
    if (MODE > 0.5) return arc(p, TUBE.x, TUBE.y, RADIUS, TUBE.w);
    return box(p, HALF, RADIUS);
}

float cover(float d) { return clamp(0.5 - d / PX, 0.0, 1.0); }

float noise(vec2 p) { return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715)))); }

void main() {
    vec2 p = vec2(gl_FragCoord.x, SCREEN - gl_FragCoord.y) * PX - CENTER;
    float grain = (noise(gl_FragCoord.xy) - 0.5) / 255.0;

    if (MODE > 1.5) {
        // Backdrop: base colour with two soft fields of warm and cool light.
        vec2 q = p / HALF;
        vec3 c = mix(TOP, BOTTOM, clamp(q.y * 0.5 + 0.5, 0.0, 1.0));
        float w = exp(-dot((q - vec2(-0.75, -0.45)) * vec2(1.0, 1.15), (q - vec2(-0.75, -0.45)) * vec2(1.0, 1.15)) * 1.5);
        float k = exp(-dot((q - vec2(0.75, -0.45)) * vec2(1.0, 1.15), (q - vec2(0.75, -0.45)) * vec2(1.0, 1.15)) * 1.5);
        c = mix(c, ACCENT.rgb, w * ACCENT.a);
        c = mix(c, LIQUID.rgb, k * LIQUID.a);
        color = vec4(c + grain, 1.0);
        return;
    }

    float d = shape(p);
    vec2 e = vec2(0.35, 0.0);
    vec2 g = vec2(shape(p + e.xy) - shape(p - e.xy), shape(p + e.yx) - shape(p - e.yx));
    g /= max(length(g), 0.0001);

    // Height profile of the edge: a quarter circle that meets a flat top.
    float t = clamp(-d / BEVEL, 0.0, 1.0);
    float slope = 1.0 - t;
    vec3 n = normalize(vec3(g * slope * RAISE, sqrt(max(1.0 - slope * slope, 0.0)) + 0.18));
    float rim = pow(1.0 - clamp(n.z, 0.0, 1.0), 1.6);

    float y = MODE > 0.5 ? p.y / (RADIUS + TUBE.w) : p.y / HALF.y;
    vec3 body = mix(TOP, BOTTOM, clamp(y * 0.5 + 0.5, 0.0, 1.0));

    if (MODE > 0.5 && TUBE.z > 0.001) {
        // Liquid inside the tube, with a thin wall of glass around it.
        float l = arc(p, TUBE.x, TUBE.y * TUBE.z, RADIUS, TUBE.w - 3.6);
        float depth = clamp(-l / (TUBE.w * 0.5), 0.0, 1.0);
        vec3 fluid = LIQUID.rgb * (0.74 + 0.34 * sqrt(depth));
        body = mix(body, fluid, cover(l));
    }

    // Bent surroundings: the edge facing up picks up bright sky, the edge
    // facing down the darker ground plus some of the accent colour.
    vec3 sky = mix(body, vec3(1.0), 0.42 * GLOSS);
    vec3 ground = mix(body * (1.0 - 0.42 * GLOSS), ACCENT.rgb, ACCENT.a);
    vec3 bent = mix(ground, sky, smoothstep(-0.8, 0.8, -n.y));
    vec3 c = mix(body, bent, rim * 0.85);

    // Light enters on one side and gathers on the opposite one. The channels
    // are read at slightly different depths, which gives a faint prism edge.
    vec2 light = normalize(LIGHT);
    float facing = dot(g * RAISE, light);
    vec3 band;
    for (int i = 0; i < 3; i++) {
        float at = -d - 1.15 - float(i - 1) * 0.28;
        band[i] = exp(-at * at * 1.1);
    }
    float glint = pow(max(facing, 0.0), 3.0) + 0.55 * pow(max(-facing, 0.0), 4.0);
    c += band * (0.10 + 0.75 * glint) * GLOSS;
    // Soft pool of gathered light just inside the far edge.
    float pool = exp(-pow((-d - BEVEL * 0.62) / (BEVEL * 0.42), 2.0));
    c += pool * max(-facing, 0.0) * 0.10 * GLOSS;

    float alpha = cover(d);
    float shade = 0.0;
    if (SHADOW > 0.0) {
        float s = shape(p - vec2(0.0, 5.0));
        float near = shape(p - vec2(0.0, 1.0));
        shade = SHADOW * (0.75 * exp(-pow(max(s + 7.0, 0.0) / 13.0, 2.0)) + 0.35 * exp(-max(near, 0.0) / 1.6));
        shade = clamp(shade, 0.0, 1.0);
    }
    float a = alpha + shade * (1.0 - alpha);
    color = vec4((clamp(c, 0.0, 1.0) + grain) * alpha, a) * OPACITY;
}
"#;

/// Compile the shader. Call for every new window, with its OpenGL context.
pub fn install(gl: &glow::Context) {
    let program = unsafe { compile(gl) };
    *PROGRAM.write().unwrap_or_else(|e| e.into_inner()) = program;
}

unsafe fn compile(gl: &glow::Context) -> Option<Program> {
    let version = ShaderVersion::get(gl);
    if !version.is_new_shader_interface() {
        return None;
    }
    unsafe {
        let program = gl.create_program().ok()?;
        for (kind, source) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, FRAGMENT)] {
            let shader = gl.create_shader(kind).ok()?;
            // 140 lacks integer operations on gl_VertexID on some drivers.
            let header = if version.version_declaration().contains("es") {
                "#version 300 es\nprecision highp float;\n"
            } else {
                "#version 330\n"
            };
            gl.shader_source(shader, &format!("{header}{source}"));
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                eprintln!("glass shader: {}", gl.get_shader_info_log(shader));
                return None;
            }
            gl.attach_shader(program, shader);
            gl.delete_shader(shader);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            eprintln!("glass program: {}", gl.get_program_info_log(program));
            return None;
        }
        let uniforms = gl.get_uniform_location(program, "u")?;
        Some(Program { program, vertices: gl.create_vertex_array().ok()?, uniforms })
    }
}

/// Aim the light. `toward` runs from -1 to 1 across the window.
pub fn set_light(toward: Vec2) {
    let v = vec2(-0.55 + toward.x * 0.75, -0.85 + toward.y * 0.35);
    LIGHT[0].store(v.x.to_bits(), Ordering::Relaxed);
    LIGHT[1].store(v.y.to_bits(), Ordering::Relaxed);
}

#[derive(Clone, Copy)]
pub struct Glass {
    pub top: Color32,
    pub bottom: Color32,
    /// Colour that the lower edge picks up, and how strongly (0 to 1).
    pub accent: Color32,
    pub accent_amount: f32,
    pub bevel: f32,
    pub shadow: f32,
    pub gloss: f32,
    /// A groove pressed into the surface instead of a slab lying on it.
    pub sunken: bool,
    /// Scales every corner radius: 1 as designed, 0 square.
    pub round: f32,
    /// A plain surface with a thin outline in this colour, without any glass.
    pub outline: Option<Color32>,
}

fn rgb(c: Color32, a: f32) -> [f32; 4] {
    [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, a]
}

fn callback(rect: Rect, mut u: [[f32; 4]; 9]) -> Shape {
    let draw = move |info: eframe::egui::PaintCallbackInfo, painter: &eframe::egui_glow::Painter| {
        let program = PROGRAM.read().unwrap_or_else(|e| e.into_inner());
        let Some(p) = program.as_ref() else { return };
        u[0][1] = 1.0 / info.pixels_per_point;
        u[6] = [
            f32::from_bits(LIGHT[0].load(Ordering::Relaxed)),
            f32::from_bits(LIGHT[1].load(Ordering::Relaxed)),
            info.screen_size_px[1] as f32,
            0.0,
        ];
        let gl = painter.gl();
        unsafe {
            gl.use_program(Some(p.program));
            gl.bind_vertex_array(Some(p.vertices));
            gl.uniform_4_f32_slice(Some(&p.uniforms), u.as_flattened());
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            gl.bind_vertex_array(None);
        }
    };
    Shape::Callback(PaintCallback { rect, callback: Arc::new(CallbackFn::new(draw_mut(draw))) })
}

/// `CallbackFn` wants `Fn`; the uniform block is copied for every call.
fn draw_mut<F>(f: F) -> impl Fn(eframe::egui::PaintCallbackInfo, &eframe::egui_glow::Painter) + Sync + Send
where
    F: FnMut(eframe::egui::PaintCallbackInfo, &eframe::egui_glow::Painter) + Clone + Sync + Send,
{
    move |info, painter| f.clone()(info, painter)
}

fn available() -> bool {
    PROGRAM.read().is_ok_and(|p| p.is_some())
}

/// The shape for a slab, for callers that learn the size after the content.
pub fn slab_shape(rect: Rect, radius: f32, g: Glass, opacity: f32) -> Shape {
    let radius = radius.min(rect.width().min(rect.height()) / 2.0).max(0.0) * g.round;
    if let Some(line) = g.outline {
        let (fill, stroke) = (g.top.gamma_multiply(opacity), Stroke::new(1.0_f32, line.gamma_multiply(opacity)));
        return Shape::Rect(RectShape::new(rect, radius, fill, stroke, StrokeKind::Inside));
    }
    if !available() {
        return Shape::rect_filled(rect, radius, g.top.gamma_multiply(opacity));
    }
    let c = rect.center();
    let bevel = g.bevel.min(rect.height() / 2.0).max(1.0);
    callback(
        rect.expand(if g.shadow > 0.0 { 30.0 } else { 2.0 }),
        [
            [0.0, 1.0, opacity, if g.sunken { -1.0 } else { 1.0 }],
            [c.x, c.y, rect.width() / 2.0, rect.height() / 2.0],
            [radius, bevel, g.shadow, g.gloss],
            rgb(g.top, 0.0),
            rgb(g.bottom, 0.0),
            rgb(g.accent, g.accent_amount),
            [0.0; 4],
            [0.0; 4],
            [0.0; 4],
        ],
    )
}

pub fn slab(paint: &Painter, rect: Rect, radius: f32, g: Glass) {
    paint.add(slab_shape(rect, radius, g, paint.opacity()));
}

pub struct Tube {
    pub center: Pos2,
    pub radius: f32,
    pub width: f32,
    pub from: f32,
    pub sweep: f32,
    /// Filled share of the tube, 0 to 1.
    pub fill: f32,
    pub liquid: Color32,
}

/// A bent glass tube holding coloured liquid.
pub fn tube(paint: &Painter, t: Tube, g: Glass) {
    if !available() {
        let line = |sweep: f32, color| {
            let n = 64;
            let at = |i| t.center + Vec2::angled(t.from + sweep * i as f32 / n as f32) * t.radius;
            paint.add(Shape::line((0..=n).map(at).collect(), Stroke::new(t.width, color)));
        };
        line(t.sweep, g.top);
        if t.fill > 0.0 {
            line(t.sweep * t.fill, t.liquid);
        }
        return;
    }
    let r = t.radius + t.width;
    paint.add(callback(
        Rect::from_center_size(t.center, vec2(r, r) * 2.0),
        [
            [1.0, 1.0, paint.opacity(), 1.0],
            [t.center.x, t.center.y, r, r],
            [t.radius, t.width / 2.0, g.shadow, g.gloss],
            rgb(g.top, 0.0),
            rgb(g.bottom, 0.0),
            rgb(g.accent, g.accent_amount),
            [0.0; 4],
            [t.from, t.sweep, t.fill.clamp(0.0, 1.0), t.width],
            rgb(t.liquid, 1.0),
        ],
    ));
}

/// Window background with a warm field on the CPU side and a cool one on the
/// GPU side. The amounts run from 0 to 1.
pub fn backdrop(paint: &Painter, rect: Rect, colors: (Color32, Color32), warm: (Color32, f32), cool: (Color32, f32)) {
    if !available() {
        paint.rect_filled(rect, 0.0, colors.0);
        return;
    }
    let c = rect.center();
    paint.add(callback(
        rect,
        [
            [2.0, 1.0, 1.0, 1.0],
            [c.x, c.y, rect.width() / 2.0, rect.height() / 2.0],
            [0.0; 4],
            rgb(colors.0, 0.0),
            rgb(colors.1, 0.0),
            rgb(warm.0, warm.1),
            [0.0; 4],
            [0.0; 4],
            rgb(cool.0, cool.1),
        ],
    ));
}

/// Rectangle between two x positions that keeps its volume: the further it is
/// stretched beyond `rest`, the flatter it gets.
/// Square blobs (`round` 0) only slide.
pub fn stretched(left: f32, right: f32, row: Rect, rest: f32, round: f32) -> Rect {
    let width = (right - left).max(4.0);
    let squash = (rest / width).clamp(0.5, 1.12).powf(0.55 * round);
    let h = row.height() * squash;
    Rect::from_min_max(pos2(left, row.center().y - h / 2.0), pos2(left + width, row.center().y + h / 2.0))
}
