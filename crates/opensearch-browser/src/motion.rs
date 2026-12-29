//! How things in the window move: towards where they belong, quickly at first and then slower.
//! What is interrupted carries on from where it is.

use eframe::egui::{Color32, Context, Id, Rgba};

/// Whether the system asks programs not to move things. Read once, when the browser starts.
fn is_still() -> bool {
    static STILL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // The tests are about the motion itself, also on a computer that asks for none.
    !cfg!(test) && *STILL.get_or_init(system_wants_stillness)
}

#[cfg(windows)]
fn system_wants_stillness() -> bool {
    use windows::Win32::Foundation::BOOL;
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    let mut animate = BOOL(1);
    let into = Some(std::ptr::from_mut(&mut animate).cast());
    let asked = unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, into, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0))
    };
    asked.is_ok() && !animate.as_bool()
}

#[cfg(not(windows))]
fn system_wants_stillness() -> bool {
    false
}

/// How much of the way is left after `seconds`.
fn left(seconds: f32) -> f32 {
    (-seconds * 20.0).exp()
}

/// A value that follows `target`, starting from `first`. Values nearer than `near` are there.
fn follow(ctx: &Context, id: Id, first: f32, target: f32, near: f32) -> f32 {
    if is_still() {
        return target;
    }
    // One frame is counted once, however often the value is asked for.
    let now = ctx.input(|i| i.time);
    let (value, then) = ctx.data(|d| d.get_temp::<(f32, f64)>(id)).unwrap_or((first, now));
    // After a rest the first step is a small one.
    let seconds = ((now - then) as f32).min(1.0 / 30.0);
    let mut value = target + (value - target) * left(seconds);
    if (value - target).abs() < near {
        value = target;
    } else {
        ctx.request_repaint();
    }
    ctx.data_mut(|d| d.insert_temp(id, (value, now)));
    value
}

/// Follows a place or size in points.
pub fn glide(ctx: &Context, id: Id, target: f32) -> f32 {
    follow(ctx, id, target, target, 0.3)
}

/// Like [`glide`], but comes from `first` when it is new.
pub fn glide_from(ctx: &Context, id: Id, first: f32, target: f32) -> f32 {
    follow(ctx, id, first, target, 0.3)
}

/// From 0 to 1 while `on`, and back.
pub fn fade(ctx: &Context, id: Id, on: bool) -> f32 {
    let target = f32::from(u8::from(on));
    follow(ctx, id, target, target, 0.01)
}

/// Follows a colour.
pub fn tint(ctx: &Context, id: Id, target: Color32) -> Color32 {
    let to = Rgba::from(target).to_array();
    let now: [f32; 4] = std::array::from_fn(|i| follow(ctx, id.with(i), to[i], to[i], 0.004));
    if now == to {
        return target;
    }
    Rgba::from_rgba_premultiplied(now[0], now[1], now[2], now[3]).into()
}

/// From 0 to 1 once, beginning when `what` is first shown or shown again after something else.
pub fn enter<T: Clone + PartialEq + Send + Sync + 'static>(ctx: &Context, id: Id, what: &T) -> f32 {
    if is_still() {
        return 1.0;
    }
    let (now, frame) = (ctx.input(|i| i.time), ctx.cumulative_pass_nr());
    let before = ctx.data(|d| d.get_temp::<(T, f64, u64)>(id));
    let began = match before {
        Some((shown, began, last)) if shown == *what && frame <= last + 1 => began,
        _ => now,
    };
    ctx.data_mut(|d| d.insert_temp(id, (what.clone(), began, frame)));
    let done = 1.0 - left((now - began) as f32 * 0.8);
    if done > 0.99 {
        return 1.0;
    }
    ctx.request_repaint();
    done
}

/// The time for something that goes on until it is over, such as loading, or `None` if nothing
/// should move. Half as many frames are enough, and leave the window's thread to the page.
pub fn pulse(ctx: &Context) -> Option<f32> {
    if is_still() {
        return None;
    }
    ctx.request_repaint_after(std::time::Duration::from_millis(33));
    Some((ctx.input(|i| i.time) % 3600.0) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::RawInput;

    fn frame<T>(ctx: &Context, time: f64, mut draw: impl FnMut(&Context) -> T) -> T {
        let mut out = None;
        let _ = ctx.run(RawInput { time: Some(time), ..Default::default() }, |ctx| out = Some(draw(ctx)));
        out.unwrap()
    }

    #[test]
    fn a_value_arrives_and_then_rests() {
        let (ctx, id) = (Context::default(), Id::new("x"));
        assert_eq!(frame(&ctx, 0.0, |c| glide(c, id, 10.0)), 10.0);
        let mut last = 10.0;
        for n in 1..40 {
            let now = frame(&ctx, f64::from(n) / 60.0, |c| glide(c, id, 110.0));
            assert!(now >= last && now <= 110.0);
            last = now;
        }
        assert_eq!(last, 110.0);
    }

    #[test]
    fn a_color_ends_as_it_was_asked_for() {
        let (ctx, id) = (Context::default(), Id::new("x"));
        let to = Color32::from_rgb(0x5b, 0x3d, 0xf0);
        frame(&ctx, 0.0, |c| tint(c, id, Color32::BLACK));
        assert_ne!(frame(&ctx, 0.016, |c| tint(c, id, to)), to);
        for n in 2..60 {
            frame(&ctx, f64::from(n) / 60.0, |c| tint(c, id, to));
        }
        assert_eq!(frame(&ctx, 1.1, |c| tint(c, id, to)), to);
    }

    #[test]
    fn what_comes_back_enters_again() {
        let (ctx, id) = (Context::default(), Id::new("x"));
        assert_eq!(frame(&ctx, 0.0, |c| enter(c, id, &1)), 0.0);
        assert_eq!(frame(&ctx, 1.0, |c| enter(c, id, &1)), 1.0);
        assert_eq!(frame(&ctx, 1.1, |c| enter(c, id, &2)), 0.0);
        frame(&ctx, 2.0, |_| ());
        frame(&ctx, 2.1, |_| ());
        assert_eq!(frame(&ctx, 2.2, |c| enter(c, id, &2)), 0.0);
    }
}
