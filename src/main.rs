//! AnyZip entry point.
//!
//! Usage: `anyzip [path]` or `anyzip --action <name> <paths>...`

mod mac;
mod ui;

use std::path::PathBuf;

fn parse_args() -> ui::Launch {
    let mut args = std::env::args_os().skip(1);
    let mut action = None;
    let mut paths = Vec::new();
    while let Some(a) = args.next() {
        if a == "--action" {
            action = args.next().map(|v| v.to_string_lossy().into_owned());
        } else if !a.to_string_lossy().starts_with("-psn_") {
            let p = PathBuf::from(a);
            paths.push(std::path::absolute(&p).unwrap_or(p));
        }
    }
    ui::Launch { action, paths }
}

fn main() -> eframe::Result {
    let launch = parse_args();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("AnyZip")
            // Empty, so the Dock keeps the app bundle's icon; otherwise the
            // toolkit replaces it with its own.
            .with_icon(egui::IconData::default())
            .with_inner_size([1000.0, 680.0])
            .with_min_inner_size([760.0, 560.0])
            .with_drag_and_drop(true),
        persist_window: true,
        // The menu bar comes from the app, not the toolkit.
        event_loop_builder: Some(Box::new(|builder| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            builder.with_default_menu(false);
            mac::watch_for_opened_files();
        })),
        ..Default::default()
    };
    eframe::run_native(
        "AnyZip",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc, launch)))),
    )
}
