//! libmpv owns decoding and a child HWND; the WebView owns playback controls.
//!
//! The client API is serialized by one lock inside libmpv. mpv.net runs
//! `mpv_wait_event` on its own thread and subscribes with `mpv_observe_property`
//! instead of polling; `mpv_wakeup` is how another thread interrupts that wait
//! (see libmpv `client.h`). This module follows that split: the UI thread never
//! calls into libmpv. Commands are merged into `Pending` and applied on the
//! session thread. Property changes are pushed to the webview. Resizing stays
//! on the main thread because it is only `SetWindowPos` on the host HWND.
use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    ffi::{c_char, c_void, CStr, CString},
    path::{Path, PathBuf},
    ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tauri::{Emitter, Manager};
use windows_sys::Win32::{Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*};

use crate::video_drop::{self, DropGuard};

// RFC 3986 path component: unreserved + sub-delims (excluding '#' and '?') + ':' + '@' + '/'.
const PATH_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'$')
    .add(b'%')
    .add(b'&')
    .add(b'\'')
    .add(b'(')
    .add(b')')
    .add(b'*')
    .add(b'+')
    .add(b',')
    .add(b':')
    .add(b';')
    .add(b'<')
    .add(b'=')
    .add(b'>')
    .add(b'?')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}')
    .add(b'~')
    .remove(b'/')
    .remove(b':');

const STATUS_EVENT: &str = "native-video-status";
const STATUS_INTERVAL: Duration = Duration::from_millis(100);
const EVENT_NONE: i32 = 0;
const EVENT_SHUTDOWN: i32 = 1;
const EVENT_END_FILE: i32 = 7;
const EVENT_PROPERTY: i32 = 22;
const FORMAT_FLAG: i32 = 3;
const FORMAT_DOUBLE: i32 = 5;
const END_EOF: i32 = 0;
const END_ERROR: i32 = 4;

type Handle = *mut c_void;
#[repr(C)]
struct Event {
    id: i32,
    error: i32,
    userdata: u64,
    data: *mut c_void,
}
#[repr(C)]
struct EndFile {
    reason: i32,
    error: i32,
}
#[repr(C)]
struct PropChange {
    name: *const c_char,
    format: i32,
    data: *mut c_void,
}

struct Api {
    create: unsafe extern "C" fn() -> Handle,
    initialize: unsafe extern "C" fn(Handle) -> i32,
    destroy: unsafe extern "C" fn(Handle),
    option: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> i32,
    set: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> i32,
    command: unsafe extern "C" fn(Handle, *const *const c_char) -> i32,
    observe: unsafe extern "C" fn(Handle, u64, *const c_char, i32) -> i32,
    wait: unsafe extern "C" fn(Handle, f64) -> *const Event,
    wakeup: unsafe extern "C" fn(Handle),
    error: unsafe extern "C" fn(i32) -> *const c_char,
    _library: libloading::Library,
}
impl Api {
    unsafe fn load(path: &Path) -> Result<Self, String> {
        let library = libloading::Library::new(path).map_err(|e| format!("无法加载内置解码器：{e}"))?;
        macro_rules! symbol {
            ($name:literal) => {
                *library.get(concat!($name, "\0").as_bytes()).map_err(|e| e.to_string())?
            };
        }
        Ok(Self {
            create: symbol!("mpv_create"),
            initialize: symbol!("mpv_initialize"),
            destroy: symbol!("mpv_terminate_destroy"),
            option: symbol!("mpv_set_option_string"),
            set: symbol!("mpv_set_property_string"),
            command: symbol!("mpv_command"),
            observe: symbol!("mpv_observe_property"),
            wait: symbol!("mpv_wait_event"),
            wakeup: symbol!("mpv_wakeup"),
            error: symbol!("mpv_error_string"),
            _library: library,
        })
    }
    fn check(&self, code: i32) -> Result<(), String> {
        if code >= 0 {
            Ok(())
        } else {
            Err(unsafe { CStr::from_ptr((self.error)(code)) }.to_string_lossy().into_owned())
        }
    }
}

/// libmpv handle owned exclusively by the session thread.
struct Player {
    api: Api,
    handle: Handle,
}
impl Player {
    fn set(&self, name: &str, value: &str, option: bool) -> Result<(), String> {
        let name = CString::new(name).map_err(|e| e.to_string())?;
        let value = CString::new(value).map_err(|e| e.to_string())?;
        self.api.check(unsafe {
            (if option { self.api.option } else { self.api.set })(self.handle, name.as_ptr(), value.as_ptr())
        })
    }
    fn command(&self, args: &[&str]) -> Result<(), String> {
        let strings = args.iter().map(|s| CString::new(*s)).collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())?;
        let mut pointers: Vec<_> = strings.iter().map(|s| s.as_ptr()).collect();
        pointers.push(ptr::null());
        self.api.check(unsafe { (self.api.command)(self.handle, pointers.as_ptr()) })
    }
}

/// Latest control values. A scrub replaces the previous seek instead of queueing one command per move.
#[derive(Default)]
struct Pending {
    pause: Option<bool>,
    volume: Option<f64>,
    muted: Option<bool>,
    seek: Option<f64>,
}
impl Pending {
    fn is_idle(&self) -> bool {
        self.pause.is_none() && self.volume.is_none() && self.muted.is_none() && self.seek.is_none()
    }
}

