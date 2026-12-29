//! The engine and its locks: one web view that shows one page of ours, with
//! a frame for each message.
//!
//! Four locks keep it from the internet, and each holds by itself: the room
//! has no network (`room`), a filter lets through our own two kinds of
//! address, a policy forbids the rest, and every navigation is refused.
use crate::{platform, room, stop, tell};
use gio_sys::{GAsyncResult, GInputStream, g_memory_input_stream_new_from_bytes};
use glib_sys::{GError, gboolean, gpointer};
use gobject_sys::{GCallback, g_object_new, g_object_ref, g_object_unref, g_signal_connect_data};
use mailroom_wire::{Ask, Heading, Link, Look, Paper, Part, People, Place, Pointer, Sheet, Thing, Title, Told, is_link};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeSet, HashMap, VecDeque},
    ffi::{CStr, CString, c_char, c_int, c_void},
    fmt::Write as _,
    ptr::{null, null_mut},
};
use wpe_jsc_sys::{JSCValue, jsc_value_to_string};
use wpe_platform_sys::*;
use wpe_webkit_sys::*;

/// Our script's world.
const WORLD: &CStr = c"mailroom";
const POLICY: &CStr = c"default-src 'none'; frame-src olo-mail:; img-src cid: olo-remote: data:; style-src 'unsafe-inline'; font-src data:; form-action 'none'; base-uri 'none'";
/// WebKit's filters know no “this or that”, so each kind of address has a
/// rule of its own.
const FILTER: &str = concat!(
    r#"[{"trigger":{"url-filter":".*"},"action":{"type":"block"}}"#,
    r#",{"trigger":{"url-filter":"^olo-mail:"},"action":{"type":"ignore-previous-rules"}}"#,
    r#",{"trigger":{"url-filter":"^olo-remote:"},"action":{"type":"ignore-previous-rules"}}"#,
    r#",{"trigger":{"url-filter":"^cid:"},"action":{"type":"ignore-previous-rules"}}"#,
    r#",{"trigger":{"url-filter":"^data:"},"action":{"type":"ignore-previous-rules"}}]"#
);

#[derive(Default)]
struct Page {
    number: u64,
    title: Title,
    parts: Vec<Part>,
    /// A word that makes a click on something of ours one that a mail can't
    /// make up.
    word: String,
    /// The address of each message, until it was given. It has a word in it
    /// that no mail can know, and it works once. So a mail with a frame can't
    /// show itself or another one in there.
    addresses: Vec<Option<String>>,
    /// Which load this is, and whether it has said something: then it is
    /// there, and a part of it can be put in another's place. Before that it
    /// still has to ask for the addresses it came with.
    load: u64,
    here: bool,
    /// What changed before that: the title, with how many stood together in
    /// it, and messages.
    late: (Option<usize>, BTreeSet<usize>),
    /// The file that is chosen, by what a click on it does.
    chosen: Option<String>,
}

/// A button of the mouse on the page. What it was pressed on has to be there
/// still when it is let go, or the click does nothing: a mail is marked read
/// just after it opens, for one. So what changes meanwhile waits.
#[derive(Clone, Copy, PartialEq)]
enum Press {
    None,
    Held,
    /// Let go, and the click may be on its way.
    Goes,
}

/// So long, in milliseconds, may a click be on its way.
const CLICK: u32 = 60;

thread_local! {
    static LOADS: Cell<u64> = const { Cell::new(0) };
    static VIEW: Cell<*mut WebKitWebView> = const { Cell::new(null_mut()) };
    static SETTINGS: Cell<*mut WebKitSettings> = const { Cell::new(null_mut()) };
    static LOOK: RefCell<Option<Look>> = const { RefCell::new(None) };
    static PAGE: RefCell<Page> = RefCell::default();
    static READY: Cell<bool> = const { Cell::new(false) };
    static PRESS: Cell<Press> = const { Cell::new(Press::None) };
    static SIZE: Cell<(u32, u32, f64)> = const { Cell::new((1, 1, 1.)) };
    static WANTS: RefCell<HashMap<u64, *mut WebKitURISchemeRequest>> = RefCell::default();
    static WANTED: Cell<u64> = const { Cell::new(0) };
    /// The page that shows is for paper, as soon as it is whole. Then: where
    /// the sheets begin that aren't taken yet.
    static PAPER: Cell<bool> = const { Cell::new(false) };
    static SHEETS: RefCell<VecDeque<(f64, f64)>> = const { RefCell::new(VecDeque::new()) };
}

fn wpe() -> *mut WPEView {
    // SAFETY: the web view lives as long as the program.
    unsafe { webkit_web_view_get_wpe_view(VIEW.get()) }
}

/// Text from WebKit, or none.
unsafe fn text(from: *const c_char) -> Option<String> {
    // SAFETY: the caller has it from WebKit: null, or a string that ends.
    (!from.is_null()).then(|| unsafe { CStr::from_ptr(from) }.to_string_lossy().into_owned())
}

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).unwrap_or_default()
}

unsafe fn on(object: gpointer, signal: &CStr, call: *const c_void) {
    // SAFETY: the caller pairs the signal with a function of its shape.
    unsafe {
        let call = std::mem::transmute::<*const c_void, GCallback>(call);
        g_signal_connect_data(object.cast(), signal.as_ptr(), call, null_mut(), None, 0);
    }
}

