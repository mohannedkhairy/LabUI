//! LabUI desktop shell — M1 tail.
//!
//! Lifecycle: first run opens the adoption wizard (setup window); after the
//! user picks a data dir (and optionally stops the Python service) the shell
//! spawns the Rust engine (sidecar in production, workspace binary in dev)
//! and opens the main window. Tray icon keeps scheduled jobs alive;
//! single-instance + autostart plugins; engine dies with the shell via the
//! stdin-pipe watchdog.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod manuscript_links;

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use rand::Rng;
use serde::{Deserialize, Serialize};
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent,
};

struct EngineChild(Mutex<Option<Child>>);
struct PendingUpdate(Mutex<Option<tauri_plugin_updater::Update>>);
static QUITTING: AtomicBool = AtomicBool::new(false);
static UPDATING: AtomicBool = AtomicBool::new(false);
static CONFIG_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AppearancePreference {
    mode: String,
    palette: String,
    font: String,
    bg: String,
}

impl AppearancePreference {
    fn valid(&self) -> bool {
        ["light", "dark", "system"].contains(&self.mode.as_str())
            && ["bench", "sage", "harbor", "plum", "ochre", "graphite"].contains(&self.palette.as_str())
            && ["editorial", "system", "classic", "plex", "readable", "modern"].contains(&self.font.as_str())
            && ["grid", "dots", "plain"].contains(&self.bg.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ShellConfig {
    #[serde(default)]
    standalone: bool,
    #[serde(default)]
    adopted: bool,
    #[serde(default)]
    data_dir: String,
    #[serde(default)]
    allow_writes: bool,
    #[serde(default = "yes")]
    minimize_to_tray: bool,
    #[serde(default)]
    autostart: bool,
    #[serde(default)]
    appearance: Option<AppearancePreference>,
    #[serde(default)]
    gen_model: String,
    #[serde(default)]
    gen_provider: String,
}

fn yes() -> bool {
    true
}

impl Default for ShellConfig {
    fn default() -> Self {
        Self {
            standalone: true,
            adopted: false,
            data_dir: String::new(),
            allow_writes: false,
            minimize_to_tray: true,
            autostart: false,
            appearance: None,
            gen_model: String::new(),
            gen_provider: String::new(),
        }
    }
}

fn config_path() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
        return PathBuf::from(xdg).join("labui-desktop").join("config.json");
    }
    #[cfg(target_os = "windows")]
    {
        // Packaged Windows apps may run without HOME/XDG_CONFIG_HOME. Prefer
        // the per-user profile rather than resolving relative to the working
        // directory (which changes between launches).
        if let Some(appdata) = std::env::var_os("APPDATA").filter(|value| !value.is_empty()) {
            return PathBuf::from(appdata).join("labui-desktop").join("config.json");
        }
        if let Some(profile) = std::env::var_os("USERPROFILE").filter(|value| !value.is_empty()) {
            return PathBuf::from(profile).join("AppData").join("Roaming").join("labui-desktop").join("config.json");
        }
    }
    let base = std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(|home| PathBuf::from(home).join(".config"))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("labui-desktop").join("config.json")
}

fn load_config() -> ShellConfig {
    std::fs::read_to_string(config_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_config(cfg: &ShellConfig) -> Result<(), String> {
    let path = config_path();
    save_config_at(cfg, &path)
}

fn save_config_at(cfg: &ShellConfig, path: &std::path::Path) -> Result<(), String> {
    use std::io::Write;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(|e| e.to_string())?;
    tmp.write_all(serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?.as_bytes()).map_err(|e| e.to_string())?;
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}

fn fresh_data_dir(app: &tauri::AppHandle) -> PathBuf {
    app.path().app_local_data_dir().expect("application data directory").join("library")
}

/// Defaults offered by the wizard: the Python install's labui.env.
fn labui_env_defaults() -> (String, String) {
    let home = std::env::var("HOME").unwrap_or_default();
    let path = PathBuf::from(home).join(".config/labui/labui.env");
    let mut data_dir = String::new();
    let mut lm_url = String::new();
    if let Ok(text) = std::fs::read_to_string(path) {
        for line in text.lines() {
            let line = line.trim();
            if let Some(v) = line.strip_prefix("LABUI_DATA_DIR=") {
                data_dir = v.trim_matches('"').to_string();
            }
            if let Some(v) = line.strip_prefix("LM_STUDIO_URL=") {
                lm_url = v.trim_matches('"').to_string();
            }
        }
    }
    (data_dir, lm_url)
}

fn python_service_active() -> bool {
    #[cfg(target_os = "linux")]
    {
        Command::new("systemctl")
            .args(["--user", "is-active", "labui"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "active")
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

#[cfg(debug_assertions)]
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn engine_binary() -> Result<PathBuf, String> {
    #[cfg(debug_assertions)]
    {
        if let Ok(p) = std::env::var("LABUI_ENGINE_BIN") {
            return Ok(PathBuf::from(p));
        }
        for profile in ["debug", "release"] {
            let p = repo_root().join("engine").join("target").join(profile).join(format!("labui-engine{}", std::env::consts::EXE_SUFFIX));
            if p.is_file() {
                return Ok(p);
            }
        }
    }
    // Production: Tauri places externalBin next to the main executable.
    if let Ok(exe) = std::env::current_exe() {
        let beside = exe.parent().unwrap().join(format!("labui-engine{}", std::env::consts::EXE_SUFFIX));
        if beside.exists() {
            return Ok(beside);
        }
    }
    Err("The LabUI engine is missing from this installation.".into())
}

fn spa_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    // Production: bundled resources; dev: workspace frontend/dist.
    if let Ok(res) = app.path().resource_dir() {
        let bundled = res.join("spa");
        if bundled.join("index.html").exists() {
            return Ok(bundled);
        }
    }
    #[cfg(debug_assertions)]
    {
        let dev = repo_root().join("frontend").join("dist");
        if dev.join("index.html").is_file() { return Ok(dev); }
    }
    Err("The LabUI interface is missing from this installation.".into())
}

fn ort_runtime_path(app: &tauri::AppHandle) -> Option<PathBuf> {
    let dir = app.path().resource_dir().ok()?.join("onnxruntime");
    ["onnxruntime.dll", "libonnxruntime.dylib", "libonnxruntime.so"]
        .into_iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
}

fn random_token() -> String {
    rand::rng()
        .sample_iter(&rand::distr::Alphanumeric)
        .take(48)
        .map(char::from)
        .collect()
}

fn connect_child(child: &mut Child, token: &str) -> Option<u16> {
    // The engine binds port zero itself; never trust an unrelated listener
    // that happens to occupy a previously probed free port.
    writeln!(child.stdin.as_mut()?, "{token}").ok()?;
    let stdout = child.stdout.take()?;
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(port) = line.strip_prefix("LABUI_PORT=").and_then(|p| p.parse::<u16>().ok()) {
                let _ = send.send(port);
                break;
            }
        }
    });
    receive.recv_timeout(Duration::from_secs(30)).ok().filter(|p| *p != 0)
}

fn shutdown_child(child: &mut Child) -> std::io::Result<std::process::ExitStatus> {
    // Let the engine drain current HTTP writes before releasing the library.
    drop(child.stdin.take());
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_secs(5) {
        if let Some(status) = child.try_wait()? { return Ok(status); }
        std::thread::sleep(Duration::from_millis(30));
    }
    child.kill()?;
    child.wait()
}

fn stop_engine(app: &tauri::AppHandle) {
    let state = app.state::<EngineChild>();
    let mut slot = state.0.lock().unwrap();
    if let Some(mut child) = slot.take() {
        if let Err(err) = shutdown_child(&mut child) {
            eprintln!("Could not complete engine shutdown: {err}");
        }
    }
}

fn spawn_engine(app: &tauri::AppHandle, cfg: &ShellConfig) -> Result<(u16, String), String> {
    let state = app.state::<EngineChild>();
    let mut slot = state.0.lock().unwrap();
    if slot.is_some() { return Err("A library is already open.".into()); }
    let token = random_token();
    let mut cmd = Command::new(engine_binary()?);
    cmd.arg("serve")
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg("0")
        .arg("--token-stdin")
        .arg("--spa")
        .arg(spa_dir(app)?)
        .arg("--watch-stdin")
        .stdout(std::process::Stdio::piped())
        .stdin(std::process::Stdio::piped());
    if !cfg.data_dir.is_empty() {
        cmd.arg("--data-dir").arg(&cfg.data_dir);
    }
    if cfg.standalone {
        cmd.arg("--standalone");
    }
    // Recheck on every launch; a previously adopted library can subsequently
    // be reopened by the legacy service.
    let independent_library = cfg.standalone
        && PathBuf::from(&cfg.data_dir) == fresh_data_dir(app);
    if cfg.allow_writes && (independent_library || !python_service_active()) {
        cmd.arg("--allow-writes");
    }
    if std::env::var_os("ORT_DYLIB_PATH").is_none() {
        if let Some(path) = ort_runtime_path(app) {
            cmd.env("ORT_DYLIB_PATH", path);
        }
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| format!("Cannot launch LabUI engine: {e}"))?;
    let Some(port) = connect_child(&mut child, &token) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err("LabUI engine did not start. Check the library lock and model settings.".into());
    };
    *slot = Some(child);
    Ok((port, token))
}

fn library_capability(origin: &str) -> tauri::ipc::CapabilityBuilder {
    // Tauri treats the sidecar SPA as remote. Bind its commands to this
    // launch's port and keep adoption exclusive to the bundled wizard.
    tauri::ipc::CapabilityBuilder::new("library-window")
        .window("main")
        .local(false)
        .remote(origin.to_owned())
        .permission("core:default")
        .permission("allow-library-window")
}

fn open_main(app: &tauri::AppHandle, port: u16, token: &str) -> tauri::Result<()> {
    let url = format!("http://127.0.0.1:{port}");
    app.add_capability(library_capability(&url))?;
    let init = format!("if (window.top === window && location.origin === {url:?} && !location.pathname.startsWith('/api/')) {{ window.__LABUI__ = {{ token: {token:?} }}; }}");
    WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url.parse().unwrap()))
        .on_navigation(move |to| to.origin().ascii_serialization() == url && !to.path().starts_with("/api/"))
        .title("LabUI")
        .inner_size(1280.0, 860.0)
        .initialization_script(&init)
        .build()?;
    Ok(())
}