fn merge_pending(slot: &mut Pending, pause: Option<bool>, volume: Option<f64>, muted: Option<bool>, seek: Option<f64>) {
    if let Some(value) = pause {
        slot.pause = Some(value);
    }
    if let Some(value) = volume {
        slot.volume = Some(value);
    }
    if let Some(value) = muted {
        slot.muted = Some(value);
    }
    if let Some(value) = seek {
        slot.seek = Some(value);
    }
}

struct Wake {
    wakeup: unsafe extern "C" fn(Handle),
    handle: usize,
}
unsafe impl Send for Wake {}

/// Shared with the webview. The session thread is the only one that calls libmpv;
/// other threads only flip `stop`, merge `pending`, and `mpv_wakeup`.
struct Session {
    id: String,
    hwnd: HWND,
    host_drop: Mutex<Option<DropGuard>>,
    mpv_drop: Mutex<Option<DropGuard>>,
    last_used: Mutex<Instant>,
    stop: AtomicBool,
    wake: Mutex<Option<Wake>>,
    pending: Mutex<Pending>,
    snapshot: Mutex<Snapshot>,
    child_drop_done: AtomicBool,
    child_drop_posted: AtomicBool,
}
unsafe impl Send for Session {}
unsafe impl Sync for Session {}

/// Hard cap on the number of libmpv instances kept alive at once. The WebView only
/// drives a single active session, but preview/overlay/orphan pipelines can pile up
/// before close() catches up. Exceeding the cap evicts the least-recently-used session.
const MAX_PLAYERS: usize = 4;

/// The mpv host HWND plus its OLE drop registration, marshalled between the
/// main thread and workers. Win32 requires `RevokeDragDrop` (registered on
/// the main STA) and `DestroyWindow` (creating thread) to run on the main
/// thread, so every drop of these handles is executed there via
/// `run_on_main_thread`; the plain-pointer types are only moved, never used
/// concurrently.
struct HostWindow {
    hwnd: HWND,
    host_drop: Option<DropGuard>,
}
unsafe impl Send for HostWindow {}

/// Create the mpv host child window and its OLE drop forwarder. MUST run on
/// the main (GUI/STA) thread: CreateWindowExW for a child of a main-thread
/// window and RegisterDragDrop are both main-thread work.
fn create_host_window(parent: HWND, app: &tauri::AppHandle) -> Result<HostWindow, String> {
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            class.as_ptr(),
            ptr::null(),
            WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_DISABLED,
            0,
            0,
            1,
            1,
            parent,
            ptr::null_mut(),
            GetModuleHandleW(ptr::null()),
            ptr::null(),
        )
    };
    if hwnd.is_null() {
        return Err("无法创建视频显示区域".into());
    }
    // wry only registered drop targets on the windows that existed at webview
    // creation, so drops over the video rectangle would die on this HWND.
    // Register our forwarder; failure is non-fatal (playback still works).
    let host_drop = match video_drop::register_drop_forwarder(windows::Win32::Foundation::HWND(hwnd as _), app.clone()) {
        Ok(guard) => Some(guard),
        Err(err) => {
            eprintln!("[native_video] register drop target on host window: {err}");
            None
        }
    };
    Ok(HostWindow { hwnd, host_drop })
}

/// OLE revocation + DestroyWindow payload. Win32 requires both on the main
/// thread (the STA that registered the drop targets / the HWND's creating
/// thread), so workers marshal this back via `run_on_main_thread`.
struct WindowCleanup {
    hwnd: HWND,
    host_drop: Option<DropGuard>,
    mpv_drop: Option<DropGuard>,
}
unsafe impl Send for WindowCleanup {}

/// Runs on the main thread: revoke the drop targets while the window is
/// still alive, then destroy it.
fn run_window_cleanup(cleanup: WindowCleanup) {
    let WindowCleanup { hwnd, host_drop, mpv_drop } = cleanup;
    drop(mpv_drop);
    drop(host_drop);
    unsafe { DestroyWindow(hwnd) };
}

fn post_cleanup(app: &tauri::AppHandle, cleanup: WindowCleanup) {
    let app = app.clone();
    let _ = app.run_on_main_thread(move || run_window_cleanup(cleanup));
}

fn wake(session: &Session) {
    let Ok(guard) = session.wake.lock() else { return };
    if let Some(wake) = &*guard {
        unsafe { (wake.wakeup)(wake.handle as Handle) };
    }
}

fn request_stop(app: &tauri::AppHandle, session: &Session) {
    session.stop.store(true, Ordering::SeqCst);
    let hwnd = session.hwnd as usize;
    let _ = app.run_on_main_thread(move || unsafe {
        ShowWindow(hwnd as HWND, SW_HIDE);
    });
    wake(session);
}

