//! Spring animation. Values keep their velocity when the target changes, so an
//! interrupted movement bends into the new one instead of jumping.
use eframe::egui::{Context, Id};
use std::sync::atomic::{AtomicBool, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Angular frequency (higher is faster) and damping (1 never overshoots).
#[derive(Clone, Copy)]
pub struct Feel(pub f32, pub f32);

/// Leading and trailing edge of a moving blob; the difference stretches it.
pub const LEAD: Feel = Feel(26.0, 0.78);
pub const TRAIL: Feel = Feel(16.5, 0.86);
/// Small reactions to the pointer.
pub const TOUCH: Feel = Feel(30.0, 0.62);
/// Colours and fades.
pub const FADE: Feel = Feel(18.0, 1.0);
/// Measured values, which only arrive every three seconds.
pub const GAUGE: Feel = Feel(3.6, 1.0);

#[derive(Clone, Copy)]
struct State {
    x: f32,
    v: f32,
    time: f64,
    moving: bool,
}

fn step(x: &mut f32, v: &mut f32, target: f32, Feel(w, z): Feel, dt: f32) {
    let n = (dt / 0.004).ceil().max(1.0);
    let h = dt / n;
    for _ in 0..n as u32 {
        *v += (w * w * (target - *x) - 2.0 * z * w * *v) * h;
        *x += *v * h;
    }
}

/// Move the value stored under `id` towards `target`. The first call returns
/// the target, so nothing animates just because it appeared.
pub fn spring(ctx: &Context, id: Id, target: f32, feel: Feel) -> f32 {
    spring_from(ctx, id, target, target, feel)
}

pub fn spring_from(ctx: &Context, id: Id, start: f32, target: f32, feel: Feel) -> f32 {
    let now = ctx.input(|i| i.time);
    let mut s = ctx.data(|d| d.get_temp::<State>(id)).unwrap_or(State { x: start, v: 0.0, time: now, moving: false });
    if !enabled() || !target.is_finite() {
        s = State { x: target, v: 0.0, time: now, moving: false };
    } else if now > s.time {
        // After a rest the stored time is old; that gap was not movement.
        let dt = if s.moving { (now - s.time).min(0.05) as f32 } else { 1.0 / 120.0 };
        step(&mut s.x, &mut s.v, target, feel, dt);
        let scale = target.abs().max(1.0);
        s.moving = (s.x - target).abs() > scale * 0.0008 || s.v.abs() > scale * 0.008;
        if !s.moving {
            (s.x, s.v) = (target, 0.0);
        }
        s.time = now;
    } else if s.x != target {
        s.moving = true;
    }
    if s.moving {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(id, s));
    s.x
}

/// 0 to 1 for a state that is off or on.
pub fn fade(ctx: &Context, id: Id, on: bool) -> f32 {
    spring(ctx, id, on as u8 as f32, FADE).clamp(0.0, 1.0)
}

/// Restart the animation stored under `id` from `x`.
pub fn restart(ctx: &Context, id: Id, x: f32) {
    let time = ctx.input(|i| i.time);
    if enabled() {
        ctx.data_mut(|d| d.insert_temp(id, State { x, v: 0.0, time, moving: true }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn springs_settle_without_blowing_up() {
        for feel in [LEAD, TRAIL, TOUCH, FADE, GAUGE] {
            for dt in [1.0 / 240.0, 1.0 / 60.0, 0.05] {
                let (mut x, mut v) = (0.0, 0.0);
                let mut peak = 0.0f32;
                for _ in 0..(4.0 / dt) as u32 {
                    step(&mut x, &mut v, 1.0, feel, dt);
                    peak = peak.max(x);
                }
                assert!((x - 1.0).abs() < 0.001, "{} {dt} {x}", feel.0);
                assert!(peak < 1.15, "{} {peak}", feel.0);
            }
        }
    }
}