// ── Tauri commands (wizard + settings) ──────────────────────────────────────

#[tauri::command]
fn setup_state(app: tauri::AppHandle) -> serde_json::Value {
    let cfg = load_config();
    let (legacy_dir, _) = labui_env_defaults();
    let data_default = fresh_data_dir(&app).to_string_lossy().into_owned();
    serde_json::json!({
        "adopted": cfg.adopted,
        "data_dir": if cfg.data_dir.is_empty() { data_default.clone() } else { cfg.data_dir.clone() },
        "data_dir_default": data_default,
        "existing_data_dir_default": legacy_dir,
        "lm_studio_url": "http://localhost:1234/v1",
        "python_active": python_service_active(),
        "minimize_to_tray": cfg.minimize_to_tray,
        "autostart": cfg.autostart,
    })
}

fn finish_setup(app: &tauri::AppHandle, cfg: &ShellConfig) -> Result<(), String> {
    let (port, token) = spawn_engine(app, cfg)?;
    if let Err(error) = save_config(cfg).and_then(|_| open_main(app, port, &token).map_err(|e| e.to_string())) {
        stop_engine(app);
        return Err(error);
    }
    if let Some(w) = app.get_webview_window("setup") { let _ = w.close(); }
    Ok(())
}

#[tauri::command]
async fn setup_new(app: tauri::AppHandle, window: tauri::WebviewWindow) -> Result<(), String> {
    let _guard = CONFIG_LOCK.lock().map_err(|e| e.to_string())?;
    if window.label() != "setup" || app.get_webview_window("main").is_some() {
        return Err("Library setup is already complete.".into());
    }
    let data_dir = fresh_data_dir(&app);
    std::fs::create_dir_all(&data_dir).map_err(|e| e.to_string())?;
    let mut cfg = load_config();
    cfg.adopted = true;
    cfg.standalone = true;
    cfg.allow_writes = true;
    cfg.data_dir = data_dir.to_string_lossy().into_owned();
    finish_setup(&app, &cfg)
}

