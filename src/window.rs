//! The app's own window on a Mac. It is not a web browser: no extensions and no
//! browser cloud services ever see the manuscript.

use crate::dialogs::{Answer, Request};
use anyhow::Result;
use muda::{
    accelerator::{Accelerator, Code, Modifiers},
    Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
};
use std::{future::Future, path::PathBuf, sync::mpsc, sync::Arc, sync::Mutex};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};
use wry::{NewWindowResponse, WebViewBuilder};

enum Signal {
    Menu(MenuEvent),
    Print,
    Exit,
    Dialog(Request),
    /// Files were opened and the page should look for them.
    Opened,
}

/// Menu entries that the page carries out: its own name for each, the title and
/// the key, with ⇧ when marked.
const FILE_ITEMS: [(&str, &str, Code, bool); 5] = [
    ("new", "New", Code::KeyN, false),
    ("open", "Open…", Code::KeyO, false),
    ("save", "Save", Code::KeyS, false),
    ("save-as", "Save As…", Code::KeyS, true),
    ("close", "Close", Code::KeyW, false),
];

fn item(id: &str, title: &str, key: Code, shift: bool) -> MenuItem {
    let mut modifiers = Modifiers::META;
    if shift {
        modifiers |= Modifiers::SHIFT;
    }
    MenuItem::with_id(id, title, true, Some(Accelerator::new(modifiers, key)))
}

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

/// Lets the page save before the program ends; if it never loaded, just ends.
const QUIT: &str = "typeof quitApp === 'function' ? quitApp() : window.ipc.postMessage('exit')";

/// Shows `url` until the server stops (the page asks it to when she quits).
pub fn run(
    runtime: tokio::runtime::Runtime,
    server: impl Future<Output = std::io::Result<()>> + Send + 'static,
    origin: String,
    url: String,
    dialogs: mpsc::Receiver<Request>,
    open: Arc<dyn Fn(Vec<PathBuf>) + Send + Sync>,
) -> Result<()> {
    let event_loop = EventLoopBuilder::<Signal>::with_user_event().build();

    let proxy = event_loop.create_proxy();
    runtime.spawn(async move {
        if let Err(e) = server.await {
            eprintln!("server stopped: {e}");
        }
        let _ = proxy.send_event(Signal::Exit);
    });

    let proxy = event_loop.create_proxy();
    std::thread::spawn(move || {
        for request in dialogs {
            if proxy.send_event(Signal::Dialog(request)).is_err() {
                break;
            }
        }
    });

    // Without these menus macOS offers no ⌘C, ⌘V, ⌘Z…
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
    let proxy = Mutex::new(event_loop.create_proxy());
    MenuEvent::set_event_handler(Some(Arc::new(move |event| {
        if let Ok(proxy) = proxy.lock() {
            let _ = proxy.send_event(Signal::Menu(event));
        }
    })));

    let window = WindowBuilder::new()
        .with_title("VocalInk")
        .with_inner_size(LogicalSize::new(1280.0, 860.0))
        .build(&event_loop)?;
    let proxy = event_loop.create_proxy();
    let webview = WebViewBuilder::new()
        .with_url(url)
        // The window never leaves this program's own page.
        .with_navigation_handler(move |to| {
            to.strip_prefix(&origin)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        })
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_ipc_handler(move |request| {
            let signal = match request.body().as_str() {
                "print" => Signal::Print,
                "exit" => Signal::Exit,
                _ => return,
            };
            let _ = proxy.send_event(signal);
        })
        .build(&window)?;

    let ask_to_quit = move |webview: &wry::WebView| {
        if let Err(e) = webview.evaluate_script(QUIT) {
            eprintln!("cannot reach the page: {e}");
        }
    };
    let opened = event_loop.create_proxy();
    event_loop.run(move |event, _, control_flow| {
        // Owned by the loop so that they live as long as it does.
        let (runtime, _menu, window) = (&runtime, &menu, &window);
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => ask_to_quit(&webview),
            Event::UserEvent(Signal::Menu(e)) if e.id() == quit.id() => ask_to_quit(&webview),
            Event::UserEvent(Signal::Menu(e)) => {
                if let Some(script) = script(e.id().0.as_str()) {
                    if let Err(e) = webview.evaluate_script(&script) {
                        eprintln!("cannot reach the page: {e}");
                    }
                }
            }
            // From Finder, or dropped onto the Dock icon.
            Event::Opened { urls } => {
                let files: Vec<PathBuf> =
                    urls.iter().filter_map(|u| u.to_file_path().ok()).collect();
                let (open, opened) = (open.clone(), opened.clone());
                runtime.spawn_blocking(move || {
                    open(files);
                    let _ = opened.send_event(Signal::Opened);
                });
            }
            Event::UserEvent(Signal::Opened) => {
                if let Err(e) = webview.evaluate_script("window.vocalink?.opened?.()") {
                    eprintln!("cannot reach the page: {e}");
                }
            }
            Event::UserEvent(Signal::Dialog(request)) => show(request, window, runtime),
            Event::UserEvent(Signal::Print) => {
                if let Err(e) = webview.print() {
                    eprintln!("cannot print: {e}");
                }
            }
            Event::UserEvent(Signal::Exit) => *control_flow = ControlFlow::Exit,
            _ => {}
        }
    })
}