/// Register the drop forwarder on mpv's render child window. mpv creates that
/// window asynchronously during the first loadfile, so this is retried until
/// the child exists. MUST run on the main thread.
fn register_mpv_child_drop(session: &Session, app: &tauri::AppHandle) {
    if session.stop.load(Ordering::SeqCst) || session.child_drop_done.load(Ordering::SeqCst) {
        return;
    }
    let mut found: Option<HWND> = None;
    unsafe extern "system" fn take_first(hwnd: HWND, lparam: LPARAM) -> windows_sys::core::BOOL {
        let slot = &mut *(lparam as *mut Option<HWND>);
        if slot.is_none() {
            *slot = Some(hwnd);
        }
        0 // FALSE: stop enumerating after the first child
    }
    unsafe {
        EnumChildWindows(session.hwnd, Some(take_first), &mut found as *mut _ as LPARAM);
    }
    let Some(child) = found else { return };
    if session.stop.load(Ordering::SeqCst) {
        return;
    }
    match video_drop::register_drop_forwarder(windows::Win32::Foundation::HWND(child as _), app.clone()) {
        Ok(guard) => {
            let mut slot = session.mpv_drop.lock().unwrap_or_else(|err| err.into_inner());
            if session.stop.load(Ordering::SeqCst) {
                drop(slot);
                drop(guard);
                return;
            }
            *slot = Some(guard);
            session.child_drop_done.store(true, Ordering::SeqCst);
        }
        Err(err) => eprintln!("[native_video] register drop target on mpv child: {err}"),
    }
}

fn poke_child_drop(app: &tauri::AppHandle, session: &Arc<Session>) {
    if session.child_drop_done.load(Ordering::SeqCst) || session.stop.load(Ordering::SeqCst) {
        return;
    }
    if session.child_drop_posted.swap(true, Ordering::SeqCst) {
        return;
    }
    let posted = Arc::clone(session);
    let session = Arc::clone(session);
    let hook = app.clone();
    if app
        .run_on_main_thread(move || {
            register_mpv_child_drop(&session, &hook);
            session.child_drop_posted.store(false, Ordering::SeqCst);
        })
        .is_err()
    {
        posted.child_drop_posted.store(false, Ordering::SeqCst);
    }
}

#[derive(Default)]
pub struct NativeVideo {
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    // Only worker threads take this lock; never hold sessions while creating a WebView.
    overlay_init: Mutex<()>,
}
#[derive(Clone, Deserialize)]
pub struct Bounds {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) visible: bool,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    time: f64,
    duration: f64,
    paused: bool,
    volume: f64,
    muted: bool,
    width: f64,
    height: f64,
    video_width: f64,
    video_height: f64,
    ended: bool,
    error: Option<String>,
    revision: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusPush {
    session: String,
    #[serde(flatten)]
    snap: Snapshot,
}

fn initial_snapshot(volume: f64, muted: bool) -> Snapshot {
    Snapshot {
        time: 0.0,
        duration: 0.0,
        paused: true,
        volume,
        muted,
        width: 0.0,
        height: 0.0,
        video_width: 0.0,
        video_height: 0.0,
        ended: false,
        error: None,
        revision: 0,
    }
}

struct Playback {
    snap: Snapshot,
    dirty: bool,
    urgent: bool,
}

fn validate_bounds(bounds: &Bounds) -> Result<(), String> {
    if ![bounds.x, bounds.y, bounds.width, bounds.height].iter().all(|v| v.is_finite() && v.abs() <= 100_000.0) {
        return Err("无效的视频区域".into());
    }
    Ok(())
}

fn apply_bounds(hwnd: HWND, bounds: &Bounds) -> Result<(), String> {
    validate_bounds(bounds)?;
    unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOP,
            bounds.x.round() as i32,
            bounds.y.round() as i32,
            bounds.width.max(1.0).round() as i32,
            bounds.height.max(1.0).round() as i32,
            SWP_NOACTIVATE | if bounds.visible && bounds.width > 0.0 && bounds.height > 0.0 { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW },
        );
    }
    Ok(())
}

/// Time updates are coalesced to the old poll interval. Pause, duration, size,
/// end-of-file, and errors flush immediately so the controls don't lag a gesture.
fn due_for_emit(dirty: bool, urgent: bool, since: Option<Duration>) -> bool {
    if !dirty {
        return false;
    }
    urgent || since.map(|elapsed| elapsed >= STATUS_INTERVAL).unwrap_or(true)
}

fn read_f64(data: *mut c_void, format: i32) -> Option<f64> {
    if format != FORMAT_DOUBLE || data.is_null() {
        return None;
    }
    let value = unsafe { *(data as *const f64) };
    if value.is_finite() { Some(value) } else { None }
}

fn read_flag(data: *mut c_void, format: i32) -> Option<bool> {
    if format != FORMAT_FLAG || data.is_null() {
        return None;
    }
    Some(unsafe { *(data as *const i32) } != 0)
}

fn assign_f64(slot: &mut f64, value: f64) -> bool {
    if *slot == value {
        return false;
    }
    *slot = value;
    true
}

/// Screen rectangle of the active video's mpv host window, if any session
/// exists. The overlay window aligns itself to this rect — it is a top-level
/// window, so screen coordinates need no client-area conversion.
pub(crate) fn active_video_screen_rect(app: &tauri::AppHandle) -> Option<(i32, i32, i32, i32)> {
    let state = app.try_state::<NativeVideo>()?;
    let hwnd = {
        let guard = state.sessions.lock().ok()?;
        guard.values().next()?.hwnd
    };
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
        return None;
    }
    Some((rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top))
}

