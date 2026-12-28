//! The app's own window on a Mac. It is not a web browser: no extensions and no
//! browser cloud services ever see the manuscript.

use anyhow::Result;
use muda::{
    accelerator::{Accelerator, Code, Modifiers},
    Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
};
use std::{future::Future, sync::Arc, sync::Mutex};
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
}

/// Lets the page save before the program ends; if it never loaded, just ends.
const QUIT: &str = "typeof quitApp === 'function' ? quitApp() : window.ipc.postMessage('exit')";

/// Shows `url` until the server stops (the page asks it to when she quits).
pub fn run(
    runtime: tokio::runtime::Runtime,
    server: impl Future<Output = std::io::Result<()>> + Send + 'static,
    origin: String,
    url: String,
) -> Result<()> {
    let event_loop = EventLoopBuilder::<Signal>::with_user_event().build();

    let proxy = event_loop.create_proxy();
    runtime.spawn(async move {
        if let Err(e) = server.await {
            eprintln!("server stopped: {e}");
        }
        let _ = proxy.send_event(Signal::Exit);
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
            &PredefinedMenuItem::undo(None),
            &PredefinedMenuItem::redo(None),
            &PredefinedMenuItem::separator(),
            &PredefinedMenuItem::cut(None),
            &PredefinedMenuItem::copy(None),
            &PredefinedMenuItem::paste(None),
            &PredefinedMenuItem::select_all(None),
        ],
    )?;
    let menu = Menu::with_items(&[&app_menu, &edit_menu])?;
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
    event_loop.run(move |event, _, control_flow| {
        // Owned by the loop so that they live as long as it does.
        let (_runtime, _menu, _window) = (&runtime, &menu, &window);
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => ask_to_quit(&webview),
            Event::UserEvent(Signal::Menu(e)) if e.id() == quit.id() => ask_to_quit(&webview),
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
