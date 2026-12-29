//! The app's own window: part of the program on a Mac and on Windows, and the
//! program `vocalink-window` on Linux. It is not a web browser: no extensions
//! and no browser cloud services ever see the manuscript.

use crate::dialogs::Request;
use anyhow::Result;
#[cfg(target_os = "macos")]
use muda::{
    accelerator::{Accelerator, Code, Modifiers},
    Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
};
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::sync::{Arc, Mutex};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy},
    window::WindowBuilder,
};
use wry::{NewWindowResponse, PermissionKind, PermissionResponse, WebContext, WebViewBuilder};

#[cfg(target_os = "linux")]
#[path = "window/linux.rs"]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::show as show_dialog;
#[cfg(not(target_os = "linux"))]
#[path = "window/native.rs"]
mod native;

pub enum Signal {
    #[cfg(target_os = "macos")]
    Menu(MenuEvent),
    Print,
    Exit,
    Dialog(Request),
    /// Another start of the program: come to the front.
    Show,
    /// Close as if the user had asked to.
    Close,
    /// The page to show, once the program that serves it is ready.
    Load(String),
}

/// Menu entries that the page carries out: its own name for each, the title and
/// the key, with ⇧ when marked.
#[cfg(target_os = "macos")]
const FILE_ITEMS: [(&str, &str, Code, bool); 5] = [
    ("new", "New", Code::KeyN, false),
    ("open", "Open…", Code::KeyO, false),
    ("save", "Save", Code::KeyS, false),
    ("save-as", "Save As…", Code::KeyS, true),
    ("close", "Close", Code::KeyW, false),
];

#[cfg(target_os = "macos")]
fn item(id: &str, title: &str, key: Code, shift: bool) -> MenuItem {
    let mut modifiers = Modifiers::META;
    if shift {
        modifiers |= Modifiers::SHIFT;
    }
    MenuItem::with_id(id, title, true, Some(Accelerator::new(modifiers, key)))
}

#[cfg(target_os = "macos")]
/// What a menu entry does in the page. The older page has no `vocalink`, and
/// its undo is the browser's.
fn script(id: &str) -> Option<String> {
    match id {
        "undo" | "redo" => Some(format!(
            "window.vocalink ? window.vocalink.{id}() : document.execCommand('{id}')"
        )),
        _ if FILE_ITEMS.iter().any(|i| i.0 == id) => Some(format!("window.vocalink?.run('{id}')")),
        _ => None,
    }
}

/// Lets the page save before the program ends; if it never loaded, just ends.
const QUIT: &str = "typeof quitApp === 'function' ? quitApp() : window.ipc.postMessage('exit')";

/// The menus of a Mac, and the id of "Quit". Without them macOS offers no ⌘C,
/// ⌘V, ⌘Z… Elsewhere the page has all the keys and there is no menu.
#[cfg(target_os = "macos")]
fn menus(proxy: EventLoopProxy<Signal>) -> Result<(Menu, MenuItem)> {
    let quit = MenuItem::new(
        "Quit VocalInk",
        true,
        Some(Accelerator::new(Modifiers::META, Code::KeyQ)),
    );
    let app_menu = Submenu::with_items(
        "VocalInk",
        true,
        &[
            &PredefinedMenuItem::hide(None),
            &PredefinedMenuItem::separator(),
            &quit,
        ],
    )?;
    let edit_menu = Submenu::with_items(
        "Edit",
        true,
        &[
            // The page has its own undo; the system's would not know of it.
            &item("undo", "Undo", Code::KeyZ, false),
            &item("redo", "Redo", Code::KeyZ, true),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::cut(None),
            &PredefinedMenuItem::copy(None),
            &PredefinedMenuItem::paste(None),
            &PredefinedMenuItem::select_all(None),
        ],
    )?;
    let file_menu = Submenu::new("File", true);
    for (id, title, key, shift) in FILE_ITEMS {
        file_menu.append(&item(id, title, key, shift))?;
    }
    let menu = Menu::with_items(&[&app_menu, &file_menu, &edit_menu])?;
    menu.init_for_nsapp();
    let proxy = Mutex::new(proxy);
    MenuEvent::set_event_handler(Some(Arc::new(move |event| {
        if let Ok(proxy) = proxy.lock() {
            let _ = proxy.send_event(Signal::Menu(event));
        }
    })));
    Ok((menu, quit))
}

/// The size the window had when it was last closed.
#[derive(serde::Serialize, serde::Deserialize)]
struct Size {
    width: f64,
    height: f64,
    maximized: bool,
}

