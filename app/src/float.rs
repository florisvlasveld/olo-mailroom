//! The panel over the foot of the mail, for as long as a letter can still be
//! stopped: what goes, Undo, and a bar that runs out.
//!
//! It is a window of its own, because nothing that ours draws can lie over a
//! mail. It takes clicks and never the keyboard: whoever sent something goes
//! on with the next mail. While a letter is open in the window the line at
//! its foot says the same (`view::state_line`), because the panel would lie
//! over what is typed.

use std::time::{Duration, Instant};

use olo_kit::{
    Bounds, ClickEvent, Cx, Doer, Element, IntoElement as _, LocalWindow, ParentElement as _, Pixels, Styled as _, TipPlace, View, WindowKind, WindowSpec, agent, canvas, div, metrics as m, point, px,
    size, style, theme,
    widgets::{Button, StringView, button_width},
};

use mailroom_engine::clock;

use crate::{
    marks, motion,
    outbox::{How, Leaves},
    win::Main,
    words::w,
    write::quiet_button,
};

/// Undo has 12 points above it, as Olo asks at the edge of a window.
const HIGH: f32 = 52.0;
/// The bar that runs out, at the foot of the panel.
const BAR: f32 = 3.0;
/// Above the buttons that answer, or the end of the list. (The desktop adds 4.)
const ABOVE: f32 = 8.0;
const WIDE: (f32, f32) = (320.0, 520.0);
/// It stays so far from the edges of the mail.
const BESIDE: f32 = 12.0;
/// A window that is being made larger or smaller has it back in its place
/// once that rests for so long.
const RESTS: Duration = Duration::from_millis(200);
/// The bar moves about one device pixel at a time.
const STEP: Duration = Duration::from_millis(33);

/// What the window knows of its panel.
#[derive(Default)]
pub struct Float {
    open: Option<(LocalWindow<Panel>, Bounds<Pixels>)>,
    want: Option<(Leaves, Bounds<Pixels>)>,
    /// For which letter, until when, and since when it shows.
    since: Option<(i64, i64, Since)>,
    /// It is about to be put right.
    waits: bool,
    /// The letter that it couldn't come for.
    fails: Option<i64>,
}

/// When it came, and how many seconds there were then.
type Since = (Instant, f32);

/// Whether a mail that is so wide, in a window so high, has room for it.
pub fn fits(v: &Main, l: &Leaves, wide: f32) -> bool {
    v.reader.write.is_none() && wide >= WIDE.0 + 2.0 * BESIDE && v.float.fails != Some(l.n)
}

fn plain(said: &str) -> f32 {
    style::text_width_app(said, style::PLAIN_SIZE, &marks::plain()).ceil()
}

/// Where it stands: in the middle of the mail, which begins at `part.0` and
/// is `part.1` wide, above the buttons that answer.
fn place(l: &Leaves, part: (f32, f32), high: f32) -> Bounds<Pixels> {
    let hurry = if l.how == How::Later { 0.0 } else { plain(&w("Send Now")) + 8.0 + m::SPACING };
    let wants = plain(&l.said()) + button_width(&w("Undo"), false) + hurry + m::SPACING + 2.0 * m::WINDOW_INSET + 2.0;
    let wide = (wants / 2.0).ceil() * 2.0;
    let wide = wide.clamp(WIDE.0, WIDE.1).min(((part.1 - 2.0 * BESIDE) / 2.0).floor() * 2.0);
    Bounds { origin: point(px((part.0 + (part.1 - wide) / 2.0).round()), px((high - ABOVE).round())), size: size(px(wide), px(1.0)) }
}

/// The panel is there for this letter, or for none. `high`: how far down it
/// may reach.
pub fn keep(v: &mut Main, leaves: Option<Leaves>, part: (f32, f32), high: f32, cx: &mut Cx<Main>) {
    let want = leaves.map(|l| {
        // (It keeps its place while it says that the letter goes.)
        let at = place(&l, part, high);
        (l, at)
    });
    let there = v.float.open.as_ref().is_some_and(|o| o.0.is_open(cx));
    let as_it_is = v.float.want == want && there == want.is_some();
    let moves = there && matches!((&v.float.want, &want), (Some(a), Some(b)) if a.0.n == b.0.n && a.1 != b.1);
    v.float.want = want;
    if as_it_is || v.float.waits {
        return;
    }
    v.float.waits = true;
    // (Not from here: the window is being drawn.)
    cx.after_do(if moves { RESTS } else { Duration::ZERO }, |v: &mut Main, cx| {
        v.float.waits = false;
        settle(v, cx);
    });
}

