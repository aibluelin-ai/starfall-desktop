// 星殞大陸桌面版：只是一個殼，遊戲邏輯全部在伺服器，更新遊戲不用重裝桌面版。
// 兩種模式（系統匣切換，會記住）：
// - 底部風景（label "strip"，預設）：貼在工作列上方、和螢幕一樣寬、200px 高、透明、置頂。
//   滑鼠只有在小人、城鎮、資訊框上面時才接收點擊，其他地方直接穿透到後面的桌面。
// - 小卡片（label "mini"）：400×116 的置頂小窗，可以拖曳，位置會記住。
// 完整遊戲（label "main"）：點風景或系統匣時才建立，關掉就釋放記憶體。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindowBuilder,
    WindowEvent,
};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_window_state::{AppHandleExt, StateFlags};

const BASE: &str = "https://07050418.xyz";
const STRIP_H: f64 = 200.0;

/// 勿擾模式：開啟時不跳系統通知（畫面裡的泡泡照常顯示）
struct Dnd(AtomicBool);
/// 目前模式："strip" 或 "mini"
struct Mode(Mutex<String>);
/// 底部風景裡可以點的區域（網頁座標，CSS 像素）：[x, y, 寬, 高]
struct Hits(Mutex<Vec<[f64; 4]>>);
/// 底部風景目前的高度（邏輯像素）：平常 200，展開面板時變高（往上長）
struct StripH(Mutex<f64>);

// ---------- 模式設定檔 ----------

fn mode_file(app: &AppHandle) -> Option<std::path::PathBuf> {
    app.path().app_config_dir().ok().map(|d| d.join("mode.txt"))
}
fn load_mode(app: &AppHandle) -> String {
    mode_file(app)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| s == "mini" || s == "strip")
        .unwrap_or_else(|| "strip".to_string())
}
fn save_mode(app: &AppHandle, mode: &str) {
    if let Some(p) = mode_file(app) {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, mode);
    }
}
fn current_mode(app: &AppHandle) -> String {
    app.state::<Mode>()
        .0
        .lock()
        .map(|m| m.clone())
        .unwrap_or_else(|_| "strip".into())
}

// ---------- 底部風景視窗 ----------

/// 算出底部風景該放的位置（實體像素）：主螢幕工作區（不含工作列／Dock）的最下面
fn strip_rect(app: &AppHandle) -> Option<(PhysicalPosition<i32>, PhysicalSize<u32>)> {
    let m = app.primary_monitor().ok().flatten()?;
    let sf = m.scale_factor();
    let wa = m.work_area();
    let logical = app
        .state::<StripH>()
        .0
        .lock()
        .map(|h| *h)
        .unwrap_or(STRIP_H);
    let h = ((logical * sf).round() as u32).min(wa.size.height);
    let y = wa.position.y + wa.size.height as i32 - h as i32;
    Some((
        PhysicalPosition::new(wa.position.x, y),
        PhysicalSize::new(wa.size.width, h),
    ))
}

fn place_strip(app: &AppHandle) {
    if let (Some(w), Some((pos, size))) = (app.get_webview_window("strip"), strip_rect(app)) {
        let _ = w.set_size(size);
        let _ = w.set_position(pos);
    }
}

fn create_strip(app: &AppHandle) -> tauri::Result<()> {
    if app.get_webview_window("strip").is_some() {
        return Ok(());
    }
    let Ok(url) = format!("{}/strip", BASE).parse::<tauri::Url>() else {
        return Ok(());
    };
    let w = WebviewWindowBuilder::new(app, "strip", WebviewUrl::External(url))
        .title("星殞大陸")
        .inner_size(1200.0, STRIP_H)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .focused(false)
        .visible(false)
        .build()?;
    place_strip(app);
    let _ = w.set_ignore_cursor_events(true);
    w.show()?;
    Ok(())
}

// ---------- 小卡片視窗 ----------

fn create_mini(app: &AppHandle) -> tauri::Result<()> {
    if app.get_webview_window("mini").is_some() {
        return Ok(());
    }
    let first = !app
        .path()
        .app_config_dir()
        .map(|d| d.join(".window-state.json").exists())
        .unwrap_or(false);
    let Ok(url) = format!("{}/mini", BASE).parse::<tauri::Url>() else {
        return Ok(());
    };
    let w = WebviewWindowBuilder::new(app, "mini", WebviewUrl::External(url))
        .title("星殞大陸")
        .inner_size(400.0, 116.0)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .focused(false)
        .build()?;
    // 第一次（還沒有記住位置）：放在主螢幕右下角
    if first {
        if let Ok(Some(m)) = w.primary_monitor() {
            let sf = m.scale_factor();
            let wa = m.work_area();
            let x = wa.position.x + wa.size.width as i32 - (420.0 * sf) as i32;
            let y = wa.position.y + wa.size.height as i32 - (136.0 * sf) as i32;
            let _ = w.set_position(PhysicalPosition::new(x, y));
        }
    }
    Ok(())
}

// ---------- 模式切換、顯示／隱藏 ----------

fn overlay_label(app: &AppHandle) -> &'static str {
    if current_mode(app) == "mini" {
        "mini"
    } else {
        "strip"
    }
}

