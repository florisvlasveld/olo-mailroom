//! The window system that WebKit believes it runs on: one display with one
//! view, whose frames go to Mailroom. Written on WebKit's C interface: the
//! Rust crates above it have no clipboard and no EGL display.
use crate::tell;
use glib_sys::{GBytes, GError, GPtrArray, GType, gboolean, gpointer};
use gobject_sys::{
    GTypeInstance, GTypeQuery, g_object_get_data, g_object_new, g_object_ref, g_object_set_data, g_object_unref, g_type_check_instance_is_a, g_type_query, g_type_register_static_simple,
};
use mailroom_wire::{Frame, Plane, Told};
use rustix::fs::{MemfdFlags, SealFlags};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    ffi::{CStr, CString, c_char, c_int, c_uint, c_void},
    os::fd::{AsFd as _, AsRawFd as _, BorrowedFd, OwnedFd},
    ptr::null_mut,
    sync::OnceLock,
};
use wpe_platform_sys::*;

const XR24: u32 = u32::from_le_bytes(*b"XR24");
const AR24: u32 = u32::from_le_bytes(*b"AR24");

/// A frame that Mailroom has.
struct Out {
    view: *mut WPEView,
    /// WebKit's own memory, which it wants back. Null when it was copied.
    buffer: *mut WPEBuffer,
    shown: bool,
    copy: Option<Copy>,
}

/// Plain memory that a frame is copied to, when there is no GPU.
struct Copy {
    number: u64,
    file: OwnedFd,
    at: *mut c_void,
    size: usize,
}

impl Drop for Copy {
    fn drop(&mut self) {
        // SAFETY: this is our own mapping, and nothing points into it.
        unsafe { libc::munmap(self.at, self.size) };
    }
}

struct Gpu {
    device: *mut WPEDRMDevice,
    egl: gpointer,
    formats: *mut WPEBufferFormats,
}

/// So many frames of a page are looked at before the rest is believed. (One
/// of the page before it can still come after it.)
const FIRST: u32 = 3;

thread_local! {
    static GPU: Cell<Option<&'static Gpu>> = const { Cell::new(None) };
    static CLIPBOARD: Cell<*mut WPEClipboard> = const { Cell::new(null_mut()) };
    /// The ground of the page, once there is one.
    static GROUND: Cell<Option<[u8; 3]>> = const { Cell::new(None) };
    /// Whether the page that was asked for last is there, and how many good
    /// frames of it are still looked at.
    static COMING: Cell<(bool, u32)> = const { Cell::new((false, FIRST)) };
    static OUT: RefCell<BTreeMap<u64, Out>> = const { RefCell::new(BTreeMap::new()) };
    static SPARE: RefCell<Vec<Copy>> = const { RefCell::new(Vec::new()) };
    static NUMBER: Cell<u64> = const { Cell::new(0) };
}

fn next() -> u64 {
    NUMBER.set(NUMBER.get() + 1);
    NUMBER.get()
}

// ---- types

/// Makes a class of ours under one of WebKit's. Our classes add no fields:
/// there is one display and one view, so what they know is above.
fn class(parent: GType, name: &'static CStr, init: unsafe extern "C" fn(gpointer, gpointer)) -> GType {
    // SAFETY: the parent is registered, and the sizes are its own.
    unsafe {
        let mut q: GTypeQuery = std::mem::zeroed();
        g_type_query(parent, &mut q);
        g_type_register_static_simple(parent, name.as_ptr(), q.class_size, Some(init), q.instance_size, None, 0)
    }
}

macro_rules! ours {
    ($get:ident, $name:literal, $parent:ident, $init:ident) => {
        fn $get() -> GType {
            static TYPE: OnceLock<GType> = OnceLock::new();
            // SAFETY: only asks for a type.
            *TYPE.get_or_init(|| class(unsafe { $parent() }, $name, $init))
        }
    };
}
ours!(display_type, c"MailroomDisplay", wpe_display_get_type, display_init);
ours!(view_type, c"MailroomView", wpe_view_get_type, view_init);
ours!(toplevel_type, c"MailroomToplevel", wpe_toplevel_get_type, toplevel_init);
ours!(clipboard_type, c"MailroomClipboard", wpe_clipboard_get_type, clipboard_init);

// ---- the display

unsafe extern "C" fn display_init(class: gpointer, _: gpointer) {
    // SAFETY: GObject calls this once, with the class struct of our type.
    let class = unsafe { &mut *class.cast::<WPEDisplayClass>() };
    class.connect = Some(connect);
    class.create_view = Some(create_view);
    class.create_toplevel = Some(create_toplevel);
    class.get_clipboard = Some(get_clipboard);
    class.get_egl_display = Some(get_egl);
    class.get_drm_device = Some(get_device);
    class.get_preferred_buffer_formats = Some(get_formats);
}