pub fn start(gpu: Option<&str>, modifiers: &[u64], look: Look, size: (u32, u32, f64)) {
    LOOK.set(Some(look));
    SIZE.set(size);
    let display = platform::display(gpu, modifiers);
    // SAFETY: WebKit's own calls, in the order its documentation gives. All
    // of these live as long as the program.
    unsafe {
        let context = webkit_web_context_new();
        webkit_web_context_set_cache_model(context, WEBKIT_CACHE_MODEL_DOCUMENT_VIEWER);
        webkit_web_context_register_uri_scheme(context, c"olo-mail".as_ptr(), Some(give_part), null_mut(), None);
        for scheme in [c"cid", c"olo-remote"] {
            webkit_web_context_register_uri_scheme(context, scheme.as_ptr(), Some(ask_picture), null_mut(), None);
        }
        let session = webkit_network_session_new_ephemeral();
        let nowhere = webkit_network_proxy_settings_new(c"http://127.0.0.1:9".as_ptr(), null());
        webkit_network_session_set_proxy_settings(session, WEBKIT_NETWORK_PROXY_MODE_CUSTOM, nowhere);

        let settings = webkit_settings_new();
        SETTINGS.set(settings);
        for off in [
            webkit_settings_set_enable_javascript as unsafe extern "C" fn(*mut WebKitSettings, gboolean),
            webkit_settings_set_enable_javascript_markup,
            webkit_settings_set_enable_media,
            webkit_settings_set_enable_mediasource,
            webkit_settings_set_enable_webaudio,
            webkit_settings_set_enable_webgl,
            webkit_settings_set_enable_html5_database,
            webkit_settings_set_enable_html5_local_storage,
            webkit_settings_set_enable_page_cache,
            webkit_settings_set_enable_smooth_scrolling,
            webkit_settings_set_enable_fullscreen,
        ] {
            off(settings, 0);
        }
        fonts(settings);

        let manager = webkit_user_content_manager_new();
        webkit_user_content_manager_register_script_message_handler(manager, WORLD.as_ptr(), WORLD.as_ptr());
        on(manager.cast(), c"script-message-received::mailroom", said as *const c_void);
        let script = c(include_str!("page.js"));
        webkit_user_content_manager_add_script(
            manager,
            webkit_user_script_new_for_world(script.as_ptr(), WEBKIT_USER_CONTENT_INJECT_ALL_FRAMES, WEBKIT_USER_SCRIPT_INJECT_AT_DOCUMENT_END, WORLD.as_ptr(), null(), null()),
        );

        let view: *mut WebKitWebView = g_object_new(
            webkit_web_view_get_type(),
            c"display".as_ptr(),
            display,
            c"web-context".as_ptr(),
            context,
            c"network-session".as_ptr(),
            session,
            c"settings".as_ptr(),
            settings,
            c"user-content-manager".as_ptr(),
            manager,
            c"default-content-security-policy".as_ptr(),
            POLICY.as_ptr(),
            null_mut::<c_void>(),
        )
        .cast();
        VIEW.set(view);
        on(view.cast(), c"decide-policy", decide as *const c_void);
        on(view.cast(), c"mouse-target-changed", over as *const c_void);
        on(view.cast(), c"context-menu", no_menu as *const c_void);
        on(view.cast(), c"load-changed", loaded as *const c_void);
        on(view.cast(), c"web-process-terminated", ended as *const c_void);
        let finder = webkit_web_view_get_find_controller(view);
        on(finder.cast(), c"counted-matches", counted as *const c_void);
        on(finder.cast(), c"found-text", found as *const c_void);

        let toplevel = wpe_display_create_toplevel(display, 1);
        wpe_view_set_toplevel(wpe(), toplevel);
        wpe_toplevel_state_changed(toplevel, WPE_TOPLEVEL_STATE_ACTIVE);
        resize(size);
        wpe_view_set_visible(wpe(), 1);
        wpe_view_map(wpe());

        let folder = c(&format!("{}/filter", std::env::var("XDG_RUNTIME_DIR").unwrap_or_default()));
        let store = webkit_user_content_filter_store_new(folder.as_ptr());
        let rules = glib_sys::g_bytes_new(FILTER.as_ptr().cast(), FILTER.len());
        webkit_user_content_filter_store_save(store, c"mail".as_ptr(), rules, null_mut(), Some(filtered), manager.cast());
    }
}

/// The filter was made, or not. Without it nothing is shown. With it an
/// empty page starts the process that draws, and `loaded` looks at its room.
unsafe extern "C" fn filtered(store: *mut gobject_sys::GObject, result: *mut GAsyncResult, manager: gpointer) {
    // SAFETY: the answer to `save` above, which gave the manager along.
    unsafe {
        let mut error: *mut GError = null_mut();
        let filter = webkit_user_content_filter_store_save_finish(store.cast(), result, &mut error);
        if filter.is_null() {
            stop(&format!("the filter wasn't made: {}", error.as_ref().and_then(|e| text(e.message)).unwrap_or_default()));
        }
        webkit_user_content_manager_add_filter(manager.cast(), filter);
        // (Never the mail, which may be waiting already.)
        webkit_web_view_load_html(VIEW.get(), c"<!doctype html>".as_ptr(), c"olo-mail://page/".as_ptr());
    }
}

unsafe extern "C" fn loaded(_: *mut WebKitWebView, event: WebKitLoadEvent, _: gpointer) {
    if event != WEBKIT_LOAD_FINISHED {
        return;
    }
    if !READY.get() {
        if let Err(why) = room::check() {
            stop(&why);
        }
        READY.set(true);
        // SAFETY: these only return numbers.
        let engine = unsafe { format!("WPE WebKit {}.{}.{}", webkit_get_major_version(), webkit_get_minor_version(), webkit_get_micro_version()) };
        tell(&Told::Ready { engine }, &[]);
        if PAGE.with_borrow(|p| p.number != 0) {
            load();
        }
        return;
    }
    if PAGE.with_borrow(|p| p.number != 0) {
        run("whole()");
    }
}

unsafe extern "C" fn ended(_: *mut WebKitWebView, reason: WebKitWebProcessTerminationReason, _: gpointer) {
    drop_wants();
    let why = match reason {
        WEBKIT_WEB_PROCESS_CRASHED => "it crashed",
        WEBKIT_WEB_PROCESS_EXCEEDED_MEMORY_LIMIT => "it took too much memory",
        _ => "it was ended",
    };
    if !READY.get() {
        stop(&format!("the process that draws didn't start: {why}"));
    }
    tell(&Told::Gone { why: why.into() }, &[]);
}