#[tauri::command]
async fn setup_adopt(app: tauri::AppHandle, window: tauri::WebviewWindow, data_dir: String, stop_python: bool) -> Result<(), String> {
    let _guard = CONFIG_LOCK.lock().map_err(|e| e.to_string())?;
    if window.label() != "setup" || app.get_webview_window("main").is_some() {
        return Err("Library setup is already complete.".into());
    }
    let dir = PathBuf::from(&data_dir);
    if !dir.is_absolute() || !dir.is_dir() {
        return Err("Select an existing library using its full path.".into());
    }
    if stop_python {
        #[cfg(target_os = "linux")]
        {
            let out = Command::new("systemctl")
                .args(["--user", "stop", "labui", "labui-findings-sweep"])
                .output()
                .map_err(|e| e.to_string())?;
            if !out.status.success() {
                return Err(format!("systemctl stop failed: {}", String::from_utf8_lossy(&out.stderr)));
            }
        }
    }
    let mut cfg = load_config();
    cfg.adopted = true;
    cfg.standalone = false;
    cfg.data_dir = data_dir;
    // Single-writer rule: disk writes only once the Python service is stopped.
    cfg.allow_writes = !python_service_active();
    finish_setup(&app, &cfg)
}

#[tauri::command]
fn settings_set(app: tauri::AppHandle, minimize_to_tray: bool, autostart: bool) -> Result<(), String> {
    let _guard = CONFIG_LOCK.lock().map_err(|e| e.to_string())?;
    let mut cfg = load_config();
    cfg.minimize_to_tray = minimize_to_tray;
    cfg.autostart = autostart;
    use tauri_plugin_autostart::ManagerExt;
    let launcher = app.autolaunch();
    if autostart {
        launcher.enable().map_err(|e| e.to_string())?;
    } else {
        launcher.disable().map_err(|e| e.to_string())?;
    }
    save_config(&cfg)?;
    Ok(())
}