fn show_overlay(app: &AppHandle) {
    let label = overlay_label(app);
    if app.get_webview_window(label).is_none() {
        let _ = if label == "mini" {
            create_mini(app)
        } else {
            create_strip(app)
        };
    }
    if let Some(w) = app.get_webview_window(label) {
        if label == "strip" {
            place_strip(app);
        }
        let _ = w.show();
    }
}

fn toggle_overlay(app: &AppHandle) {
    let label = overlay_label(app);
    match app.get_webview_window(label) {
        Some(w) if w.is_visible().unwrap_or(false) => {
            let _ = w.hide();
        }
        _ => show_overlay(app),
    }
}

fn set_mode(app: &AppHandle, mode: &str) {
    if let Ok(mut m) = app.state::<Mode>().0.lock() {
        *m = mode.to_string();
    }
    save_mode(app, mode);
    // 關掉另一種模式的視窗（釋放記憶體），打開這一種
    let other = if mode == "mini" { "strip" } else { "mini" };
    if let Some(w) = app.get_webview_window(other) {
        if other == "mini" {
            let _ = app.save_window_state(StateFlags::POSITION);
        }
        let _ = w.destroy();
    }
    show_overlay(app);
}

// ---------- 底部風景的滑鼠穿透 ----------
// 每 50ms 看一次滑鼠位置：在可以點的區域裡就接收點擊，不在就穿透。
// （透明視窗沒辦法逐像素判斷，所以由網頁回報小人、城鎮、資訊框的位置）
fn start_hover_loop(app: AppHandle) {
    std::thread::spawn(move || {
        let mut ignoring = true;
        let mut tick: u32 = 0;
        let mut last_rect: Option<(i32, i32, u32, u32)> = None;
        loop {
            std::thread::sleep(Duration::from_millis(50));
            tick = tick.wrapping_add(1);
            let Some(w) = app.get_webview_window("strip") else {
                ignoring = true;
                continue;
            };
            if !w.is_visible().unwrap_or(false) {
                continue;
            }
            // 每 3 秒檢查一次：解析度、工作列位置改了就重新貼齊
            if tick % 60 == 0 {
                if let Some((pos, size)) = strip_rect(&app) {
                    let r = (pos.x, pos.y, size.width, size.height);
                    if last_rect != Some(r) {
                        last_rect = Some(r);
                        place_strip(&app);
                    }
                }
            }
            let (Ok(cur), Ok(pos), Ok(sf)) =
                (w.cursor_position(), w.outer_position(), w.scale_factor())
            else {
                continue;
            };
            let lx = (cur.x - pos.x as f64) / sf;
            let ly = (cur.y - pos.y as f64) / sf;
            let inside = app
                .state::<Hits>()
                .0
                .lock()
                .map(|h| {
                    h.iter()
                        .any(|r| lx >= r[0] && lx <= r[0] + r[2] && ly >= r[1] && ly <= r[1] + r[3])
                })
                .unwrap_or(false);
            // 狀態改變時切換；另外每秒重設一次，避免和實際狀態對不上
            if inside == ignoring || tick % 20 == 0 {
                ignoring = !inside;
                let _ = w.set_ignore_cursor_events(ignoring);
            }
        }
    });
}

// ---------- 完整遊戲 ----------

/// 打開完整遊戲。path 是站內路徑，例如 "/"、"/#map"、"/#log-123"
fn open_main_window(app: &AppHandle, path: &str) -> tauri::Result<()> {
    let path = if path.starts_with('/') {
        path.to_string()
    } else {
        "/".to_string()
    };
    if let Some(w) = app.get_webview_window("main") {
        // 已經開著：只換分頁（不重新載入）
        if let Some(hash) = path.strip_prefix("/#") {
            let js = format!(
                "location.hash = {};",
                serde_json::to_string(&format!("#{}", hash)).unwrap_or_else(|_| "'#'".into())
            );
            let _ = w.eval(&js);
        }
        let _ = w.unminimize();
        w.show()?;
        w.set_focus()?;
        return Ok(());
    }
    let Ok(url) = format!("{}{}", BASE, path).parse::<tauri::Url>() else {
        return Ok(());
    };
    let w = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
        .title("星殞大陸 Starfall Wastes")
        .inner_size(1280.0, 860.0)
        .min_inner_size(900.0, 600.0)
        .center()
        .build()?;
    let _ = w.set_focus();
    Ok(())
}

// ---------- 給網頁呼叫的指令 ----------

/// 建立視窗的指令要用 async，否則 Windows 上會卡住
#[tauri::command]
async fn open_main(app: AppHandle, path: Option<String>) -> Result<(), String> {
    open_main_window(&app, path.as_deref().unwrap_or("/")).map_err(|e| e.to_string())
}

/// 隱藏目前的風景／小卡片（從系統匣再打開）
#[tauri::command]
fn hide_mini(app: AppHandle) {
    for label in ["mini", "strip"] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.hide();
        }
    }
}

#[tauri::command]
fn notify(app: AppHandle, state: tauri::State<'_, Dnd>, title: String, body: String) {
    if state.0.load(Ordering::Relaxed) {
        return;
    }
    let _ = app.notification().builder().title(title).body(body).show();
}

