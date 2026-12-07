// Hide the console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod claude;
mod highlight;
mod markdown;
mod openai;
mod project;
mod prompt;
mod provider;
mod stream;
mod theme;
mod window_frame;

fn main() -> eframe::Result<()> {
    use_software_rendering_in_wsl();
    #[cfg(target_os = "linux")]
    quiet_gtk_file_info_warnings();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Codesight")
            .with_inner_size([1200.0, 780.0])
            .with_min_inner_size([700.0, 450.0])
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon/icon-256.png"))
                    .expect("bundled icon is a valid PNG"),
            )
            // On Linux the app draws its own title bar (see window_frame.rs).
            .with_decorations(!window_frame::ENABLED),
        // Remember the chosen provider, model and window size between launches.
        persist_window: true,
        ..Default::default()
    };
    eframe::run_native(
        "AI Code Explainer",
        options,
        Box::new(|cc| Ok(Box::new(app::ExplainerApp::new(cc)))),
    )
}

/// WSL usually can't hand the GPU to Linux apps, which shows up as Mesa
/// errors or a blank window. Draw on the CPU there unless the user chose
/// otherwise. Runs before any other thread starts.
fn use_software_rendering_in_wsl() {
    #[cfg(target_os = "linux")]
    {
        let in_wsl = std::env::var_os("WSL_DISTRO_NAME").is_some()
            || std::fs::read_to_string("/proc/sys/kernel/osrelease")
                .is_ok_and(|r| r.to_ascii_lowercase().contains("microsoft"));
        if in_wsl && std::env::var_os("LIBGL_ALWAYS_SOFTWARE").is_none() {
            std::env::set_var("LIBGL_ALWAYS_SOFTWARE", "1");
        }
    }
}

/// GTK's file chooser prints GLib-GIO "critical" messages such as
/// "GFileInfo created without standard::type" or "g_file_info_get_size:
/// should not be reached" when it lists folders whose file types and sizes it
/// can't read, such as Windows drives under WSL (/mnt/c, /mnt/d). They are
/// harmless, so drop that family and pass every other GLib-GIO message through.
#[cfg(target_os = "linux")]
fn quiet_gtk_file_info_warnings() {
    use std::ffi::{c_char, CStr};

    fn is_file_info_noise(message: &str) -> bool {
        message.contains("GFileInfo created without")
            || (message.contains("g_file_info_get_") && message.contains("should not be reached"))
    }

    unsafe extern "C" fn filter(
        domain: *const c_char,
        level: glib_sys::GLogLevelFlags,
        message: *const c_char,
        _user_data: glib_sys::gpointer,
    ) {
        // SAFETY: GLib passes a valid NUL-terminated message, or null.
        let text = (!message.is_null()).then(|| unsafe { CStr::from_ptr(message) });
        if text.is_some_and(|t| is_file_info_noise(&t.to_string_lossy())) {
            return;
        }
        // SAFETY: forwarding GLib's own arguments to its default handler.
        unsafe { glib_sys::g_log_default_handler(domain, level, message, std::ptr::null_mut()) };
    }

    // SAFETY: registers a plain function for one log domain, before GTK starts.
    unsafe {
        glib_sys::g_log_set_handler(
            c"GLib-GIO".as_ptr(),
            glib_sys::G_LOG_LEVEL_CRITICAL,
            Some(filter),
            std::ptr::null_mut(),
        );
    }
}