#[tauri::command]
fn ui_preferences_get() -> serde_json::Value {
    let cfg = load_config();
    serde_json::json!({"appearance": cfg.appearance, "gen_model": cfg.gen_model, "gen_provider": cfg.gen_provider})
}

#[tauri::command]
fn ui_preferences_set(appearance: Option<AppearancePreference>, gen_model: Option<String>, gen_provider: Option<String>) -> Result<(), String> {
    if appearance.as_ref().is_some_and(|a| !a.valid()) {
        return Err("Unsupported appearance choice".into());
    }
    if gen_model.as_ref().is_some_and(|m| m.len() > 4096 || m.chars().any(char::is_control)) {
        return Err("Invalid generation model".into());
    }
    if gen_provider.as_ref().is_some_and(|p| p.len() > 256 || p.chars().any(char::is_control)) {
        return Err("Invalid generation provider scope".into());
    }
    let _guard = CONFIG_LOCK.lock().map_err(|e| e.to_string())?;
    let mut cfg = load_config();
    if let Some(appearance) = appearance { cfg.appearance = Some(appearance); }
    if let Some(model) = gen_model { cfg.gen_model = model; }
    if let Some(provider) = gen_provider { cfg.gen_provider = provider; }
    save_config(&cfg)
}

#[cfg(test)]
mod preference_tests {
    use super::*;