unsafe extern "C" fn connect(_: *mut WPEDisplay, _: *mut *mut GError) -> gboolean {
    1
}

unsafe extern "C" fn create_view(display: *mut WPEDisplay) -> *mut WPEView {
    // SAFETY: a new object of our type, with a property that views have.
    unsafe { g_object_new(view_type(), c"display".as_ptr(), display, null_mut::<c_void>()).cast() }
}

unsafe extern "C" fn create_toplevel(display: *mut WPEDisplay, most: c_uint) -> *mut WPEToplevel {
    // SAFETY: as above.
    unsafe { g_object_new(toplevel_type(), c"display".as_ptr(), display, c"max-views".as_ptr(), most, null_mut::<c_void>()).cast() }
}

unsafe extern "C" fn get_clipboard(display: *mut WPEDisplay) -> *mut WPEClipboard {
    if CLIPBOARD.get().is_null() {
        // SAFETY: as above. The display lives as long as the program.
        CLIPBOARD.set(unsafe { g_object_new(clipboard_type(), c"display".as_ptr(), display, null_mut::<c_void>()).cast() });
    }
    CLIPBOARD.get()
}

unsafe extern "C" fn get_egl(_: *mut WPEDisplay, error: *mut *mut GError) -> gpointer {
    match GPU.get() {
        Some(gpu) => gpu.egl,
        None => {
            // SAFETY: `error` is null or a place for an error.
            unsafe { glib_sys::g_set_error_literal(error, wpe_display_error_quark(), WPE_DISPLAY_ERROR_NOT_SUPPORTED, c"no GPU".as_ptr()) };
            null_mut()
        }
    }
}

unsafe extern "C" fn get_device(_: *mut WPEDisplay) -> *mut WPEDRMDevice {
    GPU.get().map_or(null_mut(), |g| g.device)
}

unsafe extern "C" fn get_formats(_: *mut WPEDisplay) -> *mut WPEBufferFormats {
    GPU.get().map_or(null_mut(), |g| g.formats)
}

// What we use of EGL and GBM. WebKit links both.
#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetPlatformDisplay(platform: c_uint, display: *mut c_void, attributes: *const isize) -> gpointer;
    fn eglInitialize(display: gpointer, major: *mut c_int, minor: *mut c_int) -> c_uint;
}
#[link(name = "gbm")]
unsafe extern "C" {
    fn gbm_create_device(fd: c_int) -> *mut c_void;
}
const PLATFORM_GBM: c_uint = 0x31D7;

fn gpu(node: &str, modifiers: &[u64]) -> Option<Gpu> {
    let path = CString::new(node).ok()?;
    let file = rustix::fs::open(&*path, rustix::fs::OFlags::RDWR | rustix::fs::OFlags::CLOEXEC, rustix::fs::Mode::empty()).ok()?;
    // SAFETY: plain calls of EGL, GBM and WPE on objects made here. They and
    // the file live as long as the program.
    unsafe {
        let device = gbm_create_device(std::os::fd::IntoRawFd::into_raw_fd(file));
        if device.is_null() {
            return None;
        }
        let egl = eglGetPlatformDisplay(PLATFORM_GBM, device, std::ptr::null());
        if egl.is_null() || eglInitialize(egl, null_mut(), null_mut()) == 0 {
            return None;
        }
        let device = wpe_drm_device_new(std::ptr::null(), path.as_ptr());
        let builder = wpe_buffer_formats_builder_new(device);
        wpe_buffer_formats_builder_append_group(builder, device, WPE_BUFFER_FORMAT_USAGE_RENDERING);
        for fourcc in [XR24, AR24] {
            for modifier in modifiers {
                wpe_buffer_formats_builder_append_format(builder, fourcc, *modifier);
            }
        }
        Some(Gpu { device, egl, formats: wpe_buffer_formats_builder_end(builder) })
    }
}

/// The display. With a GPU that works the frames stay in its memory.
pub fn display(node: Option<&str>, modifiers: &[u64]) -> *mut WPEDisplay {
    if let Some(gpu) = node.filter(|_| !modifiers.is_empty()).and_then(|node| gpu(node, modifiers)) {
        GPU.set(Some(Box::leak(Box::new(gpu))));
    }
    // SAFETY: a new object of our type, connected before its first use.
    unsafe {
        let display = g_object_new(display_type(), null_mut::<c_char>()).cast();
        wpe_display_connect(display, null_mut());
        display
    }
}

// ---- the window

unsafe extern "C" fn toplevel_init(class: gpointer, _: gpointer) {
    // SAFETY: as for the display.
    unsafe { (*class.cast::<WPEToplevelClass>()).resize = Some(resize) };
}

unsafe extern "C" fn resize(_: *mut WPEToplevel, _: c_int, _: c_int) -> gboolean {
    0 // Mailroom says how large it is, a page never does.
}