fn drop_wants() {
    for (_, request) in WANTS.take() {
        // SAFETY: `ask_picture` took this reference.
        unsafe { g_object_unref(request.cast()) };
    }
}

// ---- the page

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Nothing in it that ends a value.
fn safe(v: &str) -> String {
    v.replace([';', '{', '}', '<', '>', '\\'], "")
}

/// Colours and fonts as CSS.
fn style(look: &Look) -> String {
    let mut css = String::from(":root{");
    let [edge, upper, lower] = &look.button;
    for (name, value) in [
        ("ground", &look.ground),
        ("paper", &look.paper),
        ("ink", &look.ink),
        ("quiet", &look.quiet),
        ("line", &look.line),
        ("accent", &look.accent),
        ("edge", edge),
        ("upper", upper),
        ("lower", lower),
        ("font", &look.font),
    ] {
        let _ = write!(css, "--{name}:{};", safe(value));
    }
    let _ = write!(css, "--size:{}px;--space:{};color-scheme:{}}}", look.size, look.space, if look.dark { "dark" } else { "light" });
    css
}

/// The app writes this in place of an address it wasn't allowed to ask for.
const HELD: &str = "olo-held:";

/// What a message without colours of its own gets to look like the rest of
/// the desktop, and what makes a designed one dark when someone asks.
fn dress(part: &Part, look: &Look) -> String {
    let html = part.html.as_deref().unwrap_or_default();
    let mut css = if part.designed {
        // (Its paper is ours, and so are the letters that it says nothing of.)
        let ours = if look.bare { format!(":root{{font:{}px/1.45 {}}}body{{margin:0;overflow-wrap:anywhere}}", look.size, safe(&look.font)) } else { String::new() };
        let turned = "filter:invert(.93) hue-rotate(180deg)}img,video,[background]{filter:invert(1) hue-rotate(180deg)}";
        match (part.dark, look.bare) {
            (true, true) => format!("{ours}html{{{turned}"),
            (true, false) => format!("html{{background:#fff;{turned}"),
            (false, _) => ours,
        }
    } else {
        format!(
            ":root{{color-scheme:{};color:{};font:{}px/1.45 {}}}body{{margin:0;overflow-wrap:anywhere}}a:link,a:visited{{color:{}}}pre{{white-space:pre-wrap;font-family:{}}}img{{max-width:100%;height:auto}}blockquote[type=cite]{{margin:0;padding-left:11px;border-left:2px solid {};color:{}}}hr{{border:0;border-top:1px solid {}}}.mailroom_text{{white-space:pre-wrap}}",
            if look.dark { "dark" } else { "light" },
            safe(&look.ink),
            look.size,
            safe(&look.font),
            safe(&look.accent),
            safe(&look.mono),
            safe(&look.line),
            safe(&look.quiet),
            safe(&look.line),
        )
    };
    // The place of a picture that is held back.
    if html.contains(HELD) {
        css += &format!(
            "img[src^='{HELD}']{{outline:1px solid rgba(128,128,128,.35)!important;outline-offset:-1px;background:rgba(128,128,128,.08);color:#757575!important;font:{}px/1.5 {}!important;text-indent:.6em}}",
            look.size * 0.92,
            safe(&look.font)
        );
    }
    if css.is_empty() {
        return html.to_owned();
    }
    // Behind the doctype, or the mail is drawn by the old rules.
    let begin = html.trim_start();
    let end = if begin.get(..9).is_some_and(|b| b.eq_ignore_ascii_case("<!doctype")) { begin.find('>').map_or(0, |e| e + 1) } else { 0 };
    format!("{}<style>{css}</style>{}", &begin[..end], &begin[end..])
}

