//! Native menus. On macOS "Settings…" lives in the app menu in the top bar (Ingestr › Settings…),
//! on Windows/Linux in the window's File menu. Custom items are forwarded to the UI as a
//! "menu" event carrying the item id.

use tauri::menu::{Menu, MenuItemBuilder, SubmenuBuilder};
use tauri::{AppHandle, Emitter, Runtime};

pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<Menu<R>> {
    let settings = MenuItemBuilder::with_id("settings", "Settings…").accelerator("CmdOrCtrl+,").build(app)?;
    let open_folder = MenuItemBuilder::with_id("open-folder", "Open Folder…").accelerator("CmdOrCtrl+O").build(app)?;
    let grid = MenuItemBuilder::with_id("view-grid", "as Grid").accelerator("CmdOrCtrl+Alt+1").build(app)?;
    let list = MenuItemBuilder::with_id("view-list", "as List").accelerator("CmdOrCtrl+Alt+2").build(app)?;

    #[cfg(target_os = "macos")]
    {
        let app_menu = SubmenuBuilder::new(app, "Ingestr")
            .about(None)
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
        let file = SubmenuBuilder::new(app, "File").item(&open_folder).separator().close_window().build()?;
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
            .separator()
            .item(&settings)
            .separator()
            .item(&quit)
            .build()?;
        let edit = SubmenuBuilder::new(app, "Edit").cut().copy().paste().select_all().build()?;
        let view = SubmenuBuilder::new(app, "View").item(&grid).item(&list).build()?;
        Menu::with_items(app, &[&file, &edit, &view])
    }
}

pub fn on_event<R: Runtime>(app: &AppHandle<R>, id: &str) {
    match id {
        "quit" => app.exit(0),
        "settings" | "open-folder" | "view-grid" | "view-list" => {
            let _ = app.emit("menu", id);
        }
        _ => {}
    }
}