    #[test]
    fn shell_commands_are_scoped_to_the_wizard_or_the_running_sidecar() {
        use tauri::ipc::Origin;

        let mut context: tauri::Context<tauri::Wry> = tauri::generate_context!();
        let acl = context.runtime_authority_mut();
        acl.add_capability(library_capability("http://127.0.0.1:40123")).unwrap();
        let remote = |port| Origin::Remote {
            url: format!("http://127.0.0.1:{port}/manuscripts").parse().unwrap(),
        };
        let allowed = |cmd, window, origin| {
            acl.resolve_access(cmd, window, window, &origin).is_some()
        };
        for cmd in ["ui_preferences_get", "ui_preferences_set", "open_manuscript_link",
                    "setup_state", "settings_set", "update_check", "update_install", "finish_quit"] {
            assert!(allowed(cmd, "main", remote(40123)), "{cmd}");
            assert!(!allowed(cmd, "main", remote(40124)), "{cmd}");
            assert!(!allowed(cmd, "setup", remote(40123)), "{cmd}");
        }
        for cmd in ["setup_new", "setup_adopt", "setup_state", "ui_preferences_get"] {
            assert!(allowed(cmd, "setup", Origin::Local), "{cmd}");
        }
        for cmd in ["setup_new", "setup_adopt"] {
            assert!(!allowed(cmd, "main", remote(40123)), "{cmd}");
        }
        assert!(!allowed("open_manuscript_link", "setup", Origin::Local));
    }

    #[test]
    #[cfg(debug_assertions)]
    #[ignore = "requires the matching debug labui-engine binary"]
    fn isolated_sidecar_launch_authentication_and_shutdown() {
        use std::io::Read;
        let library = tempfile::tempdir().unwrap();
        let mut child = Command::new(engine_binary().unwrap())
            .args(["serve", "--standalone", "--token-stdin", "--watch-stdin", "--port", "0", "--data-dir"])
            .arg(library.path()).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped())
            .spawn().unwrap();
        let token = random_token();
        let port = connect_child(&mut child, &token).unwrap();
        let request = |key: &str| {
            let mut socket = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            write!(socket, "GET /api/ready HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {key}\r\nConnection: close\r\n\r\n").unwrap();
            let mut response = String::new();
            socket.read_to_string(&mut response).unwrap();
            response
        };
        assert!(request("wrong").starts_with("HTTP/1.1 401"));
        assert!(request(&token).starts_with("HTTP/1.1 200"));
        assert!(shutdown_child(&mut child).unwrap().success());
    }

    #[test]
    fn native_choices_roundtrip_without_changing_the_selected_library() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config.json");
        let mut cfg = ShellConfig::default();
        cfg.data_dir = "/fixture/independent-library".into();
        cfg.adopted = true;
        cfg.appearance = Some(AppearancePreference {
            mode: "dark".into(), palette: "sage".into(), font: "plex".into(), bg: "dots".into(),
        });
        cfg.gen_model = "fixture-chat".into();
        cfg.gen_provider = "openai:fixture-endpoint".into();
        assert!(cfg.appearance.as_ref().unwrap().valid());
        save_config_at(&cfg, &path).unwrap();
        let loaded: ShellConfig = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(loaded.data_dir, cfg.data_dir);
        assert_eq!(loaded.gen_model, cfg.gen_model);
        assert_eq!(loaded.gen_provider, cfg.gen_provider);
        assert_eq!(loaded.appearance.unwrap().font, "plex");
        let legacy: ShellConfig = serde_json::from_str(r#"{"standalone":true,"adopted":true,"data_dir":"/fixture/existing"}"#).unwrap();
        assert!(legacy.appearance.is_none());
        assert!(legacy.gen_model.is_empty());
        assert_eq!(legacy.data_dir, "/fixture/existing");
    }
}

fn updater_configured(app: &tauri::AppHandle) -> bool {
    app.config().plugins.0.get("updater").is_some_and(|v| {
        v["pubkey"].as_str().is_some_and(|s| !s.trim().is_empty())
            && v["endpoints"].as_array().is_some_and(|a| !a.is_empty()
                && a.iter().all(|u| u.as_str().is_some_and(|s| s.starts_with("https://"))))
    })
}

