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
    #[cfg(target_os = "linux")]
    install_desktop_entry();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Codesight")
            // Wayland ignores window icons: the desktop (and WSLg, for the
            // Windows taskbar) finds the icon through this ID's .desktop file.
            .with_app_id(APP_ID)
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
        // Keep using the settings saved before the app had an ID, which
        // otherwise would decide the settings folder.
        persistence_path: eframe::storage_dir("AI Code Explainer").map(|d| d.join("app.ron")),
        ..Default::default()
    };
    eframe::run_native(
        "AI Code Explainer",
        options,
        Box::new(|cc| Ok(Box::new(app::ExplainerApp::new(cc)))),
    )
}

const APP_ID: &str = "codesight";

/// Writes the app's icon and a .desktop file named after [`APP_ID`] into
/// ~/.local/share, so Linux desktops and WSLg show the app's icon instead of
/// a generic one. Rewrites them only when they changed (for example after the
/// binary moved); failures only cost the icon, so they are ignored.
#[cfg(target_os = "linux")]
fn install_desktop_entry() {
    use std::path::PathBuf;

    let Some(share) = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    else {
        return;
    };
    let Ok(exe) = std::env::current_exe() else { return };

    let write_if_changed = |path: PathBuf, bytes: &[u8]| {
        if std::fs::read(&path).is_ok_and(|old| old == bytes) {
            return;
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&path, bytes);
    };

    let icon = share.join(format!("icons/hicolor/256x256/apps/{APP_ID}.png"));
    write_if_changed(icon.clone(), include_bytes!("../assets/icon/icon-256.png"));

    let entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Codesight\n\
         Comment=Understand any source file\n\
         Exec=\"{}\"\n\
         Icon={}\n\
         StartupWMClass={APP_ID}\n\
         Categories=Development;\n\
         Terminal=false\n",
        exe.display(),
        icon.display(),
    );
    write_if_changed(share.join(format!("applications/{APP_ID}.desktop")), entry.as_bytes());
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
