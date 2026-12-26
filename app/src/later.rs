//! One panel for a moment that is still to come: a field that reads it as it
//! is typed, and under it the moments that are offered, each with its time.
//! Snooze and Send Later have it.

use std::cell::RefCell;

use jiff::Zoned;
use mailroom_engine::clock;
use olo_kit::{
    Bounds, Child, ClickEvent, Corner, Cx, Element, InteractiveElement as _, IntoElement as _, KeyDownEvent, Menu, MouseButton, MouseDownEvent, MouseMoveEvent, Painter, ParentElement as _, Pixels,
    Point, SharedString, Styled as _, View, WindowCx, WindowKind, WindowSpec, agent, canvas, div, metrics as m, point, px, size, style, theme,
    widgets::{Button, StringView, TextField, TextFieldEvent, text_field},
};

use crate::{
    finder::fits,
    forms,
    marks::{self, Mark},
    outbox,
    settings::{Settings, Times},
    words::{self, w},
};

/// A moment to choose.
#[derive(Debug, Clone, PartialEq)]
enum Line {
    /// As it was typed, in a sentence.
    Typed(String, Zoned),
    Offer(SharedString, Zoned),
    /// What was typed is no moment.
    Nothing,
    Gap,
    Times,
}

struct Panel {
    now: Zoned,
    /// The day that the mail names, if it names one.
    named: Option<Zoned>,
    says: fn(&Zoned, &Zoned) -> String,
    field: Child<TextField>,
    lines: Vec<Line>,
    chosen: Option<usize>,
    done: Box<dyn Fn(i64)>,
}

const WIDE: f32 = 380.0;
const FIELD: f32 = 44.0;
const ROW: f32 = 32.0;
const GAP: f32 = 7.0;
const PAD: f32 = 6.0;

/// Closes the panel that is open.
type Closer = Box<dyn Fn(&mut WindowCx)>;

thread_local! {
    static KEPT: RefCell<Option<Closer>> = const { RefCell::new(None) };
}

/// Opens the panel: at a press, or in the middle of the window.
pub fn open<V: View>(title: SharedString, named: Option<Zoned>, press: Option<Point<Pixels>>, says: fn(&Zoned, &Zoned) -> String, done: impl Fn(i64) + 'static, cx: &mut Cx<V>) {
    if let Some(close) = KEPT.take() {
        close(cx);
    }
    let vs = cx.viewport_size();
    let (wide, high) = (f32::from(vs.width), f32::from(vs.height));
    let w = WIDE.min(wide - 16.0);
    let (x, y) = match press {
        Some(p) => (f32::from(p.x).min(wide - w - 8.0).max(8.0), f32::from(p.y) + 6.0),
        None => (((wide - w) / 2.0).round(), (high * 0.09).round().max(olo_kit::menu::BAR_HEIGHT + 4.0)),
    };
    let anchor = Bounds { origin: point(px(x), px(y)), size: size(px(1.0), px(1.0)) };
    let kind = WindowKind::Popup { parent: cx.window_id(), anchor, corner: Corner::TopLeft, offset: point(px(0.0), px(0.0)) };
    let window = cx.open_window_here(WindowSpec { kind, ..WindowSpec::new(title, w, 240.0) }, move |cx| {
        let field = text_field(cx, |f| f.name(words::w("When")).hint(words::w("Such as: friday 9, tomorrow, in 3 days")).no_controls().font_size(15.0).max_len(60));
        cx.subscribe(&field, |v: &mut Panel, e: &TextFieldEvent, cx| match e {
            TextFieldEvent::Changed => v.lay(cx),
            TextFieldEvent::Entered => v.take(v.chosen, cx),
            _ => {}
        });
        field.focus(cx);
        let mut panel = Panel { now: clock::now(), named, says, field, lines: Vec::new(), chosen: None, done: Box::new(done) };
        panel.lay(cx);
        panel
    });
    if let Some(window) = window {
        KEPT.set(Some(Box::new(move |cx| window.close(cx))));
    }
}