/// 底部風景展開／收起面板：視窗往上長高（最高 800），展開時拿到鍵盤焦點才能打字聊天
#[tauri::command]
fn set_strip_expanded(app: AppHandle, expanded: bool, height: Option<f64>) {
    let h = if expanded {
        height.unwrap_or(600.0).clamp(STRIP_H, 800.0)
    } else {
        STRIP_H
    };
    if let Ok(mut cur) = app.state::<StripH>().0.lock() {
        *cur = h;
    }
    place_strip(&app);
    if let Some(w) = app.get_webview_window("strip") {
        if expanded {
            let _ = w.set_focus();
        }
    }
}

/// 底部風景回報可以點的區域
#[tauri::command]
fn set_hit_regions(state: tauri::State<'_, Hits>, rects: Vec<[f64; 4]>) {
    if let Ok(mut h) = state.0.lock() {
        *h = rects.into_iter().take(64).collect();
    }
}

// ---------- 系統匣 ----------

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let show_i = MenuItem::with_id(app, "toggle", "顯示／隱藏", true, None::<&str>)?;
    let open_i = MenuItem::with_id(app, "open", "打開遊戲", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let strip_on = current_mode(app) == "strip";
    let strip_i =
        CheckMenuItem::with_id(app, "mode_strip", "底部風景", true, strip_on, None::<&str>)?;
    let mini_i = CheckMenuItem::with_id(app, "mode_mini", "小卡片", true, !strip_on, None::<&str>)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let dnd_i = CheckMenuItem::with_id(
        app,
        "dnd",
        "勿擾模式（不跳系統通知）",
        true,
        false,
        None::<&str>,
    )?;
    let auto_on = app.autolaunch().is_enabled().unwrap_or(false);
    let auto_i = CheckMenuItem::with_id(
        app,
        "autostart",
        "開機自動啟動",
        true,
        auto_on,
        None::<&str>,
    )?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit_i = MenuItem::with_id(app, "quit", "結束星殞大陸", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &show_i, &open_i, &sep1, &strip_i, &mini_i, &sep2, &dnd_i, &auto_i, &sep3, &quit_i,
        ],
    )?;

    let (strip_c, mini_c, dnd_c, auto_c) = (
        strip_i.clone(),
        mini_i.clone(),
        dnd_i.clone(),
        auto_i.clone(),
    );
    let mut tray = TrayIconBuilder::with_id("starfall")
        .tooltip("星殞大陸")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "toggle" => toggle_overlay(app),
            "open" => {
                let a = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = open_main_window(&a, "/");
                });
            }
            "mode_strip" | "mode_mini" => {
                // 兩個選項像單選：點了哪個就切到哪個
                let mode = if event.id.as_ref() == "mode_strip" {
                    "strip"
                } else {
                    "mini"
                };
                let _ = strip_c.set_checked(mode == "strip");
                let _ = mini_c.set_checked(mode == "mini");
                let a = app.clone();
                let m = mode.to_string();
                tauri::async_runtime::spawn(async move {
                    set_mode(&a, &m);
                });
            }
            "dnd" => {
                let on = dnd_c.is_checked().unwrap_or(false);
                app.state::<Dnd>().0.store(on, Ordering::Relaxed);
            }
            "autostart" => {
                let want = auto_c.is_checked().unwrap_or(false);
                let al = app.autolaunch();
                let _ = if want { al.enable() } else { al.disable() };
            }
            "quit" => {
                let _ = app.save_window_state(StateFlags::POSITION);
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_overlay(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

fn main() {
    tauri::Builder::default()
        // 已經開著時再點一次圖示：不開第二個，直接把風景／小卡片叫出來
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_overlay(app);
        }))
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_state_flags(StateFlags::POSITION)
                .with_denylist(&["strip", "main"])
                .build(),
        )
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            None,
        ))
        .manage(Dnd(AtomicBool::new(false)))
        .manage(Mode(Mutex::new("strip".into())))
        .manage(Hits(Mutex::new(Vec::new())))
        .manage(StripH(Mutex::new(STRIP_H)))
        .invoke_handler(tauri::generate_handler![
            open_main,
            hide_mini,
            notify,
            set_hit_regions,
            set_strip_expanded
        ])
        .setup(|app| {
            let handle = app.handle().clone();
            let mode = load_mode(&handle);
            if let Ok(mut m) = handle.state::<Mode>().0.lock() {
                *m = mode;
            }
            show_overlay(&handle);
            build_tray(&handle)?;
            start_hover_loop(handle.clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            // 關閉風景／小卡片＝隱藏（從系統匣再打開）；完整遊戲視窗照常關閉、釋放記憶體
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "mini" || window.label() == "strip" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("星殞大陸桌面版啟動失敗")
        .run(|_app, event| {
            // 完整遊戲視窗關掉時不要結束程式（風景／小卡片可能是隱藏的）
            if let tauri::RunEvent::ExitRequested { code, api, .. } = event {
                if code.is_none() {
                    api.prevent_exit();
                }
            }
        });
}
