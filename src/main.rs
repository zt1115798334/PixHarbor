//! PixHarbor — a Rust reimplementation of GitNest.
//!
//! Desktop image repository manager for GitHub and Gitee: upload local images,
//! browse a remote gallery, sync by content hash and keep resumable tasks.

// Hide the console window that Windows otherwise allocates for console
// subsystem binaries. Kept in debug builds so panic/log output stays visible
// during development.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use pixharbor::database;
use pixharbor::ui;

fn main() -> eframe::Result<()> {
    pixharbor::logging::init();
    if let Err(error) = database::initialize() {
        eprintln!("数据库初始化失败：{}", error);
        log::error!("数据库初始化失败：{}", error);
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("PixHarbor")
            .with_inner_size([1360.0, 900.0])
            .with_min_inner_size([960.0, 640.0]),
        ..Default::default()
    };

    eframe::run_native(
        "PixHarbor",
        options,
        Box::new(|cc| Ok(Box::new(ui::ImageNestApp::new(cc)) as Box<dyn eframe::App>)),
    )
}