trait Evictable {
    fn last_used(&self) -> Instant;
}
impl Evictable for Arc<Session> {
    fn last_used(&self) -> Instant {
        self.last_used.lock().map(|guard| *guard).unwrap_or_else(|_| Instant::now())
    }
}

fn evict_lru_by<K, V: Evictable>(map: &mut HashMap<K, V>, mut release: impl FnMut(V))
where
    K: std::hash::Hash + Eq + Clone,
{
    if map.len() <= MAX_PLAYERS {
        return;
    }
    let victim = map.iter().min_by_key(|(_, value)| value.last_used()).map(|(key, _)| key.clone());
    if let Some(key) = victim {
        if let Some(value) = map.remove(&key) {
            release(value);
        }
    }
}

/// Turn a Windows path into a percent-encoded `file://` URL for libmpv.
///
/// mpv parses the loadfile argument as a URL. The literal sequence `#` would be
/// treated as a fragment delimiter and the rest of the path discarded, so
/// filenames containing `#` (e.g. downloaded clips from Douyin) silently fail
/// to open. Wrap the path in `file://`, normalize backslashes to forward
/// slashes, and percent-encode everything outside the URL-safe set.
fn path_to_mpv_url(path: &str) -> String {
    let normalized = path.replace('\\', "/");
    format!("file:///{}", utf8_percent_encode(&normalized, PATH_SET))
}

fn observe_playback(player: &Player) -> Result<(), String> {
    for (name, format) in [
        ("time-pos", FORMAT_DOUBLE),
        ("duration", FORMAT_DOUBLE),
        ("pause", FORMAT_FLAG),
        ("volume", FORMAT_DOUBLE),
        ("mute", FORMAT_FLAG),
        ("dwidth", FORMAT_DOUBLE),
        ("dheight", FORMAT_DOUBLE),
        ("width", FORMAT_DOUBLE),
        ("height", FORMAT_DOUBLE),
        ("eof-reached", FORMAT_FLAG),
    ] {
        let name = CString::new(name).map_err(|err| err.to_string())?;
        player.api.check(unsafe { (player.api.observe)(player.handle, 0, name.as_ptr(), format) })?;
    }
    Ok(())
}

fn note_property(playback: &mut Playback, name: &str, format: i32, data: *mut c_void) {
    if playback.snap.error.is_some() {
        return;
    }
    let mut urgent = false;
    let changed = match name {
        "time-pos" => read_f64(data, format).map(|value| assign_f64(&mut playback.snap.time, value)).unwrap_or(false),
        "duration" => {
            urgent = true;
            read_f64(data, format).map(|value| assign_f64(&mut playback.snap.duration, value)).unwrap_or(false)
        }
        "pause" => {
            urgent = true;
            read_flag(data, format)
                .map(|value| {
                    if playback.snap.paused == value {
                        false
                    } else {
                        playback.snap.paused = value;
                        true
                    }
                })
                .unwrap_or(false)
        }
        "volume" => read_f64(data, format).map(|value| assign_f64(&mut playback.snap.volume, value / 100.0)).unwrap_or(false),
        "mute" => read_flag(data, format)
            .map(|value| {
                if playback.snap.muted == value {
                    false
                } else {
                    playback.snap.muted = value;
                    true
                }
            })
            .unwrap_or(false),
        "dwidth" => {
            urgent = true;
            read_f64(data, format).map(|value| assign_f64(&mut playback.snap.width, value)).unwrap_or(false)
        }
        "dheight" => {
            urgent = true;
            read_f64(data, format).map(|value| assign_f64(&mut playback.snap.height, value)).unwrap_or(false)
        }
        "width" => {
            urgent = true;
            read_f64(data, format).map(|value| assign_f64(&mut playback.snap.video_width, value)).unwrap_or(false)
        }
        "height" => {
            urgent = true;
            read_f64(data, format).map(|value| assign_f64(&mut playback.snap.video_height, value)).unwrap_or(false)
        }
        "eof-reached" => {
            urgent = true;
            read_flag(data, format)
                .map(|value| {
                    if playback.snap.ended == value {
                        false
                    } else {
                        playback.snap.ended = value;
                        true
                    }
                })
                .unwrap_or(false)
        }
        _ => false,
    };
    if changed {
        playback.dirty = true;
        playback.urgent |= urgent;
    }
}

fn apply_pending(player: &Player, session: &Session, playback: &mut Playback) {
    let pending = {
        let Ok(mut guard) = session.pending.lock() else { return };
        if guard.is_idle() {
            return;
        }
        std::mem::take(&mut *guard)
    };
    if let Some(value) = pending.volume {
        if let Err(err) = player.set("volume", &(value * 100.0).to_string(), false) {
            eprintln!("[native_video] volume: {err}");
        }
    }
    if let Some(value) = pending.muted {
        if let Err(err) = player.set("mute", if value { "yes" } else { "no" }, false) {
            eprintln!("[native_video] mute: {err}");
        }
    }
    if let Some(value) = pending.pause {
        if let Err(err) = player.set("pause", if value { "yes" } else { "no" }, false) {
            eprintln!("[native_video] pause: {err}");
        }
    }
    if let Some(value) = pending.seek {
        if playback.snap.ended {
            playback.snap.ended = false;
            playback.dirty = true;
            playback.urgent = true;
        }
        if let Err(err) = player.command(&["seek", &value.to_string(), "absolute+exact"]) {
            eprintln!("[native_video] seek: {err}");
        }
    }
}

