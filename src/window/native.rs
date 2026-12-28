//! What the window needs from macOS and Windows: the web view they bring, their
//! file dialogs, and the server running in this same program.

use super::{Signal, Window};
use crate::dialogs::{Answer, Request};
use anyhow::Result;
use std::{future::Future, path::Path, path::PathBuf, sync::mpsc, sync::Arc, sync::Mutex};
use wry::{WebView, WebViewBuilder};

/// Without these two the web view would use services of its maker on the
/// internet. What is not on this computer is sent to a port nothing listens on.
#[cfg(windows)]
const QUIET: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
    --disable-background-networking --disable-component-update --no-pings \
    --proxy-server=http://127.0.0.1:9";

pub fn build(builder: WebViewBuilder, window: &tao::window::Window) -> Result<WebView> {
    #[cfg(windows)]
    let builder = {
        use wry::WebViewBuilderExtWindows as _;
        builder
            // Reload, the browser's find and print would fight the page's keys.
            .with_browser_accelerator_keys(false)
            .with_hotkeys_zoom(true)
            .with_additional_browser_args(QUIET)
    };
    Ok(builder.build(window)?)
}

/// The icon that is built into the program.
#[cfg(windows)]
pub fn with_icon(builder: tao::window::WindowBuilder) -> tao::window::WindowBuilder {
    use tao::platform::windows::IconExtWindows as _;
    builder.with_window_icon(tao::window::Icon::from_resource(1, None).ok())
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
        let folder = Some(folder).filter(|_| !cfg!(target_os = "macos"));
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
        let proxy = self.proxy();
        runtime.spawn(async move {
            if let Err(e) = server.await {
                eprintln!("server stopped: {e}");
            }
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
        self.show_until_closed(
            move |request, window| show(request, window, &runtime),
            move |files| {
                let open = open.clone();
                // The page looks for them by itself.
                opening.spawn_blocking(move || open(files));
            },
        )
    }
}
