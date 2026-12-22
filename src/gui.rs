//! Desktop window: runs the Pirot server in-process and shows the app in a native
//! WebKit window (macOS) / WebView2 (Windows) / WebKitGTK (Linux). No browser needed.

use crate::brain::Brain;
use crate::server;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::{DragDropEvent, WebViewBuilder};

enum UserEvent {
    /// Start moving the window (the app has no title bar of its own).
    Drag,
    /// Folders/files dropped onto the window.
    Drop(Vec<String>),
    DragHover(bool),
}

/// Window size from last time, `.pirot/window.json`.
fn last_size(p: &std::path::Path) -> (f64, f64) {
    let v: serde_json::Value = std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let get = |k: &str, d: f64, min: f64| v[k].as_f64().filter(|x| (min..=6000.0).contains(x)).unwrap_or(d);
    (get("w", 1320.0, 860.0), get("h", 840.0, 560.0))
}

pub fn run(brain: Brain) {
    let size_file = brain.root.join(".pirot/window.json");
    let (w, h) = last_size(&size_file);
    let theme = crate::config::Config::load(&brain.root).theme;
    // first free port in 7777..7799 (so a second instance or an old server doesn't clash)
    let (server, url) = (7777..7800).find_map(|p| server::bind(p).ok()).unwrap_or_else(|| {
        eprintln!("no free port between 7777 and 7799");
        std::process::exit(1);
    });
    server::spawn(brain, server, url.clone());

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let mut wb = WindowBuilder::new()
        .with_title("Pirot Brain")
        .with_inner_size(LogicalSize::new(w, h))
        .with_min_inner_size(LogicalSize::new(860.0, 560.0));
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::WindowBuilderExtMacOS;
        wb = wb.with_titlebar_transparent(true).with_title_hidden(true).with_fullsize_content_view(true);
    }
    let window = wb.build(&event_loop).expect("could not create the window");
    // the macOS menu bar: ⌘Q quits, ⌘C/⌘V/⌘Z work in text fields, ⌘W and ⌘M on the window
    #[cfg(target_os = "macos")]
    let _menu = menu();

    let p1 = event_loop.create_proxy();
    let p2 = event_loop.create_proxy();
    // the colour behind the page while it loads, so the window never flashes in the wrong theme
    let dark = theme == "dark" || (theme == "system" && window.theme() == tao::window::Theme::Dark);
    let webview = WebViewBuilder::new()
        .with_url(&url)
        .with_background_color(if dark { (13, 19, 26, 255) } else { (237, 243, 246, 255) })
        .with_ipc_handler(move |req| {
            if req.body() == "drag" {
                let _ = p1.send_event(UserEvent::Drag);
            }
        })
        .with_drag_drop_handler(move |e| match e {
            DragDropEvent::Enter { .. } => {
                let _ = p2.send_event(UserEvent::DragHover(true));
                true
            }
            DragDropEvent::Leave => {
                let _ = p2.send_event(UserEvent::DragHover(false));
                true
            }
            DragDropEvent::Drop { paths, .. } => {
                let v = paths.iter().map(|p| p.to_string_lossy().to_string()).collect();
                let _ = p2.send_event(UserEvent::Drop(v));
                true
            }
            _ => true,
        })
        .build(&window)
        .expect("could not create the web view");

    let mut size = None;
    event_loop.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => *flow = ControlFlow::Exit,
            Event::WindowEvent { event: WindowEvent::Resized(s), .. } if window.fullscreen().is_none() => {
                size = Some(s.to_logical::<f64>(window.scale_factor()));
            }
            Event::LoopDestroyed => {
                if let Some(s) = size {
                    let _ = crate::text::write_atomic(&size_file, format!("{{\"w\": {:.0}, \"h\": {:.0}}}\n", s.width, s.height));
                }
            }
            Event::UserEvent(UserEvent::Drag) => {
                let _ = window.drag_window();
            }
            Event::UserEvent(UserEvent::DragHover(on)) => {
                let _ = webview.evaluate_script(&format!("window.pirotDragHover && window.pirotDragHover({on})"));
            }
            Event::UserEvent(UserEvent::Drop(paths)) => {
                let js = serde_json::to_string(&paths).unwrap_or("[]".into());
                let _ = webview.evaluate_script(&format!("window.pirotDrop && window.pirotDrop({js})"));
            }
            _ => {}
        }
    });
}

#[cfg(target_os = "macos")]
fn menu() -> muda::Menu {
    use muda::{AboutMetadata, Menu, PredefinedMenuItem as P, Submenu};
    let about = AboutMetadata { name: Some("Pirot Brain".into()), version: Some(env!("CARGO_PKG_VERSION").into()), ..Default::default() };
    let app = Submenu::with_items(
        "Pirot Brain",
        true,
        &[&P::about(None, Some(about)), &P::separator(), &P::hide(None), &P::hide_others(None), &P::show_all(None), &P::separator(), &P::quit(None)],
    )
    .unwrap();
    let edit = Submenu::with_items(
        "Edit",
        true,
        &[&P::undo(None), &P::redo(None), &P::separator(), &P::cut(None), &P::copy(None), &P::paste(None), &P::select_all(None)],
    )
    .unwrap();
    let win = Submenu::with_items("Window", true, &[&P::minimize(None), &P::maximize(None), &P::fullscreen(None), &P::separator(), &P::close_window(None)]).unwrap();
    let m = Menu::with_items(&[&app, &edit, &win]).unwrap();
    m.init_for_nsapp();
    m
}