fn secret() -> String {
    let mut bytes = [0u8; 16];
    if rustix::rand::getrandom(&mut bytes, rustix::rand::GetRandomFlags::empty()) != Ok(bytes.len()) {
        stop("the computer gives no random numbers");
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

const TAG: &str = r#"<svg width="11" height="11" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linejoin="round"><path d="M3 3h8.500L21 12.500 12.500 21 3 11.500z"/><path d="M7.500 7.500h.01" stroke-linecap="round" stroke-width="3.200"/></svg>"#;

/// A PDF: a page with a red band across it, as Olo draws one, and what it is
/// in the band. Without the letters it looks like a printer.
const PDF: &str = r##"<svg width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.350" stroke-linejoin="round" stroke-linecap="round"><path d="M5.500 9V3.500C5.500 2.700 6.200 2 7 2h8.500l5 5v2M15.500 2v5h5M5.500 21v.500c0 .300.200.500.500.500h14c.300 0 .500-.200.500-.500V21"/><path d="M1 10h22v10H1z" fill="#d8322c" stroke="none"/><path d="M5 17.700v-5.400h2.300a1.700 1.700 0 0 1 0 3.400H5M10.600 12.300v5.400h1.200a2.700 2.700 0 0 0 0-5.400zM16.800 17.700v-5.400h3.200M16.800 15.100h2.600" stroke="#fff"/></svg>"##;

/// The sign of a kind of file.
fn sign(name: &str) -> String {
    if name == "pdf" {
        return PDF.into();
    }
    let path = match name {
        "image" => r#"<path d="M3 4h18v16H3z"/><path d="m3 16 5-5 5 5 3-3 5 5"/><path d="M15.500 8.500h.01" stroke-width="3"/>"#,
        "text" => r#"<path d="M5 3h10l4 4v14H5z"/><path d="M8 11h8M8 15h8M8 7h4"/>"#,
        "sheet" => r#"<path d="M4 4h16v16H4z"/><path d="M4 10h16M4 15h16M10 4v16"/>"#,
        "event" => r#"<path d="M4 6h16v14H4z"/><path d="M4 11h16M8 3v5M16 3v5"/>"#,
        "box" => r#"<path d="M4 8h16v12H4zM3 4h18v4H3z"/><path d="M10 12h4"/>"#,
        _ => r#"<path d="M5 3h10l4 4v14H5z"/><path d="M14 3v5h5"/>"#,
    };
    format!(r#"<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.800" stroke-linejoin="round" stroke-linecap="round">{path}</svg>"#)
}

/// A click on this becomes `Told::Acted`.
fn act(word: &str, what: &str, class: &str, name: &str) -> String {
    let what = escape(what);
    let name = if name.is_empty() { String::new() } else { format!(" data-name=\"{}\"", escape(name)) };
    format!("<a target=_blank class=\"{class}\" data-act=\"{what}\"{name} href=\"olo-mail://act/{word}/{what}\">")
}

const DOWN: &str = r#"<svg width="9" height="9" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"><path d="M4 8l8 8 8-8"/></svg>"#;

/// Everyone a message is from and to, each of them to click.
fn people(word: &str, all: &[People]) -> String {
    if all.is_empty() {
        return String::new();
    }
    let mut out = String::from("<div class=people>");
    for p in all {
        let _ = write!(out, "<span>{}</span><div>{}", escape(&p.word), escape(&p.said));
        for (i, w) in p.who.iter().enumerate() {
            let name = if w.name.is_empty() { String::new() } else { format!("{} ", escape(&w.name)) };
            let comma = if i + 1 < p.who.len() { ", " } else { "" };
            let _ = write!(out, "{}{name}<span class=quiet>{}</span></a>{comma}", act(word, &w.act, "who", format!("{} {}", w.name, w.address).trim()), escape(&w.address));
        }
        out += "</div>";
    }
    out + "</div>"
}

fn head(word: &str, h: &Heading, folded: bool) -> String {
    let ring = h.ring.as_ref().map(|r| format!(";box-shadow:0 0 0 1.5px var(--paper),0 0 0 {}px {}", if folded { 3 } else { 4 } as f64 - 0.5, escape(&safe(r)))).unwrap_or_default();
    let mut out = format!("<i style=\"background:{};color:{}{ring}\">{}</i><div>", escape(&safe(&h.colour)), escape(&safe(&h.letters)), escape(&h.initials));
    let star = if h.starred { " <span class=star>★</span>" } else { "" };
    let _ = if folded {
        write!(out, "<p><b>{}</b>{star} &nbsp;<span class=quiet>{}</span></p>", escape(&h.name), escape(&h.first))
    } else {
        let address = if h.address.is_empty() { String::new() } else { format!(" <span class=quiet>{}</span>", escape(&h.address)) };
        let of = |what: &str, class: &str, name: &str, shows: String| if what.is_empty() { shows } else { format!("{}{shows}</a>", act(word, what, class, name)) };
        let who = of(&h.who, "who", format!("{} {}", h.name, h.address).trim(), format!("<b>{}</b>{address}", escape(&h.name)));
        let to = of(&h.unfolds, if h.full { "to full" } else { "to" }, &h.to, format!("<span class=quiet>{}{}</span>", escape(&h.to), if h.unfolds.is_empty() { "" } else { DOWN }));
        write!(out, "<p>{who}{star}</p><p>{to}</p>{}", people(word, &h.people))
    };
    let _ = write!(out, "</div><time>{}</time>", escape(&h.when));
    out
}

fn title(page: &Page) -> String {
    let t = &page.title;
    let mut out = String::from("<div id=title>");
    if !t.subject.is_empty() {
        let _ = write!(out, "<h1>{}</h1>", escape(&t.subject));
    }
    for c in &t.chips {
        let _ = write!(
            out,
            "{}<span style=\"color:{};display:contents\">{TAG}</span>{}</a>",
            act(&page.word, &c.act, "chip", &c.name).replacen('>', &format!(" style=\"background:{}\">", escape(&safe(&c.ground))), 1),
            escape(&safe(&c.colour)),
            escape(&c.name)
        );
    }
    out + "</div>"
}

fn stack(page: &Page) -> String {
    match &page.title.earlier {
        Some((_, h)) => format!("<div class=stack id=stack>{}{}</a></div>", act(&page.word, "earlier", "head", &format!("{} {}", h.name, h.first)), head(&page.word, h, true)),
        None => "<div id=stack hidden></div>".into(),
    }
}

fn papers(word: &str, at: usize, all: &[Paper], chosen: Option<&str>, look: &Look) -> String {
    if all.is_empty() {
        return String::new();
    }
    let mut out = String::from("<div class=papers>");
    for (i, p) in all.iter().enumerate() {
        let what = format!("file:{at}:{i}");
        let class = format!("paper{}{}", if p.preview { " shot" } else { "" }, if chosen == Some(&*what) { " chosen" } else { "" });
        out += &act(word, &what, &class, &p.name);
        out += &if p.preview { format!("<img src=\"cid:olo-file-{at}-{i}\" alt=\"\">") } else { sign(&p.sign) };
        let _ = write!(out, "<span><b>{}</b><em>{}</em></span></a>", escape(&p.name), escape(&p.size));
    }
    if all.len() > 1 {
        let _ = write!(out, "{}{}</a>", act(word, &format!("save:{at}"), "button", ""), escape(&look.words.save_all));
    }
    out + "</div>"
}

/// A message, with a new address for its frame.
fn article(page: &mut Page, at: usize, look: &Look) -> String {
    let (word, part) = (&page.word, &page.parts[at]);
    let hidden = page.title.earlier.as_ref().is_some_and(|e| at < e.0);
    let class = |on: bool, name: &'static str| if on { name } else { "" };
    let mut out = format!(
        "<article id=part-{at} class=\"{} {} {} {}\"{}>",
        if part.designed { "designed" } else { "plain" },
        class(part.folded, "folded"),
        class(part.dark, "dark"),
        class(part.heading.as_ref().is_some_and(|h| h.unread), "unread"),
        if hidden { " hidden" } else { "" }
    );
    if let Some(h) = &part.heading {
        let what = format!("part:{at}");
        let _ = if part.folded {
            write!(out, "{}{}</a>", act(word, &what, "head", &format!("{}: {}", h.name, h.first)), head(word, h, true))
        } else {
            // (What folds it lies under what else can be clicked.)
            write!(out, "<div class=head>{}</a>{}</div>", act(word, &what, "over", &format!("{}, {}, {}", h.name, h.to, h.when)), head(word, h, false))
        };
    }
    if !part.folded && !hidden {
        if part.html.is_some() {
            let address = format!("olo-mail://page/{}/{at}/{}", page.number, secret());
            // (What was quoted stands above it already, but for the first.)
            let paper = match (look.print, at) {
                (false, _) => String::new(),
                (_, 0) => " data-whole".into(),
                _ => format!(" data-out=\"{}\"", escape(&look.words.left_out)),
            };
            let passed = part.passed.map(|p| format!(" data-passed={p}")).unwrap_or_default();
            // No scripts, forms or downloads. With `allow-popups` a click on a
            // link reaches `decide`, which refuses it and tells.
            let _ = write!(
                out,
                "<div class=mail><iframe sandbox=\"allow-same-origin allow-popups\" data-zoom=\"{}\" data-quoted=\"{}\" data-forwarded=\"{}\" data-to=\"{}\" data-subject=\"{}\"{passed}{paper} src=\"{address}\"></iframe></div>",
                if part.zoom > 0. { part.zoom } else { 1. },
                escape(&look.words.quoted),
                escape(&look.words.forwarded),
                escape(&look.words.to),
                escape(&part.subject)
            );
            page.addresses[at] = Some(address);
        }
        if let Some(n) = &part.note {
            let _ = write!(out, "<p class=note>{}</p>", escape(n));
        }
        out += &papers(word, at, &part.papers, page.chosen.as_deref(), look);
    }
    out + "</article>"
}

fn html(page: &mut Page, look: &Look) -> String {
    page.word = secret();
    page.addresses = vec![None; page.parts.len()];
    LOADS.set(LOADS.get() + 1);
    (page.load, page.here, page.late) = (LOADS.get(), false, Default::default());
    let mut out = format!(
        "<!doctype html><meta charset=utf-8><style>{}{}</style><body data-load={}{}>{}{}",
        style(look),
        include_str!("page.css"),
        page.load,
        match (look.print, look.bare) {
            (_, true) => " class=\"print bare\"",
            (true, _) => " class=print",
            _ => "",
        },
        title(page),
        stack(page)
    );
    for at in 0..page.parts.len() {
        out += &article(page, at, look);
    }
    out
}

/// Loads the page that is asked for. Nothing before the rooms were looked at.
fn load() {
    if !READY.get() {
        return;
    }
    drop_wants();
    platform::loading(LOOK.with_borrow(|l| l.as_ref().map(|l| rgb(&l.ground)).unwrap_or_default()));
    let html = with_look(html);
    // SAFETY: strings that live through the call.
    unsafe { webkit_web_view_load_html(VIEW.get(), c(&html).as_ptr(), c"olo-mail://page/".as_ptr()) };
}

/// The numbers of a colour as Mailroom writes them, `rgb(1 2 3)`.
fn rgb(css: &str) -> [u8; 3] {
    let mut all = css.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok());
    std::array::from_fn(|_| all.next().unwrap_or(0))
}

fn with_look(f: impl FnOnce(&mut Page, &Look) -> String) -> String {
    PAGE.with_borrow_mut(|page| LOOK.with_borrow(|look| look.as_ref().map(|look| f(page, look)))).unwrap_or_default()
}

/// Puts something else in the place of an element of our page.
fn put(id: &str, html: String) {
    if READY.get() {
        run(&format!("put({},{})", serde_json::Value::from(id), serde_json::Value::from(html)));
    }
}

/// Runs a line of our own in our own world.
fn run(script: &str) {
    // SAFETY: strings that live through the call, and no answer asked.
    unsafe { webkit_web_view_evaluate_javascript(VIEW.get(), c(script).as_ptr(), -1, WORLD.as_ptr(), null(), null_mut(), None, null_mut()) };
}

unsafe fn answer(request: *mut WebKitURISchemeRequest, bytes: Option<(&[u8], &str)>) {
    // SAFETY: the caller has a live request. WebKit takes what it needs.
    unsafe {
        let Some((bytes, kind)) = bytes else {
            let error = glib_sys::g_error_new_literal(glib_sys::g_quark_from_static_string(c"mailroom".as_ptr()), 0, c"left out".as_ptr());
            webkit_uri_scheme_request_finish_error(request, error);
            glib_sys::g_error_free(error);
            return;
        };
        let data = glib_sys::g_bytes_new(bytes.as_ptr().cast(), bytes.len());
        let stream: *mut GInputStream = g_memory_input_stream_new_from_bytes(data);
        webkit_uri_scheme_request_finish(request, stream, bytes.len() as i64, c(kind).as_ptr());
        g_object_unref(stream.cast());
        glib_sys::g_bytes_unref(data);
    }
}

/// A message of the page that shows now: `olo-mail://page/PAGE/PART/WORD`.
unsafe extern "C" fn give_part(request: *mut WebKitURISchemeRequest, _: gpointer) {
    // SAFETY: WebKit gives a live request.
    unsafe {
        let address = text(webkit_uri_scheme_request_get_uri(request)).unwrap_or_default();
        let html = PAGE.with_borrow_mut(|p| {
            let i = p.addresses.iter().position(|a| a.as_ref() == Some(&address))?;
            p.addresses[i] = None;
            LOOK.with_borrow(|look| Some(dress(&p.parts[i], look.as_ref()?)))
        });
        answer(request, html.as_deref().map(|h| (h.as_bytes(), "text/html; charset=utf-8")));
    }
}

unsafe extern "C" fn ask_picture(request: *mut WebKitURISchemeRequest, _: gpointer) {
    // SAFETY: WebKit gives a live request, which we keep until its answer.
    unsafe {
        let address = text(webkit_uri_scheme_request_get_uri(request)).unwrap_or_default();
        WANTED.set(WANTED.get() + 1);
        let want = WANTED.get();
        g_object_ref(request.cast());
        WANTS.with_borrow_mut(|w| w.insert(want, request));
        tell(&Told::Wants { page: PAGE.with_borrow(|p| p.number), want, address }, &[]);
    }
}

// ---- what WebKit says

#[derive(serde::Deserialize)]
struct Said {
    load: u64,
    laid: Option<Laid>,
    #[serde(default)]
    whole: bool,
    seek: Option<f64>,
    at: Option<f64>,
    words: Option<String>,
    sheets: Option<Vec<Sheet>>,
}

#[derive(serde::Deserialize)]
struct Laid {
    height: f64,
    parts: Vec<Place>,
    things: Vec<Thing>,
    links: Vec<Link>,
}

unsafe extern "C" fn said(_: *mut WebKitUserContentManager, value: *mut JSCValue, _: gpointer) {
    // SAFETY: a live value, and a string that is ours to free.
    let words = unsafe {
        let raw = jsc_value_to_string(value);
        let words = text(raw).unwrap_or_default();
        glib_sys::g_free(raw.cast());
        words
    };
    let (page, load, here) = PAGE.with_borrow(|p| (p.number, p.load, p.here));
    // (What the page before this one still had to say is of no use.)
    let Some(said) = serde_json::from_str::<Said>(&words).ok().filter(|s| page != 0 && s.load == load) else { return };
    if !here {
        arrived();
    }
    if let Some(laid) = said.laid {
        let links = laid.links.into_iter().filter_map(|l| leads(&l.to).map(|to| Link { to, ..l })).collect();
        tell(&Told::Laid { page, height: laid.height, parts: laid.parts, things: laid.things, links }, &[]);
    }
    if let Some(to) = said.at {
        tell(&Told::At { page, to }, &[]);
    }
    if let Some(to) = said.seek {
        tell(&Told::Seek { page, to }, &[]);
    }
    if let Some(words) = said.words {
        tell(&Told::Words { page, words }, &[]);
    }
    if let Some(sheets) = said.sheets {
        SHEETS.set(sheets.iter().map(|s| (s.top, s.high)).collect());
        tell(&Told::Sheets { sheets }, &[]);
        next_sheet();
    }
    if said.whole {
        if PAPER.take() {
            run("sheets()");
        }
        tell(&Told::Whole { page }, &[]);
    }
}

/// Goes to the next sheet and takes its picture. (Both are asked of the same
/// process, one after the other.)
fn next_sheet() {
    let Some((top, _)) = SHEETS.with_borrow(|s| s.front().copied()) else { return };
    run(&format!("go({top})"));
    // SAFETY: the view lives as long as the program.
    unsafe { webkit_web_view_get_snapshot(VIEW.get(), WEBKIT_SNAPSHOT_REGION_VISIBLE, WEBKIT_SNAPSHOT_OPTIONS_NONE, null_mut(), Some(taken), null_mut()) };
}

unsafe extern "C" fn taken(_: *mut gobject_sys::GObject, result: *mut GAsyncResult, _: gpointer) {
    let Some((_, high)) = SHEETS.with_borrow_mut(VecDeque::pop_front) else { return };
    // SAFETY: the answer to the snapshot that was asked for. The picture is
    // ours to let go, after its bytes were copied.
    let (file, width, height, stride) = unsafe {
        let image = webkit_web_view_get_snapshot_finish(VIEW.get(), result, null_mut());
        if image.is_null() {
            stop("no picture of the page could be made");
        }
        let (width, height, stride) = (webkit_image_get_width(image) as u32, webkit_image_get_height(image) as u32, webkit_image_get_stride(image));
        let height = height.min((high * SIZE.get().2).ceil() as u32);
        let bytes = webkit_image_as_bytes(image);
        let mut size = 0;
        let data = glib_sys::g_bytes_get_data(bytes, &raw mut size).cast::<u8>();
        let size = size.min(stride as usize * height as usize);
        let file = mailroom_wire::sealed(if data.is_null() { &[] } else { std::slice::from_raw_parts(data, size) });
        g_object_unref(image.cast());
        (file, width, height, stride)
    };
    match file {
        Ok(file) => tell(&Told::Sheet { width, height, stride }, &[std::os::fd::AsFd::as_fd(&file)]),
        Err(e) => stop(&format!("no memory for a sheet: {e}")),
    }
    next_sheet();
}

/// Only our own page and its messages load. A click on anything else is told
/// to Mailroom, and stays without effect here.
unsafe extern "C" fn decide(_: *mut WebKitWebView, decision: *mut WebKitPolicyDecision, kind: WebKitPolicyDecisionType, _: gpointer) -> gboolean {
    // SAFETY: WebKit gives a decision of the class that `kind` names.
    unsafe {
        if kind == WEBKIT_POLICY_DECISION_TYPE_RESPONSE {
            return 0;
        }
        let action = webkit_navigation_policy_decision_get_navigation_action(decision.cast());
        let address = text(webkit_uri_request_get_uri(webkit_navigation_action_get_request(action))).unwrap_or_default();
        let clicked = webkit_navigation_action_get_navigation_type(action) == WEBKIT_NAVIGATION_TYPE_LINK_CLICKED;
        if !clicked && kind == WEBKIT_POLICY_DECISION_TYPE_NAVIGATION_ACTION && ours(&address) {
            webkit_policy_decision_use(decision);
            return 1;
        }
        webkit_policy_decision_ignore(decision);
        if clicked {
            if let Some(what) = acted(&address) {
                tell(&Told::Acted { page: PAGE.with_borrow(|p| p.number), act: what }, &[]);
                released();
                return 1;
            }
            match place(&address) {
                Some((part, name)) => run(&format!("seek({part},{})", serde_json::Value::from(name))),
                None if is_link(&address) => tell(&Told::Clicked { link: address }, &[]),
                None => {}
            }
        }
        1
    }
}

/// What of ours was clicked, by the word that only our page has.
fn acted(address: &str) -> Option<String> {
    let rest = address.strip_prefix("olo-mail://act/")?;
    PAGE.with_borrow(|p| rest.strip_prefix(&p.word).filter(|_| !p.word.is_empty()).and_then(|r| r.strip_prefix('/')).map(plain))
}

fn plain(escaped: &str) -> String {
    // SAFETY: a string that lives through the call, and one that is ours.
    unsafe {
        let raw = glib_sys::g_uri_unescape_string(c(escaped).as_ptr(), null());
        let plain = text(raw);
        glib_sys::g_free(raw.cast());
        plain.unwrap_or_default()
    }
}

/// A place in a message of this page: which message, and the place's name.
fn place(address: &str) -> Option<(usize, String)> {
    let (part, name) = address.strip_prefix(&format!("olo-mail://page/{}/", PAGE.with_borrow(|p| p.number)))?.split_once('#')?;
    Some((part.split('/').next()?.parse().ok()?, plain(name)))
}

/// Where a link of a mail leads, when a click on it does something.
fn leads(address: &str) -> Option<String> {
    match place(address) {
        Some((_, name)) => Some(format!("#{name}")),
        None => is_link(address).then(|| address.to_owned()),
    }
}

fn ours(address: &str) -> bool {
    address == "olo-mail://page/" || PAGE.with_borrow(|p| p.addresses.iter().flatten().any(|a| a == address))
}

unsafe extern "C" fn over(_: *mut WebKitWebView, hit: *mut WebKitHitTestResult, _: u32, _: gpointer) {
    // SAFETY: a live result.
    let (link, words) =
        unsafe { if webkit_hit_test_result_context_is_link(hit) != 0 { (text(webkit_hit_test_result_get_link_uri(hit)), text(webkit_hit_test_result_get_link_label(hit))) } else { (None, None) } };
    let link = link.filter(|l| is_link(l));
    let words = words.filter(|_| link.is_some());
    tell(&Told::Over { link, words }, &[]);
}

unsafe extern "C" fn no_menu(_: *mut WebKitWebView, _: *mut c_void, _: *mut c_void, _: gpointer) -> gboolean {
    1
}

// ---- what Mailroom asks

unsafe fn fonts(settings: *mut WebKitSettings) {
    LOOK.with_borrow(|look| {
        let Some(look) = look else { return };
        // SAFETY: live settings, and strings that live through the calls.
        unsafe {
            webkit_settings_set_default_font_family(settings, c(&look.font).as_ptr());
            webkit_settings_set_monospace_font_family(settings, c(&look.mono).as_ptr());
        }
    });
}

fn resize((width, height, scale): (u32, u32, f64)) {
    // A view higher than this never draws again, not even when it shrinks.
    let most = (16384. / scale).floor().max(1.) as u32;
    let (width, height) = (width.clamp(1, most) as c_int, height.clamp(1, most) as c_int);
    // SAFETY: the view and its window live as long as the program.
    unsafe {
        let toplevel = wpe_view_get_toplevel(wpe());
        wpe_toplevel_scale_changed(toplevel, scale);
        wpe_toplevel_resized(toplevel, width, height);
        wpe_view_resized(wpe(), width, height);
    }
}

fn send(event: *mut WPEEvent) {
    // SAFETY: a new event, which is ours to let go.
    unsafe {
        wpe_view_event(wpe(), event);
        wpe_event_unref(event);
    }
}

fn now() -> u32 {
    // SAFETY: only reads the clock.
    (unsafe { glib_sys::g_get_monotonic_time() } / 1000) as u32
}

/// The page is there. What changed in the meantime is put in it.
fn arrived() {
    let (title, parts) = PAGE.with_borrow_mut(|p| {
        p.here = true;
        std::mem::take(&mut p.late)
    });
    platform::arrived();
    put_late(title, parts);
}

fn put_late(title: Option<usize>, parts: BTreeSet<usize>) {
    if let Some(earlier) = title {
        retitle(earlier);
    }
    for at in parts {
        renew(at);
    }
}

/// Nothing is pressed any more. What waited for that is put in the page.
fn released() {
    PRESS.set(Press::None);
    let late = PAGE.with_borrow_mut(|p| p.here.then(|| std::mem::take(&mut p.late)));
    if let Some((title, parts)) = late {
        put_late(title, parts);
    }
}

unsafe extern "C" fn click_went(_: gpointer) -> gboolean {
    if PRESS.get() == Press::Goes {
        released();
    }
    0
}

/// Whether a change can be put in the page now.
fn takes(p: &Page) -> bool {
    p.here && PRESS.get() == Press::None
}

/// Makes the title once more. `earlier`: how many messages stood together in
/// one line before.
fn retitle(earlier: usize) {
    let now = PAGE.with_borrow_mut(|p| {
        if !takes(p) {
            p.late.0.get_or_insert(earlier);
        }
        takes(p).then(|| p.title.earlier.as_ref().map_or(0, |e| e.0))
    });
    let Some(now) = now else { return };
    put("title", with_look(|p, _| title(p)));
    if (now, earlier) != (0, 0) {
        put("stack", with_look(|p, _| stack(p)));
    }
    if now != earlier {
        // Those that were in one line together stand by themselves.
        for at in 0..earlier.max(now) {
            renew(at);
        }
    }
}

/// Makes a message of the page that shows once more.
fn renew(at: usize) {
    let now = PAGE.with_borrow_mut(|p| {
        if !takes(p) {
            p.late.1.insert(at);
        }
        takes(p)
    });
    if !now {
        return;
    }
    put(&format!("part-{at}"), with_look(|p, look| if at < p.parts.len() { article(p, at, look) } else { String::new() }));
}

thread_local! {
    static FINDS: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn find(words: Option<String>, back: bool) {
    // SAFETY: the controller lives as long as the view, and the string
    // through the call.
    unsafe {
        let finder = webkit_web_view_get_find_controller(VIEW.get());
        let Some(words) = words.filter(|w| !w.is_empty()) else {
            FINDS.set(None);
            webkit_find_controller_search_finish(finder);
            return;
        };
        if FINDS.with_borrow(|f| f.as_ref() == Some(&words)) {
            if back { webkit_find_controller_search_previous(finder) } else { webkit_find_controller_search_next(finder) }
        } else {
            let how = WEBKIT_FIND_OPTIONS_CASE_INSENSITIVE | WEBKIT_FIND_OPTIONS_WRAP_AROUND;
            webkit_find_controller_count_matches(finder, c(&words).as_ptr(), how, 999);
            webkit_find_controller_search(finder, c(&words).as_ptr(), how, 999);
            FINDS.set(Some(words));
        }
    }
}

unsafe extern "C" fn counted(_: *mut WebKitFindController, count: u32, _: gpointer) {
    tell(&Told::Found { count: if count == u32::MAX { 999 } else { count } }, &[]);
}

unsafe extern "C" fn found(_: *mut WebKitFindController, _: u32, _: gpointer) {
    run("moved()");
}

pub fn ask(ask: Ask, files: Vec<std::os::fd::OwnedFd>) {
    match ask {
        Ask::Start { .. } => stop("it was started twice"),
        Ask::Show { page, title, parts } => {
            PAGE.set(Page { number: page, title, parts, ..Page::default() });
            load();
        }
        Ask::Title { page, title: new } => {
            let old = PAGE.with_borrow_mut(|p| (p.number == page).then(|| std::mem::replace(&mut p.title, new)));
            if let Some(old) = old {
                retitle(old.earlier.map_or(0, |e| e.0));
            }
        }
        Ask::Part { page, at, part } => {
            if PAGE.with_borrow_mut(|p| p.number == page && p.parts.get_mut(at).map(|p| *p = part).is_some()) {
                renew(at);
            }
        }
        Ask::Look { look } => {
            LOOK.set(Some(look));
            // SAFETY: the settings live as long as the program.
            unsafe { fonts(SETTINGS.get()) };
            load();
        }
        Ask::Size { width, height, scale } if scale.is_finite() && scale > 0. => {
            SIZE.set((width, height, scale));
            resize(SIZE.get());
        }
        Ask::Size { .. } => {}
        Ask::Scroll { to } if to.is_finite() => run(&format!("go({to})")),
        Ask::Scroll { .. } => {}
        Ask::Pan { part, to } if to.is_finite() => run(&format!("pan({part},{to})")),
        Ask::Pan { .. } => {}
        Ask::Find { words, back } => find(words, back),
        Ask::Pointer { what, x, y, button, count, held, shift, ctrl, alt } => {
            let mut modifiers = 0;
            for (on, bit) in [
                (shift, WPE_MODIFIER_KEYBOARD_SHIFT),
                (ctrl, WPE_MODIFIER_KEYBOARD_CONTROL),
                (alt, WPE_MODIFIER_KEYBOARD_ALT),
                (held & 1 != 0, WPE_MODIFIER_POINTER_BUTTON1),
                (held & 2 != 0, WPE_MODIFIER_POINTER_BUTTON2),
                (held & 4 != 0, WPE_MODIFIER_POINTER_BUTTON3),
            ] {
                if on {
                    modifiers |= bit;
                }
            }
            let mouse = WPE_INPUT_SOURCE_MOUSE;
            let selects = matches!(what, Pointer::Move) && held & 1 != 0;
            // SAFETY: new events for a live view.
            send(unsafe {
                match what {
                    Pointer::Down => wpe_event_pointer_button_new(WPE_EVENT_POINTER_DOWN, wpe(), mouse, now(), modifiers, button, x, y, count),
                    Pointer::Up => wpe_event_pointer_button_new(WPE_EVENT_POINTER_UP, wpe(), mouse, now(), modifiers, button, x, y, 0),
                    Pointer::Move => wpe_event_pointer_move_new(WPE_EVENT_POINTER_MOVE, wpe(), mouse, now(), modifiers, x, y, 0., 0.),
                    Pointer::Leave => wpe_event_pointer_move_new(WPE_EVENT_POINTER_LEAVE, wpe(), mouse, now(), modifiers, x, y, 0., 0.),
                }
            });
            if selects {
                run("moved()");
            }
            match what {
                Pointer::Down => PRESS.set(Press::Held),
                // (Or it was let go where nobody told.)
                _ if PRESS.get() == Press::Held && (what == Pointer::Up || held == 0) => {
                    PRESS.set(Press::Goes);
                    // SAFETY: a function of ours that needs nothing.
                    unsafe { glib_sys::g_timeout_add(CLICK, Some(click_went), null_mut()) };
                }
                _ => {}
            }
        }
        // SAFETY: a live view.
        Ask::Focus { on } => unsafe { if on { wpe_view_focus_in(wpe()) } else { wpe_view_focus_out(wpe()) } },
        Ask::Choose { act } => {
            run(&format!("choose({})", serde_json::Value::from(act.clone())));
            PAGE.with_borrow_mut(|p| p.chosen = act);
        }
        Ask::SelectAll | Ask::Copy => {
            let command = if ask == Ask::Copy { c"Copy" } else { c"SelectAll" };
            if ask == Ask::SelectAll {
                run("enter()");
            }
            // SAFETY: a live view and a fixed string.
            unsafe { webkit_web_view_execute_editing_command(VIEW.get(), command.as_ptr()) };
        }
        Ask::Words => run("words()"),
        Ask::Sheets => PAPER.set(true),
        Ask::Picture { want, kind } => {
            let Some(request) = WANTS.with_borrow_mut(|w| w.remove(&want)) else { return };
            let bytes = files.into_iter().next().and_then(|f| mailroom_wire::contents(f, 32 << 20).ok());
            // SAFETY: `ask_picture` kept the request for this.
            unsafe {
                answer(request, bytes.as_deref().zip(kind.as_deref()));
                g_object_unref(request.cast());
            }
        }
        Ask::Shown { frame } => platform::shown(frame),
        Ask::Free { frame } => platform::free(frame),
    }
}
