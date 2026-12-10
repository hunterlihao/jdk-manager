mod config;
mod scanner;
mod switcher;

use config::{Config, SwitchMode};
use scanner::JdkInfo;
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, WindowEvent, Wry};

pub struct AppState {
    config: Mutex<Config>,
    cache: Mutex<Vec<JdkInfo>>,
    tray: Mutex<Option<TrayIcon<Wry>>>,
}

fn collect_jdks(cfg: &Config) -> Vec<JdkInfo> {
    let mut list = scanner::scan(&cfg.scan_dirs, &cfg.ignored_paths);
    let current = switcher::current_target(cfg);
    for jdk in &mut list {
        jdk.is_current = current
            .as_ref()
            .is_some_and(|c| switcher::same_path(c, &jdk.path));
    }
    list
}

fn rescan(app: &AppHandle) -> Vec<JdkInfo> {
    let state = app.state::<AppState>();
    let cfg = state.config.lock().unwrap().clone();
    let list = collect_jdks(&cfg);
    *state.cache.lock().unwrap() = list.clone();
    let _ = app.emit("jdks-updated", &list);
    let _ = refresh_tray(app, &list);
    list
}

fn switch_by_id(
    app: &AppHandle,
    id: &str,
    mode: Option<SwitchMode>,
) -> Result<switcher::SwitchReport, String> {
    let state = app.state::<AppState>();
    let mut cfg = state.config.lock().unwrap().clone();
    if let Some(m) = mode {
        cfg.mode = m;
    }

    let cached = state.cache.lock().unwrap().clone();
    let list = if cached.is_empty() {
        collect_jdks(&cfg)
    } else {
        cached
    };
    let jdk = list
        .into_iter()
        .find(|j| j.id == id)
        .ok_or_else(|| "未找到该 JDK，请重新扫描".to_string())?;

    let report = switcher::switch_to(&cfg, Path::new(&jdk.path))?;

    cfg.current_id = Some(jdk.id.clone());
    cfg.pending_id = if report.need_admin {
        Some(jdk.id.clone())
    } else {
        None
    };
    config::save(&cfg)?;
    *state.config.lock().unwrap() = cfg.clone();

    let updated = collect_jdks(&cfg);
    *state.cache.lock().unwrap() = updated.clone();
    let _ = app.emit("jdks-updated", &updated);
    let _ = refresh_tray(app, &updated);
    Ok(report)
}

fn refresh_tray(app: &AppHandle, list: &[JdkInfo]) -> tauri::Result<()> {
    let state = app.state::<AppState>();
    let guard = state.tray.lock().unwrap();
    if let Some(tray) = guard.as_ref() {
        let menu = build_menu(app, list)?;
        tray.set_menu(Some(menu))?;
    }
    Ok(())
}

fn build_menu(app: &AppHandle, jdks: &[JdkInfo]) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    if jdks.is_empty() {
        menu.append(&MenuItem::with_id(app, "empty", "未发现 JDK", false, None::<&str>)?)?;
    } else {
        for jdk in jdks {
            let label = format!(
                "{}  {}  {}",
                jdk.version,
                jdk.vendor,
                if jdk.is_jdk { "JDK" } else { "JRE" }
            );
            menu.append(&CheckMenuItem::with_id(
                app,
                format!("jdk:{}", jdk.id),
                label,
                true,
                jdk.is_current,
                None::<&str>,
            )?)?;
        }
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, "open", "打开主窗口", true, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "rescan", "重新扫描", true, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?)?;
    Ok(menu)
}

fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn handle_menu(app: &AppHandle, id: &str) {
    match id {
        "quit" => app.exit(0),
        "open" => show_main(app),
        "rescan" => {
            rescan(app);
        }
        other if other.starts_with("jdk:") => {
            let jdk_id = other.trim_start_matches("jdk:");
            if let Err(err) = switch_by_id(app, jdk_id, None) {
                let _ = app.emit("switch-error", err);
            }
        }
        _ => {}
    }
}

#[tauri::command]
fn scan_jdks(app: AppHandle) -> Vec<JdkInfo> {
    rescan(&app)
}

#[tauri::command]
fn get_config(app: AppHandle) -> Config {
    app.state::<AppState>().config.lock().unwrap().clone()
}

#[tauri::command]
fn save_config(app: AppHandle, config: Config) -> Result<Config, String> {
    config::save(&config)?;
    {
        let state = app.state::<AppState>();
        *state.config.lock().unwrap() = config.clone();
    }
    rescan(&app);
    Ok(config)
}

#[tauri::command]
fn set_default(
    app: AppHandle,
    id: String,
    mode: Option<SwitchMode>,
) -> Result<switcher::SwitchReport, String> {
    switch_by_id(&app, &id, mode)
}

#[tauri::command]
fn get_java_home() -> Option<String> {
    switcher::effective_java_home()
}

#[tauri::command]
fn open_in_explorer(path: String) -> Result<(), String> {
    Command::new("explorer")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("打开目录失败：{e}"))
}

#[tauri::command]
fn is_elevated() -> bool {
    switcher::is_elevated()
}

/// 以管理员身份重新启动自身（UAC 提权），成功后退出当前实例
#[tauri::command]
fn restart_as_admin(app: AppHandle) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;

    let exe = std::env::current_exe().map_err(|e| format!("获取程序路径失败：{e}"))?;
    let verb: Vec<u16> = "runas".encode_utf16().chain(std::iter::once(0)).collect();
    let file: Vec<u16> = exe
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    if (result as isize) <= 32 {
        return Err("请求管理员权限失败（可能被用户取消）".to_string());
    }
    app.exit(0);
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let cfg = config::load();
            let list = collect_jdks(&cfg);
            app.manage(AppState {
                config: Mutex::new(cfg),
                cache: Mutex::new(list.clone()),
                tray: Mutex::new(None),
            });

            let handle = app.handle().clone();
            let menu = build_menu(&handle, &list)?;
            let icon = app.default_window_icon().cloned().expect("缺少应用图标");

            let tray = TrayIconBuilder::with_id("main-tray")
                .icon(icon)
                .tooltip("JDK Manager")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| handle_menu(app, event.id().0.as_str()))
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;

            *app.state::<AppState>().tray.lock().unwrap() = Some(tray);

            // 提权重启后自动补完上次被系统级 PATH 阻塞的切换
            let pending = app.state::<AppState>().config.lock().unwrap().pending_id.clone();
            if let Some(id) = pending {
                if switcher::is_elevated() {
                    let _ = switch_by_id(&handle, &id, None);
                }
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            scan_jdks,
            get_config,
            save_config,
            set_default,
            get_java_home,
            open_in_explorer,
            is_elevated,
            restart_as_admin
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