#[tauri::command]
async fn update_check(app: tauri::AppHandle) -> Result<serde_json::Value, String> {
    if !updater_configured(&app) {
        return Ok(serde_json::json!({"configured":false,
            "message":"Signed updates are not configured for this build."}));
    }
    use tauri_plugin_updater::UpdaterExt;
    let update = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    let result = if let Some(u) = &update {
        serde_json::json!({"configured":true,"version":u.version,"notes":u.body})
    } else { serde_json::json!({"configured":true,"version":null}) };
    *app.state::<PendingUpdate>().0.lock().unwrap() = update;
    Ok(result)
}

#[tauri::command]
async fn update_install(app: tauri::AppHandle, version: String) -> Result<(), String> {
    if !updater_configured(&app) { return Err("Signed updates are not configured.".into()); }
    if UPDATING.swap(true, Ordering::SeqCst) { return Err("An update is already in progress.".into()); }
    let update = app.state::<PendingUpdate>().0.lock().unwrap().take();
    let result = async {
        let update = update.ok_or("Check for updates first.")?;
        if update.version != version { return Err("The selected update changed. Check again.".to_string()); }
        // download verifies the Minisign signature AND signed version before
        // install() is reached. Never install an arbitrary frontend URL.
        let bytes = update.download(|_, _| {}, || {}).await.map_err(|e|e.to_string())?;
        update.install(&bytes).map_err(|e|e.to_string())?;
        Ok(())
    }.await;
    UPDATING.store(false, Ordering::SeqCst);
    result
}

#[tauri::command]
fn finish_quit(app: tauri::AppHandle) {
    QUITTING.store(true, Ordering::SeqCst);
    app.exit(0);
}

fn request_quit(app: &tauri::AppHandle) {
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.set_focus();
        // Native close/quit does not consistently trigger beforeunload in WebKit.
        // Reuse the same cancellable guard as SPA navigation.
        if main.eval("if (window.dispatchEvent(new Event('labui:before-navigate',{cancelable:true}))) { window.__TAURI_INTERNALS__.invoke('finish_quit'); }").is_ok() {
            return;
        }
    }
    finish_quit(app.clone());
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(PendingUpdate(Mutex::new(None)))
        .manage(EngineChild(Mutex::new(None)))
        .invoke_handler(tauri::generate_handler![manuscript_links::open_manuscript_link, setup_state, setup_new, setup_adopt, settings_set, ui_preferences_get, ui_preferences_set, update_check, update_install, finish_quit])
        .setup(|app| {
            let cfg = load_config();
            // Tray
            let show = MenuItem::with_id(app, "show", "Show LabUI", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &quit])?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .menu(&menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "show" => {
                        if let Some(w) = app.get_webview_window("main") {
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "quit" => request_quit(app),
                    _ => {}
                })
                .build(app)?;

            if cfg.adopted {
                let (port, token) = spawn_engine(app.handle(), &cfg)?;
                if let Err(error) = open_main(app.handle(), port, &token) {
                    stop_engine(app.handle());
                    return Err(error.into());
                }
            } else {
                WebviewWindowBuilder::new(
                    app,
                    "setup",
                    WebviewUrl::App("index.html".into()),
                )
                .title("LabUI — Setup")
                .inner_size(720.0, 640.0)
                .initialization_script("window.__LABUI__ = { setup: true };")
                .build()?;
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let cfg = load_config();
                if window.label() == "main" && !QUITTING.load(Ordering::SeqCst) {
                    api.prevent_close();
                    if cfg.minimize_to_tray { let _ = window.hide(); }
                    else { request_quit(window.app_handle()); }
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("build tauri app")
        .run(|app, event| match event {
            RunEvent::ExitRequested { api, .. } => {
                if !QUITTING.load(Ordering::SeqCst) && app.get_webview_window("main").is_some() {
                    api.prevent_exit();
                    request_quit(app);
                }
            }
            RunEvent::Exit => stop_engine(app),
            _ => {}
        });
}