/// The moments that fit what was typed. That itself is the first, if it is
/// one.
fn lines(typed: &str, named: Option<&Zoned>, now: &Zoned, times: &Times, says: fn(&Zoned, &Zoned) -> String) -> Vec<Line> {
    let rest = outbox::moments(now, times).into_iter().filter(|m| named != Some(&m.1));
    let all = named.iter().map(|z| (w("The Day in the Mail"), (*z).clone())).chain(rest);
    if typed.trim().is_empty() {
        return all.map(|(name, z)| Line::Offer(name, z)).chain([Line::Gap, Line::Times]).collect();
    }
    let read = outbox::moment(typed, now, times);
    let offers = all.filter(|(name, z)| fits(typed, name) && Some(z) != read.as_ref()).map(|(name, z)| Line::Offer(name, z)).collect::<Vec<_>>();
    let mut out: Vec<Line> = read.map(|z| Line::Typed(says(&z, now), z)).into_iter().chain(offers).collect();
    if out.is_empty() {
        out.push(Line::Nothing);
    }
    out
}

fn high(l: &Line) -> f32 {
    if matches!(l, Line::Gap) { GAP } else { ROW }
}

fn can_be_chosen(l: &Line) -> bool {
    !matches!(l, Line::Gap | Line::Nothing)
}

impl Panel {
    fn lay(&mut self, cx: &mut Cx<Self>) {
        let typed = self.field.read(cx).text().to_owned();
        self.lines = lines(&typed, self.named.as_ref(), &self.now, &Settings::shared().times, self.says);
        self.chosen = self.lines.iter().position(can_be_chosen);
        let tall = FIELD + 1.0 + self.lines.iter().map(high).sum::<f32>() + 2.0 * PAD;
        let was = cx.viewport_size();
        if (f32::from(was.height) - tall).abs() > 0.5 {
            cx.resize_window(size(was.width, px(tall)));
        }
        cx.invalidate();
    }

    fn take(&mut self, i: Option<usize>, cx: &mut Cx<Self>) {
        match i.and_then(|i| self.lines.get(i)) {
            Some(Line::Typed(_, z) | Line::Offer(_, z)) => (self.done)(z.timestamp().as_second()),
            Some(Line::Times) => times(),
            _ => return,
        }
        cx.close_window();
    }

    fn key(&mut self, e: &KeyDownEvent, cx: &mut Cx<Self>) {
        let rows: Vec<usize> = (0..self.lines.len()).filter(|i| can_be_chosen(&self.lines[*i])).collect();
        let at = self.chosen.and_then(|c| rows.iter().position(|r| *r == c)).unwrap_or(0);
        match e.keystroke.key.as_str() {
            "escape" => cx.close_window(),
            "down" => self.chosen = rows.get((at + 1).min(rows.len().saturating_sub(1))).copied(),
            "up" => self.chosen = rows.get(at.saturating_sub(1)).copied(),
            _ => return,
        }
        cx.stop_propagation();
        cx.invalidate();
    }

    fn line_at(&self, y: f32) -> Option<usize> {
        let mut y = y - FIELD - 1.0 - PAD;
        (y >= 0.0).then(|| {
            self.lines.iter().position(|l| {
                y -= high(l);
                y < 0.0
            })
        })?
    }