// ---- the view

unsafe extern "C" fn view_init(class: gpointer, _: gpointer) {
    // SAFETY: as for the display.
    let class = unsafe { &mut *class.cast::<WPEViewClass>() };
    class.render_buffer = Some(render);
    class.set_cursor_from_name = Some(cursor);
    class.can_be_mapped = Some(can_be_mapped);
}

unsafe extern "C" fn can_be_mapped(_: *mut WPEView) -> gboolean {
    1
}

unsafe extern "C" fn cursor(_: *mut WPEView, name: *const c_char) {
    if !name.is_null() {
        // SAFETY: WebKit gives a string that ends.
        tell(&Told::Cursor { name: unsafe { CStr::from_ptr(name) }.to_string_lossy().into_owned() }, &[]);
    }
}

/// WebKit has drawn a frame. It draws the next one when we say that this one
/// was shown, so the desktop sets the pace.
unsafe extern "C" fn render(view: *mut WPEView, buffer: *mut WPEBuffer, damage: *const WPERectangle, n: c_uint, _: *mut *mut GError) -> gboolean {
    // SAFETY: WebKit gives live objects and `n` rectangles.
    unsafe {
        let (width, height) = (wpe_buffer_get_width(buffer), wpe_buffer_get_height(buffer));
        let rects = if n == 0 || damage.is_null() { &[][..] } else { std::slice::from_raw_parts(damage, n as usize) };
        let edge = |of: fn(&WPERectangle) -> i32| rects.iter().map(of);
        let [left, top] = [edge(|r| r.x).min().unwrap_or(0), edge(|r| r.y).min().unwrap_or(0)];
        let damage = [left, top, edge(|r| r.x + r.width).max().unwrap_or(0) - left, edge(|r| r.y + r.height).max().unwrap_or(0) - top];
        let number = next();
        if !is_painted(buffer) {
            // (WebKit goes on when it hears that a frame was shown, but not
            // from within this call.)
            hold(number, view, buffer, None);
            glib_sys::g_idle_add_full(glib_sys::G_PRIORITY_DEFAULT, Some(unseen), number as gpointer, None);
            return 1;
        }
        let is = |t: GType| g_type_check_instance_is_a(buffer.cast::<GTypeInstance>(), t) != 0;
        if is(wpe_buffer_dma_buf_get_type()) {
            let b = buffer.cast::<WPEBufferDMABuf>();
            let count = wpe_buffer_dma_buf_get_n_planes(b);
            let planes = (0..count).map(|i| Plane { offset: wpe_buffer_dma_buf_get_offset(b, i), stride: wpe_buffer_dma_buf_get_stride(b, i) }).collect();
            let files: Vec<_> = (0..count).map(|i| BorrowedFd::borrow_raw(wpe_buffer_dma_buf_get_fd(b, i))).collect();
            let mut id = g_object_get_data(buffer.cast(), c"mailroom".as_ptr()) as u64;
            if id == 0 {
                id = next();
                g_object_set_data(buffer.cast(), c"mailroom".as_ptr(), id as gpointer);
            }
            let frame = Frame {
                frame: number,
                buffer: id,
                width: width as u32,
                height: height as u32,
                fourcc: wpe_buffer_dma_buf_get_format(b),
                modifier: wpe_buffer_dma_buf_get_modifier(b),
                plain: false,
                planes,
                damage,
            };
            hold(number, view, buffer, None);
            tell(&Told::Frame(frame), &files);
        } else if is(wpe_buffer_shm_get_type()) {
            let b = buffer.cast::<WPEBufferSHM>();
            let stride = wpe_buffer_shm_get_stride(b);
            let mut size = 0;
            let from = glib_sys::g_bytes_get_data(wpe_buffer_shm_get_data(b), &mut size);
            let Some(copy) = copy(from, size.min(stride as usize * height as usize)) else { return 0 };
            let frame =
                Frame { frame: number, buffer: copy.number, width: width as u32, height: height as u32, fourcc: XR24, modifier: 0, plain: true, planes: vec![Plane { offset: 0, stride }], damage };
            tell(&Told::Frame(frame), &[copy.file.as_fd()]);
            hold(number, view, buffer, Some(copy));
        } else {
            return 0;
        }
    }
    1
}

unsafe extern "C" fn unseen(number: gpointer) -> gboolean {
    free(number as u64);
    0
}

/// A page begins to load, on this ground.
pub fn loading(ground: [u8; 3]) {
    GROUND.set(Some(ground));
    COMING.set((false, FIRST));
}

/// It is there, though perhaps not painted yet.
pub fn arrived() {
    COMING.set((true, FIRST));
}

