//! What the window needs from macOS and Windows: the web view they bring, their
//! file dialogs, and the server running in this same program.

use super::{Signal, Window};
use crate::dialogs::{Answer, Request};
#[cfg(windows)]
use anyhow::Context as _;
use anyhow::Result;
use std::{future::Future, path::Path, path::PathBuf, sync::mpsc, sync::Arc, sync::Mutex};
#[cfg(windows)]
use tao::event_loop::EventLoopProxy;
#[cfg(windows)]
use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment;
use wry::{WebView, WebViewBuilder};

/// Without these two the web view would use services of its maker on the
/// internet. What is not on this computer is sent to a port nothing listens on.
#[cfg(windows)]
const QUIET: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
    --disable-background-networking --disable-component-update --no-pings \
    --proxy-server=http://127.0.0.1:9";

/// WebView2 as wry would start it, with our switches, and told that crash
/// reports are ours to deal with: they would go to its maker, and may hold
/// pieces of the text.
#[cfg(windows)]
fn environment(folder: Option<&Path>) -> Result<ICoreWebView2Environment> {
    use webview2_com::{
        CoreWebView2EnvironmentOptions, CreateCoreWebView2EnvironmentCompletedHandler,
        Microsoft::Web::WebView2::Win32::{
            CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2EnvironmentOptions,
        },
    };
    use windows::core::{HSTRING, PCWSTR};
    let folder = HSTRING::from(folder.unwrap_or(Path::new("")));
    let options = CoreWebView2EnvironmentOptions::default();
    // SAFETY: nothing else has the options yet.
    unsafe {
        options.set_additional_browser_arguments(QUIET.into());
        options.set_is_custom_crash_reporting_enabled(true);
    }
    let options = ICoreWebView2EnvironmentOptions::from(options);
    let (tx, made) = mpsc::channel();
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| {
            // SAFETY: the strings and the options live until the call returns.
            unsafe {
                CreateCoreWebView2EnvironmentWithOptions(
                    PCWSTR::null(),
                    &folder,
                    &options,
                    &handler,
                )
            }
            .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |error, environment| {
            error?;
            let _ = tx.send(environment);
            Ok(())
        }),
    )?;
    made.recv()?.context("WebView2 did not start")
}

pub fn build(
    builder: WebViewBuilder,
    window: &tao::window::Window,
    folder: Option<&Path>,
) -> Result<WebView> {
    #[cfg(not(windows))]
    let _ = folder;
    #[cfg(windows)]
    let builder = {
        use wry::WebViewBuilderExtWindows as _;
        builder
            // Reload, the browser's find and print would fight the page's keys.
            .with_browser_accelerator_keys(false)
            .with_hotkeys_zoom(true)
            // It carries the data folder and the switches.
            .with_environment(environment(folder)?)
    };
    Ok(builder.build(window)?)
}

/// The icon that is built into the program.
#[cfg(windows)]
pub fn with_icon(builder: tao::window::WindowBuilder) -> tao::window::WindowBuilder {
    use tao::platform::windows::IconExtWindows as _;
    builder.with_window_icon(tao::window::Icon::from_resource(1, None).ok())
}

/// A page whose process has crashed cannot be asked to close, and only the
/// Task Manager would be left. One that does not even count to one is gone.
#[cfg(windows)]
pub fn end_if_the_page_is_gone(webview: &WebView, proxy: EventLoopProxy<Signal>) {
    use std::sync::atomic::{AtomicBool, Ordering};
    let there = Arc::new(AtomicBool::new(false));
    let answered = there.clone();
    let asked = webview.evaluate_script_with_callback("1", move |answer| {
        answered.store(answer == "1", Ordering::Relaxed);
    });
    if let Err(e) = asked {
        eprintln!("cannot reach the page: {e}");
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(10));
        if !there.load(Ordering::Relaxed) {
            eprintln!("the page stopped");
            let _ = proxy.send_event(Signal::Exit);
        }
    });
}

/// When Windows logs off, restarts or updates, it asks first. The answer is
/// "not yet": the page finishes the recording, saves and closes, and Windows
/// goes on when the program is gone.
#[cfg(windows)]
pub fn save_before_shutdown(window: &tao::window::Window, proxy: EventLoopProxy<Signal>) {
    use tao::platform::windows::WindowExtWindows as _;
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy},
        UI::{
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::{WM_ENDSESSION, WM_QUERYENDSESSION},
        },
    };
    unsafe extern "system" fn asked(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        data: usize,
    ) -> LRESULT {
        // SAFETY: `data` is the proxy leaked below, only used on this thread.
        let proxy = unsafe { &*(data as *const EventLoopProxy<Signal>) };
        match message {
            WM_QUERYENDSESSION => {
                let why: Vec<u16> = "Saving your writing\0".encode_utf16().collect();
                // SAFETY: the window is this one; the text ends in zero.
                unsafe { ShutdownBlockReasonCreate(hwnd, why.as_ptr()) };
                let _ = proxy.send_event(Signal::Close);
                0
            }
            // It was called off.
            WM_ENDSESSION if wparam == 0 => {
                // SAFETY: the window is this one.
                unsafe { ShutdownBlockReasonDestroy(hwnd) };
                0
            }
            // SAFETY: passes on what came.
            _ => unsafe { DefSubclassProc(hwnd, message, wparam, lparam) },
        }
    }
    let data = Box::into_raw(Box::new(proxy)) as usize;
    // SAFETY: the window belongs to this thread; `data` is never freed.
    unsafe { SetWindowSubclass(window.hwnd() as HWND, Some(asked), 1, data) };
}