    fn paint(&self, g: &mut Painter, b: Bounds<Pixels>) {
        let p = theme::palette();
        let plain = style::PLAIN_SIZE;
        let mut y = b.top() + px(PAD);
        for (i, l) in self.lines.iter().enumerate() {
            let r = style::snap(g, Bounds { origin: point(b.left(), y), size: size(b.size.width, px(high(l))) });
            y += px(high(l));
            let cy = r.center().y;
            let on = self.chosen == Some(i);
            let quiet = if on { style::c(p.list_selected_item_text) } else { marks::quiet(&p, p.document_background) };
            let ink = if on { quiet } else { style::c(p.document_text) };
            if on {
                style::fill_rect(g, r, style::c(style::selection_ground(&p, p.document_background, true)));
            }
            let (mark, name, when): (_, SharedString, _) = match l {
                Line::Gap => {
                    style::hline(g, r.left(), r.right(), cy, marks::ruled(&p, p.document_background));
                    continue;
                }
                Line::Nothing => {
                    let said = w("This isn’t a moment ahead.");
                    style::label_fit(g, r.left() + px(40.0), cy, style::Align::Left, said.clone(), plain, marks::plain(), quiet, r.size.width - px(54.0));
                    g.agent(agent::Node { role: "Label", name: Some(said), bounds: r, enabled: true, ..Default::default() });
                    continue;
                }
                Line::Typed(said, _) => (Mark::Clock, said.clone().into(), None),
                Line::Offer(name, z) => (Mark::Clock, name.clone(), Some(words::back_short(z.timestamp().as_millisecond(), &self.now))),
                Line::Times => (Mark::Settings, w("Times…"), None),
            };
            marks::mark(g, mark, point(r.left() + px(22.0), cy), quiet);
            let mut end = r.right() - px(14.0);
            if let Some(when) = &when {
                end = style::label(g, end, cy, style::Align::Right, when.clone(), plain, marks::plain(), quiet).left() - px(10.0);
            }
            let x = r.left() + px(40.0);
            style::label_fit(g, x, cy, style::Align::Left, name.clone(), plain, marks::plain(), ink, end - x);
            let value = when.map(SharedString::from);
            g.agent(agent::Node { role: "ListItem", name: Some(name), value, bounds: r, enabled: true, clickable: true, selected: Some(on), focused: on, ..Default::default() });
        }
    }
}

impl View for Panel {
    type Message = ();

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let p = theme::palette();
        let sign = canvas(|g, b| marks::mark(g, Mark::Clock, b.center(), style::secondary_text(&theme::palette()))).paint_key(1).w(px(marks::SIGN)).h(px(marks::SIGN)).flex_shrink_0();
        let field = div().flex_1().min_w_0().h(px(22.0)).child(&self.field);
        let head = div().w_full().h(px(FIELD)).flex_shrink_0().px(px(15.0)).flex().flex_row().items_center().gap(px(11.0)).child(sign).child(field);
        let line = canvas(|g, b| style::hline(g, b.left(), b.right(), b.top(), marks::ruled(&theme::palette(), theme::palette().document_background))).paint_key(2).w_full().h(px(1.0)).flex_shrink_0();
        let rows = olo_kit::view_canvas::<Panel>(|v, g, b| v.paint(g, b)).key_by::<Panel>(|v| style::key((format!("{:?}", v.lines), v.chosen))).flex_1().w_full();
        let edge = canvas(|g, b| style::frame_rect(g, style::snap(g, b), marks::line(&theme::palette()))).paint_key(3).absolute().inset_0();
        div()
            .size_full()
            .relative()
            .bg(style::c(p.document_background))
            .flex()
            .flex_col()
            .child(head)
            .child(line)
            .child(rows)
            .child(edge)
            .on_mouse_move(cx.listener(|v: &mut Panel, e: &MouseMoveEvent, cx| {
                let at = v.line_at(f32::from(e.position.y)).filter(|i| can_be_chosen(&v.lines[*i]));
                if at.is_some() && at != v.chosen {
                    v.chosen = at;
                    cx.invalidate();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v: &mut Panel, e: &MouseDownEvent, cx| {
                    let at = v.line_at(f32::from(e.position.y));
                    v.take(at, cx);
                }),
            )
            .capture_key_down(cx.listener(|v: &mut Panel, e: &KeyDownEvent, cx| v.key(e, cx)))
            .into_element()
    }
}

// ---- The times ----

/// The hours that the panel offers, as a small window.
struct Hours {
    times: Times,
}

/// Each time: its name, its word, and between which hours it can be.
const EACH: [(&str, &str, u16, u16); 4] = [("Morning", "morning", 5, 11), ("Afternoon", "afternoon", 12, 16), ("Evening", "evening", 17, 22), ("Weekend", "weekend", 6, 12)];

pub fn times() {
    forms::open(w("Times for Later"), 320.0, |_| Hours { times: Settings::shared().times });
}

fn said(minutes: u16) -> SharedString {
    let now = clock::now();
    now.with().hour((minutes / 60) as i8).minute((minutes % 60) as i8).build().map(|z| words::time(&z)).unwrap_or_default().into()
}

impl View for Hours {
    type Message = ();

