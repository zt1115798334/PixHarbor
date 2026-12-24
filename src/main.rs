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

/// Hold a named Windows mutex for the entire process lifetime. If another
/// PixHarbor instance is already running, exit immediately (with a message)
/// so the two processes never race on the same SQLite DB/cache directory.
/// On non-Windows platforms the handle stays `None` (no guard).
#[cfg(windows)]
struct SingleInstance(Option<*mut std::ffi::c_void>);

#[cfg(windows)]
impl SingleInstance {
    fn acquire() -> Self {
        use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
        use windows_sys::Win32::System::Threading::CreateMutexW;
        let name: Vec<u16> = "Local\\PixHarbor_SingleInstance\0".encode_utf16().collect();
        let handle = unsafe { CreateMutexW(std::ptr::null(), 1, name.as_ptr()) };
        if handle.is_null() {
            return Self(None);
        }
        let last_error = unsafe { GetLastError() };
        if last_error == ERROR_ALREADY_EXISTS {
            unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
            eprintln!("PixHarbor 已在运行，请勿重复启动。");
            std::process::exit(0);
        }
        Self(Some(handle))
    }
}

#[cfg(windows)]
impl Drop for SingleInstance {
    fn drop(&mut self) {
        if let Some(handle) = self.0 {
            unsafe { windows_sys::Win32::Foundation::CloseHandle(handle) };
        }
    }
}

#[cfg(not(windows))]
struct SingleInstance;
#[cfg(not(windows))]
impl SingleInstance {
    fn acquire() -> Self { Self }
}

fn main() -> eframe::Result<()> {
    let _single_instance = SingleInstance::acquire();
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