fn dispatch(player: &Player, playback: &mut Playback, event: &Event) -> bool {
    if event.id == EVENT_SHUTDOWN {
        return true;
    }
    if event.id == EVENT_END_FILE && !event.data.is_null() {
        let end = unsafe { &*(event.data as *const EndFile) };
        let reason = end.reason;
        let code = end.error;
        if reason == END_EOF && !playback.snap.ended {
            playback.snap.ended = true;
            playback.dirty = true;
            playback.urgent = true;
        }
        if reason == END_ERROR && playback.snap.error.is_none() {
            let message = player.api.check(code).err().unwrap_or_else(|| "未知错误".into());
            playback.snap.error = Some(format!("视频解码失败：{message}"));
            playback.dirty = true;
            playback.urgent = true;
        }
    }
    if event.id != EVENT_PROPERTY || event.data.is_null() {
        return false;
    }
    let prop = unsafe { &*(event.data as *const PropChange) };
    if prop.name.is_null() {
        return false;
    }
    let name = unsafe { CStr::from_ptr(prop.name) }.to_string_lossy().into_owned();
    note_property(playback, &name, prop.format, prop.data);
    false
}

fn flush_emit(app: &tauri::AppHandle, session: &Session, playback: &mut Playback, last_emit: &mut Option<Instant>) {
    let since = last_emit.map(|instant| instant.elapsed());
    if !due_for_emit(playback.dirty, playback.urgent, since) {
        return;
    }
    playback.dirty = false;
    playback.urgent = false;
    playback.snap.revision = playback.snap.revision.saturating_add(1);
    *last_emit = Some(Instant::now());
    if let Ok(mut slot) = session.snapshot.lock() {
        *slot = playback.snap.clone();
    }
    if let Ok(mut used) = session.last_used.lock() {
        *used = Instant::now();
    }
    let _ = app.emit(
        STATUS_EVENT,
        StatusPush { session: session.id.clone(), snap: playback.snap.clone() },
    );
}

fn shutdown_player(app: &tauri::AppHandle, player: Player, session: &Session) {
    if let Ok(mut wake) = session.wake.lock() {
        wake.take();
    }
    unsafe { (player.api.destroy)(player.handle) };
    let cleanup = WindowCleanup {
        hwnd: session.hwnd,
        host_drop: session.host_drop.lock().unwrap_or_else(|err| err.into_inner()).take(),
        mpv_drop: session.mpv_drop.lock().unwrap_or_else(|err| err.into_inner()).take(),
    };
    post_cleanup(app, cleanup);
}

/// Initialize libmpv against an already positioned host window. Runs on the
/// session thread. The window's event loop keeps pumping meanwhile.
fn init_player(library: &Path, hwnd: HWND, path: &str, volume: f64, muted: bool) -> Result<Player, String> {
    let api = unsafe { Api::load(library)? };
    let handle = unsafe { (api.create)() };
    if handle.is_null() {
        return Err("无法创建解码器".into());
    }
    let player = Player { api, handle };
    let init = (|| -> Result<(), String> {
        for (name, value) in [
            ("config", "no"),
            ("terminal", "no"),
            ("input-default-bindings", "no"),
            ("input-vo-keyboard", "no"),
            ("input-cursor", "no"),
            ("osc", "no"),
            ("osd-level", "0"),
            ("idle", "yes"),
            ("keep-open", "yes"),
            ("hwdec", "auto-safe"),
            ("vo", "gpu"),
            ("gpu-api", "d3d11"),
        ] {
            player.set(name, value, true)?;
        }
        player.set("wid", &(hwnd as usize as u32).to_string(), true)?;
        player.set("volume", &(volume * 100.0).to_string(), true)?;
        player.set("mute", if muted { "yes" } else { "no" }, true)?;
        player.api.check(unsafe { (player.api.initialize)(handle) })?;
        observe_playback(&player)?;
        player.command(&["loadfile", &path_to_mpv_url(path)])?;
        Ok(())
    })();
    if let Err(err) = init {
        unsafe { (player.api.destroy)(player.handle) };
        return Err(err);
    }
    Ok(player)
}

struct Boot {
    app: tauri::AppHandle,
    host: HostWindow,
    library: PathBuf,
    path: String,
    volume: f64,
    muted: bool,
    session: String,
    ready: mpsc::Sender<Result<(), String>>,
}