    fn command(&mut self, command: &str, cx: &mut Cx<Self>) -> bool {
        let to = |word: &str| command.strip_prefix(word).and_then(|n| n.strip_prefix(':')).and_then(|n| n.parse::<u16>().ok()).filter(|n| *n < 24 * 60);
        if command == "close" {
            cx.close_window();
            return true;
        }
        let Some((word, at)) = EACH.iter().find_map(|e| Some((e.1, to(e.1)?))) else { return false };
        *self.times.of(word) = at;
        let mut s = Settings::shared();
        s.times = self.times;
        s.save();
        cx.invalidate();
        true
    }

    fn body(&mut self, cx: &mut Cx<Self>) -> Element {
        let names = EACH.iter().map(|e| style::text_width_app(&w(e.0), style::PLAIN_SIZE, &marks::plain())).fold(0.0, f32::max).ceil() + 24.0;
        let mut all = forms::form(cx);
        for (name, word, from, to) in EACH {
            let now = *self.times.of(word);
            let open = cx.listener(move |_: &mut Hours, e: &ClickEvent, cx| {
                let mut menu = Menu::new("");
                for n in from * 2..=to * 2 {
                    menu = menu.item(said(n * 30), format!("{word}:{}", n * 30)).checked(n * 30 == now);
                }
                let me = cx.view_ref();
                olo_kit::menu::context_menu(cx, menu, e.position(), move |c, cx| {
                    let c = c.to_owned();
                    me.update(cx, move |v: &mut Hours, cx| _ = v.command(&c, cx));
                });
            });
            let button = Button::new(said(now)).id(word).menu().agent_value(said(now)).on_click(open);
            all = all.child(div().w_full().flex().flex_row().items_center().child(div().w(px(names)).flex_shrink_0().child(StringView::new(w(name)))).child(button));
        }
        let note = StringView::new(w("For Snooze and Send Later, and for a day that you type without a time.")).small(true).dim(true).wrap(true);
        let done = Button::new(w("Close")).id("close").default(true).on_click(cx.listener(|_: &mut Hours, _: &ClickEvent, cx| cx.close_window()));
        all.child(note).child(div().mt(px(m::TIGHT)).flex().justify_end().child(done)).into_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_typed_comes_first() {
        let now: Zoned = "2027-01-13T14:05+01:00[Europe/Amsterdam]".parse().unwrap();
        let all = |typed: &str, named: Option<&Zoned>| -> Vec<String> {
            let say = |l: Line| match l {
                Line::Typed(said, _) => said,
                Line::Offer(name, z) => format!("{name} {}", z.strftime("%a %H:%M")),
                l => format!("{l:?}"),
            };
            lines(typed, named, &now, &Times::default(), |z, _| z.strftime("= %a %H:%M").to_string()).into_iter().map(say).collect()
        };
        assert_eq!(all("", None), ["This Evening Wed 18:00", "Tomorrow Morning Thu 08:00", "Tomorrow Afternoon Thu 13:00", "This Weekend Sat 09:00", "Monday Morning Mon 08:00", "Gap", "Times"]);
        assert_eq!(all("friday 9", None), ["= Fri 09:00"]);
        // (The same moment stands there once.)
        assert_eq!(all("tomorrow", None), ["= Thu 08:00", "Tomorrow Afternoon Thu 13:00"]);
        assert_eq!((all("even", None), all("soon", None)), (vec!["This Evening Wed 18:00".to_owned()], vec!["Nothing".to_owned()]));
        let day = "2027-01-14T08:00+01:00[Europe/Amsterdam]".parse().unwrap();
        assert_eq!(all("", Some(&day))[..3], ["The Day in the Mail Thu 08:00", "This Evening Wed 18:00", "Tomorrow Afternoon Thu 13:00"]);
    }
}
