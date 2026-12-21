pub mod commands;
pub mod calendar;
pub use powertodo_core::{domain, error, store};
pub mod platform;
pub mod scheduler;
pub mod sync;
// `tauri::tray` exists only with cfg(desktop).
#[cfg(desktop)]
pub mod tray;
pub mod window;

use tauri::{Emitter, Manager};

use commands::AppState;

/// Id of the app menu's own Quit item (macOS).
#[cfg(target_os = "macos")]
const QUIT_MENU_ID: &str = "powertodo-quit";

/// Tauri's default macOS menu, except that the app menu's Quit is our own item. The predefined
/// Quit sends `terminate:`, which tao reports only as `RunEvent::Exit` (no `ExitRequested`), so
/// held projects could not be asked about. Our item goes through `on_menu_event` instead. The
/// other menus (Edit's copy / paste / undo, Window) stay as they are, so text editing shortcuts
/// keep working. Windows / Linux have no default menu; their window close goes through
/// `CloseRequested`.
#[cfg(target_os = "macos")]
fn app_menu(handle: &tauri::AppHandle) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{AboutMetadata, Menu, MenuItem, PredefinedMenuItem, Submenu};

    let menu = Menu::default(handle)?;
    // The first submenu of the default menu is the app menu (About … Quit). Rebuild it with the
    // same items and our Quit.
    menu.remove_at(0)?;
    let pkg = handle.package_info();
    let config = handle.config();
    let about = AboutMetadata {
        name: Some(pkg.name.clone()),
        version: Some(pkg.version.to_string()),
        copyright: config.bundle.copyright.clone(),
        authors: config.bundle.publisher.clone().map(|p| vec![p]),
        ..Default::default()
    };
    let quit = MenuItem::with_id(
        handle,
        QUIT_MENU_ID,
        "PowerToDo を終了",
        true,
        Some("CmdOrCtrl+Q"),
    )?;
    let app_submenu = Submenu::with_items(
        handle,
        pkg.name.clone(),
        true,
        &[
            &PredefinedMenuItem::about(handle, None, Some(about))?,
            &PredefinedMenuItem::separator(handle)?,
            &PredefinedMenuItem::services(handle, None)?,
            &PredefinedMenuItem::separator(handle)?,
            &PredefinedMenuItem::hide(handle, None)?,
            &PredefinedMenuItem::hide_others(handle, None)?,
            &PredefinedMenuItem::separator(handle)?,
            &quit,
        ],
    )?;
    menu.prepend(&app_submenu)?;
    Ok(menu)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Before any HTTP client of the sync is built (reqwest has no provider of its own).
    sync::tls::install_crypto_provider();
    let builder = tauri::Builder::default();
    // One app per user (仕様 §9): with close-to-tray, launching the app again while it runs
    // hidden would start a second scheduler and a second saver on the same xlsx files. The
    // second launch exits and the running one shows its window instead. Must be the first
    // plugin (the plugin's README: plugins run in the order they are added).
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
        window::show_main_window(app);
    }));
    // Updates are checked and installed by the commands in `commands::update`; the page gets no
    // `updater:*` permission.
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    // Start at login (resident sync spec 2): driven from `commands::autostart`.
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_autostart::Builder::new().build());
    // The window opens at the size and place it had when the app last quit. Visibility is left out:
    // the tray and autostart decide whether it shows.
    #[cfg(desktop)]
    let builder = builder.plugin(
        tauri_plugin_window_state::Builder::new()
            .with_state_flags(
                tauri_plugin_window_state::StateFlags::SIZE
                    | tauri_plugin_window_state::StateFlags::POSITION
                    | tauri_plugin_window_state::StateFlags::MAXIMIZED,
            )
            .build(),
    );
    #[cfg(target_os = "macos")]
    let builder = builder.menu(app_menu).on_menu_event(|handle, event| {
        if event.id() == QUIT_MENU_ID {
            window::request_quit(handle);
        }
    });
    let app = builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        // Network changes and the login sheet on iOS; does nothing elsewhere.
        .plugin(tauri_plugin_powertodo_ios::init())
        .setup(|app| {
            let dir = platform::app_data_dir(app.handle())?;
            app.manage(AppState::new(dir));
            // Buttons and the action handler first: notifications shown before a handler
            // exists report no clicks.
            scheduler::register(app.handle());
            scheduler::start(app.handle().clone());
            commands::start_sync(app.handle());
            // After the settings are loaded (by `start_sync`).
            commands::autostart::reconcile_at_startup(app.handle());
            #[cfg(mobile)]
            {
                use tauri_plugin_powertodo_ios::PowerToDoIosExt;
                let handle = app.handle().clone();
                if let Err(e) = app.powertodo_ios().on_path_change(move |info| {
                    commands::sync::on_network_changed(&handle, &info);
                }) {
                    eprintln!("network monitor: {e}");
                }
                commands::health::on_launch(app.handle());
            }
            #[cfg(desktop)]
            tray::setup(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_state,
            commands::set_data_dir,
            commands::watch_status,
            commands::platform_info,
            commands::pick_folder,
            commands::reveal_data_dir,
            commands::retry_save,
            commands::list_projects,
            commands::get_project,
            commands::reload_project,
            commands::create_project,
            commands::rename_project,
            commands::delete_project,
            commands::add_section,
            commands::rename_section,
            commands::reorder_sections,
            commands::add_task,
            commands::update_task,
            commands::complete_task,
            commands::delete_task,
            commands::duplicate_task,
            commands::docs::list_docs,
            commands::docs::read_doc,
            commands::docs::create_doc,
            commands::docs::save_doc,
            commands::docs::delete_doc,
            commands::productivity::productivity_summary,
            commands::health::health_status,
            commands::health::health_request,
            commands::health::health_refresh,
            commands::health::health_days,
            commands::journal::journal_days,
            commands::journal::journal_save,
            commands::journal::journal_auto,
            commands::productivity::productivity_settings,
            commands::productivity::set_productivity_settings,
            commands::comments::list_comments,
            commands::comments::comment_counts,
            commands::comments::add_comment,
            commands::comments::edit_comment,
            commands::comments::delete_comment,
            commands::comments::list_note_files,
            commands::comments::attachment_counts,
            commands::comments::attach_to_note,
            commands::comments::detach_from_note,
            commands::attachments::add_attachment,
            commands::attachments::read_attachment,
            commands::attachments::open_attachment,
            commands::attachments::reveal_attachment,
            commands::attachments::save_attachment_as,
            commands::attachments::attachment_usage,
            commands::move_task,
            commands::reorder_tasks,
            commands::move_task_within,
            commands::reorder_projects,
            commands::update_project,
            commands::set_project_favorite,
            commands::set_project_archived,
            commands::open_project_file,
            commands::reveal_project_file,
            commands::set_today_order,
            commands::quick_add,
            commands::parse_quick_add,
            commands::parse_due_text,
            commands::parse_recurrence,
            commands::summarize_recurrence,
            commands::settings,
            commands::update_settings,
            commands::start_view,
            commands::set_start_view,
            commands::icon_badge,
            commands::set_icon_badge,
            commands::view_options,
            commands::set_view_option,
            commands::today_view,
            commands::upcoming_view,
            commands::label_view,
            commands::labels,
            commands::add_label,
            commands::update_label,
            commands::rename_label,
            commands::delete_label,
            commands::reschedule_overdue,
            commands::search,
            commands::counts,
            commands::resolve_external_change,
            commands::held_projects,
            commands::quit,
            commands::snooze_reminder,
            commands::pending_reminders,
            commands::notification_permission,
            commands::request_notification_permission,
            commands::show_main_window,
            commands::sync::sync_settings,
            commands::sync::set_sync_backend,
            commands::sync::tailnet_status,
            commands::sync::tailnet_login,
            commands::sync::tailnet_logout,
            commands::sync::tailnet_retry,
            commands::sync::tailnet_reset,
            commands::sync::nas_check,
            commands::sync::nas_disconnect,
            commands::sync::sync_now,
            commands::sync::sync_status,
            commands::sync::sync_recover,
            commands::sync::google_login,
            commands::sync::google_login_cancel,
            commands::calendar::calendar_accounts,
            commands::calendar::calendar_login,
            commands::calendar::calendar_logout,
            commands::calendar::calendar_calendars,
            commands::calendar::calendar_links,
            commands::calendar::calendar_set_links,
            commands::calendar::calendar_events,
            commands::calendar::open_web_link,
            commands::notify_check::notification_check,
            commands::notify_check::notification_test,
            commands::sync::google_logout,
            commands::update::update_status,
            commands::update::update_check,
            commands::update::update_install,
            commands::update::set_update_auto_check,
            commands::autostart::autostart_status,
            commands::autostart::set_autostart,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    // tao reports one `Resumed` right after launch (seen in the simulator): the start-up sync
    // covers it. Later ones are returns from the background.
    #[cfg(mobile)]
    let launched = std::sync::atomic::AtomicBool::new(false);
    app.run(move |handle, event| match event {
        // iOS: the app came back to the front (`applicationWillEnterForeground`; tao reports it
        // as a window event). `RunEvent::Resumed` is the event loop waking up, not this.
        #[cfg(mobile)]
        tauri::RunEvent::WindowEvent {
            event: tauri::WindowEvent::Resumed,
            ..
        } => {
            if launched.swap(true, std::sync::atomic::Ordering::SeqCst) {
                commands::sync::on_resumed(handle);
                scheduler::on_resumed(handle);
                commands::health::refresh_in_background(handle, false);
            }
        }
        // iOS: going to the background. Nothing is closed (spec 3.4): the proxy is checked on
        // the next run; the edits are written now because the process may be stopped.
        #[cfg(mobile)]
        tauri::RunEvent::WindowEvent {
            event: tauri::WindowEvent::Suspended,
            ..
        } => {
            if let Some(state) = handle.try_state::<AppState>() {
                state.flush_all();
            }
            scheduler::on_suspended(handle);
        }
        // Quitting (Cmd+Q, or the last window closing) must not drop an external change the
        // user has not decided about: keep running and let the UI ask. The `quit` command exits
        // with a code, which is let through.
        tauri::RunEvent::ExitRequested { api, code, .. } => {
            if code.is_none()
                && let Some(state) = handle.try_state::<AppState>()
            {
                let held = state.held_projects();
                if !held.is_empty() {
                    api.prevent_exit();
                    let _ = handle.emit("exit-blocked", held);
                }
            }
        }
        // Closing the main window hides it (kept in the tray / Dock) unless the user turned that
        // off; then it ends the app, after asking about held projects while the page can still
        // ask. See `tray::close_policy`.
        #[cfg(desktop)]
        tauri::RunEvent::WindowEvent {
            label,
            event: tauri::WindowEvent::CloseRequested { api, .. },
            ..
        } if label == window::MAIN_WINDOW => tray::on_close_requested(handle, &api),
        // Dock icon click while no window is visible (macOS).
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } => window::show_main_window(handle),
        // Edits are written 1 s after the last change; do not lose the last second on quit.
        // Edits that cannot be written to their own file (held, or the file changed on disk)
        // go to a recovery copy in `archive/` (in `<app data>/recovery/` when `archive/` cannot
        // be written): the Dock's Quit or a logout reaches only this event, without
        // `ExitRequested`, so the UI never got to ask.
        tauri::RunEvent::Exit => {
            if let Some(state) = handle.try_state::<AppState>() {
                state.flush_all();
            }
            // The Tailscale sidecar ends with our end of its stdin anyway; this is quicker.
            commands::sync::shutdown(handle);
        }
        _ => {}
    });
}