fn session_main(boot: Boot) {
    let Boot { app, host, library, path, volume, muted, session: session_id, ready } = boot;
    let HostWindow { hwnd, host_drop } = host;
    let player = match init_player(&library, hwnd, &path, volume, muted) {
        Ok(player) => player,
        Err(err) => {
            let _ = ready.send(Err(err));
            post_cleanup(&app, WindowCleanup { hwnd, host_drop, mpv_drop: None });
            return;
        }
    };
    let session = Arc::new(Session {
        id: session_id.clone(),
        hwnd,
        host_drop: Mutex::new(host_drop),
        mpv_drop: Mutex::new(None),
        last_used: Mutex::new(Instant::now()),
        stop: AtomicBool::new(false),
        wake: Mutex::new(None),
        pending: Mutex::new(Pending::default()),
        snapshot: Mutex::new(initial_snapshot(volume, muted)),
        child_drop_done: AtomicBool::new(false),
        child_drop_posted: AtomicBool::new(false),
    });
    match app.state::<NativeVideo>().sessions.lock() {
        Ok(mut map) => {
            if let Some(previous) = map.insert(session_id.clone(), Arc::clone(&session)) {
                request_stop(&app, &previous);
            }
            let evict_app = app.clone();
            evict_lru_by(&mut map, move |victim| request_stop(&evict_app, &victim));
        }
        Err(err) => {
            let _ = ready.send(Err(err.to_string()));
            shutdown_player(&app, player, &session);
            return;
        }
    }
    if let Ok(mut wake) = session.wake.lock() {
        *wake = Some(Wake { wakeup: player.api.wakeup, handle: player.handle as usize });
    }
    if ready.send(Ok(())).is_err() {
        if let Ok(mut map) = app.state::<NativeVideo>().sessions.lock() {
            if map.get(&session_id).is_some_and(|current| Arc::ptr_eq(current, &session)) {
                map.remove(&session_id);
            }
        }
        shutdown_player(&app, player, &session);
        return;
    }
    run_loop(&app, &player, &session);
    if let Ok(mut map) = app.state::<NativeVideo>().sessions.lock() {
        if map.get(&session_id).is_some_and(|current| Arc::ptr_eq(current, &session)) {
            map.remove(&session_id);
        }
    }
    shutdown_player(&app, player, &session);
}

fn run_loop(app: &tauri::AppHandle, player: &Player, session: &Arc<Session>) {
    let mut playback = Playback {
        snap: session.snapshot.lock().map(|guard| guard.clone()).unwrap_or_else(|_| initial_snapshot(1.0, false)),
        dirty: false,
        urgent: false,
    };
    let mut last_emit = None;
    loop {
        if session.stop.load(Ordering::SeqCst) {
            break;
        }
        apply_pending(player, session, &mut playback);
        if session.stop.load(Ordering::SeqCst) {
            break;
        }
        let first = unsafe { &*(player.api.wait)(player.handle, 0.1) };
        let mut shutdown = dispatch(player, &mut playback, first);
        if !shutdown && first.id != EVENT_NONE {
            for _ in 0..64 {
                if session.stop.load(Ordering::SeqCst) {
                    shutdown = true;
                    break;
                }
                let event = unsafe { &*(player.api.wait)(player.handle, 0.0) };
                if event.id == EVENT_NONE {
                    break;
                }
                shutdown = dispatch(player, &mut playback, event);
                if shutdown {
                    break;
                }
            }
        }
        poke_child_drop(app, session);
        flush_emit(app, session, &mut playback, &mut last_emit);
        if shutdown {
            break;
        }
    }
}

#[tauri::command]
pub async fn native_video_open(
    window: tauri::Window,
    session: String,
    path: String,
    bounds: Bounds,
    volume: f64,
    muted: bool,
) -> Result<(), String> {
    // This is a multi-WebView window once video-overlay exists. Injecting
    // WebviewWindow here (or in layout/close) makes Tauri reject subsequent
    // commands with "current webview is not a WebviewWindow".
    if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
        return Err("无效音量".into());
    }
    crate::media_server::open_media(&path).map_err(|e| e.to_string())?;
    let library = if cfg!(debug_assertions) {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/mpv/libmpv-2.dll")
    } else {
        window.app_handle().path().resource_dir().map_err(|e| e.to_string())?.join("native/mpv/libmpv-2.dll")
    };
    let app = window.app_handle().clone();
    // HWND is a bare pointer and not Send; marshal it to the main thread as
    // an address and reinterpret it there. It is only ever used as an HWND
    // again, never dereferenced concurrently.
    let parent_addr = window.hwnd().map_err(|e| e.to_string())?.0 as usize;
    // HWND + OLE registration must stay on the main (GUI/STA) thread; this
    // command runs on the async runtime. The channel also doubles as an
    // error path: if the main-thread closure is dropped (app shutting down),
    // the sender drops and recv() unblocks with an error instead of hanging.
    let (tx, rx) = mpsc::channel::<Result<HostWindow, String>>();
    let hook = app.clone();
    app.run_on_main_thread(move || {
        let created = create_host_window(parent_addr as HWND, &hook).and_then(|host| {
            apply_bounds(host.hwnd, &bounds)?;
            Ok(host)
        });
        let _ = tx.send(created);
    })
    .map_err(|e| e.to_string())?;
    let host = tauri::async_runtime::spawn_blocking(move || rx.recv().map_err(|err| err.to_string())?)
        .await
        .map_err(|e| e.to_string())??;

    let (ready_tx, ready_rx) = mpsc::channel();
    let boot = Boot { app, host, library, path, volume, muted, session, ready: ready_tx };
    // Own the closure as a whole: destructuring HostWindow in the closure would
    // capture its fields and bypass the manual Send impl.
    std::thread::Builder::new()
        .name("mpv-session".into())
        .spawn(move || session_main(boot))
        .map_err(|err| format!("无法启动解码线程：{err}"))?;
    tauri::async_runtime::spawn_blocking(move || ready_rx.recv().map_err(|err| err.to_string())?)
        .await
        .map_err(|e| e.to_string())?
}