const SIZE: &str = "size.json";

impl Size {
    /// Without a folder to remember it in (a Mac), or before the first close.
    fn read(folder: Option<&Path>) -> Size {
        let stored = folder
            .and_then(|f| std::fs::read(f.join(SIZE)).ok())
            .and_then(|b| serde_json::from_slice::<Size>(&b).ok());
        match stored {
            // Nothing that could not be used.
            Some(s) if s.width >= 300.0 && s.height >= 200.0 => s,
            _ => Size {
                width: 1280.0,
                height: 860.0,
                maximized: false,
            },
        }
    }
}

/// The window, made but not yet showing a page.
pub struct Window {
    event_loop: EventLoop<Signal>,
    window: tao::window::Window,
    webview: wry::WebView,
    /// Where the window's own files are kept; `None` on a Mac.
    folder: Option<PathBuf>,
    #[cfg(target_os = "macos")]
    menu: (Menu, MenuItem),
    /// Says when the server has stopped.
    #[cfg(target_os = "macos")]
    ended: Option<std::sync::mpsc::Receiver<()>>,
    // Owned so that it lives as long as the web view.
    _context: WebContext,
}

/// Whether `url` is one of this program's own pages.
fn own(url: &str, origin: &str) -> bool {
    url.strip_prefix(origin)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// A link that the user's browser should take.
fn outside(url: &str) -> bool {
    let scheme = url.split_once(':').map(|parts| parts.0);
    matches!(scheme, Some("http" | "https" | "mailto"))
}

impl Window {
    /// A window for the pages below `origin`. `folder` keeps what the window
    /// remembers; `browser` opens links that lead elsewhere. Fails when this
    /// computer cannot show web pages in a window.
    pub fn create(origin: &str, folder: Option<&Path>, browser: fn(&str)) -> Result<Window> {
        #[cfg(target_os = "linux")]
        linux::prepare();
        let event_loop = EventLoopBuilder::<Signal>::with_user_event().build();
        #[cfg(target_os = "macos")]
        let menu = menus(event_loop.create_proxy())?;

        let size = Size::read(folder);
        let builder = WindowBuilder::new()
            .with_title("VocalInk")
            .with_inner_size(LogicalSize::new(size.width, size.height))
            .with_maximized(size.maximized);
        #[cfg(windows)]
        let builder = native::with_icon(builder);
        let window = builder.build(&event_loop)?;
        #[cfg(target_os = "linux")]
        linux::set_icon(&window);

        if let Some(folder) = folder {
            std::fs::create_dir_all(folder)?;
        }
        let mut context = WebContext::new(folder.map(Path::to_path_buf));
        let proxy = event_loop.create_proxy();
        let (own_origin, new_origin) = (origin.to_string(), origin.to_string());
        let mut builder = WebViewBuilder::new_with_web_context(&mut context)
            .with_url("about:blank")
            // The window never leaves this program's own page.
            .with_navigation_handler(move |to| {
                if to == "about:blank" || own(&to, &own_origin) {
                    return true;
                }
                if outside(&to) {
                    browser(&to);
                }
                false
            })
            .with_new_window_req_handler(move |to, _| {
                if outside(&to) && !own(&to, &new_origin) {
                    browser(&to);
                }
                NewWindowResponse::Deny
            })
            .with_ipc_handler(move |request| {
                let signal = match request.body().as_str() {
                    "print" => Signal::Print,
                    "exit" => Signal::Exit,
                    _ => return,
                };
                let _ = proxy.send_event(signal);
            });
        // Only this program's page can be in the window, so what is allowed
        // here is allowed to it alone.
        if !cfg!(target_os = "macos") {
            builder = builder
                .with_clipboard(true)
                .with_permission_handler(|kind| match kind {
                    PermissionKind::Microphone | PermissionKind::ClipboardRead => {
                        PermissionResponse::Allow
                    }
                    _ => PermissionResponse::Deny,
                });
        }
        #[cfg(not(target_os = "linux"))]
        let webview = native::build(builder, &window, folder)?;
        #[cfg(target_os = "linux")]
        let webview = linux::build(builder, &window, event_loop.create_proxy())?;
        #[cfg(windows)]
        native::save_before_shutdown(&window, event_loop.create_proxy());

        Ok(Window {
            event_loop,
            window,
            webview,
            folder: folder.map(Path::to_path_buf),
            #[cfg(target_os = "macos")]
            menu,
            #[cfg(target_os = "macos")]
            ended: None,
            _context: context,
        })
    }

    pub fn proxy(&self) -> EventLoopProxy<Signal> {
        self.event_loop.create_proxy()
    }

    /// Draws the window until the process ends. `dialog` shows one of the
    /// computer's dialogs, `opened` is given files the system hands over.
    pub fn show_until_closed(
        self,
        mut dialog: impl FnMut(Request, &tao::window::Window) + 'static,
        opened: impl Fn(Vec<PathBuf>) + 'static,
    ) -> ! {
        let Window {
            event_loop,
            window,
            webview,
            folder,
            #[cfg(target_os = "macos")]
            menu,
            #[cfg(target_os = "macos")]
            ended,
            _context,
        } = self;
        // Whether the program ends because the page is done.
        #[cfg(target_os = "macos")]
        let mut leaving = false;
        let ask_to_quit = |webview: &wry::WebView| {
            if let Err(e) = webview.evaluate_script(QUIT) {
                eprintln!("cannot reach the page: {e}");
            }
        };
        let mut size = Size::read(folder.as_deref());
        #[cfg(windows)]
        let proxy = event_loop.create_proxy();
        event_loop.run(move |event, _, control_flow| {
            // Owned by the loop so that they live as long as it does.
            let (window, _context) = (&window, &_context);
            *control_flow = ControlFlow::Wait;
            match event {
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => {
                    #[cfg(windows)]
                    native::end_if_the_page_is_gone(&webview, proxy.clone());
                    ask_to_quit(&webview)
                }
                Event::UserEvent(Signal::Close) => ask_to_quit(&webview),
                Event::WindowEvent {
                    event: WindowEvent::Resized(to),
                    ..
                } => {
                    size.maximized = window.is_maximized();
                    // A maximized window keeps the size it will go back to.
                    if !size.maximized && to.width > 0 {
                        let to = to.to_logical(window.scale_factor());
                        (size.width, size.height) = (to.width, to.height);
                    }
                }
                Event::LoopDestroyed => {
                    #[cfg(target_os = "macos")]
                    if let Some(ended) = ended.as_ref().filter(|_| !leaving) {
                        native::save_before_the_end(|| ask_to_quit(&webview), ended);
                    }
                    let stored = folder.as_ref().zip(serde_json::to_vec(&size).ok());
                    if let Some((folder, bytes)) = stored {
                        let _ = std::fs::write(folder.join(SIZE), bytes);
                    }
                }
                #[cfg(target_os = "macos")]
                Event::UserEvent(Signal::Menu(e)) if e.id() == menu.1.id() => ask_to_quit(&webview),
                #[cfg(target_os = "macos")]
                Event::UserEvent(Signal::Menu(e)) => {
                    let _ = &menu.0;
                    if let Some(script) = script(e.id().0.as_str()) {
                        if let Err(e) = webview.evaluate_script(&script) {
                            eprintln!("cannot reach the page: {e}");
                        }
                    }
                }
                // From Finder, or dropped onto the Dock icon.
                #[cfg(target_os = "macos")]
                Event::Opened { urls } => {
                    opened(urls.iter().filter_map(|u| u.to_file_path().ok()).collect())
                }
                Event::UserEvent(Signal::Dialog(request)) => dialog(request, window),
                Event::UserEvent(Signal::Print) => {
                    if let Err(e) = webview.print() {
                        eprintln!("cannot print: {e}");
                    }
                }
                Event::UserEvent(Signal::Show) => {
                    window.set_visible(true);
                    window.set_minimized(false);
                    window.set_focus();
                }
                Event::UserEvent(Signal::Load(url)) => {
                    if let Err(e) = webview.load_url(&url) {
                        eprintln!("cannot show the page: {e}");
                        *control_flow = ControlFlow::Exit;
                    }
                }
                Event::UserEvent(Signal::Exit) => *control_flow = ControlFlow::Exit,
                _ => {}
            }
            #[cfg(target_os = "macos")]
            {
                leaving |= *control_flow == ControlFlow::Exit;
            }
            // Only a Mac is told of files this way.
            let _ = &opened;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_programs_own_pages_stay_in_the_window() {
        let origin = "http://127.0.0.1:8737";
        assert!(own("http://127.0.0.1:8737/?k=1", origin));
        assert!(own(origin, origin));
        assert!(!own("http://127.0.0.1:87370/", origin));
        assert!(!own("http://127.0.0.1:8737.example.org/", origin));
        assert!(outside("https:example") && outside("mailto:a@b.c"));
        for never in ["file:/etc/passwd", "javascript:alert(1)", "ms-settings:x"] {
            assert!(!outside(never), "{never}");
        }
    }
}