fn settle(v: &mut Main, cx: &mut Cx<Main>) {
    let Some((l, at)) = v.float.want.clone() else {
        if let Some(o) = v.float.open.take() {
            o.0.close(cx);
        }
        return;
    };
    let since = match v.float.since {
        Some((n, until, since)) if (n, until) == (l.n, l.until) => since,
        _ => (Instant::now(), (l.until * 1000 - clock::now().timestamp().as_millisecond()).max(1) as f32 / 1000.0),
    };
    v.float.since = Some((l.n, l.until, since));
    if let Some(o) = &v.float.open {
        let (l, wide) = (l.clone(), at.size.width);
        let told = o.1 == at && o.0.update(cx, move |p, cx| p.tell(l, since, wide, cx)).is_some();
        if told {
            return;
        }
        o.0.close(cx);
    }
    let kind = WindowKind::Tip { parent: cx.window_id(), anchor: at, place: TipPlace::Above, takes_pointer: true };
    let spec = WindowSpec { kind, focus: false, ..WindowSpec::new(w("Undo Send"), at.size.width.into(), HIGH) };
    let (n, doer) = (l.n, cx.doer());
    let window = cx.open_window_here(spec, move |_| Panel { leaves: l, since, wide: at.size.width.into(), ticks: false, doer });
    if window.is_none() {
        // (The line at the foot says it instead.)
        v.float.fails = Some(n);
        cx.invalidate();
    }
    v.float.open = window.map(|o| (o, at));
}

pub struct Panel {
    leaves: Leaves,
    since: Since,
    wide: f32,
    /// The bar goes on by itself.
    ticks: bool,
    doer: Doer<Main>,
}

/// How much of the bar is left. In whole seconds where nothing moves.
fn left(gone: f32, all: f32, moves: bool) -> f32 {
    let left = (all - gone).max(0.0);
    if moves { left / all } else { left.ceil() / all.ceil() }
}

impl Panel {
    fn tell(&mut self, l: Leaves, since: Since, wide: Pixels, cx: &mut Cx<Self>) {
        (self.leaves, self.since, self.wide) = (l, since, wide.into());
        cx.invalidate();
    }

    /// Has the window below do it. After Undo the letter is there, and the
    /// keyboard with it.
    fn does(&self, command: String, cx: &Cx<Self>) -> impl Fn(&ClickEvent, &mut olo_kit::WindowCx) + 'static {
        cx.listener(move |p: &mut Panel, _: &ClickEvent, _| {
            let command = command.clone();
            _ = p.doer.run(move |v: &mut Main, cx| {
                cx.activate_window();
                v.command(&command, cx);
            });
        })
    }
}

impl View for Panel {
    type Message = ();

    fn message(&mut self, _: (), _: &mut Cx<Self>) {}

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let moves = motion::moves();
        let (gone, all) = (self.since.0.elapsed().as_secs_f32(), self.since.1);
        let part = if self.leaves.how == How::Goes { 0.0 } else { left(gone, all, moves) };
        if part > 0.0 && !self.ticks {
            self.ticks = true;
            // (By whole seconds: until the next of them.)
            let next = if moves { STEP } else { Duration::from_secs_f32(((all - gone).fract() + 0.02).min(1.0)) };
            cx.after_do(next, |p: &mut Panel, cx| {
                p.ticks = false;
                cx.invalidate();
            });
        }
        let seconds = (all - gone).max(0.0).ceil() as i64;
        let ground = canvas(move |g, b| {
            let p = theme::palette();
            let b = style::snap(g, b);
            style::fill_rect(g, b, style::c(p.menu_background));
            let bar = Bounds { origin: point(b.left(), b.bottom() - px(BAR)), size: size(b.size.width * part, px(BAR)) };
            style::fill_rect(g, style::snap(g, bar), style::c(p.control_highlight));
            style::frame_rect(g, b, marks::line(&p));
            if part > 0.0 {
                let of = Bounds { origin: point(b.left(), b.bottom() - px(BAR)), size: size(b.size.width, px(BAR)) };
                agent::record(g, agent::Node { role: "ProgressBar", name: Some(w("Undo Send")), value: Some(seconds.to_string().into()), bounds: of, enabled: true, ..Default::default() });
            }
        })
        .paint_key(style::key((part.to_bits(), seconds)))
        .absolute()
        .inset_0();
        let said = StringView::new(self.leaves.said()).color(style::c(theme::palette().menu_item_text)).cut(true);
        let hurry = self.leaves.hurry().map(|c| quiet_button("hurry", w("Send Now"), self.does(c, cx)));
        let undo = self.leaves.undo().map(|c| Button::new(w("Undo")).id("hold").on_click(self.does(c, cx)));
        div()
            .relative()
            .w(px(self.wide))
            .h(px(HIGH))
            .pb(px(BAR))
            .px(px(m::WINDOW_INSET))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(m::SPACING))
            .child(ground)
            .child(div().flex_1().min_w_0().child(said))
            .children(hurry)
            .children(undo)
            .into_element()
    }
}

#[cfg(test)]
mod tests {
    use super::left;

    #[test]
    fn the_bar_runs_out() {
        assert_eq!((left(0.0, 9.6, true), left(4.8, 9.6, true), left(9.6, 9.6, true), left(12.0, 9.6, true)), (1.0, 0.5, 0.0, 0.0));
        // Where nothing moves it goes down once a second, and is whole at first.
        assert_eq!((left(0.0, 9.6, false), left(0.5, 9.6, false), left(0.7, 9.6, false), left(9.6, 9.6, false)), (1.0, 1.0, 0.9, 0.0));
    }
}