/// WebView2 creation must originate outside synchronous IPC handlers. HWND
/// and OLE work stays in the synchronous commands on the UI thread.
#[tauri::command]
pub async fn native_video_overlay(app: tauri::AppHandle, session: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<NativeVideo>();
        let _init = state.overlay_init.lock().map_err(|e| e.to_string())?;
        // A fast file switch may have closed the session while the command
        // was in flight; don't create the overlay for a ghost session.
        if !state.sessions.lock().map_err(|e| e.to_string())?.contains_key(&session) {
            return Ok(());
        }
        crate::video_overlay::ensure(&app)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn native_video_layout(window: tauri::Window, state: tauri::State<'_, NativeVideo>, session: String, bounds: Bounds) -> Result<(), String> {
    validate_bounds(&bounds)?;
    let hwnd = {
        let guard = state.sessions.lock().map_err(|e| e.to_string())?;
        let Some(player) = guard.get(&session) else { return Ok(()) };
        if let Ok(mut used) = player.last_used.lock() {
            *used = Instant::now();
        }
        player.hwnd
    };
    let app = window.app_handle().clone();
    let hwnd_addr = hwnd as usize;
    let hook = app.clone();
    app.run_on_main_thread(move || {
        let _ = apply_bounds(hwnd_addr as HWND, &bounds);
        let _ = crate::video_overlay::sync(&hook);
    })
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn native_video_close(window: tauri::Window, session: String) -> Result<(), String> {
    let app = window.app_handle().clone();
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let result = match remove_session(&app.state::<NativeVideo>().sessions, &session) {
            // The session thread sees `stop`, wakes out of mpv_wait_event, and
            // destroys libmpv itself. This command only flips that flag.
            Some(player) => {
                request_stop(&app, &player);
                Ok(())
            }
            None => Err("会话不存在".into()),
        };
        // Keep one reusable WebView. A stale close must not hide a newer session,
        // and closing during asynchronous creation must not race its label reuse.
        if app.state::<NativeVideo>().sessions.lock().map_err(|e| e.to_string())?.is_empty() {
            crate::video_overlay::hide(&app);
        }
        result
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Remove a session from the map; the session thread tears the player down
/// after `request_stop`, so this stays lock-scope pure.
fn remove_session(state: &Mutex<HashMap<String, Arc<Session>>>, session: &str) -> Option<Arc<Session>> {
    let mut guard = state.lock().ok()?;
    guard.remove(session)
}

#[tauri::command]
pub async fn native_video_control(
    state: tauri::State<'_, NativeVideo>,
    session: String,
    paused: Option<bool>,
    volume: Option<f64>,
    muted: Option<bool>,
    time: Option<f64>,
) -> Result<(), String> {
    if let Some(value) = volume {
        if !value.is_finite() || !(0.0..=1.0).contains(&value) {
            return Err("无效音量".into());
        }
    }
    if let Some(value) = time {
        if !value.is_finite() || value < 0.0 {
            return Err("无效播放位置".into());
        }
    }
    let player = {
        let guard = state.sessions.lock().map_err(|e| e.to_string())?;
        let Some(player) = guard.get(&session) else { return Err("会话不存在".into()) };
        if let Ok(mut used) = player.last_used.lock() {
            *used = Instant::now();
        }
        Arc::clone(player)
    };
    {
        let mut pending = player.pending.lock().map_err(|e| e.to_string())?;
        merge_pending(&mut pending, paused, volume, muted, time);
    }
    wake(&player);
    Ok(())
}

/// Cached snapshot written by the session thread. Does not call libmpv.
#[tauri::command]
pub async fn native_video_status(state: tauri::State<'_, NativeVideo>, session: String) -> Result<Option<Snapshot>, String> {
    let guard = state.sessions.lock().map_err(|e| e.to_string())?;
    let Some(player) = guard.get(&session) else { return Ok(None) };
    if let Ok(mut used) = player.last_used.lock() {
        *used = Instant::now();
    }
    let snap = player.snapshot.lock().map_err(|e| e.to_string())?;
    Ok(Some(snap.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> NativeVideo {
        NativeVideo::default()
    }

    #[test]
    fn evict_lru_is_a_noop_under_capacity() {
        struct Stub(Instant);
        impl Evictable for Stub {
            fn last_used(&self) -> Instant {
                self.0
            }
        }
        let mut map: HashMap<&str, Stub> = HashMap::new();
        map.insert("only".into(), Stub(Instant::now()));
        evict_lru_by(&mut map, |_| {});
        assert!(map.contains_key("only"));
    }

    /// Filling the map past the cap MUST drop entries in age order, even
    /// when only the *first* insertion is too old. Belt-and-braces check
    /// against the previous "exactly MAX" under-capacity assertion.
    #[test]
    fn evict_lru_trims_when_over_capacity() {
        struct Stub(Instant);
        impl Evictable for Stub {
            fn last_used(&self) -> Instant {
                self.0
            }
        }
        let now = Instant::now();
        let mut map: HashMap<usize, Stub> = HashMap::new();
        for (i, age) in [60, 50, 40, 30, 20].iter().enumerate() {
            map.insert(i, Stub(now - Duration::from_secs(*age)));
        }
        assert_eq!(map.len(), 5);
        evict_lru_by(&mut map, |_| {});
        assert_eq!(map.len(), MAX_PLAYERS);
        // The oldest entry (60s) is gone; the four most-recent remain.
        assert!(!map.contains_key(&0));
        for i in 1..5 {
            assert!(map.contains_key(&i));
        }
    }

    #[test]
    fn close_returns_error_when_session_missing() {
        // Validates that the backend distinguishes "stale destroy after reopen"
        // from a normal close. The frontend swallows the error in destroy().
        let state = store();
        let result = remove_session(&state.sessions, "ghost");
        assert!(result.is_none());
    }

    #[test]
    fn pending_controls_keep_the_latest_seek() {
        let mut slot = Pending::default();
        merge_pending(&mut slot, Some(false), None, None, Some(1.0));
        merge_pending(&mut slot, None, Some(0.2), Some(true), Some(9.5));
        assert_eq!(slot.pause, Some(false));
        assert_eq!(slot.volume, Some(0.2));
        assert_eq!(slot.muted, Some(true));
        assert_eq!(slot.seek, Some(9.5));
        assert!(!slot.is_idle());
    }

    #[test]
    fn time_updates_wait_but_pause_flushes() {
        assert!(!due_for_emit(false, true, Some(STATUS_INTERVAL)));
        assert!(due_for_emit(true, true, Some(Duration::from_millis(0))));
        assert!(!due_for_emit(true, false, Some(Duration::from_millis(40))));
        assert!(due_for_emit(true, false, Some(STATUS_INTERVAL)));
        assert!(due_for_emit(true, false, None));
    }

    #[test]
    fn property_events_update_playback_without_marking_time_urgent() {
        let mut playback = Playback { snap: initial_snapshot(1.0, false), dirty: false, urgent: false };
        let time = 1.25f64;
        note_property(&mut playback, "time-pos", FORMAT_DOUBLE, &time as *const f64 as *mut c_void);
        assert!(playback.dirty);
        assert!(!playback.urgent);
        assert_eq!(playback.snap.time, 1.25);
        let paused = 0i32;
        note_property(&mut playback, "pause", FORMAT_FLAG, &paused as *const i32 as *mut c_void);
        assert!(playback.urgent);
        assert!(!playback.snap.paused);
        note_property(&mut playback, "time-pos", 0, &time as *const f64 as *mut c_void);
        assert_eq!(playback.snap.time, 1.25);
    }

    #[test]
    fn status_push_uses_camel_case() {
        let json = serde_json::to_value(StatusPush {
            session: "native-1".into(),
            snap: initial_snapshot(0.5, true),
        })
        .unwrap();
        assert_eq!(json["session"], "native-1");
        assert_eq!(json["videoWidth"], 0.0);
        assert_eq!(json["videoHeight"], 0.0);
        assert_eq!(json["muted"], true);
        assert_eq!(json["revision"], 0);
        assert!(json.get("video_width").is_none());
        assert!(json.get("snap").is_none());
    }

    #[test]
    fn path_to_mpv_url_encodes_hash_in_filename() {
        // Douyin downloads often contain '#' in the filename. Without encoding
        // mpv would treat '#' as a fragment delimiter and discard the rest.
        let url = path_to_mpv_url(r"Y:\NewG\douyin\济南最后的深情\2026\当我意识到00后也开始对口型 #简约日常穿搭 #越素越帅 #简约穿搭分享 #简约干净 #简约氛围感_7666671267526130338.mp4");
        assert!(url.starts_with("file:///Y:/"));
        assert!(!url.contains("对口型 "), "raw text after '#' would leak through: {url}");
        assert!(url.contains("%E5%8F%A3"), "first three UTF-8 bytes of '口' should appear: {url}");
        // No unescaped '#' survives anywhere in the URL body.
        let body = &url["file://".len()..];
        assert!(!body.contains('#'), "raw '#' must be percent-encoded: {url}");
    }

    #[test]
    fn path_to_mpv_url_normalizes_separators() {
        let url = path_to_mpv_url(r"C:\videos\clip.mp4");
        assert_eq!(url, "file:///C:/videos/clip.mp4");
    }

    #[test]
    fn path_to_mpv_url_handles_spaces_and_unicode() {
        let url = path_to_mpv_url(r"D:\Movies\假期 2026\旅行.mp4");
        assert!(url.starts_with("file:///D:/"));
        assert!(url.contains("%E5%81%87%E6%9C%9F"));
        assert!(url.contains("%20"));
    }
}
