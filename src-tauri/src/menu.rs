//! Native menus. On macOS "Settings…" lives in the app menu in the top bar (Ingestr › Settings…),
//! on Windows/Linux in the window's File menu. Custom items are forwarded to the UI as a
//! "menu" event carrying the item id.

use tauri::menu::{Menu, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Runtime};

pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let settings = MenuItemBuilder::with_id("settings", "Settings…").accelerator("CmdOrCtrl+,").build(app)?;
    let open_folder = MenuItemBuilder::with_id("open-folder", "Open Folder…").accelerator("CmdOrCtrl+O").build(app)?;
    let verify = MenuItemBuilder::with_id("verify", "Verify Backup…").accelerator("CmdOrCtrl+Shift+V").build(app)?;
    let history = MenuItemBuilder::with_id("history", "Find in Ingest History…").accelerator("CmdOrCtrl+Shift+F").build(app)?;
    let grid = MenuItemBuilder::with_id("view-grid", "as Grid").accelerator("CmdOrCtrl+Alt+1").build(app)?;
    let list = MenuItemBuilder::with_id("view-list", "as List").accelerator("CmdOrCtrl+Alt+2").build(app)?;
    // Only in builds that can update themselves (cargo feature "updater").
    let updates = MenuItemBuilder::with_id("check-updates", "Check for Updates…").enabled(cfg!(feature = "updater")).build(app)?;

    #[cfg(target_os = "macos")]
    {
        let mut app_menu = SubmenuBuilder::new(app, "Ingestr").about(None);
        if cfg!(feature = "updater") {
            app_menu = app_menu.item(&updates);
        }
        let app_menu = app_menu
            .separator()
            .item(&settings)
            .separator()
            .services()
            .separator()
            .hide()
            .hide_others()
            .show_all()
            .separator()
            .quit()
            .build()?;
        let file = SubmenuBuilder::new(app, "File").item(&open_folder).item(&verify).item(&history).separator().close_window().build()?;
        let edit = SubmenuBuilder::new(app, "Edit").undo().redo().separator().cut().copy().paste().select_all().build()?;
        let view = SubmenuBuilder::new(app, "View").item(&grid).item(&list).separator().fullscreen().build()?;
        let window = SubmenuBuilder::new(app, "Window").minimize().maximize().build()?;
        Menu::with_items(app, &[&app_menu, &file, &edit, &view, &window])
    }

    #[cfg(not(target_os = "macos"))]
    {
        let quit = MenuItemBuilder::with_id("quit", "Quit").accelerator("CmdOrCtrl+Q").build(app)?;
        let file = SubmenuBuilder::new(app, "File")
            .item(&open_folder)
            .item(&verify)
            .item(&history)
            .separator()
            .item(&settings)
            .separator()
            .item(&quit)
            .build()?;
        let edit = SubmenuBuilder::new(app, "Edit").cut().copy().paste().select_all().build()?;
        let view = SubmenuBuilder::new(app, "View").item(&grid).item(&list).build()?;
        if cfg!(feature = "updater") {
            let help = SubmenuBuilder::new(app, "Help").item(&updates).build()?;
            return Menu::with_items(app, &[&file, &edit, &view, &help]);
        }
        Menu::with_items(app, &[&file, &edit, &view])
    }
}

pub fn on_event<R: Runtime>(app: &AppHandle<R>, id: &str) {
    match id {
        "quit" => app.exit(0),
        "settings" | "open-folder" | "verify" | "history" | "view-grid" | "view-list" | "check-updates" => {
            let _ = app.emit("menu", id);
        }
        _ => {}
    }
}

// ------------------------------------------------------------------ quitting during an ingest

use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

/// Set once the user has agreed to quit; lets the next exit request through.
static FORCE_QUIT: AtomicBool = AtomicBool::new(false);
/// A confirmation dialog is already on screen.
static ASKING: AtomicBool = AtomicBool::new(false);

/// True when quitting (or closing the window) must wait for the user's confirmation.
pub fn should_block_quit() -> bool {
    !FORCE_QUIT.load(SeqCst) && crate::ingest::running_jobs() > 0
}

/// Ask whether to quit while ingests are running. On "Quit anyway" the ingests are cancelled
/// (which removes their partial files) and the app exits once they have stopped.
pub fn confirm_quit<R: Runtime>(app: &AppHandle<R>) {
    if ASKING.swap(true, SeqCst) {
        return;
    }
    let n = crate::ingest::running_jobs();
    let what = if n == 1 { "An ingest is".to_string() } else { format!("{n} ingests are") };
    let app = app.clone();
    app.dialog()
        .message(format!(
            "{what} still running. Quitting now cancels {} and the files that are not finished will not be on the destination.",
            if n == 1 { "it" } else { "them" }
        ))
        .title("Quit while ingesting?")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom("Quit Anyway".into(), "Keep Ingesting".into()))
        .show(move |quit| {
            ASKING.store(false, SeqCst);
            if !quit {
                return;
            }
            FORCE_QUIT.store(true, SeqCst);
            std::thread::spawn(move || {
                crate::ingest::cancel_all();
                for _ in 0..50 {
                    if crate::ingest::running_jobs() == 0 {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                app.exit(0);
            });
        });
}