/// Whether a frame has the page in it. While one loads, WebKit also draws
/// frames in which nothing was painted yet. They are black, or white in a
/// dark window, and it says that all of it was painted. But the corner of our
/// page always has the colour of its ground.
unsafe fn is_painted(buffer: *mut WPEBuffer) -> bool {
    let ((here, first), Some(ground)) = (COMING.get(), GROUND.get()) else { return false };
    if first == 0 {
        return true;
    }
    // SAFETY: a live buffer. Its pixels stay its own.
    let corner = unsafe {
        let mut size = 0;
        let pixels = wpe_buffer_import_to_pixels(buffer, null_mut());
        let at = if pixels.is_null() { null_mut() } else { glib_sys::g_bytes_get_data(pixels, &mut size).cast_mut().cast::<u8>() };
        (!at.is_null() && size >= 4).then(|| [*at.add(2), *at.add(1), *at])
    };
    // (Where nobody can look, a page that is there is believed.)
    let painted = corner.map_or(here, |c| c.iter().zip(ground).all(|(a, b)| a.abs_diff(b) < 4));
    if painted && here {
        COMING.set((true, first - 1));
    }
    painted
}

fn hold(number: u64, view: *mut WPEView, buffer: *mut WPEBuffer, copy: Option<Copy>) {
    // SAFETY: both are live objects. `free` lets them go.
    unsafe {
        g_object_ref(view.cast());
        g_object_ref(buffer.cast());
    }
    OUT.with_borrow_mut(|out| out.insert(number, Out { view, buffer, shown: false, copy }));
}

fn copy(from: *const c_void, size: usize) -> Option<Copy> {
    let mut spare = SPARE.take();
    spare.retain(|c| c.size == size);
    let copy = spare.pop().or_else(|| {
        let file = rustix::fs::memfd_create(c"mailroom frame", MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING).ok()?;
        rustix::fs::ftruncate(&file, size as u64).ok()?;
        rustix::fs::fcntl_add_seals(&file, SealFlags::SHRINK | SealFlags::GROW | SealFlags::SEAL).ok()?;
        // SAFETY: a new mapping of the whole of a file of our own.
        let at = unsafe { libc::mmap(null_mut(), size, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, file.as_raw_fd(), 0) };
        (at != libc::MAP_FAILED).then(|| Copy { number: next(), file, at, size })
    });
    SPARE.set(spare);
    let copy = copy?;
    // SAFETY: both are `size` bytes long, and nobody shows this copy now.
    unsafe { std::ptr::copy_nonoverlapping(from.cast::<u8>(), copy.at.cast(), size) };
    Some(copy)
}

/// The screen shows this frame.
pub fn shown(number: u64) {
    let found = OUT.with_borrow_mut(|out| out.get_mut(&number).and_then(|o| (!std::mem::replace(&mut o.shown, true)).then_some((o.view, o.buffer))));
    if let Some((view, buffer)) = found {
        // SAFETY: `hold` keeps both.
        unsafe { wpe_view_buffer_rendered(view, buffer) };
    }
}

/// The desktop is done with this frame, which may be before it was shown.
pub fn free(number: u64) {
    shown(number);
    let Some(out) = OUT.with_borrow_mut(|out| out.remove(&number)) else { return };
    // SAFETY: `hold` took both references.
    unsafe {
        wpe_view_buffer_released(out.view, out.buffer);
        g_object_unref(out.buffer.cast());
        g_object_unref(out.view.cast());
    }
    if let Some(copy) = out.copy {
        SPARE.with_borrow_mut(|spare| spare.push(copy));
    }
}

// ---- the clipboard

unsafe extern "C" fn clipboard_init(class: gpointer, _: gpointer) {
    // SAFETY: as for the display.
    unsafe { (*class.cast::<WPEClipboardClass>()).changed = Some(copied) };
}

/// A page put something on the clipboard: Mailroom puts it on the real one.
/// Nothing is ever read from there for a page.
unsafe extern "C" fn copied(_: *mut WPEClipboard, _: *mut GPtrArray, _: gboolean, content: *mut WPEClipboardContent) {
    if content.is_null() {
        return;
    }
    // SAFETY: live objects, and strings and bytes that they own.
    unsafe {
        let text = wpe_clipboard_content_get_text(content);
        let html: *mut GBytes = wpe_clipboard_content_get_bytes(content, c"text/html".as_ptr());
        let html = (!html.is_null()).then(|| {
            let mut size = 0;
            let at = glib_sys::g_bytes_get_data(html, &mut size).cast::<u8>();
            let bytes = if at.is_null() { &[][..] } else { std::slice::from_raw_parts(at, size) };
            String::from_utf8_lossy(bytes).trim_end_matches('\0').to_owned()
        });
        if !text.is_null() {
            tell(&Told::Copied { text: CStr::from_ptr(text).to_string_lossy().into_owned(), html }, &[]);
        }
    }
}