/// Logging out, or Quit in the Dock: a Mac says so only when it ends the
/// program, and does not wait for an answer. Holding it up for this long lets the
/// page store its last words: it sends them to the server, whose threads go on
/// meanwhile, and the end of the server is the sign that it is done. Events are
/// not handled in here: `tao` would take a lock again that it holds.
#[cfg(target_os = "macos")]
const LAST_MOMENT: std::time::Duration = std::time::Duration::from_secs(2);

#[cfg(target_os = "macos")]
pub fn save_before_the_end(ask: impl FnOnce(), ended: &mpsc::Receiver<()>) {
    // Ended already, or gone.
    if !matches!(ended.try_recv(), Err(mpsc::TryRecvError::Empty)) {
        return;
    }
    ask();
    if let Err(mpsc::RecvTimeoutError::Timeout) = ended.recv_timeout(LAST_MOMENT) {
        eprintln!("the page did not finish saving in time");
    }
}

/// The panel is a sheet on the window; its answer arrives later, so the event
/// loop is not held up.
fn show(request: Request, window: &tao::window::Window, runtime: &tokio::runtime::Runtime) {
    let panel = rfd::AsyncFileDialog::new().set_parent(window);
    match request {
        Request::Open { extensions, reply } => {
            let chosen = panel.add_filter("Documents", &extensions).pick_files();
            runtime.spawn(async move {
                let answer = match chosen.await {
                    Some(files) => {
                        Answer::Chosen(files.iter().map(|f| f.path().to_path_buf()).collect())
                    }
                    None => Answer::Cancelled,
                };
                let _ = reply.send(answer);
            });
        }
        Request::Save {
            name,
            extension,
            reply,
        } => {
            let path = PathBuf::from(name);
            let mut panel = panel.add_filter("Documents", &[extension]);
            if let Some(folder) = path.parent().filter(|p| p.is_absolute()) {
                panel = panel.set_directory(folder);
            }
            if let Some(file) = path.file_name() {
                panel = panel.set_file_name(file.to_string_lossy());
            }
            let chosen = panel.save_file();
            runtime.spawn(async move {
                let answer = match chosen.await {
                    Some(file) => Answer::Chosen(file.path().to_path_buf()),
                    None => Answer::Cancelled,
                };
                let _ = reply.send(answer);
            });
        }
    }
}

impl Window {
    /// The window, or `None` with the reason printed: then the browser does.
    /// The last argument is for Linux, where the window is another program.
    pub fn open(origin: &str, folder: &Path, browser: fn(&str)) -> Option<Window> {
        // A Mac keeps the window's memory and size itself.
        let folder = (!cfg!(target_os = "macos")).then_some(folder);
        Window::create(origin, folder, browser)
            .map_err(|e| eprintln!("no window of its own, using the browser: {e:#}"))
            .ok()
    }

    /// Brings the window to the front, from any thread.
    pub fn shower(&self) -> Arc<dyn Fn() + Send + Sync> {
        let proxy = Mutex::new(self.proxy());
        Arc::new(move || {
            if let Ok(proxy) = proxy.lock() {
                let _ = proxy.send_event(Signal::Show);
            }
        })
    }

    /// Asks the page to save and close, from any thread.
    pub fn closer(&self) -> Arc<dyn Fn() + Send + Sync> {
        let proxy = Mutex::new(self.proxy());
        Arc::new(move || {
            if let Ok(proxy) = proxy.lock() {
                let _ = proxy.send_event(Signal::Close);
            }
        })
    }

    /// Shows `url` until the server stops (the page asks it to when the user
    /// quits). `open` is given files the system hands to a running app.
    pub fn run(
        self,
        runtime: tokio::runtime::Runtime,
        server: impl Future<Output = std::io::Result<()>> + Send + 'static,
        url: String,
        dialogs: mpsc::Receiver<Request>,
        _quit: impl FnOnce() + Send + 'static,
        open: Arc<dyn Fn(Vec<PathBuf>) + Send + Sync>,
    ) -> Result<()> {
        #[cfg(target_os = "macos")]
        let (end, ended) = mpsc::channel();
        let proxy = self.proxy();
        runtime.spawn(async move {
            if let Err(e) = server.await {
                eprintln!("server stopped: {e}");
            }
            #[cfg(target_os = "macos")]
            let _ = end.send(());
            let _ = proxy.send_event(Signal::Exit);
        });
        let proxy = self.proxy();
        std::thread::spawn(move || {
            for request in dialogs {
                if proxy.send_event(Signal::Dialog(request)).is_err() {
                    break;
                }
            }
        });
        let _ = self.proxy().send_event(Signal::Load(url));
        let runtime = Arc::new(runtime);
        let opening = runtime.clone();
        #[cfg(target_os = "macos")]
        let window = Window {
            ended: Some(ended),
            ..self
        };
        #[cfg(not(target_os = "macos"))]
        let window = self;
        window.show_until_closed(
            move |request, window| show(request, window, &runtime),
            move |files| {
                let open = open.clone();
                // The page looks for them by itself.
                opening.spawn_blocking(move || open(files));
            },
        )
    }
}
