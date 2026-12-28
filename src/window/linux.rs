//! What the window needs from GTK and WebKitGTK: a microphone for the page,
//! the icon, and the desktop's file dialogs.

use super::Signal;
use crate::dialogs::{Answer, Request};
use anyhow::{Context, Result};
use gtk::{glib, prelude::*};
use std::path::{Path, PathBuf};
use tao::{event_loop::EventLoopProxy, platform::unix::WindowExtUnix as _};
use webkit2gtk::{SettingsExt as _, WebViewExt as _};
use wry::{WebView, WebViewBuilder, WebViewBuilderExtUnix as _, WebViewExtUnix as _};

/// Also the name of the desktop file, by which the desktop finds the icon.
const NAME: &str = "vocalink";

pub fn prepare() {
    glib::set_prgname(Some(NAME));
    glib::set_application_name("VocalInk");
}

/// For the title bar and the task switcher where the program is not installed.
pub fn set_icon(window: &tao::window::Window) {
    let png = include_bytes!("../../assets/brand/icon-1024.png");
    let icon = gtk::gdk_pixbuf::Pixbuf::from_read(std::io::Cursor::new(png))
        .ok()
        .and_then(|i| i.scale_simple(128, 128, gtk::gdk_pixbuf::InterpType::Bilinear));
    window.gtk_window().set_icon(icon.as_ref());
}

pub fn build(
    builder: WebViewBuilder,
    window: &tao::window::Window,
    proxy: EventLoopProxy<Signal>,
) -> Result<WebView> {
    let area = window.default_vbox().context("no place for the page")?;
    let webview = builder.build_gtk(area)?;
    let inner = webview.webview();
    // Off by default, and without it there is no microphone at all.
    let settings = webkit2gtk::WebViewExt::settings(&inner).context("no settings")?;
    settings.set_enable_media_stream(true);
    // A page whose process is gone cannot be asked to close.
    inner.connect_web_process_terminated(move |_, _| {
        eprintln!("the page stopped");
        let _ = proxy.send_event(Signal::Exit);
    });
    Ok(webview)
}

fn filter(name: &str, extensions: &[String]) -> gtk::FileFilter {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some(name));
    for e in extensions {
        // The dialog tells capitals apart.
        filter.add_pattern(&format!("*.{e}"));
        filter.add_pattern(&format!("*.{}", e.to_uppercase()));
    }
    filter
}

/// Shows the desktop's dialog and waits; the window stays drawn meanwhile.
pub fn show(request: Request, window: &tao::window::Window) {
    let chooser = |title, action| {
        let parent = Some(window.gtk_window());
        gtk::FileChooserNative::new(Some(title), parent, action, None, None)
    };
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    match request {
        Request::Open { extensions, reply } => {
            let dialog = chooser("Open", gtk::FileChooserAction::Open);
            dialog.set_select_multiple(true);
            dialog.set_current_folder(&home);
            dialog.add_filter(filter("Documents", &extensions));
            let all = gtk::FileFilter::new();
            all.set_name(Some("All files"));
            all.add_pattern("*");
            dialog.add_filter(all);
            let answer = match dialog.run() {
                gtk::ResponseType::Accept => Answer::Chosen(dialog.filenames()),
                _ => Answer::Cancelled,
            };
            let _ = reply.send(answer);
        }
        Request::Save {
            name,
            extension,
            reply,
        } => {
            let dialog = chooser("Save As", gtk::FileChooserAction::Save);
            dialog.set_do_overwrite_confirmation(true);
            dialog.add_filter(filter("Documents", &[extension]));
            let name = Path::new(&name);
            let folder = name.parent().filter(|p| p.is_absolute());
            dialog.set_current_folder(folder.unwrap_or(&home));
            if let Some(file) = name.file_name() {
                dialog.set_current_name(&*file.to_string_lossy());
            }
            let answer = match (dialog.run(), dialog.filename()) {
                (gtk::ResponseType::Accept, Some(path)) => Answer::Chosen(path),
                _ => Answer::Cancelled,
            };
            let _ = reply.send(answer);
        }
    }
}
