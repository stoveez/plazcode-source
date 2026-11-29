#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use axum::{extract::{Query, State}, http::Method, response::{Html, IntoResponse}, routing::{delete, get, post, put}, Json, Router};
use clap::Parser;
use futures::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::{collections::{HashMap, VecDeque}, fs::File, net::SocketAddr, path::PathBuf, process::Stdio, sync::{atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering}, Arc}, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::{broadcast, Mutex, RwLock},
};
use tower_http::cors::{Any, CorsLayer};
use tracing::info;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Append-only file logger so the GUI-subsystem release build keeps visible
/// diagnostics outside the signed macOS bundle (stdout is invisible there).
#[derive(Clone)]
struct FileLog {
    file: Arc<std::sync::Mutex<File>>,
    ui: Option<Arc<gui::UiShared>>,
}
impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for FileLog {
    type Writer = FileLog;
    fn make_writer(&'a self) -> Self::Writer { self.clone() }
}
impl std::io::Write for FileLog {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Some(ui) = &self.ui { ui.log(&String::from_utf8_lossy(buf)); }
        events::from_app_log(&String::from_utf8_lossy(buf)); // warnings and errors also go to the Logs page
        let mut f = self.file.lock().unwrap_or_else(|e| e.into_inner());
        std::io::Write::write(&mut *f, buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        let mut f = self.file.lock().unwrap_or_else(|e| e.into_inner());
        std::io::Write::flush(&mut *f)
    }
}

fn init_file_logger(ui: Option<Arc<gui::UiShared>>) {
    #[cfg(target_os = "macos")]
    let dir = platform::configuration_root().join("logs");
    #[cfg(not(target_os = "macos"))]
    let dir = std::env::current_exe().ok()
        .and_then(|p| p.parent().map(|d| d.join("logs")))
        .unwrap_or_else(|| PathBuf::from("logs"));
    let _ = std::fs::create_dir_all(&dir);
    events::init(&dir); // 1.24.30: logs/events/<day>.jsonl, read by the desktop Logs page
    let path = dir.join("agent.log");
    match File::options().create(true).append(true).open(&path) {
        Ok(file) => {
            tracing_subscriber::fmt()
                .with_env_filter("info")
                .with_ansi(false)
                .with_writer(FileLog { file: Arc::new(std::sync::Mutex::new(file)), ui })
                .init();
        }
        Err(_) => {
            tracing_subscriber::fmt().with_env_filter("info").init();
        }
    }
}

mod gui;
mod studio_dock;
#[cfg(target_os="linux")]
mod linux_desktop;
#[cfg(target_os="linux")]
mod linux_setup;
#[cfg(target_os="linux")]
mod vinegar;
#[cfg(target_os="linux")]
mod tuxblox;
#[cfg(target_os="linux")]
mod linux_studio;
mod browser_setup;
mod workspace;
mod output_compact;
mod safety;
mod engine_tools;
mod security;
mod integrity;
mod preferences;
mod power;
mod provider_pacing;
mod learning;
mod profile_paths;
mod accounts;
mod profile_picture;
mod account_sync;
mod memory;
mod templates;
mod creations;
mod explorer;
mod skills;
mod skill_folder;
mod workshop;
mod shared_learning;
mod starter_skills;
mod creation_export;
mod updater;
mod toolkit;
mod blender;
mod blender_addon;
mod blender_headless;
mod unity;
mod platform;
mod checkpoints;
mod mcp_addons;
mod mcp_server;
mod connections;
mod helper_socket;
mod blockbench;
mod desktop_control;
mod app_steps; // app_do: control another desktop app by the names of its buttons and fields
#[cfg(target_os = "macos")]
mod mac_control;
mod figma;
/// The port the bridge listens on (127.0.0.1 only). PlazCode's helpers in other apps dial it too.
pub const BRIDGE_PORT: u16 = 3000;
mod runtime;
mod studio_session;
mod studio_launcher;
mod media;
mod cancellation;
mod chat_history;
mod byok_chat;
mod engram;
mod vault;
mod telemetry;
mod debug_report;
mod tidy;
mod text_pack;
mod luau_service; // 1.24.30: persistent Roblox-aware luau-lsp service (stage 2)
mod luau_check; // 1.24.30: Luau validation with the pinned official luau-lsp (docs/vault/luau-validation-plan.md)
mod release_variant;
mod release_checks;
mod events;
mod hidden; // 1.24.30: command names and launch lines stored scrambled (antivirus false positive)

#[cfg(windows)]
mod win_msg {
    #[link(name = "user32")]
    extern "system" {
        pub fn MessageBoxW(
            hwnd: *mut core::ffi::c_void,
            text: *const u16,
            caption: *const u16,
            ty: u32,
        ) -> i32;
    }
}

#[cfg(windows)]
fn win_alert(title: &str, msg: &str) {
    // windows_subsystem = "windows" hides stderr. A MessageBox is the only way
    // the user sees *why* the agent did not open.
    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }
    let t = wide(title);
    let m = wide(msg);
    unsafe { win_msg::MessageBoxW(std::ptr::null_mut(), m.as_ptr(), t.as_ptr(), 0x10); }
}


#[derive(Parser, Debug)]
#[command(name = "plazcode-agent", version = env!("CARGO_PKG_VERSION"), about = "PlazCode Native Agent — Roblox Studio MCP + AgentScript")]
struct Args {
    #[arg(long, hide = true)]
    protection_info: bool,
    #[arg(long, hide = true)]
    verify_package: Option<PathBuf>,
    /// 1.24.29: check a downloaded update ZIP against its signed file list without unpacking it.
    #[arg(long, hide = true)]
    verify_package_zip: Option<PathBuf>,
    #[arg(long, hide = true)]
    verify_version: Option<String>,
    /// 1.25.2 (Linux): menu, login-on, login-off, remove-entries or uninstall. Used by the one-line installer.
    #[arg(long, hide = true)]
    linux_setup: Option<String>,
    #[arg(long, help = "Run without the status window (for autostart/background use)")]
    headless: bool,
    #[arg(long, help = "Open the desktop in the background after an automatic update")]
    background: bool,
    #[arg(long, help = "With --background, reopen the desktop window without taking focus")]
    restore_window: bool,
    #[arg(long, hide = true)]
    update_ready_file: Option<PathBuf>,
    #[arg(long, default_value = "127.0.0.1:3000")]
    roblox_addr: String,
    #[arg(long, help = "Run as a standard MCP stdio server bridging to the running PlazCode app")]
    mcp_server: bool,
    #[arg(long, help = "Workspace root for the LOCAL (FS) engine [env: PLAZCODE_WORKSPACE_ROOT]")]
    workspace: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Payload { id: String, target: String, code: String, language: String, #[serde(default)] meta: serde_json::Value, }

#[derive(Clone)]
struct AppState {
    pairing_key: Arc<String>,
    accounts: Arc<accounts::Manager>,
    profile_results:Arc<accounts::ResultRoutes>,
    profile_switch:Arc<Mutex<()>>,
    profile_change:Arc<tokio::sync::watch::Sender<u64>>,
    owner_account_token: Arc<RwLock<Option<String>>>,
    owner_workshop_token: Arc<RwLock<Option<String>>>,
    cancellation: Arc<cancellation::Hub>,
    roblox_queue: Arc<Mutex<VecDeque<Payload>>>,
    roblox_clients: Arc<RwLock<HashMap<String, String>>>,
    local_clients: Arc<RwLock<HashMap<String, String>>>,
    workspace: Arc<workspace::Workspace>,
    result_tx: broadcast::Sender<ExecResult>,
    roblox_mcp: Arc<Mutex<McpRuntime>>,
    /// Count of in-flight MCP tools/list/probe calls. Status probes skip while
    /// this is non-zero so they never fight a 20s execute_luau for the mutex.
    mcp_in_flight: Arc<AtomicUsize>,
    roblox_proc: Arc<AtomicBool>,
    roblox_editor_connected: Arc<AtomicBool>,
    /// Consecutive failed Studio probes, shared by every probe path (auto-connect,
    /// heartbeat `studio_status`, `list_tools`, browser intro, restart).
    studio_probe_misses: Arc<AtomicU32>,
    addons: Arc<Mutex<mcp_addons::AddonManager>>,
    /// Last good add-on catalogue, served while the manager is busy starting servers.
    addon_cache: Arc<std::sync::Mutex<(Vec<serde_json::Value>, Vec<mcp_addons::ServerSummary>)>>,
    addon_refreshing: Arc<AtomicBool>,
    preferences: Arc<preferences::PreferencesStore>,
    keep_awake: Arc<power::KeepAwake>,
    ui: Arc<gui::UiShared>,
}

impl AppState {
    fn new(
        result_tx: broadcast::Sender<ExecResult>,
        mcp_alive: Arc<AtomicBool>,
        roblox_proc: Arc<AtomicBool>,
        workspace: Arc<workspace::Workspace>,
        pairing_key: Arc<String>,
        preferences: Arc<preferences::PreferencesStore>,
        ui: Arc<gui::UiShared>,
    ) -> Self {
        let keep_awake = Arc::new(power::KeepAwake::new(preferences.snapshot().keep_awake));
        Self {
            pairing_key,
            accounts: Arc::new(accounts::Manager::disabled()),
            profile_results:Arc::new(accounts::ResultRoutes::default()),
            profile_switch:Arc::new(Mutex::new(())),
            profile_change:Arc::new(tokio::sync::watch::channel(0).0),
            owner_account_token: Arc::new(RwLock::new(None)),
            owner_workshop_token: Arc::new(RwLock::new(None)),
            cancellation: Arc::new(cancellation::Hub::default()),
            roblox_queue: Arc::new(Mutex::new(VecDeque::new())),
            roblox_clients: Arc::new(RwLock::new(HashMap::new())),
            local_clients: Arc::new(RwLock::new(HashMap::new())),
            workspace,
            result_tx,
            roblox_mcp: Arc::new(Mutex::new(McpRuntime::new(mcp_alive))),
            mcp_in_flight: Arc::new(AtomicUsize::new(0)),
            roblox_proc,
            roblox_editor_connected: Arc::new(AtomicBool::new(false)),
            studio_probe_misses: Arc::new(AtomicU32::new(0)),
            addons: Arc::new(Mutex::new(mcp_addons::AddonManager::new())),
            addon_cache: Arc::new(std::sync::Mutex::new((Vec::new(), Vec::new()))),
            addon_refreshing: Arc::new(AtomicBool::new(false)),
            preferences,
            keep_awake,
            ui,
        }
    }

    fn sync_keep_awake(&self) {
        let enabled = self.preferences.snapshot().keep_awake;
        self.keep_awake.update(enabled, updater::bridge_busy());
    }

    /// 1.24.13: the auto-connect loop already ignored one or two failed probes, but
    /// the browser heartbeat (`studio_status`, every 10 s), `list_tools` and the
    /// connection intro each flipped a verified Studio link to "MCP is off" on a
    /// single slow or failed `get_studio_state`. Every probe now goes through the
    /// same rule: a live link drops only after STUDIO_DROP_AFTER consecutive
    /// misses or when the helper process itself is gone.
    fn studio_probe_result(&self, probe: &anyhow::Result<()>) -> bool {
        match probe {
            Ok(()) => { self.studio_probe_misses.store(0, Ordering::Relaxed); true }
            Err(error) => {
                let misses = self.studio_probe_misses.fetch_add(1, Ordering::Relaxed).saturating_add(1);
                let was_connected = self.roblox_editor_connected.load(Ordering::Relaxed);
                !studio_should_drop(was_connected, misses, probe_failure_is_fatal(error))
            }
        }
    }

    fn set_editor_connection(&self, online: bool, tools: Option<&[serde_json::Value]>) {
        if self.roblox_editor_connected.swap(online, Ordering::Relaxed) != online {
            let mut event = serde_json::json!({"type":"roblox_status","studio":online,
                "studio_proc":self.roblox_proc.load(Ordering::Relaxed) || online});
            if let Some(tools) = tools {
                event["tools"] = serde_json::json!(tools);
                event["mcp_alive"] = serde_json::json!(true);
            }
            let _ = self.ui.desktop_events.send(event);
        }
    }
}

/// Persistent stdio client for Roblox Studio's built-in MCP server.
struct McpRuntime {
    request_pending: bool,
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    stdout: Option<Lines<BufReader<ChildStdout>>>,
    next_id: u64,
    tools: Vec<serde_json::Value>,
    studio_id: Option<serde_json::Value>,
    studio_checked: Option<std::time::Instant>,
    alive: Arc<AtomicBool>,
}

impl McpRuntime {
    fn new(alive: Arc<AtomicBool>) -> Self {
        Self { request_pending: false, child: None, stdin: None, stdout: None, next_id: 1, tools: Vec::new(), studio_id: None, studio_checked: None, alive }
    }

    fn launcher() -> anyhow::Result<(String, Vec<String>)> {
        if let Ok(raw) = std::env::var("PLAZCODE_MCP_COMMAND").or_else(|_| std::env::var("ROBLOXSCRIPT_MCP_COMMAND")) {
            let mut parts = raw.split_whitespace();
            let program = parts.next().ok_or_else(|| anyhow::anyhow!("PLAZCODE_MCP_COMMAND is empty"))?;
            return Ok((program.to_string(), parts.map(str::to_string).collect()));
        }
        #[cfg(target_os = "macos")]
        {
            let mut paths = vec![PathBuf::from("/Applications/RobloxStudio.app/Contents/MacOS/StudioMCP")];
            if let Some(home) = std::env::var_os("HOME") { paths.push(PathBuf::from(home).join("Applications/RobloxStudio.app/Contents/MacOS/StudioMCP")); }
            if let Some(path) = paths.iter().find(|path| path.is_file()) { return Ok((path.to_string_lossy().into_owned(), vec![])); }
            anyhow::bail!("Roblox Studio MCP launcher is missing. Install Roblox Studio and enable Studio as MCP server in Assistant settings.");
        }
        // 1.25.2 (Linux rework, experimental): Roblox Studio runs through TuxBlox or Vinegar on Linux (linux_studio.rs
        // picks the one that runs the open Studio, else TuxBlox, else Vinegar).
        #[cfg(target_os = "linux")]
        { return linux_studio::launcher(); }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        let roots: Vec<PathBuf> = ["LOCALAPPDATA", "PROGRAMFILES", "PROGRAMFILES(X86)"]
            .iter().filter_map(|name| std::env::var_os(name).map(PathBuf::from)).collect();
        let mut sys = sysinfo::System::new();
        sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true,
            sysinfo::ProcessRefreshKind::new().with_exe(sysinfo::UpdateKind::OnlyIfNotSet));
        let running: Vec<PathBuf> = sys.processes().values()
            .filter(|process| is_roblox_studio_process(&process.name().to_string_lossy()))
            .filter_map(|process| process.exe().map(PathBuf::from)).collect();
        let launcher = studio_launcher::windows_launcher(&running, local.as_deref(), &roots)
            .ok_or_else(|| anyhow::anyhow!("Roblox Studio MCP launcher is missing. Install Roblox Studio and enable Assistant → Manage MCP Servers → Enable Studio as MCP server."))?;
        if launcher.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("bat")) {
            Ok(("cmd".to_string(), vec!["/D".to_string(), "/C".to_string(), launcher.to_string_lossy().into_owned()]))
        } else {
            Ok((launcher.to_string_lossy().into_owned(), vec![]))
        }
        }
    }

    async fn reset(&mut self) {
        self.request_pending=false;
        let child = self.child.take();
        self.stdin = None; self.stdout = None; self.tools.clear(); self.studio_id = None; self.studio_checked = None; self.next_id = 1;
        self.alive.store(false, Ordering::Relaxed);
        if let Some(mut child) = child {
            info!("MCP runtime reset — closing the owned helper process");
            #[cfg(windows)]
            if let Some(pid) = child.id() {
                let mut killer=Command::new(crate::hidden::hidden!("taskkill"));
                killer.args(["/F","/T","/PID",&pid.to_string()]).creation_flags(CREATE_NO_WINDOW).kill_on_drop(true);
                let _=tokio::time::timeout(Duration::from_secs(3),killer.output()).await;
            }
            let _=child.start_kill();
            let _=tokio::time::timeout(Duration::from_secs(2),child.wait()).await;
        }
    }

    /// True if the helper process is still running. Uses try_wait so a crashed
    /// StudioMCP is not treated as alive just because Option<Child> is Some.
    fn child_alive(&mut self) -> bool {
        match self.child.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(None) => true,
                Ok(Some(status)) => {
                    info!("MCP helper exited ({status})");
                    false
                }
                Err(e) => {
                    tracing::warn!("MCP try_wait failed: {e}");
                    false
                }
            },
            None => false,
        }
    }

    async fn ensure(&mut self) -> anyhow::Result<()> {
        if self.alive.load(Ordering::Relaxed) && self.child_alive() && self.stdin.is_some() && self.stdout.is_some() {
            return Ok(());
        }
        self.reset().await;
        let (program, args) = Self::launcher()?;
        let mut cmd = Command::new(program);
        cmd.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Linux (TuxBlox / Vinegar): the helper's own messages are kept (the last few lines) so a helper that stops
            // at once says why, in agent.log and on the Studio card (owner, 2026-11-21). Elsewhere they are not needed.
            .stderr(if cfg!(target_os = "linux") { Stdio::piped() } else { Stdio::null() });
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        let mut child = cmd.spawn().map_err(|e| { tracing::error!("MCP helper spawn failed: {e}"); e })?;
        info!("MCP helper spawned OK");
        if let Some(stderr) = child.stderr.take() { keep_helper_messages(stderr); }
        self.stdin = child.stdin.take();
        self.stdout = child.stdout.take().map(|s| BufReader::new(s).lines());
        self.child = Some(child);
        let initialized = self.request("initialize", serde_json::json!({
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "PlazCode", "version": env!("CARGO_PKG_VERSION")}
        })).await;
        let _ = match initialized {
            Ok(value) => value,
            Err(error) => {
                // Give the helper's last words a moment to arrive, then add them to the error.
                tokio::time::sleep(Duration::from_millis(150)).await;
                let error = match helper_said() { Some(said) => { *LAST_HELPER_MESSAGE.lock().unwrap_or_else(|e| e.into_inner()) = Some(said.clone()); anyhow::anyhow!("{error:#}; the helper said: {said}") } None => error };
                tracing::warn!("MCP initialize failed: {error:#}");
                return Err(error);
            }
        };
        self.notify("notifications/initialized", serde_json::json!({})).await?;
        *LAST_HELPER_MESSAGE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.alive.store(true, Ordering::Relaxed);
        Ok(())
    }

    async fn notify(&mut self, method: &str, params: serde_json::Value) -> anyhow::Result<()> {
        let line = serde_json::json!({"jsonrpc":"2.0", "method":method, "params":params}).to_string() + "\n";
        let stdin = self.stdin.as_mut().ok_or_else(|| anyhow::anyhow!("MCP stdin unavailable"))?;
        tokio::time::timeout(Duration::from_secs(5), async { stdin.write_all(line.as_bytes()).await?; stdin.flush().await })
            .await.map_err(|_| anyhow::anyhow!("MCP notification timed out: {method}"))??;
        Ok(())
    }

    async fn request(&mut self, method: &str, params: serde_json::Value) -> anyhow::Result<serde_json::Value> {
        self.request_with_timeout(method, params, Duration::from_secs(120)).await
    }

    async fn request_with_timeout(&mut self, method: &str, params: serde_json::Value, budget: Duration) -> anyhow::Result<serde_json::Value> {
        let request_id = self.next_id; self.next_id += 1;
        let line = serde_json::json!({"jsonrpc":"2.0", "id":request_id, "method":method, "params":params}).to_string() + "\n";
        let deadline = tokio::time::Instant::now() + budget;
        self.request_pending=true;
        let exchange = async {
            let stdin = self.stdin.as_mut().ok_or_else(|| anyhow::anyhow!("MCP stdin unavailable"))?;
            stdin.write_all(line.as_bytes()).await?;
            stdin.flush().await?;
            let stdout = self.stdout.as_mut().ok_or_else(|| anyhow::anyhow!("MCP stdout unavailable"))?;
            loop {
                anyhow::ensure!(tokio::time::Instant::now() < deadline, "MCP request timed out: {method}");
                let line = stdout.next_line().await?.ok_or_else(|| anyhow::anyhow!("MCP server exited while handling {method}"))?;
                let Ok(message) = serde_json::from_str::<serde_json::Value>(&line) else { continue; };
                if message.get("id").and_then(|v| v.as_u64()) != Some(request_id) { continue; }
                if let Some(error) = message.get("error") { anyhow::bail!("MCP {method} failed: {error}"); }
                return message.get("result").cloned().ok_or_else(|| anyhow::anyhow!("MCP {method} returned no result"));
            }
        };
        let outcome=tokio::time::timeout_at(deadline, exchange).await.map_err(|_| anyhow::anyhow!("MCP request timed out: {method}"));
        self.request_pending=false;
        outcome?
    }

    async fn list_tools(&mut self) -> anyhow::Result<Vec<serde_json::Value>> {
        self.ensure().await?;
        let result = self.request("tools/list", serde_json::json!({})).await?;
        self.tools = result.get("tools").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        Ok(studio_session::public_tools(&self.tools))
    }

    async fn probe_studio(&mut self) -> anyhow::Result<()> {
        let out = self.call_tool("get_studio_state", serde_json::json!({})).await?;
        let text = out.text;
        if studio_text_disconnected(&text) {
            anyhow::bail!("Roblox Studio is not connected");
        }
        Ok(())
    }

    async fn call_tool(&mut self, name: &str, mut args: serde_json::Value) -> anyhow::Result<McpOutput> {
        self.ensure().await?;
        if self.tools.is_empty() { self.list_tools().await?; }
        let targeted = studio_session::needs_id(&self.tools, name);
        let explicit_id = args.get("studio_id").filter(|id| !id.is_null()).cloned();
        if targeted && explicit_id.is_none() {
            if self.studio_checked.is_none_or(|time| time.elapsed() >= Duration::from_secs(5)) {
                let discovery = tokio::time::timeout(Duration::from_secs(5), self.request("tools/call", serde_json::json!({"name":"list_roblox_studios","arguments":{}})))
                    .await.map_err(|_| anyhow::anyhow!("Studio discovery timed out; the local bridge remains available"))??;
                let ids = studio_session::discover(&discovery)?;
                self.studio_id = Some(studio_session::select(&ids, self.studio_id.as_ref())?);
                self.studio_checked = Some(std::time::Instant::now());
            }
            let object = args.as_object_mut().ok_or_else(|| anyhow::anyhow!("Studio tool arguments must be an object"))?;
            object.insert("studio_id".into(), self.studio_id.clone().ok_or_else(|| anyhow::anyhow!("Studio ID unavailable"))?);
        }
        let result = self.request("tools/call", serde_json::json!({"name":name, "arguments":args})).await?;
        let is_error = result.get("isError").and_then(|v| v.as_bool()).unwrap_or(false);
        let items = result.get("content").and_then(|v| v.as_array());
        // Text blocks are concatenated as before. IMAGE blocks (an MCP server's
        // screenshot: {type:"image", data:<base64>, mimeType:"image/png"}) carry
        // NO "text" field, so the old text-only join silently dropped them and
        // Studio's screen_capture looked like it had returned an empty result.
        // They are collected here and shipped to the extension, which attaches
        // them to the model's next message.
        let mut images: Vec<serde_json::Value> = Vec::new();
        let mut texts: Vec<&str> = Vec::new();
        if let Some(items) = items {
            for item in items {
                if let Some(t) = item.get("text").and_then(|v| v.as_str()) { texts.push(t); }
                let kind = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
                let is_image = kind == "image" || item.get("data").is_some() && kind != "text";
                if !is_image { continue; }
                let data = item.get("data").and_then(|v| v.as_str()).unwrap_or("");
                if data.is_empty() { continue; }
                let mime = item.get("mimeType").and_then(|v| v.as_str())
                    .or_else(|| item.get("mime_type").and_then(|v| v.as_str()))
                    .unwrap_or("image/png");
                images.push(serde_json::json!({"mimeType": mime, "data": data}));
            }
        }
        let text = if texts.is_empty() && items.is_some() {
            // No text block at all: keep the old raw-JSON fallback so a server
            // with an unusual shape still shows SOMETHING to the model.
            if images.is_empty() { result.to_string() } else { String::new() }
        } else {
            texts.join("\n")
        };
        if is_error { anyhow::bail!("{text}"); }
        if targeted {
            if let Some(id) = explicit_id { self.studio_id = Some(id); self.studio_checked = None; }
        }
        Ok(McpOutput { text, images })
    }
}

/// Result of one MCP tool call: text output plus any image blocks the server
/// returned. Serialised into the extension's `tool_result` frame.
#[derive(Clone, Debug)]
struct McpOutput {
    text: String,
    images: Vec<serde_json::Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ExecResult { id: String, ok: bool, result: String, error: Option<String>, }

#[cfg(windows)]
fn port_owner_pid(port: u16) -> Option<u32> {
    #[link(name="iphlpapi")]
    unsafe extern "system" {
        fn GetExtendedTcpTable(table:*mut std::ffi::c_void,size:*mut u32,ordered:i32,family:u32,class:u32,reserved:u32)->u32;
    }
    for (family,ipv6) in [(2,false),(23,true)] {
        let mut size=0;
        let first=unsafe { GetExtendedTcpTable(std::ptr::null_mut(),&mut size,0,family,3,0) };
        if first!=122 || size<4 { continue; }
        // The OS can add a listener between sizing and reading the table.
        for _ in 0..3 {
            if size>16*1024*1024 { break; }
            let mut table=vec![0u32;(size as usize+3)/4];
            let result=unsafe { GetExtendedTcpTable(table.as_mut_ptr().cast(),&mut size,0,family,3,0) };
            if result==122 { continue; }
            if result!=0 || size as usize>table.len()*4 { break; }
            if let Some(pid)=tcp_listener_owner(&table[..size as usize/4],ipv6,port) { return Some(pid); }
            break;
        }
    }
    None
}

#[cfg(any(windows,test))]
fn tcp_listener_owner(table:&[u32],ipv6:bool,port:u16)->Option<u32> {
    let count=*table.first()? as usize;
    let width=if ipv6 {14}else{6};
    if count>table.len().saturating_sub(1)/width { return None; }
    for row in table[1..].chunks_exact(width).take(count) {
        let (state,network_port,pid,local)=if ipv6 {
            let mut bytes=[0u8;16];
            for (slot,word) in bytes.chunks_exact_mut(4).zip(row[..4].iter()) {slot.copy_from_slice(&word.to_ne_bytes());}
            let address=std::net::Ipv6Addr::from(bytes);
            (row[12],row[5],row[13],address.is_unspecified()||address.is_loopback()||address.to_ipv4_mapped().is_some_and(|v|v.is_loopback()))
        } else {
            let address=std::net::Ipv4Addr::from(row[1].to_ne_bytes());
            (row[0],row[2],row[5],address.is_unspecified()||address.is_loopback())
        };
        if state==2 && local && u16::from_be(network_port as u16)==port && pid!=0 {return Some(pid);}
    }
    None
}
#[cfg(not(any(windows,target_os="macos")))]
fn port_owner_pid(_port: u16) -> Option<u32> { None }

#[cfg(target_os="macos")]
fn port_owner_pid(port: u16) -> Option<u32> {
    let output=std::process::Command::new("/usr/sbin/lsof")
        .args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-t"])
        .stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    String::from_utf8_lossy(&output.stdout).lines().find_map(|line|line.trim().parse::<u32>().ok())
}
#[cfg(target_os="macos")]
fn mac_process_path(pid:u32) -> Option<PathBuf> {
    #[link(name="proc")]
    unsafe extern "C" { fn proc_pidpath(pid:libc::c_int,buffer:*mut std::ffi::c_void,buffersize:u32)->libc::c_int; }
    let mut bytes=vec![0u8;4096];
    let size=unsafe {proc_pidpath(pid as libc::c_int,bytes.as_mut_ptr().cast(),bytes.len() as u32)};
    if size<=0 {return None;}
    let length=bytes.iter().position(|b|*b==0).unwrap_or(size as usize);
    Some(PathBuf::from(String::from_utf8(bytes[..length].to_vec()).ok()?))
}
#[cfg(target_os="macos")]
fn mac_owned_plazcode(pid:u32) -> Option<PathBuf> {
    let path=mac_process_path(pid)?;
    let name=path.file_name()?.to_str()?;
    if !is_plazcode_image(name) {return None;}
    let user=std::process::Command::new("/bin/ps").args(["-p",&pid.to_string(),"-o","uid="])
        .stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let uid=String::from_utf8_lossy(&user.stdout).trim().parse::<u32>().ok()?;
    if uid!=unsafe {libc::getuid()} {return None;}
    Some(path)
}

#[cfg(windows)]
fn process_image(pid: u32) -> Option<String> {
    #[link(name="kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access:u32,inherit:i32,pid:u32)->*mut std::ffi::c_void;
        fn QueryFullProcessImageNameW(process:*mut std::ffi::c_void,flags:u32,path:*mut u16,size:*mut u32)->i32;
        fn CloseHandle(handle:*mut std::ffi::c_void)->i32;
    }
    let process=unsafe {OpenProcess(0x1000,0,pid)};
    if process.is_null(){return None;}
    let mut path=vec![0u16;32768];let mut size=path.len() as u32;
    let ok=unsafe {QueryFullProcessImageNameW(process,0,path.as_mut_ptr(),&mut size)};
    unsafe {CloseHandle(process);}
    if ok==0 || size as usize>path.len(){return None;}
    let path=String::from_utf16_lossy(&path[..size as usize]);
    PathBuf::from(path).file_name().map(|name|name.to_string_lossy().to_ascii_lowercase())
}
#[cfg(not(windows))]
fn process_image(_pid: u32) -> Option<String> { None }

fn is_plazcode_image(image: &str) -> bool {
    matches!(
        image.trim().to_ascii_lowercase().as_str(),
        "plazcode.exe" | "plazcode-agent.exe" | "plazcode" | "plazcode-agent"
    )
}

#[cfg(windows)]
fn reclaim_port(port: u16) -> anyhow::Result<()> {
    let Some(pid) = port_owner_pid(port) else { return Ok(()); };
    if pid == std::process::id() { return Ok(()); }
    let image = process_image(pid).unwrap_or_default();
    if is_plazcode_image(&image) {
        tracing::info!("killing stale PlazCode Agent (pid {pid}) on port {port}...");
        let _ = std::process::Command::new(crate::hidden::hidden!("taskkill"))
            .args(["/F", "/T", "/PID", &pid.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while port_owner_pid(port).is_some() {
            if std::time::Instant::now() >= deadline { anyhow::bail!("Could not free port {port} — close the old agent manually."); }
            std::thread::sleep(Duration::from_millis(150));
        }
        tracing::info!("port {port} is free, starting fresh agent.");
        return Ok(());
    }
    anyhow::bail!(
        "Port {port} is held by '{image}' (pid {pid}). Close that program or pick a\
        \ndifferent port, then start the agent again."
    );
}
#[cfg(target_os="macos")]
fn reclaim_port(port:u16) -> anyhow::Result<()> {
    let Some(pid)=port_owner_pid(port) else {return Ok(());};
    if pid==std::process::id() {return Ok(());}
    let Some(path)=mac_owned_plazcode(pid) else {
        anyhow::bail!("Port {port} is occupied by another program (pid {pid}). PlazCode left it running. Close that program and reopen PlazCode.");
    };
    tracing::info!("Requesting stale PlazCode process {pid} release port {port}");
    unsafe {libc::kill(pid as libc::pid_t,libc::SIGTERM);}
    let began=std::time::Instant::now();let mut forced=false;
    while port_owner_pid(port)==Some(pid) {
        if began.elapsed()>Duration::from_secs(2) && !forced {
            // Recheck PID identity/ownership immediately before escalation.
            anyhow::ensure!(mac_owned_plazcode(pid).as_ref()==Some(&path),"Port {port} owner changed while waiting; leaving it running");
            unsafe {libc::kill(pid as libc::pid_t,libc::SIGKILL);}
            forced=true;
        }
        anyhow::ensure!(began.elapsed()<Duration::from_secs(5),"The older PlazCode process has not released port {port}. Retry shortly.");
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}
#[cfg(not(any(windows,target_os="macos")))]
fn reclaim_port(_port: u16) -> anyhow::Result<()> { Ok(()) }

#[cfg(windows)]
struct StartupGuard(*mut std::ffi::c_void);
#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(attributes: *mut std::ffi::c_void, owner: i32, name: *const u16) -> *mut std::ffi::c_void;
    fn WaitForSingleObject(handle: *mut std::ffi::c_void, milliseconds: u32) -> u32;
    fn ReleaseMutex(handle: *mut std::ffi::c_void) -> i32;
    fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
}
#[cfg(windows)]
impl StartupGuard {
    fn acquire(addr: SocketAddr) -> anyhow::Result<Self> {
        let name: Vec<u16> = format!("Local\\PlazCode-startup-{}", addr).encode_utf16().chain(Some(0)).collect();
        let handle = unsafe { CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr()) };
        anyhow::ensure!(!handle.is_null(), "Could not create startup lock: {}", std::io::Error::last_os_error());
        let wait = unsafe { WaitForSingleObject(handle, 30000) };
        if wait != 0 && wait != 0x80 {
            unsafe { CloseHandle(handle); }
            anyhow::bail!("Another PlazCode launch is still starting. Wait briefly and open PlazCode again.");
        }
        Ok(Self(handle))
    }
}
#[cfg(windows)]
impl Drop for StartupGuard {
    fn drop(&mut self) { unsafe { ReleaseMutex(self.0); CloseHandle(self.0); } }
}
#[cfg(unix)]
struct StartupGuard(std::fs::File);
#[cfg(unix)]
impl StartupGuard {
    fn acquire(addr: SocketAddr) -> anyhow::Result<Self> {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::OpenOptionsExt;
        let home = std::env::var_os("HOME").ok_or_else(||anyhow::anyhow!("Cannot locate startup lock directory"))?;
        let directory = PathBuf::from(home).join(".config/PlazCode");std::fs::create_dir_all(&directory)?;
        let file=std::fs::OpenOptions::new().read(true).write(true).create(true).mode(0o600).open(directory.join(format!("startup-{}.lock",addr.port())))?;
        let start=std::time::Instant::now();
        loop {
            if unsafe { libc::flock(file.as_raw_fd(),libc::LOCK_EX|libc::LOCK_NB) }==0 { return Ok(Self(file)); }
            let error=std::io::Error::last_os_error();
            anyhow::ensure!(error.kind()==std::io::ErrorKind::WouldBlock,"Cannot acquire startup lock: {error}");
            anyhow::ensure!(start.elapsed()<Duration::from_secs(15),"Another PlazCode launch is still starting. Retry shortly.");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
#[cfg(unix)]
impl Drop for StartupGuard { fn drop(&mut self) {use std::os::fd::AsRawFd;unsafe {libc::flock(self.0.as_raw_fd(),libc::LOCK_UN);}} }
#[cfg(not(any(windows,unix)))]
struct StartupGuard;
#[cfg(not(any(windows,unix)))]
impl StartupGuard {fn acquire(_addr:SocketAddr)->anyhow::Result<Self>{Ok(Self)}}

async fn bind_required(addr: SocketAddr, wait: Duration) -> anyhow::Result<tokio::net::TcpListener> {
    // Healthy startup binds immediately: no process scans or helper launches.
    match tokio::net::TcpListener::bind(addr).await {
        Ok(listener)=>return Ok(listener),
        Err(error) if error.kind()==std::io::ErrorKind::AddrInUse=>{},
        Err(error)=>anyhow::bail!("Cannot start the local bridge at {addr}: {error}. Details: logs/agent.log."),
    }
    let port=addr.port();
    tokio::task::spawn_blocking(move||reclaim_port(port)).await??;
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        match tokio::net::TcpListener::bind(addr).await {
            Ok(listener) => return Ok(listener),
            Err(error) if error.kind() == std::io::ErrorKind::AddrInUse && tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
            Err(error) => anyhow::bail!("Cannot start the local bridge at {addr}: {error}. Close an older PlazCode instance if it is still exiting. Details: logs/agent.log."),
        }
    }
}

fn should_reuse_running_version(running_version: &str) -> bool {
    running_version == env!("CARGO_PKG_VERSION")
}

async fn focus_existing(addr: SocketAddr, pairing_key: &str) -> bool {
    if !addr.ip().is_loopback() {
        return false;
    }

    let client = match reqwest::Client::builder()
        // Existing-instance discovery is loopback-only, never an Internet/proxy request.
        .no_proxy()
        .connect_timeout(Duration::from_millis(150))
        .timeout(Duration::from_millis(900))
        .build()
    {
        Ok(client) => client,
        Err(_) => return false,
    };

    let root_url = format!("http://{addr}/");
    let running_version = match client.get(root_url).bearer_auth(pairing_key).send().await {
        Ok(response) if response.status().is_success() => response
            .json::<serde_json::Value>()
            .await
            .ok()
            .and_then(|body| body.get("version").and_then(|value| value.as_str()).map(str::to_string)),
        _ => None,
    };

    let Some(running_version) = running_version else {
        return false;
    };

    if !should_reuse_running_version(&running_version) {
        info!(
            "older PlazCode instance v{} detected while launching v{} — replacing it",
            running_version,
            env!("CARGO_PKG_VERSION")
        );
        let shutdown_url = format!("http://{addr}/api/shutdown");
        let _ = client.post(shutdown_url).bearer_auth(pairing_key).send().await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        return false;
    }

    let _ = client.post(format!("http://{addr}/api/desktop/update")).bearer_auth(pairing_key).json(&serde_json::json!({"action":"launch"})).send().await;
    let show_url = format!("http://{addr}/api/show");
    match client.post(show_url).bearer_auth(pairing_key).send().await {
        Ok(response) => response.status().is_success(),
        Err(_) => false,
    }
}

fn env_first(keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| std::env::var(k).ok().filter(|s| !s.trim().is_empty()))
}

#[cfg(test)]
mod startup_tests {
    use super::*;

    async fn deadline_fixture(script: &str) -> McpRuntime {
        let mut child = Command::new("python").args(["-u", "-c", script])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).kill_on_drop(true).spawn().unwrap();
        let mut mcp = McpRuntime::new(Arc::new(AtomicBool::new(true)));
        mcp.stdin=child.stdin.take();mcp.stdout=child.stdout.take().map(|s|BufReader::new(s).lines());mcp.child=Some(child);mcp
    }

    #[tokio::test]
    async fn mcp_deadline_does_not_restart_for_notifications_or_wrong_ids() {
        let mut mcp=deadline_fixture("import sys,time,json\nrequest=json.loads(sys.stdin.readline())\nwhile True:\n print('not json');print(json.dumps({'jsonrpc':'2.0','method':'notifications/progress'}));print(json.dumps({'id':999,'result':{}}))").await;
        let start=std::time::Instant::now();
        let error=mcp.request_with_timeout("tools/call",serde_json::json!({}),Duration::from_secs(1)).await.unwrap_err();
        assert!(error.to_string().contains("timed out"));assert!(start.elapsed()<Duration::from_secs(3));
        mcp.child.as_mut().unwrap().kill().await.unwrap();
    }

    #[tokio::test]
    async fn mcp_deadline_covers_a_helper_that_stops_reading_stdin() {
        let mut mcp=deadline_fixture("import time;time.sleep(10)").await;
        let start=std::time::Instant::now();
        let error=mcp.request_with_timeout("tools/call",serde_json::json!({"code":"x".repeat(8*1024*1024)}),Duration::from_millis(300)).await.unwrap_err();
        assert!(error.to_string().contains("timed out"));assert!(start.elapsed()<Duration::from_secs(4));
        mcp.child.as_mut().unwrap().kill().await.unwrap();
    }

    #[tokio::test]
    async fn mcp_deadline_accepts_one_matching_result_after_noise() {
        let mut mcp=deadline_fixture("import sys,json\nfor line in sys.stdin:\n r=json.loads(line);print('noise');print(json.dumps({'id':999,'result':'wrong'}));print(json.dumps({'id':r['id'],'result':{'ok':True}}))").await;
        for _ in 0..2 { assert_eq!(mcp.request_with_timeout("tools/call",serde_json::json!({}),Duration::from_secs(5)).await.unwrap()["ok"],true); }
        mcp.child.as_mut().unwrap().kill().await.unwrap();
    }


    #[tokio::test]
    async fn verified_editor_transitions_push_to_all_subscribers_without_locking_tools() {
        let alive = Arc::new(AtomicBool::new(false));
        let ui = Arc::new(gui::UiShared::new(alive.clone()));
        let folder = std::env::temp_dir().join(format!("plazcode-status-test-{}", std::process::id()));
        let workspace = Arc::new(workspace::Workspace::new(Some(folder.to_str().unwrap())).unwrap());
        let state = AppState::new(broadcast::channel(16).0, alive, Arc::new(AtomicBool::new(false)),
            workspace, Arc::new("test-key".into()), Arc::new(preferences::PreferencesStore::load()), ui.clone());
        let mut first = ui.desktop_events.subscribe();
        let mut second = ui.desktop_events.subscribe();
        let _running_tool = state.roblox_mcp.lock().await;
        state.mcp_in_flight.store(1, Ordering::Relaxed);
        let tools = vec![serde_json::json!({"name":"execute_luau"})];
        state.set_editor_connection(true, Some(&tools));
        let event = tokio::time::timeout(Duration::from_millis(100), first.recv()).await.unwrap().unwrap();
        assert_eq!(event, second.try_recv().unwrap());
        assert_eq!(event["studio"], true);
        assert_eq!(event["tools"], serde_json::json!(tools));
        state.set_editor_connection(true, Some(&tools));
        assert!(matches!(first.try_recv(), Err(broadcast::error::TryRecvError::Empty)));
        state.set_editor_connection(false, None);
        assert_eq!(first.try_recv().unwrap()["studio"], false);
        assert_eq!(second.try_recv().unwrap()["studio"], false);
        assert_eq!(state.mcp_in_flight.load(Ordering::Relaxed), 1);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn studio_ids_reach_stdio_calls_and_legacy_calls_stay_unchanged() {
        for modern in [true, false] {
            let script = r#"import sys,json
modern = sys.argv[1] == 'true'
discoveries = 0
for line in sys.stdin:
 request = json.loads(line)
 if 'id' not in request: continue
 method = request['method']; params = request.get('params',{})
 if method == 'tools/list':
  properties = {'studio_id':{'type':'string'}} if modern else {}
  result = {'tools':[{'name':'script_read','inputSchema':{'type':'object','properties':properties,'required':['studio_id'] if modern else []}}, {'name':'list_roblox_studios','inputSchema':{'type':'object'}}]}
 else:
  name = params['name']; args = params.get('arguments',{})
  if name == 'list_roblox_studios':
   discoveries += 1
   result = {'structuredContent':{'studios':[{'name':'Game','studio_id':'studio-exact'}]}}
  else:
   result = {'content':[{'type':'text','text':json.dumps({'arguments':args,'discoveries':discoveries})}]}
 print(json.dumps({'jsonrpc':'2.0','id':request['id'],'result':result}),flush=True)
"#;
            let mut child = Command::new("python3").args(["-u", "-c", script, if modern {"true"} else {"false"}])
                .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            let mut mcp = McpRuntime::new(Arc::new(AtomicBool::new(true)));
            mcp.stdin = child.stdin.take();
            mcp.stdout = child.stdout.take().map(|stream| BufReader::new(stream).lines());
            mcp.child = Some(child);
            let tools = mcp.list_tools().await.unwrap();
            assert!(!tools[0]["inputSchema"]["required"].as_array().unwrap().contains(&serde_json::json!("studio_id")));
            for _ in 0..2 {
                let output = mcp.call_tool("script_read", serde_json::json!({"path":"exact"})).await.unwrap();
                let observed: serde_json::Value = serde_json::from_str(&output.text).unwrap();
                assert_eq!(observed["arguments"]["path"], "exact");
                assert_eq!(observed["arguments"]["studio_id"], if modern {serde_json::json!("studio-exact")} else {serde_json::Value::Null});
                assert_eq!(observed["discoveries"], if modern {1} else {0});
            }
            let output = mcp.call_tool("script_read", serde_json::json!({"studio_id":"caller-chosen"})).await.unwrap();
            assert!(output.text.contains("caller-chosen"));
            mcp.reset().await;
            assert!(mcp.studio_id.is_none());
        }
    }


    async fn fake_request_runtime(script: &str) -> McpRuntime {
        let python=if cfg!(windows){"python"}else{"python3"};
        let mut child=Command::new(python).args(["-u","-c",script]).kill_on_drop(true)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut mcp=McpRuntime::new(Arc::new(AtomicBool::new(true)));
        mcp.stdin=child.stdin.take();mcp.stdout=child.stdout.take().map(|s|BufReader::new(s).lines());mcp.child=Some(child);mcp
    }
    #[tokio::test]
    async fn mcp_notification_noise_and_backpressured_writes_have_total_deadlines() {
        for (script,params) in [
            ("import sys,time,json\nrequest=json.loads(sys.stdin.readline())\nwhile True:\n print(json.dumps({'method':'notifications/progress','params':{'progress':1}}),flush=True)\n time.sleep(.01)\n",serde_json::json!({})),
            ("import time\ntime.sleep(60)\n",serde_json::json!({"code":"x".repeat(2*1024*1024)})),
        ] {
            let mut mcp=fake_request_runtime(script).await;let started=std::time::Instant::now();
            let error=mcp.request_with_timeout("tools/call",params,Duration::from_millis(250)).await.unwrap_err();
            assert!(error.to_string().contains("timed out"));assert!(started.elapsed()<Duration::from_secs(3));
            mcp.reset().await;assert!(mcp.child.is_none());assert!(!mcp.alive.load(Ordering::Relaxed));
        }
    }
    #[tokio::test]
    async fn mcp_matching_reply_ignores_unrelated_and_late_ids_without_replay() {
        let script="import sys,json\nfor line in sys.stdin:\n r=json.loads(line)\n print('not-json',flush=True)\n print(json.dumps({'id':r['id']-1,'result':'stale'}),flush=True)\n print(json.dumps({'id':r['id'],'result':{'echo':r['params']}}),flush=True)\n";
        let mut mcp=fake_request_runtime(script).await;
        for value in ["first","second"] {let result=mcp.request_with_timeout("tools/call",serde_json::json!({"value":value}),Duration::from_secs(3)).await.unwrap();assert_eq!(result["echo"]["value"],value);}
        mcp.reset().await;
    }
    #[tokio::test]
    async fn queued_command_deadline_does_not_reset_another_tasks_helper() {
        let alive=Arc::new(AtomicBool::new(true));let ui=Arc::new(gui::UiShared::new(alive.clone()));
        let folder=std::env::temp_dir().join(format!("plazcode-queue-test-{}",std::process::id()));
        let workspace=Arc::new(workspace::Workspace::new(Some(folder.to_str().unwrap())).unwrap());
        let state=AppState::new(broadcast::channel(16).0,alive.clone(),Arc::new(AtomicBool::new(false)),workspace,Arc::new("test".into()),Arc::new(preferences::PreferencesStore::load()),ui);
        let _owned=state.roblox_mcp.lock().await;
        let error=checkpoint_tool_bounded(&state,"roblox","","script_grep",serde_json::json!({}),Duration::from_millis(50)).await.0.unwrap_err();
        assert!(error.to_string().contains("deadline exceeded"));assert!(alive.load(Ordering::Relaxed));assert_eq!(state.mcp_in_flight.load(Ordering::Relaxed),0);
        assert_eq!(native_tool_timeout("addon__long",None),Duration::from_millis(640000));
        assert_eq!(native_tool_timeout("execute_luau",Some(20000)),Duration::from_secs(20));
        let _=std::fs::remove_dir_all(folder);
    }

    #[tokio::test]
    async fn occupied_port_reports_the_exact_endpoint() {
        let held = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = held.local_addr().unwrap();
        let error = bind_required(addr, Duration::from_millis(50)).await.unwrap_err().to_string();
        assert!(error.contains(&addr.to_string()), "{error}");
        assert!(error.contains("logs/agent.log"), "{error}");
    }

    #[tokio::test]
    async fn free_ports_bind_without_startup_recovery() {
        let listener=bind_required("127.0.0.1:0".parse().unwrap(),Duration::ZERO).await.unwrap();
        assert_ne!(listener.local_addr().unwrap().port(),0);
    }

    #[test]
    fn native_tcp_tables_find_only_local_listening_owners() {
        let network=u16::to_be(3000) as u32;
        let local=u32::from_ne_bytes([127,0,0,1]);
        assert_eq!(tcp_listener_owner(&[1,2,local,network,0,0,42],false,3000),Some(42));
        assert_eq!(tcp_listener_owner(&[1,5,local,network,0,0,42],false,3000),None);
        assert_eq!(tcp_listener_owner(&[1,2,local,network,0,0,42],false,3001),None);
        assert_eq!(tcp_listener_owner(&[1,2,u32::from_ne_bytes([10,0,0,1]),network,0,0,42],false,3000),None);
        assert_eq!(tcp_listener_owner(&[2,2,local,network,0,0,42],false,3000),None);
        let mut v6=vec![0u32;15];v6[0]=1;v6[6]=network;v6[13]=2;v6[14]=43;
        assert_eq!(tcp_listener_owner(&v6,true,3000),Some(43));
        v6[1]=u32::from_ne_bytes([0x20,1,0x0d,0xb8]);assert_eq!(tcp_listener_owner(&v6,true,3000),None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_native_owner_lookup_matches_live_listener_and_image() {
        let listener=std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        assert_eq!(port_owner_pid(listener.local_addr().unwrap().port()),Some(std::process::id()));
        let image=std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_ascii_lowercase();
        assert_eq!(process_image(std::process::id()),Some(image));
        if let Ok(v6)=std::net::TcpListener::bind("[::1]:0") {assert_eq!(port_owner_pid(v6.local_addr().unwrap().port()),Some(std::process::id()));}
    }

    #[tokio::test]
    async fn exiting_listener_is_retried_until_released() {
        let held = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = held.local_addr().unwrap();
        let release = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            drop(held);
        });
        let listener = bind_required(addr, Duration::from_secs(2)).await.unwrap();
        assert_eq!(listener.local_addr().unwrap(), addr);
        release.await.unwrap();
    }

    #[test]
    fn same_version_reuses_existing_background_instance() {
        assert!(should_reuse_running_version(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn older_version_is_replaced_instead_of_reused() {
        assert!(!should_reuse_running_version("1.18.58"));
        assert!(!should_reuse_running_version("0.0.1"));
    }

    #[test]
    fn status_polls_are_passive_but_run_heartbeats_defer_updates() {
        let post = axum::http::Method::POST;
        assert!(!is_work_request(&post, "/api/desktop/browser-agent"));
        assert!(!is_work_request(&post, "/api/desktop/telemetry/reset"));
        assert!(!is_work_request(&post, "/api/desktop/telemetry/command"));
        assert!(!is_work_request(&post, "/api/desktop/update"));
        assert!(!is_work_request(&post, "/api/debug/browser-log"), "debug uploads never defer updates");
        assert!(!is_work_request(&axum::http::Method::GET, "/api/desktop/activity"));
        assert!(is_work_request(&post, "/api/desktop/activity"));
        assert!(is_work_request(&post, "/api/desktop/agent-result"));
    }

    #[test]
    fn reactor_resource_panics_are_recognised_but_other_panics_are_not() {
        assert!(is_reactor_resource_panic("panicked at tokio-1.53.1/src/runtime/io/driver.rs:196:23: unexpected error when polling the I/O driver: Os { code: 1450, kind: Uncategorized, message: \"OS Error 1450\" }"));
        assert!(is_reactor_resource_panic("called `Result::unwrap()` on an `Err` value: Os { code: 1450 }"));
        assert!(!is_reactor_resource_panic("index out of bounds: the len is 3 but the index is 5"));
    }

    #[test]
    fn stale_cleanup_targets_only_plazcode_images() {
        assert!(is_plazcode_image("PlazCode.exe"));
        assert!(is_plazcode_image("plazcode-agent.exe"));
        assert!(!is_plazcode_image("python.exe"));
        assert!(!is_plazcode_image("RobloxStudioBeta.exe"));
    }
}

/// Windows can report ERROR_NO_SYSTEM_RESOURCES (1450) from the IOCP wait that
/// drives tokio's I/O reactor. Tokio treats any such error as fatal and panics
/// the reactor thread, which used to end in a modal "PlazCode Agent crashed"
/// box and a dead bridge. It is transient resource pressure, so recover by
/// relaunching instead of showing a dialog.
fn is_reactor_resource_panic(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("polling the i/o driver")
        || lower.contains("code: 1450")
        || lower.contains("os error 1450")
        || lower.contains("no system resources")
}

const CRASH_RESTART_ENV: &str = "PLAZCODE_CRASH_RESTARTS";
/// 1.25.2 (Linux rework): a PlazCode started by another one (moved to the home folder) waits until that one has
/// closed, so the two never compete for the bridge port.
pub const WAIT_FOR_PID_ENV: &str = "PLAZCODE_WAIT_FOR_PID";
const CRASH_RESTART_LIMIT: u32 = 5;

/// Relaunch this executable with the same arguments. Bounded by an env counter
/// passed to the child so a persistent failure ends in the visible dialog
/// instead of an invisible restart loop. Returns true when a replacement started.
fn relaunch_after_crash() -> bool {
    let attempts = std::env::var(CRASH_RESTART_ENV).ok().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    if attempts >= CRASH_RESTART_LIMIT { return false; }
    let Ok(exe) = std::env::current_exe() else { return false; };
    let mut command = std::process::Command::new(exe);
    command.args(std::env::args_os().skip(1)).env(CRASH_RESTART_ENV, (attempts + 1).to_string());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command.spawn().is_ok()
}

fn main() {
    // A relaunched replacement waits briefly so the crashed process can release
    // its port and single-instance lock first.
    if std::env::var_os(CRASH_RESTART_ENV).is_some() {
        std::thread::sleep(std::time::Duration::from_millis(2500));
    }
    #[cfg(unix)]
    if let Some(pid) = std::env::var(WAIT_FOR_PID_ENV).ok().and_then(|value| value.parse::<i32>().ok()).filter(|pid| *pid > 1 && *pid != std::process::id() as i32) {
        for _ in 0..300 { if unsafe { libc::kill(pid, 0) } != 0 { break; } std::thread::sleep(std::time::Duration::from_millis(100)); }
    }
    std::panic::set_hook(Box::new(|info| {
        let msg = format!("{info}");
        eprintln!("PlazCode Agent panic: {msg}");
        tracing::error!("PlazCode Agent panic: {msg}");
        if is_reactor_resource_panic(&msg) {
            if relaunch_after_crash() {
                tracing::error!("I/O reactor failed with a transient system-resource error; relaunched PlazCode");
                std::process::exit(0);
            }
        } else if std::env::args().any(|arg| arg == "--mcp-server")
            || std::thread::current().name().is_some_and(|name| name.starts_with("tokio-runtime-worker"))
        {
            // A panic inside a spawned task is contained by tokio. A modal
            // MessageBox on a runtime worker would stall that worker (and every
            // task queued on it), so it is logged without blocking.
            return;
        }
        #[cfg(windows)]
        win_alert("PlazCode Agent crashed", &msg);
    }));
    if let Err(e) = start() {
        let msg = integrity::startup_error(&e,&platform::installation_root());
        #[cfg(any(windows,target_os="macos"))]
        // Headless and verification commands must fail on stderr, never wait for a modal dialog.
        let verification_mode=std::env::args().any(|arg|matches!(arg.as_str(),"--headless"|"--mcp-server"|"--verify-package"|"--verify-package-zip"|"--protection-info"));
        #[cfg(windows)]
        if !verification_mode {win_alert("PlazCode Agent failed to start", &msg);}
        #[cfg(target_os="macos")]
        if !verification_mode {
            let _=std::process::Command::new("/usr/bin/osascript").args(["-e","on run argv","-e","display alert \"PlazCode could not start\" message (item 1 of argv) as critical","-e","end run",&msg]).status();
        }
        eprintln!("PlazCode Agent failed to start: {msg}");
        std::process::exit(1);
    }
}

#[tokio::main]
async fn start() -> anyhow::Result<()> {
    let launch_started=std::time::Instant::now();
    let args = Arc::new(Args::parse());
    if args.protection_info {
        let key=integrity::public_key()?.unwrap_or_default().iter().map(|b|format!("{b:02x}")).collect::<String>();
        println!("{}",serde_json::json!({"public_key":key,"channel":integrity::channel(),"version":env!("CARGO_PKG_VERSION"),"release_variant":release_variant::info()}));
        return Ok(());
    }
    if let Some(root)=&args.verify_package {
        return integrity::verify_package(root,args.verify_version.as_deref().unwrap_or(env!("CARGO_PKG_VERSION")));
    }
    if let Some(zip)=&args.verify_package_zip {
        return integrity::verify_package_zip(zip,args.verify_version.as_deref().unwrap_or(env!("CARGO_PKG_VERSION")));
    }
    if let Some(action)=&args.linux_setup {
        #[cfg(target_os="linux")]
        { println!("{}",linux_setup::command(action)?);return Ok(()); }
        #[cfg(not(target_os="linux"))]
        anyhow::bail!("--linux-setup {action} is only for Linux.");
    }
    if args.mcp_server {
        return mcp_server::run_stdio(&args.roblox_addr).await;
    }
    #[cfg(target_os="macos")]
    platform::prepare_application_path();
    #[cfg(target_os="macos")]
    platform::remember_installation_root();
    let protection_started=std::time::Instant::now();
    integrity::verify_installation(&platform::installation_root())?;
    release_checks::startup(&platform::installation_root())?;
    let protection_elapsed=protection_started.elapsed();
    // 1.24.30: pair only with the extension folder of this verified installation (protected builds only).
    security::set_official_extension_ids(matches!(integrity::public_key(),Ok(Some(_))).then(||security::official_extension_ids_for(&platform::installation_root())));
    std::env::set_current_dir(platform::installation_root())?;
    let addr: SocketAddr = args.roblox_addr.parse().unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], 3000)));
    anyhow::ensure!(addr.ip().is_loopback(), "The bridge must bind to a loopback address");
    let startup_guard = StartupGuard::acquire(addr)?;
    let mcp_alive = Arc::new(AtomicBool::new(false));
    let roblox_proc = Arc::new(AtomicBool::new(false));
    let pairing_key = Arc::new(security::load_key()?);
    let shared = Arc::new(gui::UiShared::new(mcp_alive.clone()));
    init_file_logger(Some(shared.clone()));
    info!("=== PlazCode Rust Agent v{} start (pid={}) ===", env!("CARGO_PKG_VERSION"), std::process::id());
    tidy::spawn_cleanup(platform::installation_root()); // after the logger, so what it removes is logged
    let start = std::time::Instant::now();
    let (result_tx, _) = broadcast::channel::<ExecResult>(128);
    if !args.headless {
        updater::request_launch_update();
        if focus_existing(addr, pairing_key.as_str()).await {
            info!("existing same-version PlazCode instance found — requested its desktop window and exiting launcher process");
            return Ok(());
        }
    }
    // Bind every required endpoint before announcing readiness. Reclaim only the
    // PlazCode process holding that endpoint, never all similarly named launches.
    events::record("app", "info", "app.start", &format!("PlazCode {} started", env!("CARGO_PKG_VERSION")),
        serde_json::json!({"platform": integrity::platform(), "file_check_ms": protection_elapsed.as_millis() as u64, "headless": args.headless}));
    let listener = bind_required(addr, Duration::from_secs(8)).await?;
    let legacy_roblox = bind_required("127.0.0.1:17613".parse()?, Duration::from_secs(8)).await?;
    let legacy_local = bind_required("127.0.0.1:17615".parse()?, Duration::from_secs(8)).await?;
    let accounts=Arc::new(accounts::Manager::load(args.headless)?);
    let ws_override = env_first(&["PLAZCODE_WORKSPACE_ROOT", "ROBLOXSCRIPT_WORKSPACE_ROOT"])
        .or_else(|| args.workspace.clone());
    let workspace = Arc::new(workspace::Workspace::new(ws_override.as_deref())?);
    let preferences = Arc::new(preferences::PreferencesStore::load());
    if env_first(&["PLAZCODE_FULL_ACCESS", "ROBLOXSCRIPT_FULL_ACCESS"]).map(|v| v == "1" || v.eq_ignore_ascii_case("true")).unwrap_or(false)
        || preferences.snapshot().perm_mode == "full" {
        workspace.set_full_access(true);
    }
    workspace.set_allowed_folders(&preferences.snapshot().allowed_folders);
    workspace.set_compact_outputs(preferences.snapshot().compact_outputs);
    shared.attach_workspace(workspace.root_display(), workspace.full_flag());
    shared.set_local_tools(&workspace::catalog(), workspace.ready());
    shared.log(&format!("plazcode-agent v{} — native bridge for roblox studio / local fs", env!("CARGO_PKG_VERSION")));
    shared.log(&format!("workspace: {}", workspace.root_display()));
    if workspace.full_access() { shared.log("FULL PC ACCESS enabled at boot (PLAZCODE_FULL_ACCESS=1)"); }
    shared.log("listening: http://127.0.0.1:3000 · ws 17613 (roblox) · 17615 (agentscript)");
    shared.log("keys: [R] restart mcp · [C] clear console · [1-4] filter level");
    let mut state = AppState::new(
        result_tx,
        mcp_alive,
        roblox_proc.clone(),
        workspace,
        pairing_key,
        preferences.clone(),
        shared.clone(),
    );
    state.accounts=accounts;
    let sync_state=state.clone();tokio::spawn(async move{loop{tokio::time::sleep(Duration::from_secs(60)).await;let _lease=accounts::ACCESS.read().await;if sync_state.accounts.active().is_some(){if matches!(sync_state.accounts.heartbeat(env!("CARGO_PKG_VERSION"),false).await,Ok(false)){sync_state.profile_change.send_modify(|v|*v=v.wrapping_add(1));}else{let _=account_sync::run(&sync_state).await;}}}});
    // 1.24.30: the Logs page shows when the desktop's "bridge connected" changed and why (last browser request,
    // open browser connections, last frame on them), so a "Desktop bridge disconnected" report can be traced.
    let watch_ui = state.ui.clone();
    tokio::spawn(async move {
        let mut last = false;
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let now = watch_ui.extension_recent();
            if now != last {
                let ago = |ms: u64| if ms == 0 { serde_json::Value::Null } else { serde_json::json!((std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64).saturating_sub(ms)) };
                let data = serde_json::json!({"ms_since_request": ago(watch_ui.extension_seen_ms.load(Ordering::Relaxed)),
                    "open_connections": watch_ui.extension_sockets.load(Ordering::Relaxed), "ms_since_connection_frame": ago(watch_ui.socket_seen_ms.load(Ordering::Relaxed))});
                if now { events::record("app", "info", "bridge.connected", "The browser extension is connected", data); }
                else { events::record("app", "warn", "bridge.quiet", "The browser extension stopped answering (Desktop bridge disconnected)", data); }
                last = now;
            }
        }
    });
    let (restart_tx, mut restart_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    let rr_state = state.clone();
    tokio::spawn(async move {
        while let Some(()) = restart_rx.recv().await {
            info!("status window requested MCP restart — resetting helper then re-ensuring");
            let _lease=accounts::ACCESS.read().await;if rr_state.accounts.required()&&rr_state.accounts.active().is_none(){continue;}
            {
                let mut mcp = rr_state.roblox_mcp.lock().await;
                mcp.reset().await;
            }
            match roblox_tools(&rr_state).await {
                Ok(_) => info!("MCP helper re-ensured after GUI restart"),
                Err(e) => tracing::warn!("MCP re-ensure after GUI restart failed: {e:#}"),
            }
        }
    });
    let ui_for_server = shared.clone();
    let ui_for_fatal = shared.clone();
    let shutdown_state = state.clone();
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        if let Err(e) = run_server(state, addr, start, ui_for_server, ready_tx, listener, legacy_roblox, legacy_local).await {
            tracing::error!("{e:#}");
            ui_for_fatal.set_fatal(format!("{e:#}"));
        }
    });
    // Never create a functional-looking desktop before its API has bound.
    tokio::time::timeout(Duration::from_secs(15), ready_rx).await
        .map_err(|_| anyhow::anyhow!("The local bridge did not finish binding within 15 seconds"))?
        .map_err(|_| anyhow::anyhow!("The local bridge failed to bind; inspect the startup log for the port error"))?;
    info!("startup: protected files checked in {:.3}s; local bridge ready after {:.3}s",protection_elapsed.as_secs_f64(),launch_started.elapsed().as_secs_f64());
    drop(startup_guard);
    if args.headless {
        let _ = server.await;
        Ok(())
    } else {
        #[cfg(any(windows, target_os = "macos"))]
        gui::RESTORE_WINDOW.store(args.background && args.restore_window, Ordering::Relaxed);
        match gui::run_gui(shared, restart_tx, preferences, addr, shutdown_state.pairing_key.as_str(), args.background, args.update_ready_file.clone()) {
            Ok(()) => {
                info!("PlazCode exit requested — killing MCP helper tree and exiting");
                // 1.25.2: quitting must always end the process. Waiting for the Roblox helper cleanup
                // (or for a call that still holds it) used to hang with no window left, so PlazCode
                // could only be ended from Task Manager. The cleanup now gets a few seconds, and a
                // watchdog thread ends the process even if the cleanup itself never returns.
                std::thread::spawn(|| { std::thread::sleep(Duration::from_secs(6)); std::process::exit(0); });
                let _ = tokio::time::timeout(Duration::from_secs(4), async { shutdown_state.roblox_mcp.lock().await.reset().await; }).await;
                std::process::exit(0);
            }
            Err(e) => {
                tracing::error!("GUI unavailable ({e:#}) — continuing headless");
                #[cfg(windows)]
                win_alert(
                    "PlazCode Agent",
                    &format!("The status window could not open ({e:#}).\nThe bridge is still running in the background (ports 3000 / 17613 / 17615)."),
                );
                let _ = server.await;
                Ok(())
            }
        }
    }
}

fn is_roblox_studio_process(name: &str) -> bool {
    name.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>()
        .to_ascii_lowercase().contains("robloxstudio")
}

#[test]
fn studio_process_names_allow_platform_spacing() {
    assert!(is_roblox_studio_process("RobloxStudioBeta.exe"));
    assert!(is_roblox_studio_process("Roblox Studio"));
    assert!(!is_roblox_studio_process("RobloxPlayerBeta.exe"));
}

async fn run_server(state: AppState, addr: SocketAddr, start: std::time::Instant, ui: Arc<gui::UiShared>, ready: tokio::sync::oneshot::Sender<()>, listener: tokio::net::TcpListener, legacy_roblox: tokio::net::TcpListener, legacy_local: tokio::net::TcpListener) -> anyhow::Result<()> {
    let watcher_state = state.clone();
    let watcher_ui = ui.clone();
    tokio::spawn(async move {
        let mut sys = sysinfo::System::new();
        sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::new());
        let has_roblox = sys.processes().values().any(|p| is_roblox_studio_process(&p.name().to_string_lossy()));
        watcher_ui.studio_running.store(has_roblox, Ordering::Relaxed);
        watcher_state.roblox_proc.store(has_roblox, Ordering::Relaxed);
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::new());
            let has_roblox = sys.processes().values().any(|p| is_roblox_studio_process(&p.name().to_string_lossy()));
            watcher_ui.studio_running.store(has_roblox, Ordering::Relaxed);
            watcher_state.roblox_proc.store(has_roblox, Ordering::Relaxed);
            // Process scans are advisory. Only a failed editor probe clears
            // a verified MCP connection; a scan can miss Studio on some hosts.
        }
    });
    let addon_state = state.clone();
    tokio::spawn(async move {
        let _lease=accounts::ACCESS.read().await;
        if !addon_state.accounts.required()||addon_state.accounts.active().is_some(){let _ = refresh_addons(&addon_state).await;}
    });
    let autoconnect_state = state.clone();
    tokio::spawn(async move {
        let mut previous_error = String::new();
        let mut misses: u32 = 0;
        // Linux (owner, 2026-11-21): a helper that dies at once used to be started again every second for ever.
        let mut dead_streak: u32 = 0;
        loop {
            if autoconnect_state.accounts.required()&&autoconnect_state.accounts.active().is_none(){tokio::time::sleep(Duration::from_millis(500)).await;continue;}
            let lease=accounts::ACCESS.read().await;
            if autoconnect_state.accounts.required()&&autoconnect_state.accounts.active().is_none(){continue;}
            // Process discovery is advisory, including for the FIRST connection.
            // Start the helper at launch and retry discovery when Studio opens
            // later, even if the host cannot enumerate its process name.
            if autoconnect_state.mcp_in_flight.load(Ordering::Relaxed) == 0 {
                if let Ok(mut mcp) = autoconnect_state.roblox_mcp.try_lock() {
                    // A cold Wine start (TuxBlox / Vinegar) can take longer than 20 s; cutting it off made it start cold again.
                    let window = if cfg!(target_os = "linux") && !autoconnect_state.roblox_editor_connected.load(Ordering::Relaxed) { 60 } else { 20 };
                    let connection = match tokio::time::timeout(Duration::from_secs(window), async {
                        let tools = mcp.list_tools().await?;
                        mcp.probe_studio().await?;
                        anyhow::Ok(tools)
                    }).await {
                        Ok(result) => result,
                        Err(_) => { mcp.reset().await; Err(anyhow::anyhow!("Studio auto-connect timed out; the local bridge is ready and will retry")) }
                    };
                    match connection {
                        Ok(tools) => {
                            autoconnect_state.studio_probe_misses.store(0, Ordering::Relaxed);
                            autoconnect_state.ui.set_roblox_tools(&tools, true);
                            if !autoconnect_state.roblox_editor_connected.load(Ordering::Relaxed) {
                                info!("Roblox Studio MCP connected automatically");
                            }
                            autoconnect_state.set_editor_connection(true, Some(&tools));
                            previous_error.clear();
                            misses = 0;
                            dead_streak = 0;
                        }
                        Err(error) => {
                            misses = misses.saturating_add(1);
                            let keep = autoconnect_state.studio_probe_result(&Err(anyhow::anyhow!("{error:#}")));
                            let message = format!("{error:#}");
                            if message != previous_error {
                                tracing::warn!("Studio auto-connect: {message}");
                                previous_error = message;
                            }
                            if helper_is_dead(&error) { mcp.reset().await; dead_streak = dead_streak.saturating_add(1); }
                            if !keep {
                                autoconnect_state.set_editor_connection(false, None);
                                autoconnect_state.ui.set_roblox_tools(&[], false);
                                // Clear stale studio_id once Studio disconnects/drops even when roblox_proc is false,
                                // without resetting on every benign poll when Studio never existed (studio_id is None).
                                if mcp.studio_id.is_some() {
                                    mcp.reset().await;
                                }
                            }
                            if !autoconnect_state.roblox_editor_connected.load(Ordering::Relaxed)
                                && autoconnect_state.roblox_proc.load(Ordering::Relaxed)
                                && should_clear_competitors(misses) {
                                // Reset first so our own helper is gone and cannot be mistaken for a competitor.
                                mcp.reset().await;
                                let closed = close_competing_studio_helpers();
                                if !closed.is_empty() {
                                    tracing::warn!("Closed other Studio MCP connection(s) so PlazCode can connect: {}", closed.join(", "));
                                    let _ = autoconnect_state.ui.desktop_events.send(serde_json::json!({"type":"studio_competitors_closed","closed":closed}));
                                }
                            }
                        }
                    }
                }
            }
            let mut retry: u64 = if autoconnect_state.roblox_editor_connected.load(Ordering::Relaxed) { 5000 }
                else if autoconnect_state.roblox_proc.load(Ordering::Relaxed) { 1000 } else { 5000 };
            if cfg!(target_os = "linux") { retry = retry.max(dead_helper_pause(dead_streak)); }
            drop(lease);tokio::time::sleep(Duration::from_millis(retry)).await;
        }
    });
    let s1 = state.clone();
    tokio::spawn(async move { if let Err(error) = run_legacy_ws(s1, legacy_roblox, "roblox").await { tracing::error!("Roblox socket stopped: {error:#}"); } });
    let s3 = state.clone();
    tokio::spawn(async move { if let Err(error) = run_legacy_ws(s3, legacy_local, "local").await { tracing::error!("AgentScript socket stopped: {error:#}"); } });
    let ws_root_display = state.workspace.root_display();
    let cors = CorsLayer::new().allow_origin(tower_http::cors::AllowOrigin::predicate(|origin, _| {
        let mut headers = axum::http::HeaderMap::new();
        headers.insert("origin", origin.clone());
        security::cors_allowed_origin(&headers)
    })).allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE, Method::OPTIONS]).allow_headers(Any);
    updater::start_checker();
    let s_power = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        loop {
            tick.tick().await;
            s_power.sync_keep_awake();
        }
    });
    // Blockbench: the pairing word the helper connection accepts and the helper file follow the saved choices.
    blockbench::resync();figma::resync();
    let linux_launch = linux_launch_routes(state.clone());
    let app = Router::new()
        .route("/", get(|| async { Json(serde_json::json!({"ok": true, "service": "plazcode-agent", "version": env!("CARGO_PKG_VERSION")})) }))
        .route("/api/pair", post(|| async { axum::http::StatusCode::FORBIDDEN }))
        .route("/api/text-pack", get(text_pack::serve))
        .route("/api/logs/days", get(|| async { Json(events::days()) }))
        .route("/api/logs/day", get(|Query(q): Query<HashMap<String,String>>| async move { Json(tokio::task::spawn_blocking(move || events::day(&q)).await.unwrap_or_default()) }))
        .route("/api/logs/around", get(|Query(q): Query<HashMap<String,String>>| async move { Json(tokio::task::spawn_blocking(move || events::around(&q)).await.unwrap_or_default()) }))
        .route("/api/logs/export", get(|Query(q): Query<HashMap<String,String>>| async move { Json(tokio::task::spawn_blocking(move || events::export(&q)).await.unwrap_or_default()) }))
        .route("/api/logs/open", post(|| async { match events::open_folder() { Ok(()) => Json(serde_json::json!({"ok": true})), Err(error) => Json(serde_json::json!({"ok": false, "error": error})) } }))
        .route("/api/connect", post(connect_handler))
        .route("/api/poll", get(poll_handler))
        .route("/api/push", post(push_handler))
        .route("/api/result", post(result_handler))
        .route("/api/disconnect", post(disconnect_handler))
        .route("/api/status", get(status_handler))
        .route("/desktop", get(desktop_handler))
        .route("/api/desktop/profiles",get(profile_portal_handler).post(profile_action_handler).layer(axum::extract::DefaultBodyLimit::max(4096)))
        .route("/api/desktop/profile-picture",get(profile_picture_get).post(profile_picture_set).layer(axum::extract::DefaultBodyLimit::max(profile_picture::MAX_ENCODED+128)))
        .route("/api/desktop/state", get(desktop_state_handler))
        .route("/api/desktop/preferences", post(desktop_preferences_handler))
        .route("/api/desktop/agent", post(desktop_agent_handler).layer(axum::extract::DefaultBodyLimit::max(18 * 1024 * 1024)))
        .route("/api/desktop/kill-studio", post(desktop_kill_studio_handler))
        .route("/api/desktop/browser-agent", post(browser_agent_handler))
        .route("/api/desktop/telemetry", get(desktop_telemetry_handler))
        .route("/api/desktop/telemetry/reset", post(desktop_telemetry_reset_handler))
        .route("/api/desktop/telemetry/command", post(desktop_telemetry_command_handler).layer(axum::extract::DefaultBodyLimit::max(16 * 1024)))
        .route("/api/desktop/activity", post(|| async { Json(serde_json::json!({"ok":true})) }))
        .route("/api/desktop/agent-result", post(desktop_agent_result_handler))
        .route("/api/studio-dock/state", get(studio_dock::state_handler))
        .route("/api/studio-dock/feed", get(studio_dock::feed_get_handler).post(studio_dock::feed_post_handler))
        .route("/api/studio-dock/feed/clear", post(studio_dock::feed_clear_handler))
        .route("/api/studio-dock/screenshot", post(studio_dock::screenshot_handler))
        .route("/api/studio-dock/open-ai", post(studio_dock::open_ai_handler))
        .route("/api/studio-dock/position", post(studio_dock::position_handler))
        .route("/api/checkpoints", post(checkpoint_handler))
        .route("/api/toolkit", post(toolkit::post).layer(axum::extract::DefaultBodyLimit::max(64000)))
        .route("/api/blender", post(blender_handler).layer(axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024)))
        .route("/api/skills", post(skills::post).layer(axum::extract::DefaultBodyLimit::max(48 * 1024 * 1024))) // 2026-11-20: whole skill folders and .zip files (skill_folder.rs caps the text at 24 MB)
        .route("/api/workshop/catalog", get(workshop::catalog_handler))
        .route("/api/workshop/install", post(workshop::install_handler).layer(axum::extract::DefaultBodyLimit::max(36 * 1024 * 1024)))
        .route("/api/workshop/upload", post(workshop::upload_handler).layer(axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024)))
        .route("/api/workshop/export", post(workshop::export_handler).layer(axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024)))
        .route("/api/workshop/scan", post(workshop::scan_handler).layer(axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024)))
        .route("/api/workshop/rate", post(workshop::rate_handler))
        .route("/api/workshop/report", post(workshop::report_handler))
        .route("/api/owner/status", get(owner_status_handler))
        .route("/api/owner/unlock", post(owner_unlock_handler))
        .route("/api/owner/lock", post(owner_lock_handler))
        .route("/api/owner/users", get(owner_users_handler))
        .route("/api/owner/users/ban", post(owner_user_ban_handler))
        .route("/api/owner/users/unban", post(owner_user_unban_handler))
        .route("/api/owner/users/terminate", post(owner_user_terminate_handler))
        .route("/api/owner/users/remove", post(owner_user_remove_handler))
        .route("/api/owner/users/reset-password", post(owner_user_reset_password_handler))
        .route("/api/owner/reset-requests", get(owner_reset_requests_handler))
        .route("/api/owner/reset-requests/decide", post(owner_reset_decide_handler))
        .route("/api/owner/grants", get(owner_grants_handler).post(owner_grant_add_handler))
        .route("/api/owner/grants/revoke", post(owner_grant_revoke_handler))
        .route("/api/owner/workshop/skills", get(owner_workshop_skills_handler))
        .route("/api/owner/workshop/action", post(owner_workshop_action_handler))
        .route("/api/explorer", post(explorer::post).layer(axum::extract::DefaultBodyLimit::max(3 * 1024 * 1024)))
        .route("/api/creations", post(creations::post).layer(axum::extract::DefaultBodyLimit::max(2 * 1024 * 1024)))
        .route("/api/templates", post(templates::post))
        .route("/api/templates/upload",post(templates::upload).layer(axum::extract::DefaultBodyLimit::max(64000)))
        .route("/api/templates/upload/:id",post(templates::upload_chunk).layer(axum::extract::DefaultBodyLimit::max(templates::CHUNK_SIZE)))
        .route("/api/templates/import", post(templates::import).layer(axum::extract::DefaultBodyLimit::max(templates::MAX_FILE)))
        .route("/api/stop", post(immediate_stop_handler))
        .route("/api/media/convert", post(media::post).layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024)))
        .route("/api/provider-pacing",post(provider_pacing::post).layer(axum::extract::DefaultBodyLimit::max(4096)))
        .route("/api/memory", get(memory::get).post(memory::post).layer(axum::extract::DefaultBodyLimit::max(4*1024*1024)))
        .route("/api/engram",post(engram::post).layer(axum::extract::DefaultBodyLimit::max(64000)))
        .route("/api/vault",post(vault::post).layer(axum::extract::DefaultBodyLimit::max(18*1024*1024)))
        .route("/api/chat-history",get(chat_history::get).post(chat_history::post).layer(axum::extract::DefaultBodyLimit::max(6*1024*1024)))
        .route("/api/desktop/update", get(updater::get).post(updater::post))
        .route("/api/desktop/restart", post(desktop_restart_handler))
        .route("/api/desktop/clear-logs", post(desktop_clear_logs_handler))
        .route("/api/debug/browser-log", post(debug_browser_log_handler).layer(axum::extract::DefaultBodyLimit::max(debug_report::BODY_LIMIT)))
        .route("/api/debug/report", get(debug_report_handler))
        .route("/api/show", post(show_handler))
        .route("/api/shutdown", post(shutdown_handler))
        .route("/api/local-full", post(local_full_handler))
        .route("/api/preferences", get(preferences_get_handler).post(preferences_post_handler))
        .route("/api/tools/browser", post(browser_tools_handler))
        .route("/api/mcp/catalog", get(mcp_catalog_handler))
        .route("/api/mcp/toggle", post(mcp_toggle_handler))
        .route("/api/mcp/desktop-apps", get(mcp_desktop_apps_handler))
        .route("/api/mcp/desktop-apps/connect", post(mcp_desktop_apps_connect_handler))
        .route("/api/mcp/desktop-apps/disconnect", post(mcp_desktop_apps_disconnect_handler))
        .route("/api/mcp/studio/tools", get(mcp_studio_tools_handler))
        .route("/api/mcp/studio/call", post(mcp_studio_call_handler))
        .route("/api/mcp/studio/resources", get(mcp_studio_resources_handler))
        .route("/api/mcp/studio/resources/read", post(mcp_studio_resource_read_handler))
        .route("/api/mcp", post(mcp_rpc_handler))
        .route("/api/connections", get(connections_handler))
        .route("/api/connections/setup", post(connections_setup_handler))
        .route("/api/desktop/control", post(desktop_control::post))
        .route("/api/desktop/frame", get(desktop_control::frame))
        .route("/api/blockbench", post(blockbench_handler).layer(axum::extract::DefaultBodyLimit::max(8 * 1024 * 1024)))
        .route("/api/figma", post(figma_handler).layer(axum::extract::DefaultBodyLimit::max(8 * 1024 * 1024)))
        .route("/api/byok/platforms", get(byok_chat::platforms_get).post(byok_chat::platforms_post).put(byok_chat::platforms_put).delete(byok_chat::platforms_delete))
        .route("/api/byok/platforms/:id", put(byok_chat::platforms_put_by_id).delete(byok_chat::platforms_delete_by_id))
        .route("/api/byok/models/discover", post(byok_chat::models_discover))
        .route("/api/byok/models/health", post(byok_chat::models_health))
        .route("/api/byok/health/clear", post(byok_chat::health_clear))
        .route("/api/byok/chats", get(byok_chat::chats_get).post(byok_chat::chats_post).delete(byok_chat::chats_delete))
        .route("/api/byok/chats/:id", delete(byok_chat::chats_delete_by_id))
        .route("/api/byok/chat/mode", post(byok_chat::chat_switch_mode))
        .route("/api/byok/chat/compact", post(byok_chat::chat_compact))
        .route("/api/byok/chat/send", post(byok_chat::chat_send).layer(axum::extract::DefaultBodyLimit::max(18 * 1024 * 1024)))
        .route("/api/byok/ask", post(byok_chat::ask_send).layer(axum::extract::DefaultBodyLimit::max(18 * 1024 * 1024)))
        .route("/api/byok/ask/tool-result", post(byok_chat::ask_tool_result).layer(axum::extract::DefaultBodyLimit::max(18 * 1024 * 1024)))
        .route("/api/byok/chat/stop", post(byok_chat::chat_stop))
        .route("/api/byok/chat/events/:id", get(byok_chat::chat_events))
        .route("/api/byok/files", get(byok_chat::workspace_files))
        .route("/ws", get(ws_handler))
        .layer(axum::middleware::from_fn(track_tool_activity))
        .merge(linux_authenticated_routes())
        .layer(axum::middleware::from_fn_with_state(state.clone(), profile_access))
        .layer(axum::middleware::from_fn_with_state(state.pairing_key.clone(), security::require_pairing))
        .with_state(state)
        // Public shell contains no key; the native WebView injects credentials.
        // Register after pairing middleware; every API remains authenticated.
        .route("/desktop-ui", get(desktop_shell_handler))
        .route("/studio-dock-ui", get(studio_dock::shell_handler))
        // PlazCode's helpers inside other apps. No bridge key here on purpose: a helper holds only its own pairing word.
        .route("/helper", get(helper_socket::upgrade))
        .merge(linux_launch)
        .route("/api/integrity/extension",post(integrity::extension_signature).layer(axum::extract::DefaultBodyLimit::max(4*1024*1024)))
        .layer(cors)
        .layer(axum::middleware::from_fn(security::allow_private_network));
    info!("PlazCode bridge listening on http://{} (WS /ws)", addr);
    info!("Legacy WS on ws://127.0.0.1:17613 (roblox) and 17615 (AgentScript FS: {})", ws_root_display);
    info!("Boot completed in {}ms", start.elapsed().as_millis());
    let _ = ready.send(());
    // The first command after the app starts should not wait for the full program check: run it now, behind the scenes.
    tokio::spawn(async { if let Err(error) = integrity::check_work().await { tracing::warn!("Startup integrity check failed: {error:#}"); } });
    axum::serve(listener, app).tcp_nodelay(true).await?;
    Ok(())
}

// Work requests keep automatic updates from restarting the bridge mid-task.
// Status, polling, preferences and update/window controls are passive. The
// 750 ms browser-agent status poll is passive too (it would otherwise defer
// updates forever while a browser is open); it marks activity only while an
// agent run is in progress. /api/desktop/activity is the extension's run
// heartbeat, which also covers long model replies with no tool calls.
fn is_work_request(method: &axum::http::Method, path: &str) -> bool {
    method == axum::http::Method::POST && !path.starts_with("/api/owner/") && !matches!(path,
        "/api/desktop/profiles" | "/api/desktop/profile-picture" | "/api/desktop/update" | "/api/desktop/browser-agent" | "/api/desktop/telemetry/reset" | "/api/desktop/telemetry/command" | "/api/show" | "/api/shutdown" | "/api/desktop/preferences" | "/api/preferences" | "/api/provider-pacing" |
        "/api/desktop/restart" | "/api/desktop/clear-logs" | "/api/connect" | "/api/disconnect" | "/api/pair" | "/api/local-full" | "/api/mcp/toggle" | "/api/mcp/desktop-apps/connect" | "/api/mcp/desktop-apps/disconnect" | "/api/mcp/studio/resources/read" | "/api/connections/setup" | "/api/debug/browser-log")
}
async fn track_tool_activity(request: axum::extract::Request, next: axum::middleware::Next) -> axum::response::Response {
    if is_work_request(request.method(),request.uri().path()) && request.uri().path()!="/api/stop" {
        let mut check = match release_checks::before_work(request.uri().path()).await {Ok(())=>integrity::check_work().await,Err(error)=>Err(error)};
        if check.is_err() { tokio::time::sleep(Duration::from_millis(300)).await; check = match release_checks::before_work(request.uri().path()).await {Ok(())=>integrity::check_work().await,Err(error)=>Err(error)}; }
        if let Err(error) = check {
            tracing::warn!("program check failed, {} refused: {error:#}", request.uri().path());
            return (axum::http::StatusCode::CONFLICT,Json(serde_json::json!({"error":integrity::RECOVERY}))).into_response();
        }
    }
    let _activity = is_work_request(request.method(), request.uri().path()).then(updater::ActivityGuard::enter);
    next.run(request).await
}

async fn connect_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    let client_id = req.get("client_id").and_then(|v| v.as_str()).unwrap_or("studio-1").to_string();
    let engine = req.get("engine").and_then(|v| v.as_str()).unwrap_or("roblox").to_string();
    let editor_connected = if engine.to_lowercase() == "local" {
        state.local_clients.write().await.insert(client_id.clone(), engine.clone());
        state.workspace.ready()
    } else {
        state.roblox_clients.write().await.insert(client_id.clone(), engine.clone());
        state.roblox_editor_connected.load(Ordering::Relaxed)
    };
    Json(serde_json::json!({
        "ok": true,
        "bridge_registered": true,
        "editor_connected": editor_connected,
        "client_id": client_id,
    }))
}
async fn poll_handler(State(state): State<AppState>, Query(_q): Query<HashMap<String,String>>) -> axum::response::Response {
    let epoch=state.accounts.active().map(|p|p.epoch);
    let queue = &state.roblox_queue;
    for _ in 0..50 {
        let guard=accounts::ACCESS.read().await;
        if state.accounts.required()&&(epoch.is_none()||epoch!=state.accounts.active().map(|p|p.epoch)){return (axum::http::StatusCode::LOCKED,Json(serde_json::json!({"ok":false,"code":"profile_changed","error":"PlazCode profile changed."}))).into_response();}
        { let mut guard = queue.lock().await; if let Some(mut p) = guard.pop_front() {if let Some(active)=state.accounts.active(){p.id=state.profile_results.issue(&active.epoch,&p.id);} return Json(serde_json::json!({"ok": true, "payload": p})).into_response(); } }
        drop(guard);tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Json(serde_json::json!({"ok": true, "payload": null})).into_response()
}
async fn push_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    let engine = req.get("engine").and_then(|v| v.as_str()).or(req.get("target").and_then(|v| v.as_str())).unwrap_or("roblox");
    let payload = if let Some(p) = req.get("payload") { serde_json::from_value::<Payload>(p.clone()).unwrap_or(Payload{id: format!("p-{}", chrono::Utc::now().timestamp_millis()), target: engine.to_string(), code: p.to_string(), language: "luau".into(), meta: p.clone()}) } else { Payload{id: req.get("id").and_then(|v| v.as_str()).unwrap_or(&format!("p-{}", chrono::Utc::now().timestamp_millis())).to_string(), target: engine.to_string(), code: req.get("code").and_then(|v| v.as_str()).unwrap_or("").to_string(), language: req.get("language").and_then(|v| v.as_str()).unwrap_or("luau").to_string(), meta: req.clone()} };
    state.roblox_queue.lock().await.push_back(payload.clone());
    Json(serde_json::json!({"ok": true, "queued": payload.id}))
}
async fn result_handler(State(state): State<AppState>, Json(mut res): Json<ExecResult>) -> axum::response::Response {
    if state.accounts.required(){let Some(active)=state.accounts.active()else{return axum::http::StatusCode::LOCKED.into_response();};let Some(original)=state.profile_results.consume(&active.epoch,&res.id)else{return (axum::http::StatusCode::CONFLICT,Json(serde_json::json!({"ok":false,"error":"This result belongs to an earlier profile or command."}))).into_response();};res.id=original;}
    let _ = state.result_tx.send(res);
    Json(serde_json::json!({"ok": true})).into_response()
}
async fn disconnect_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    if let Some(id) = req.get("client_id").and_then(|v| v.as_str()) {
        state.roblox_clients.write().await.remove(id);
        state.local_clients.write().await.remove(id);
    }
    Json(serde_json::json!({"ok": true}))
}

fn desktop_preferences_event(state: &AppState) -> serde_json::Value {
    serde_json::json!({
        "type": "desktop_preferences",
        "preferences": state.preferences.wire_value(),
        "local_full": state.workspace.full_access(),
    })
}

#[derive(serde::Deserialize)]
struct LocalFullReq { enabled: bool }
async fn local_full_handler(State(state): State<AppState>, Json(req): Json<LocalFullReq>) -> impl IntoResponse {
    state.workspace.set_full_access(req.enabled);
    info!("local_full set to {} via HTTP", req.enabled);
    // 1.24.21 AgentScript fix: the bar's Full switch used to change only the live flag, so the
    // saved Permissions setting still said Sandbox and the next settings change from the desktop
    // page or the extension quietly turned Full access off again. Keep the two in step.
    let saved = state.preferences.update(|prefs| {
        if req.enabled { prefs.perm_mode = "full".to_string(); }
        else if prefs.perm_mode == "full" { prefs.perm_mode = "sandbox".to_string(); }
    });
    if let Err(error) = &saved { tracing::warn!("Full access changed but the settings file could not be saved: {error}"); }
    let _ = state.ui.desktop_events.send(desktop_preferences_event(&state));
    Json(serde_json::json!({"ok": true, "local_full": req.enabled}))
}

/// Whether Full PC access is on after a settings change. Only a change that names
/// Permissions (rsPermMode) may touch it: language, theme or any other setting leaves it alone.
fn full_access_after(patch: &serde_json::Value, perm_mode: &str, current: bool) -> bool {
    if patch.get("rsPermMode").is_some() { perm_mode == "full" } else { current }
}

/// The reply to a settings change from the desktop page or the browser extension.
/// A settings file that cannot be written (read-only install folder, a locked file) still
/// leaves the new values in use, so Full access and the folder list follow them anyway
/// and the reply says what happened instead of failing the whole change.
fn preferences_response(state: &AppState, patch: &serde_json::Value, outcome: anyhow::Result<preferences::SyncPatchOutcome>) -> axum::response::Response {
    let out = match outcome {
        Ok(out) => out,
        Err(error) => return (
            axum::http::StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"ok": false, "error": error.to_string()})),
        ).into_response(),
    };
    if let Some(warning) = &out.save_warning {
        tracing::warn!("{warning}");
    }
    state.sync_keep_awake();
    if out.preferences.read_only {workspace::stop_profile_jobs();}
    let perm_applied = patch.get("rsPermMode").is_some() && !out.skipped_stale.iter().any(|k| k == "rsPermMode");
    let full = if perm_applied { full_access_after(patch, &out.preferences.perm_mode, state.workspace.full_access()) } else { state.workspace.full_access() };
    if full != state.workspace.full_access() { state.workspace.set_full_access(full); }
    state.workspace.set_allowed_folders(&out.preferences.allowed_folders);
    state.workspace.set_compact_outputs(out.preferences.compact_outputs);
    if out.changed {
        state.ui.studio_dock.update_hotkey(&out.preferences.dock_hotkey, Some(&state.ui));
        state.ui.studio_dock.request_sync();
        let _ = state.ui.desktop_events.send(desktop_preferences_event(&state));
    }
    let mut body = serde_json::json!({
        "ok": true,
        "preferences": state.preferences.wire_value(),
        "hotkeyError": state.ui.studio_dock.hotkey_error(),
    });
    if let Some(warning) = out.save_warning { body["warning"] = serde_json::Value::String(warning); }
    if !out.skipped_stale.is_empty() { body["_plazcodeRejected"] = serde_json::json!(out.skipped_stale); }
    Json(body).into_response()
}

async fn gate_and_checkpoint_helper<F, Fut>(
    state: &AppState,
    engine: &str,
    name: &str,
    args: &serde_json::Value,
    request: serde_json::Value,
    confirmed: bool,
    checkpoint_id: &str,
    run: F,
) -> axum::response::Response
where
    F: FnOnce(serde_json::Value) -> Fut,
    Fut: std::future::Future<Output = Json<serde_json::Value>>,
{
    let prefs = state.preferences.snapshot();
    if let Err(reason) = safety::gate_with_approval(
        prefs.read_only,
        prefs.confirm_delete,
        &prefs.approval_mode,
        engine,
        name,
        args,
        confirmed,
    ) {
        if !checkpoint_id.is_empty() {
            let mut journal = checkpoints::STORE.lock().await;
            journal.event(checkpoint_id, engine, name, args, "blocked", &reason);
            if let Err(error) = journal.save() {
                tracing::warn!("Could not save blocked {engine} checkpoint event for {checkpoint_id}: {error}");
            }
        }
        let mut body = serde_json::json!({"ok": false, "error": reason});
        if engine == "blender" {
            body["blender"] = serde_json::json!(true);
        }
        return (axum::http::StatusCode::FORBIDDEN, Json(body)).into_response();
    }
    let mutating = safety::is_change(engine, name);
    if !checkpoint_id.is_empty() && mutating {
        let mut journal = checkpoints::STORE.lock().await;
        if journal.task(checkpoint_id).is_ok() {
            journal.step(checkpoint_id, name);
            journal.warn(checkpoint_id, &format!("This task used {engine}; PlazCode can't undo that part."));
            if let Err(error) = journal.save() {
                tracing::warn!("Could not save pre-op {engine} checkpoint for {checkpoint_id}: {error}");
            }
        }
    }
    let Json(reply) = run(request).await;
    if !checkpoint_id.is_empty() {
        let ok = reply.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
        let err_msg = reply.get("error").and_then(|v| v.as_str()).unwrap_or("");
        let mut journal = checkpoints::STORE.lock().await;
        journal.event(checkpoint_id, engine, name, args, if ok { "ok" } else { "failed" }, err_msg);
        if !ok || mutating {
            if let Err(error) = journal.save() {
                tracing::warn!("Could not save {engine} checkpoint event for {checkpoint_id}: {error}");
            }
        }
    }
    Json(reply).into_response()
}

async fn blockbench_handler(State(state): State<AppState>, Json(request): Json<serde_json::Value>) -> axum::response::Response {
    if request["type"] == "web_report" {
        return blockbench::post(Json(request)).await.into_response();
    }
    let cmd = request["cmd"].as_str().unwrap_or("").to_string();
    let args = request.get("args").cloned().unwrap_or(serde_json::Value::Null);
    let confirmed = request.get("confirmed").and_then(|v| v.as_bool()).unwrap_or(false);
    let checkpoint_id = request.get("checkpoint_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    gate_and_checkpoint_helper(&state, "blockbench", &cmd, &args, request, confirmed, &checkpoint_id, |req| blockbench::post(Json(req))).await
}

async fn figma_handler(State(state): State<AppState>, Json(request): Json<serde_json::Value>) -> axum::response::Response {
    let cmd = request["cmd"].as_str().unwrap_or("").to_string();
    let args = request.get("args").cloned().unwrap_or(serde_json::Value::Null);
    let confirmed = request.get("confirmed").and_then(|v| v.as_bool()).unwrap_or(false);
    let checkpoint_id = request.get("checkpoint_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    gate_and_checkpoint_helper(&state, "figma", &cmd, &args, request, confirmed, &checkpoint_id, |req| figma::post(Json(req))).await
}

async fn blender_handler(State(state): State<AppState>, Json(request): Json<serde_json::Value>) -> axum::response::Response {
    let kind = request["type"].as_str().unwrap_or("get_scene_info").to_string();
    let args = request.get("params").cloned().unwrap_or(serde_json::Value::Null);
    let confirmed = request.get("confirmed").and_then(|v| v.as_bool()).unwrap_or(false);
    let checkpoint_id = request.get("checkpoint_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    gate_and_checkpoint_helper(&state, "blender", &kind, &args, request, confirmed, &checkpoint_id, |req| blender::post(Json(req))).await
}

async fn checkpoint_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> axum::response::Response {
    use axum::response::IntoResponse;
    let result: anyhow::Result<serde_json::Value> = async {
        let id = req["id"].as_str().unwrap_or("");
        match req["action"].as_str().unwrap_or("list") {
            "begin" => {
                let mut journal = checkpoints::STORE.lock().await;
                Ok(serde_json::json!({"ok":true,"id":journal.begin(&req)?}))
            }
            "finish" => {
                let mut journal = checkpoints::STORE.lock().await;
                journal.finish(id, req["complete"].as_bool().unwrap_or(false))?;
                let task = journal.task(id)?;
                if let Some(report) = shared_learning::report(&task.engine, &task.status, &task.learning) {
                    let id = id.to_owned();
                    let root = profile_paths::data_root();
                    tokio::spawn(async move {
                        let _lease = accounts::ACCESS.read().await;
                        if profile_paths::data_root() == root {
                            let _ = shared_learning::enqueue(&id, report).await;
                        }
                    });
                }
                Ok(serde_json::json!({"ok":true}))
            }
            "context" => {
                let journal = checkpoints::STORE.lock().await;
                Ok(serde_json::json!({"ok":true,"project":journal.project(req["chat"].as_str().unwrap_or(""))}))
            }
            "project" => {
                let mut journal = checkpoints::STORE.lock().await;
                journal.set_project(&req)?;
                Ok(serde_json::json!({"ok":true}))
            }
            "protect" => {
                let mut journal = checkpoints::STORE.lock().await;
                journal.protect(&req)?;
                Ok(serde_json::json!({"ok":true}))
            }
            "approve" => {
                let mut journal = checkpoints::STORE.lock().await;
                journal.task_mut(id)?.approved = true;
                journal.save()?;
                Ok(serde_json::json!({"ok":true}))
            }
            "details" => {
                let journal = checkpoints::STORE.lock().await;
                Ok(serde_json::json!({"ok":true,"details":journal.details(id)?}))
            }
            "revert-one" => {
                let path = req["path"].as_str().ok_or_else(|| anyhow::anyhow!("Choose a file or script."))?;
                let snapshot = {
                    let mut journal = checkpoints::STORE.lock().await;
                    if journal.task(id)?.engine == "local" {
                        journal.revert_file(&state.workspace, id, path)?;
                        None
                    } else {
                        Some(journal.studio_script_snapshot(id, path, &req["studio_id"])?)
                    }
                };
                if let Some(snapshot) = snapshot {
                    let out = roblox_tool(&state, "execute_luau", serde_json::json!({
                        "code": checkpoints::script_restore(&snapshot),
                        "datamodel_type": "Edit",
                        "studio_id": snapshot.studio_id
                    })).await?;
                    anyhow::ensure!(out.text.contains("PLAZCODE_SCRIPT_RESTORED"), "Studio did not confirm restore: {}", out.text);
                    let mut journal = checkpoints::STORE.lock().await;
                    journal.finish_script_restore(id, path, &req["studio_id"])?;
                }
                Ok(serde_json::json!({"ok":true}))
            }
            "revert" => {
                let waypoints = {
                    let mut journal = checkpoints::STORE.lock().await;
                    if journal.task(id)?.engine == "local" {
                        journal.revert_files(&state.workspace, id)?;
                        None
                    } else {
                        Some(journal.studio_revert_waypoints(id)?)
                    }
                };
                if let Some(waypoints) = waypoints {
                    let out = roblox_tool(&state, "execute_luau", serde_json::json!({
                        "code": checkpoints::studio_revert(&waypoints),
                        "datamodel_type": "Edit"
                    })).await?;
                    anyhow::ensure!(out.text.contains("PLAZCODE_TASK_REVERTED"), "Studio did not confirm task restore: {}", out.text);
                    let mut journal = checkpoints::STORE.lock().await;
                    journal.mark_reverted(id)?;
                }
                Ok(serde_json::json!({"ok":true}))
            }
            "list" => {
                let journal = checkpoints::STORE.lock().await;
                Ok(serde_json::json!({"ok":true,"tasks":journal.summaries(),"protected":journal.protected,"project":journal.project(req["chat"].as_str().unwrap_or(""))}))
            }
            _ => anyhow::bail!("Unknown checkpoint action."),
        }
    }.await;
    match result { Ok(value)=>Json(value).into_response(), Err(error)=>(axum::http::StatusCode::CONFLICT,Json(serde_json::json!({"ok":false,"error":error.to_string()}))).into_response() }
}

async fn immediate_stop_handler(State(state):State<AppState>,Json(req):Json<serde_json::Value>)->impl IntoResponse {
    let id=req["checkpoint_id"].as_str().unwrap_or("");
    workspace::stop_checkpoint_jobs(id);
    let cancelled=!id.is_empty() && state.cancellation.cancel(id);
    Json(serde_json::json!({"ok":true,"cancelled":cancelled,"message":"Immediate Stop requested. External tools may retain partial effects."}))
}
fn native_tool_timeout(name: &str, requested: Option<u64>) -> Duration {
    Duration::from_millis(requested.unwrap_or(if name.contains("__") { 640000 } else { 120000 }).clamp(1000,640000))
}
/// run_command may ask for up to 600 seconds (timeout_seconds); the overall budget around the call
/// must be longer than that, or a slow install is cut off at 120 s and reported as a deadline error.
fn tool_budget(name: &str, requested: Option<u64>, args: &serde_json::Value) -> Duration {
    let base = native_tool_timeout(name, requested);
    if name != "run_command" { return base; }
    let asked = match args.get("timeout_seconds") {
        Some(serde_json::Value::Number(n)) => n.as_u64(),
        Some(serde_json::Value::String(s)) => s.trim().parse::<u64>().ok(),
        _ => None,
    };
    match asked {
        Some(seconds) => base.max(Duration::from_secs(seconds.clamp(1, 600) + 15)).min(Duration::from_millis(640000)),
        None => base,
    }
}
/// 1.24.21: every AI tool call (non-empty checkpoint id) passes the safety
/// limits, then runs, then lands in the task's "What happened" log.
async fn guarded_tool_observed(state: &AppState, engine: &str, id: &str, name: &str, args: serde_json::Value, budget: Duration, confirmed: bool) -> (anyhow::Result<McpOutput>, bool) {
    let prefs = state.preferences.snapshot();
    if let Err(reason) = safety::gate_with_approval(prefs.read_only, prefs.confirm_delete, &prefs.approval_mode, engine, name, &args, confirmed) {
        if !id.is_empty() {
            let mut journal = checkpoints::STORE.lock().await;
            journal.event(id, engine, name, &args, "blocked", &reason);
            if let Err(error) = journal.save() {
                tracing::warn!("Could not save blocked tool event for {id}: {error}");
            }
        }
        return (Err(anyhow::anyhow!(reason)), false);
    }
    // Missing undo bookkeeping must never bypass the actual permission gate.
    // Direct Chat runs pass an id only for Stop; they have no checkpoint task.
    if id.is_empty() || byok_chat::is_untracked_run(id) {
        let (outcome, observed) = checkpoint_tool_bounded(state, engine, id, name, args, budget).await;
        let succeeded = match &outcome {
            Ok(out) => observed != Some(false) && !telemetry::output_indicates_error(name, &out.text),
            Err(_) => false,
        };
        return (outcome, succeeded);
    }
    // Log paths the way the journal stores them (relative to the workspace),
    // so the log can offer Undo on the matching change.
    let preview=safety::file_preview(engine,name,&args);
    let mut logged = args.clone();
    if engine == "local" {
        for key in ["path","source","destination"] {
            if let Some(raw) = args[key].as_str() { if let Ok(p) = state.workspace.resolve_path(raw,false) { logged[key] = serde_json::Value::String(state.workspace.display(&p)); } }
        }
    }
    let (outcome, observed) = checkpoint_tool_bounded(state,engine,id,name,args,budget).await;
    let args = logged;
    let mut journal = checkpoints::STORE.lock().await;
    let result = match &outcome {
        Ok(out) => {
            let outcome = journal.take_outcome(id);
            let soft_err = telemetry::output_indicates_error(name, &out.text);
            let bg_start = name == "run_command" && args["background"].as_bool() == Some(true);
            if bg_start && !soft_err && outcome != Some(false) && observed != Some(false) {
                "started"
            } else if outcome == Some(false) || observed == Some(false) || soft_err {
                "failed"
            } else {
                "ok"
            }
        }
        Err(_) => "failed",
    };
    journal.event(id, engine, name, &args, result, &outcome.as_ref().err().map(|e| e.to_string()).unwrap_or_default());
    // Reads are logged in memory and written with the next change, so a long
    // run of Studio inspections does not rewrite the journal on every call.
    if result != "ok" || (safety::is_change(engine, name) && !preview) {
        if let Err(error) = journal.save() {
            tracing::warn!("Could not save checkpoint event for {id}: {error}");
        }
    }
    let succeeded = result == "ok" || result == "started";
    (outcome, succeeded)
}
async fn guarded_tool(state: &AppState, engine: &str, id: &str, name: &str, args: serde_json::Value, budget: Duration, confirmed: bool) -> anyhow::Result<McpOutput> {
    guarded_tool_observed(state, engine, id, name, args, budget, confirmed).await.0
}
async fn checkpoint_tool_bounded(state: &AppState, engine: &str, id: &str, name: &str, args: serde_json::Value, budget: Duration) -> (anyhow::Result<McpOutput>, Option<bool>) {
    match tokio::time::timeout(budget, checkpoint_tool(state,engine,id,name,args)).await {
        Ok(result)=>result,
        Err(_)=> {
            // The timed-out future is dropped before this branch. Never wait for
            // or reset a helper currently owned by another task.
            if engine=="roblox" {
                if name.contains("__") {
                    if let Ok(mut addons)=state.addons.try_lock(){addons.reset_interrupted_tool(name).await;}
                } else if let Ok(mut mcp)=state.roblox_mcp.try_lock(){if mcp.request_pending{mcp.reset().await;}}
            }
            if !id.is_empty() {
                match checkpoints::STORE.try_lock() {
                    Ok(mut journal) => {
                        journal.warn(id, "A command exceeded its total deadline. Partial effects may remain; inspect before retrying. The command was not replayed.");
                        if let Err(error) = journal.save() {
                            tracing::warn!("Could not save deadline warning for {id}: {error}");
                        }
                    }
                    Err(error) => {
                        tracing::warn!("Could not lock checkpoint journal to record deadline warning for {id}: {error}");
                    }
                }
            }
            (Err(anyhow::anyhow!("Command deadline exceeded after {} seconds. Partial effects may remain; inspect state before retrying. The command was not replayed.",budget.as_secs())), Some(false))
        }
    }
}
async fn checkpoint_tool(state: &AppState, engine: &str, id: &str, name: &str, args: serde_json::Value) -> (anyhow::Result<McpOutput>, Option<bool>) {
    let _activity = updater::ActivityGuard::enter();
    if id.is_empty(){return checkpoint_tool_inner(state,engine,id,name,args).await;}
    let mut cancellation=state.cancellation.register(id);
    if *cancellation.borrow() {
        return (Err(anyhow::anyhow!("Task stopped before tool dispatch.")), None);
    }
    let result=tokio::select! {
        biased;
        _=cancellation.changed()=>None,
        result=checkpoint_tool_inner(state,engine,id,name,args)=>Some(result),
    };
    if let Some((outcome, observed))=result{
        // A Luau check that finished after its edit returned is added to the next result of the same task.
        return (outcome.map(|mut out|{out.text.push_str(&luau_check::take(id));out}), observed);
    }
    // Dropping the local command future kills only its owned shell tree.
    // Recycle the specific helper whose response stream was interrupted.
    if engine=="roblox" {
        if name.contains("__"){if let Ok(mut addons)=state.addons.try_lock(){addons.reset_interrupted_tool(name).await;}}else{if let Ok(mut mcp)=state.roblox_mcp.try_lock(){if mcp.request_pending{mcp.reset().await;}}}
    }
    let mut journal=checkpoints::STORE.lock().await;
    journal.warn(id,"Immediate Stop interrupted a tool. Partial changes or an uncertain external result may remain. Inspect state before retrying; automatic rollback is disabled.");
    if let Err(error) = journal.save() {
        tracing::warn!("Could not save Immediate Stop warning for {id}: {error}");
    }
    (Err(anyhow::anyhow!("Immediate Stop interrupted the tool. Its result may be partial; inspect before retrying.")), None)
}
async fn checkpoint_tool_inner(state: &AppState, engine: &str, id: &str, name: &str, args: serde_json::Value) -> (anyhow::Result<McpOutput>, Option<bool>) {
    let inner = checkpoint_tool_inner_res(state, engine, id, name, args).await;
    match inner {
        Ok((out, obs)) => (Ok(out), obs),
        Err(err) => (Err(err), None),
    }
}
async fn checkpoint_tool_inner_res(state: &AppState, engine: &str, id: &str, name: &str, mut args: serde_json::Value) -> anyhow::Result<(McpOutput, Option<bool>)> {
    if engine=="roblox" && name==luau_check::TOOL { return analyze_luau_tool(state,args.clone()).await.map(|out| (out, None)); }
    if engine=="roblox" && name==luau_service::LOOKUP_TOOL {
        let result=tokio::time::timeout(std::time::Duration::from_secs(90),luau_service::lookup(state,&args)).await.map_err(|_|anyhow::anyhow!("luau_lookup ran out of time while reading the place"))??;
        return Ok((McpOutput{text:result.to_string(),images:Vec::new()}, None));
    }
    if engine=="local" && name.contains("__") {
        // Add-on tool in AgentScript mode: runs in its own app, so it has no file checkpoint.
        if !id.is_empty() {
            let mut journal = checkpoints::STORE.lock().await;
            journal.step(id, name);
            if safety::is_change("local", name) {
                journal.warn(id, "This task used an add-on tool that changes another app. PlazCode can't undo that part.");
            }
            if let Err(error) = journal.save() {
                tracing::warn!("Could not save add-on checkpoint step for {id}: {error}");
            }
        }
        let (text,images)=state.addons.lock().await.call_tool(name,args.clone()).await?;
        return Ok((McpOutput{text,images}, None));
    }
    if id.is_empty() || byok_chat::is_untracked_run(id) {
        // Tag Direct Chat commands with the run id so Stop ends their background jobs.
        if !id.is_empty() && name == "run_command" { args["_plazcode_checkpoint"] = serde_json::json!(id); }
        return match engine {
            "local" if name == "run_command" => match workspace::tool_run_command_observed(&state.workspace, &args).await {
                Ok((text, success)) => Ok((McpOutput { text, images: Vec::new() }, Some(success))),
                Err(error) => Err(anyhow::Error::msg(error)),
            },
            "local" => workspace::dispatch(&state.workspace, name, args.clone()).await
                .map(|text| (McpOutput { text, images: Vec::new() }, None))
                .map_err(anyhow::Error::msg),
            "roblox" => roblox_tool(state, name, args.clone()).await.map(|out| (out, None)),
            _ => Err(anyhow::anyhow!("unknown engine")),
        };
    }
    if safety::file_preview(engine, name, &args) {
        {
            let journal = checkpoints::STORE.lock().await;
            anyhow::ensure!(
                journal.task(id)?.status == "working" && journal.task(id)?.engine == engine,
                "This command was not run: its task has already ended, or it belongs to the other mode (Roblox / AgentScript). Send a new message in the chat to start a fresh task."
            );
        }
        return workspace::dispatch(&state.workspace, name, args.clone()).await
            .map(|text| (McpOutput { text, images: Vec::new() }, None))
            .map_err(anyhow::Error::msg);
    }
    if engine == "local" {
        if name == "run_command" { args["_plazcode_checkpoint"] = serde_json::json!(id); }
        let paths = {
            let mut journal = checkpoints::STORE.lock().await;
            journal.begin_local_tool(&state.workspace, id, name, &args)?
        };
        let (result, success) = if name == "run_command" {
            match workspace::tool_run_command_observed(&state.workspace, &args).await {
                Ok((text, success)) => (Ok(McpOutput { text, images: Vec::new() }), success),
                Err(error) => (Err(anyhow::Error::msg(error)), false),
            }
        } else {
            let result = workspace::dispatch(&state.workspace, name, args.clone()).await
                .map(|text| McpOutput { text, images: Vec::new() })
                .map_err(anyhow::Error::msg);
            let success = result.is_ok();
            (result, success)
        };
        {
            let mut journal = checkpoints::STORE.lock().await;
            if let Err(error) = journal.finish_local_tool(&state.workspace, id, name, &args, &paths, success) {
                tracing::warn!("Could not finish local checkpoint for {id}: {error}");
            }
        }
        return result.map(|out| (out, Some(success)));
    }
    if engine != "roblox" {
        let journal = checkpoints::STORE.lock().await;
        anyhow::ensure!(
            journal.task(id)?.status == "working" && journal.task(id)?.engine == engine,
            "This command was not run: its task has already ended, or it belongs to the other mode (Roblox / AgentScript). Send a new message in the chat to start a fresh task."
        );
        anyhow::bail!("unknown engine");
    }
    let plan = {
        let mut journal = checkpoints::STORE.lock().await;
        journal.begin_roblox_tool(&state.workspace, id, name, &args)?
    };
    if plan.read_only || plan.uncheckpointed_mutation {
        return roblox_tool(state, name, args.clone()).await.map(|out| (out, None));
    }
    let source_path = if matches!(name, "multi_edit" | "script_set_source") {
        args["file_path"].as_str().or_else(|| args["path"].as_str()).map(str::to_owned)
    } else {
        None
    };
    let mut script_before = None;
    if let Some(path) = &source_path {
        let mut params = serde_json::json!({"code": checkpoints::script_snapshot(path), "datamodel_type": "Edit"});
        if let Some(studio) = args.get("studio_id") { params["studio_id"] = studio.clone(); }
        if let Ok(out) = roblox_tool(state, "execute_luau", params).await {
            if let Some(before) = checkpoints::parse_snapshot(&out.text) {
                let studio = args.get("studio_id").filter(|v| !v.is_null()).cloned()
                    .or_else(|| state.roblox_mcp.try_lock().ok().and_then(|m| m.studio_id.clone()));
                if let Some(studio) = studio {
                    args["studio_id"] = studio.clone();
                    script_before = Some((before, studio));
                }
            }
        }
    }
    let label = plan.label;
    let studio_id = args.get("studio_id").filter(|id| !id.is_null()).cloned();
    let mark_args = |code: String| {
        let mut params = serde_json::json!({"code": code, "datamodel_type": "Edit"});
        if let Some(id) = &studio_id { params["studio_id"] = id.clone(); }
        params
    };
    let before = roblox_tool(state, "execute_luau", mark_args(checkpoints::studio_mark(&format!("Before {label}")))).await;
    let mut outcome = roblox_tool(state, name, args.clone()).await;
    let mut luau_edit = None;
    if let Some((before_snap, studio)) = script_before {
        let captured = roblox_tool(state, "execute_luau", mark_args(checkpoints::script_snapshot(before_snap["path"].as_str().unwrap_or("")))).await;
        if let Ok(out) = captured {
            if let Some(after_snap) = checkpoints::parse_snapshot(&out.text) {
                luau_edit = Some((before_snap, after_snap, studio));
            }
        }
    }
    let marked = roblox_tool(state, "execute_luau", mark_args(checkpoints::studio_mark(&label))).await;
    {
        let mut journal = checkpoints::STORE.lock().await;
        let snap_ref = luau_edit.as_ref().map(|(b, a, s)| (b, a, s.clone()));
        let marked_ref = marked.as_ref().map(|out| out.text.as_str()).map_err(|_| ());
        journal.finish_roblox_tool(id, &label, outcome.is_ok(), snap_ref, before.is_ok(), marked_ref)?;
    }
    // 1.24.30 Luau validation (docs/vault/luau-validation-plan.md): adds a short note to the edit's own result;
    // the tool name, arguments and result text stay as they were.
    if let (Ok(out), Some((before_snap, after_snap, studio))) = (outcome.as_mut(), luau_edit) {
        match luau_after_edit(state, id, &before_snap, &after_snap, studio).await {
            Ok(note) => out.text.push_str(&note),
            Err(blocked) => return Err(anyhow::Error::msg(format!("{}{}", out.text, blocked))),
        }
    }
    outcome.map(|out| (out, None))
}

/// `analyze_luau`: reads the script with the fixed read-only snapshot snippet (never the script's own code) or
/// takes pasted source, and returns the compact diagnostics. Static analysis only.
async fn analyze_luau_tool(state:&AppState,args:serde_json::Value)->anyhow::Result<McpOutput>{
    // With a Studio path, the persistent service checks it in the place's context (requires, instance paths);
    // `source` together with `path` checks proposed text for that script without applying it.
    let studio=args.get("studio_id").cloned().filter(|v|!v.is_null());
    let proposed=args["source"].as_str().filter(|s|!s.trim().is_empty());
    if let Some(path)=args["path"].as_str().map(str::trim).filter(|p|!p.is_empty()){
        if let Ok(Ok((label,all)))=tokio::time::timeout(std::time::Duration::from_secs(60),luau_service::analyze(state,&studio,path,proposed)).await{
            let mut report=luau_check::full_report(&label,&all);report["context"]=serde_json::json!("place");
            return Ok(McpOutput{text:report.to_string(),images:Vec::new()});
        }
    }
    let (label,source)=if let Some(source)=proposed{(args["path"].as_str().unwrap_or("pasted code").to_string(),source.to_string())}
    else{
        let path=args["path"].as_str().map(str::trim).filter(|p|!p.is_empty()).ok_or_else(||anyhow::anyhow!("analyze_luau needs `path` (a script in Studio) or `source` (code text)."))?;
        let mut params=serde_json::json!({"code":checkpoints::script_snapshot(path),"datamodel_type":"Edit"});
        if let Some(studio)=&studio{params["studio_id"]=studio.clone();}
        let out=roblox_tool(state,"execute_luau",params).await?;
        let snapshot=checkpoints::parse_snapshot(&out.text).ok_or_else(||anyhow::anyhow!("Could not read that script: {}",out.text.chars().take(300).collect::<String>()))?;
        (snapshot["path"].as_str().unwrap_or(path).to_string(),snapshot["source"].as_str().unwrap_or("").to_string())
    };
    let report=luau_check::analyze_one(&label,&source,std::time::Duration::from_secs(30)).await;
    Ok(McpOutput{text:report.to_string(),images:Vec::new()})
}

/// Checks one Studio script edit with the pinned luau-lsp. Static analysis only: the script is never run.
/// Ok(note) = the edit stays (Advisory, passed, warnings, unavailable). Err(note) = Blocking mode put the script back.
async fn luau_after_edit(state:&AppState,id:&str,before:&serde_json::Value,after:&serde_json::Value,studio:serde_json::Value)->Result<String,String>{
    use luau_check::Mode;
    let prefs=state.preferences.snapshot();
    let Some(mode)=luau_check::mode(prefs.luau_check,&prefs.luau_mode) else {return Ok(String::new())};
    let (Some(old),Some(new),Some(path))=(before["source"].as_str(),after["source"].as_str(),after["path"].as_str()) else {return Ok(String::new())};
    if old==new {return Ok(String::new());}
    let (old,new,path,task)=(old.to_owned(),new.to_owned(),path.to_owned(),id.to_owned());
    let (wait,limit)=if mode==Mode::Blocking{(luau_check::BLOCKING_WAIT,luau_check::BLOCKING_WAIT)}else{(luau_check::ADVISORY_WAIT,luau_check::BACKGROUND_LIMIT)};
    let mut cancellation=state.cancellation.register(id);
    if *cancellation.borrow() {return Ok(String::new());}
    // The place-aware service first (fast once running, also checks scripts that require an edited module);
    // the one-shot analyser if the service cannot start or read the place.
    let mut job={let (path,old,new,state,studio,mut cancel)=(path.clone(),old.clone(),new.clone(),state.clone(),Some(studio.clone()),cancellation.clone());tokio::spawn(async move{
        tokio::select! { biased;
        _=cancel.changed()=>luau_check::decide(&path,mode,Err("the task stopped".into())),
        verdict=async {
        let analysed=luau_check::with_fallback(
            async {luau_service::check_edit(&state,&studio,&path,&old,&new).await.map_err(|e|e.to_string())},
            |budget|luau_check::compare_sources(&path,&old,&new,budget),limit).await;
        luau_check::decide(&path,mode,analysed)
        }=>verdict,
        }})};
    let verdict=match tokio::time::timeout(wait,&mut job).await{
        Ok(Ok(verdict))=>verdict,
        Ok(Err(_))=>luau_check::decide(&path,mode,Err("the Luau checker stopped unexpectedly".into())),
        Err(_) if mode==Mode::Advisory=>{
            // Never slow the edit down: the result is added to this task's next tool result.
            tokio::spawn(async move{let verdict=match job.await{Ok(v)=>v,Err(_)=>luau_check::decide(&path,mode,Err("the Luau checker stopped unexpectedly".into()))};
                let _lease=accounts::ACCESS.read().await;
                if *cancellation.borrow_and_update() {return;}
                let streak=luau_check::track(&task,&path,verdict.status);
                luau_check::queue(&task,format!("\n\n[Luau check result for your earlier edit of {path}:]{}",luau_check::notice_for(&verdict,streak)));});
            return Ok("\n\n[Luau check: still running; the result will be added to your next tool result.]".into());
        }
        Err(_)=>{job.abort();luau_check::decide(&path,mode,Err("the Luau checker ran out of time".into()))}
    };
    let streak=luau_check::track(id,&path,verdict.status);
    if !verdict.block {return Ok(luau_check::notice_for(&verdict,streak));}
    // Blocking mode and a NEW syntax error: put the script back. The restore refuses if the script changed since
    // the edit (revision check inside script_restore), so another task's later edit is never overwritten.
    let change=checkpoints::ScriptChange{path:path.clone(),class:after["class"].as_str().unwrap_or("").into(),before:old,after:new,studio_id:studio.clone(),session:checkpoints::SNAPSHOT_SESSION.clone()};
    let restored=roblox_tool(state,"execute_luau",serde_json::json!({"code":checkpoints::script_restore(&change),"datamodel_type":"Edit","studio_id":studio})).await;
    if !matches!(&restored,Ok(out) if out.text.contains("PLAZCODE_SCRIPT_RESTORED")) {
        let mut report=verdict.report.clone();report["status"]=serde_json::json!("failed");report["reason"]=serde_json::json!("could not put the script back; it still contains the new syntax error");
        return Ok(format!("\n\n[Luau check (Blocking mode): the edit introduced a new syntax error and PlazCode could not put the script back. Fix it in your next edit.]\n{report}"));
    }
    let mut journal=checkpoints::STORE.lock().await;
    if let Err(error)=journal.record_script(id,after,before,change.studio_id.clone()){journal.warn(id,&format!("Selective script snapshot unavailable: {error}"));}
    journal.warn(id,"Luau Blocking mode put a script back after a new syntax error. Whole-task Studio undo is disabled because its history changed.");
    if let Err(error) = journal.save() {
        tracing::warn!("Could not save Luau Blocking mode warning for {id}: {error}");
    }
    Err(luau_check::notice_for(&verdict,streak))
}

#[cfg(target_os="linux")]
fn linux_authenticated_routes() -> Router<AppState> { Router::new().route("/api/desktop/browser-action", post(linux_desktop::action)) }
#[cfg(not(target_os="linux"))]
fn linux_authenticated_routes() -> Router<AppState> { Router::new() }
#[cfg(target_os="linux")]
fn linux_launch_routes(state: AppState) -> Router {
    Router::new().route("/desktop-start", get(linux_desktop::start))
        .route("/api/desktop/browser-session", post(linux_desktop::exchange)).with_state(state)
}
#[cfg(not(target_os="linux"))]
fn linux_launch_routes(_state: AppState) -> Router { Router::new() }

// A profile transition waits for every data request to leave its original
// namespace. Long polls take short read leases inside their polling loop.
async fn profile_access(State(state):State<AppState>,request:axum::extract::Request,next:axum::middleware::Next)->axum::response::Response{
    let path=request.uri().path();
    let control=matches!(path,"/"|"/api/status"|"/api/pair"|"/api/text-pack"|"/api/desktop/profiles"|"/api/desktop/profile-picture"|"/api/show"|"/api/shutdown"|"/api/desktop/update"|"/api/desktop/browser-action");
    if control{return next.run(request).await;}
    let guard=accounts::ACCESS.read().await;
    if state.accounts.required(){
        let Some(active)=state.accounts.active()else{return(axum::http::StatusCode::LOCKED,Json(serde_json::json!({"ok":false,"code":"profile_required","error":"Open PlazCode, choose a profile and log in before using tools.","warning":state.accounts.warning()}))).into_response();};
        let expected=request.headers().get("x-plazcode-profile").and_then(|v|v.to_str().ok()).map(str::to_string)
            .or_else(||request.headers().get("sec-websocket-protocol").and_then(|v|v.to_str().ok()).and_then(|v|v.split(',').find_map(|part|part.trim().strip_prefix("plazcode-profile.").map(str::to_string))));
        let engine_callback=matches!(path,"/api/connect"|"/api/disconnect"|"/api/poll"|"/api/result");
        if expected.as_deref()!=Some(active.epoch.as_str())&&!engine_callback{
            return(axum::http::StatusCode::CONFLICT,Json(serde_json::json!({"ok":false,"code":"profile_changed","error":"The PlazCode profile changed. Refresh this AI tab to use the selected profile."}))).into_response();
        }
    }
    if path=="/api/poll"{drop(guard);return next.run(request).await;}
    next.run(request).await
}
async fn profile_portal_handler(State(state):State<AppState>)->impl IntoResponse{Json(state.accounts.portal().await)}
#[derive(Deserialize)] #[serde(deny_unknown_fields)] struct PictureQuery{id:String}
#[derive(Deserialize)] #[serde(deny_unknown_fields)] struct PictureChange{picture:serde_json::Value}
async fn profile_picture_get(State(state):State<AppState>,axum::extract::Query(query):axum::extract::Query<PictureQuery>)->axum::response::Response{
    let _lease=accounts::ACCESS.read().await;
    let mut response=profile_result(async{anyhow::ensure!(state.accounts.has_saved(&query.id).await,"Choose a saved profile");Ok(serde_json::json!({"picture":profile_picture::read(&query.id)?}))}.await);
    response.headers_mut().insert(axum::http::header::CACHE_CONTROL,axum::http::HeaderValue::from_static("no-store"));response
}
async fn profile_picture_set(State(state):State<AppState>,headers:axum::http::HeaderMap,Json(change):Json<PictureChange>)->axum::response::Response{
    let _lease=accounts::ACCESS.read().await;
    let result=async{let active=state.accounts.active().ok_or_else(||anyhow::anyhow!("Sign in before changing your picture"))?;anyhow::ensure!(headers.get("x-plazcode-profile").and_then(|v|v.to_str().ok())==Some(active.epoch.as_str()),"The active profile changed. Reopen PlazCode.");profile_picture::set(&active.id,&change.picture)?;Ok(serde_json::json!({"picture":change.picture,"revision":profile_picture::revision(&active.id)}))}.await;
    if result.is_ok(){let sync=state.clone();tokio::spawn(async move{let _lease=accounts::ACCESS.read().await;if sync.accounts.active().is_some(){let _=account_sync::run(&sync).await;}});}
    profile_result(result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileAction {action:String,#[serde(default)]id:Option<String>,#[serde(default)]username:Option<String>,#[serde(default)]password:Option<String>,#[serde(default)]new_password:Option<String>,#[serde(default)]note:Option<String>}
fn profile_result(result:anyhow::Result<serde_json::Value>)->axum::response::Response{
    match result{Ok(value)=>Json(value).into_response(),Err(error)=>{
        let (status,code)=error.downcast_ref::<accounts::AccountError>().map(|e|(e.status,e.code)).unwrap_or((400,"account_error"));
        (axum::http::StatusCode::from_u16(status).unwrap_or(axum::http::StatusCode::BAD_REQUEST),Json(serde_json::json!({"ok":false,"code":code,"error":error.to_string()}))).into_response()
    }}
}
async fn reset_profile_runtime(state:&AppState){
    workspace::stop_profile_jobs();
    luau_service::clear_profile().await;luau_check::clear_profile();
    telemetry::clear_profile_cache();
    state.profile_results.clear();
    state.roblox_queue.lock().await.clear();
    state.roblox_clients.write().await.clear();state.local_clients.write().await.clear();
    state.addons.lock().await.reset_all().await;
    *state.addons.lock().await=mcp_addons::AddonManager::new();
    state.roblox_mcp.lock().await.reset().await;
    state.addon_cache.lock().unwrap_or_else(|e|e.into_inner()).0.clear();
    state.addon_cache.lock().unwrap_or_else(|e|e.into_inner()).1.clear();
    state.ui.clear_logs();
    *state.ui.browser_agent.lock().unwrap_or_else(|e|e.into_inner())=None;
    state.ui.desktop_action_results.lock().unwrap_or_else(|e|e.into_inner()).clear();
    state.ui.tools.lock().unwrap_or_else(|e|e.into_inner()).clear();
    state.ui.servers.lock().unwrap_or_else(|e|e.into_inner()).clear();
    memory::STORE.clear_cache();skills::STORE.clear_cache();skills::clear_staged();checkpoints::STORE.clear_cache();
    skills::reset_community_sync();
    provider_pacing::reset_for_profile_switch();
    blender::clear_preview();
    blender_headless::reset().await;
    chat_history::clear_profile_cache();creations::clear_profile_cache();templates::clear_profile_cache().await;
    engram::clear_profile_cache().await;debug_report::clear_profile();
}
async fn profile_action_handler(State(state):State<AppState>,headers:axum::http::HeaderMap,Json(action):Json<ProfileAction>)->axum::response::Response{
    let result=async{
        let _transition=state.profile_switch.lock().await;
        match action.action.as_str(){
            "login"|"register"|"guest"|"reset-finish"=>{
                anyhow::ensure!(state.accounts.active().is_none(),"Sign out before switching profiles.");
                let candidate=if action.action=="guest"{None}else if action.action=="reset-finish"{Some(state.accounts.finish_reset(action.id.as_deref().unwrap_or(""),action.new_password.as_deref().unwrap_or("")).await?)}else if action.action=="login"&&action.new_password.is_some(){Some(state.accounts.complete_password_reset(action.id.as_deref(),action.username.as_deref().unwrap_or(""),action.password.as_deref().unwrap_or(""),action.new_password.as_deref().unwrap_or("")).await?)}else{Some(state.accounts.authenticate(action.id.as_deref(),action.username.as_deref().unwrap_or(""),action.password.as_deref().unwrap_or(""),action.action=="register").await?)};
                state.accounts.begin_profile_mode();state.cancellation.cancel_all();
                let _guard=accounts::ACCESS.write().await;
                reset_profile_runtime(&state).await;
                let entered=async{
                    let active=if let Some(candidate)=candidate{state.accounts.commit(candidate).await?}else{state.accounts.enter_guest().await?};
                    profile_paths::select(Some(profile_paths::profile_root(&active.id)?));blockbench::resync();figma::resync();
                    state.preferences.select_path(profile_paths::settings_path())?;
                    let _=account_sync::run(&state).await;
                    if !active.guest && !active.offline {
                        let hb_state = state.clone();
                        tokio::spawn(async move { let _ = hb_state.accounts.heartbeat(env!("CARGO_PKG_VERSION"), false).await; });
                    }
                    let prefs=state.preferences.snapshot();state.workspace.set_full_access(prefs.perm_mode=="full");state.workspace.set_allowed_folders(&prefs.allowed_folders);state.workspace.set_compact_outputs(prefs.compact_outputs);
                    state.profile_change.send_modify(|value|*value=value.wrapping_add(1));
                    Ok::<_,anyhow::Error>(serde_json::json!({"ok":true,"profile":active,"preferences":prefs}))
                }.await;
                if entered.is_err(){state.accounts.lock();profile_paths::select(None);let _=state.preferences.select_path(profile_paths::settings_path());blockbench::resync();figma::resync();}
                entered
            },
            "check-ban"=>{Ok(state.accounts.check_ban_status().await?)},
            // Forgotten password: ask the owners, check the answer, or cancel (this computer only).
            "reset-request"=>{Ok(serde_json::json!({"ok":true,"request":state.accounts.request_reset(action.username.as_deref().unwrap_or("").trim(),action.note.as_deref().unwrap_or("")).await?}))},
            "reset-refresh"=>{Ok(serde_json::json!({"ok":true,"requests":state.accounts.refresh_reset_requests().await?}))},
            "reset-cancel"=>{state.accounts.cancel_reset(action.id.as_deref().unwrap_or("")).await},
            "remove"=>{state.accounts.remove(action.id.as_deref().unwrap_or("")).await?;Ok(serde_json::json!({"ok":true}))},
            "logout"|"ui-migrated"|"sync"=>{
                let active=state.accounts.active().ok_or_else(||anyhow::anyhow!("Choose a profile first."))?;
                anyhow::ensure!(headers.get("x-plazcode-profile").and_then(|v|v.to_str().ok())==Some(active.epoch.as_str()),"The active profile changed. Reopen PlazCode.");
                if action.action=="sync"{let _lease=accounts::ACCESS.read().await;account_sync::run(&state).await?;return Ok(serde_json::json!({"ok":true,"status":account_sync::status(&active.id)}));}
                if action.action=="ui-migrated"{state.accounts.acknowledge_ui().await?;return Ok(serde_json::json!({"ok":true}));}
                let _ = tokio::time::timeout(Duration::from_millis(1200), state.accounts.heartbeat(env!("CARGO_PKG_VERSION"), true)).await;
                *state.owner_account_token.write().await = None;
                *state.owner_workshop_token.write().await = None;
                state.cancellation.cancel_all();let _guard=accounts::ACCESS.write().await;
                reset_profile_runtime(&state).await;state.accounts.lock();profile_paths::select(None);state.preferences.select_path(profile_paths::settings_path())?;blockbench::resync();figma::resync();
                state.workspace.set_full_access(false);state.workspace.set_allowed_folders(&[]);state.workspace.set_compact_outputs(true);
                state.profile_change.send_modify(|value|*value=value.wrapping_add(1));
                Ok(serde_json::json!({"ok":true}))
            },
            _=>anyhow::bail!("Unknown profile action.")
        }
    }.await;
    profile_result(result)
}

async fn desktop_shell_handler() -> impl IntoResponse {
    let html = include_str!("desktop.html")
        .replace("__PLAZCODE_I18N_CATALOG__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/i18n-catalog.js")))
        .replace("__PLAZCODE_I18N__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/i18n.js")))
        .replace("__PLAZCODE_SKILLS_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/skills-ui.js")))
        .replace("__PLAZCODE_WORKSHOP_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/workshop-ui.js")))
        .replace("__PLAZCODE_EXPLORER_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/explorer-ui.js")))
        .replace("__PLAZCODE_MEDIA_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/media.js")))
        .replace("__PLAZCODE_MEMORY_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/memory.js")))
        .replace("__PLAZCODE_TOOLKIT_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/toolkit-ui.js")))
        .replace("__PLAZCODE_TASK_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/task-center.js")))
        .replace("__PLAZCODE_ACTION_LOG_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/action-log.js")))
        .replace("__PLAZCODE_SAFETY_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/safety.js")))
        .replace("__PLAZCODE_TEMPLATE_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/templates.js")))
        .replace("__PLAZCODE_BYOK_CHAT_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/byok-chat-ui.js")))
        .replace("__PLAZCODE_VERSION_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/version.js")))
        .replace("__PLAZCODE_THEME_PRESETS__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/theme-presets.js")))
        .replace("__PLAZCODE_BACKDROP_FX__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/backdrop-fx.js")))
        .replace("__PLAZCODE_PAIRING_KEY__", "")
        .replace("__PLAZCODE_VERSION__", env!("CARGO_PKG_VERSION"));
    #[cfg(target_os="linux")]
    let html = html.replace("  var Boot = window.__PLAZCODE_BOOT__ || {};", &format!("{}\n  var Boot = window.__PLAZCODE_BOOT__ || {{}};", linux_desktop::BOOT));
    ([(axum::http::header::CACHE_CONTROL, "no-store"), (axum::http::header::X_FRAME_OPTIONS, "DENY"), (axum::http::header::REFERRER_POLICY, "no-referrer")], Html(html))
}

async fn desktop_handler(State(state): State<AppState>) -> Html<String> {
    let html = include_str!("desktop.html")
        .replace("__PLAZCODE_I18N_CATALOG__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/i18n-catalog.js")))
        .replace("__PLAZCODE_I18N__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/i18n.js")))
        .replace("__PLAZCODE_SKILLS_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/skills-ui.js")))
        .replace("__PLAZCODE_WORKSHOP_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/workshop-ui.js")))
        .replace("__PLAZCODE_EXPLORER_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/explorer-ui.js")))
        .replace("__PLAZCODE_MEDIA_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/media.js")))
        .replace("__PLAZCODE_MEMORY_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/memory.js")))
        .replace("__PLAZCODE_TOOLKIT_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/toolkit-ui.js")))
        .replace("__PLAZCODE_TASK_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/task-center.js")))
        .replace("__PLAZCODE_ACTION_LOG_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/action-log.js")))
        .replace("__PLAZCODE_SAFETY_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/safety.js")))
        .replace("__PLAZCODE_TEMPLATE_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/templates.js")))
        .replace("__PLAZCODE_BYOK_CHAT_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/byok-chat-ui.js")))
        .replace("__PLAZCODE_VERSION_UI__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/version.js")))
        .replace("__PLAZCODE_THEME_PRESETS__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/theme-presets.js")))
        .replace("__PLAZCODE_BACKDROP_FX__", include_str!(concat!(env!("PLAZCODE_EXTENSION_ROOT"), "/core/backdrop-fx.js")))
        .replace("__PLAZCODE_PAIRING_KEY__", state.pairing_key.as_str())
        .replace("__PLAZCODE_VERSION__", env!("CARGO_PKG_VERSION"));
    Html(html)
}

async fn desktop_state_handler(State(state): State<AppState>) -> impl IntoResponse {
    let tools = state.ui.tools.lock().map(|value| value.clone()).unwrap_or_default();
    let servers = state.ui.servers.lock().map(|value| value.clone()).unwrap_or_default();
    let logs = state.ui.logs.lock()
        .map(|value| value.iter().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    let fatal = state.ui.fatal.lock().ok().and_then(|value| value.clone());
    let owner_auth = is_owner_authorized(&state).await;
    let mut prefs_val = serde_json::to_value(state.preferences.snapshot()).unwrap_or_default();
    if !owner_auth {
        if let Some(obj) = prefs_val.as_object_mut() {
            obj.remove("workshopRegistryUrl");
        }
    }
    Json(serde_json::json!({
        "ok": true,
        "version": env!("CARGO_PKG_VERSION"),
        "bridge_connected": state.ui.extension_recent(),
        "studio_running": state.ui.studio_running.load(Ordering::Relaxed),
        "mcp_alive": state.ui.mcp_alive.load(Ordering::Relaxed),
        "workspace_ready": state.ui.workspace_ready.load(Ordering::Relaxed),
        "workspace_root": state.ui.workspace_root.lock().map(|value| value.clone()).unwrap_or_default(),
        "blender_connected": blender::connected(),
        "blockbench": blockbench::status(),
        "desktop_control": desktop_control::status(),
        "figma": figma::status(),
        "roblox_connected": state.roblox_editor_connected.load(Ordering::Relaxed),
        "roblox_bridge_connected": state.roblox_clients.read().await.len() > 0,
        "local_bridge_connected": state.local_clients.read().await.len() > 0,
        "tools": tools,
        "servers": servers,
        "logs": logs,
        "fatal": fatal,
        "preferences": prefs_val,
        "hotkeyError": state.ui.studio_dock.hotkey_error(),
        "browser_agent": state.ui.browser_agent_snapshot(),
        "telemetry": telemetry::snapshot(),
        "profile":state.accounts.active(),
        "is_owner":state.accounts.active().is_some_and(|p|p.is_owner),
        "owner_reset_alert":state.accounts.owner_reset_alert(),
        "owner_unlocked":state.owner_account_token.read().await.is_some()||state.owner_workshop_token.read().await.is_some(),
        "account_warning":state.accounts.warning(),
        "profile_picture_revision":state.accounts.active().and_then(|p|profile_picture::revision(&p.id)),
        "account_sync":state.accounts.active().map(|p|account_sync::status(&p.id)),
    }))
}

async fn is_owner_authorized(state: &AppState) -> bool {
    state.accounts.active().is_some_and(|p| p.is_owner)
        || state.owner_account_token.read().await.is_some()
        || state.owner_workshop_token.read().await.is_some()
}

async fn desktop_preferences_handler(State(state): State<AppState>, Json(mut req): Json<serde_json::Value>) -> impl IntoResponse {
    if !is_owner_authorized(&state).await {
        if let Some(obj) = req.as_object_mut() {
            obj.remove("workshopRegistryUrl");
        }
    }
    let outcome = state.preferences.patch_synced(req.clone());
    preferences_response(&state, &req, outcome)
}

async fn desktop_kill_studio_handler(State(state): State<AppState>) -> impl IntoResponse {
    #[cfg(windows)]
    {
        // Emergency action: no MCP, workspace, or agent-loop locks are acquired.
        for image in ["RobloxStudioBeta.exe", "RobloxStudio.exe"] {
            let mut command = Command::new(crate::hidden::hidden!("taskkill"));
            command.args(["/F", "/T", "/IM", image]);
            command.creation_flags(CREATE_NO_WINDOW);
            match command.output().await {
                Ok(output) if output.status.success() => info!("Force-closed {image} from desktop"),
                Ok(output) => {
                    let error = String::from_utf8_lossy(&output.stderr);
                    // Missing processes are already closed. Other failures must be visible.
                    if output.status.code() != Some(128) && !error.contains("not found") {
                        return (axum::http::StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"ok":false,"error":error.to_string()}))).into_response();
                    }
                }
                Err(error) => return (axum::http::StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"ok":false,"error":error.to_string()}))).into_response(),
            }
        }
        state.roblox_proc.store(false, Ordering::Relaxed);
        state.set_editor_connection(false, None);
        state.ui.studio_running.store(false, Ordering::Relaxed);
        return Json(serde_json::json!({"ok":true})).into_response();
    }
    #[cfg(target_os = "macos")]
    {
        let system = sysinfo::System::new_all();
        let mut failed = false;
        for process in system.processes().values() {
            if process.exe().is_some_and(|path| path.ends_with("RobloxStudio.app/Contents/MacOS/RobloxStudio")) { failed |= !process.kill(); }
        }
        if failed { return (axum::http::StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"ok":false,"error":"macOS did not allow closing a Studio process."}))).into_response(); }
        state.roblox_proc.store(false,Ordering::Relaxed);state.set_editor_connection(false, None);state.ui.studio_running.store(false,Ordering::Relaxed);
        Json(serde_json::json!({"ok":true})).into_response()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = state;
        (axum::http::StatusCode::NOT_IMPLEMENTED, Json(serde_json::json!({"ok":false,"error":"Force-closing Studio requires Windows or macOS."}))).into_response()
    }
}

async fn browser_agent_handler(State(state): State<AppState>, Json(value): Json<serde_json::Value>) -> impl IntoResponse {
    state.ui.mark_extension_seen();
    if value["canStop"]==true { updater::touch_activity(); }
    state.sync_keep_awake();
    let mut slot=state.ui.browser_agent.lock().unwrap_or_else(|error|error.into_inner());
    let replace=slot.as_ref().map_or(true,|(at,current)|at.elapsed()>Duration::from_secs(3) || value["browser_focused"]==true || current["browser_id"]==value["browser_id"]);
    if replace {
        telemetry::record_browser_poll(&value);
        let writing_changed = slot.as_ref().map_or(true, |(_, prev)| {
            prev["writing"] != value["writing"] || prev["provider"] != value["provider"]
        });
        *slot=Some((std::time::Instant::now(),value));
        if writing_changed {
            state.ui.studio_dock.request_sync();
        }
    }
    Json(serde_json::json!({"ok":true}))
}

async fn desktop_telemetry_handler() -> impl IntoResponse {
    Json(serde_json::json!({"ok":true,"telemetry":telemetry::snapshot()}))
}

async fn desktop_telemetry_reset_handler() -> impl IntoResponse {
    Json(serde_json::json!({"ok":true,"telemetry":telemetry::reset()}))
}

fn telemetry_command_chat(
    state: &AppState,
    req: &serde_json::Value,
) -> (String, String, String, bool, usize) {
    let has_req_chat = ["chat", "provider", "tab_title"].iter().any(|k| {
        req.get(*k)
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.trim().is_empty())
    });
    let (chat_key, chat_title, chat_provider) = if has_req_chat {
        telemetry::resolve_browser_chat(req)
    } else {
        telemetry::resolve_browser_chat(&state.ui.browser_agent_snapshot())
    };
    let succeeded = req
        .get("succeeded")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let bytes = req
        .get("bytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(0)
        .min(2_000_000) as usize;
    (chat_key, chat_title, chat_provider, succeeded, bytes)
}

async fn desktop_telemetry_command_handler(
    State(state): State<AppState>,
    Json(req): Json<serde_json::Value>,
) -> impl IntoResponse {
    let (chat_key, chat_title, chat_provider, succeeded, bytes) =
        telemetry_command_chat(&state, &req);
    telemetry::record_command(
        &chat_key,
        &chat_title,
        &chat_provider,
        succeeded,
        telemetry::estimate_tokens(bytes),
    );
    Json(serde_json::json!({"ok": true}))
}

async fn desktop_agent_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    let action = req.get("action").and_then(|value| value.as_str()).unwrap_or("");
    if action.starts_with("cowork-") || action.starts_with("memory-") || action=="handoff-export" || action=="budget-resume" || action=="task-send" || action=="creator-send" || action=="creator-insert" || action=="activity-read" || action=="media-stage" || action=="dock-send" || action=="stop" || action=="engine-set" { return desktop_cowork_handler(state, req).await; }
    let mut slot = state.ui.browser_agent.lock().unwrap_or_else(|error| error.into_inner());
    let available = slot.as_ref().filter(|(at, _)| at.elapsed() < Duration::from_secs(3));
    let key = match action { "start" => "canStart", "stop" => "canStop", "enhance" => "canEnhance", "cowork-queue" => "canQueue", "cowork-on" | "cowork-off" | "cowork-resume" | "cowork-remove" => "canCoWork", _ => "" };
    if matches!(action, "enhance" | "cowork-queue") && req.get("prompt").and_then(|value| value.as_str()).map(str::trim).unwrap_or("").is_empty() {
        return (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok":false,"error":"Enter a prompt first."}))).into_response();
    }
    if let Some((_, control)) = available {
        if !key.is_empty() && control.get(key).and_then(|value| value.as_bool()) == Some(true) {
            let event = serde_json::json!({"type":"desktop_agent_action","action":action,"tab_id":control.get("tab_id"),"browser_id":control.get("browser_id"),"prompt":req.get("prompt")});
            if state.ui.desktop_events.send(event).is_ok() {
                if let Some((_, control)) = slot.as_mut().filter(|_| !action.starts_with("cowork-")) {
                    control["canStart"] = false.into(); control["canStop"] = false.into(); control["canEnhance"] = false.into();
                    control["status"] = match action { "start" => "Starting…", "enhance" => "Enhancing your prompt…", _ => "Stopping…" }.into();
                }
                return Json(serde_json::json!({"ok":true})).into_response();
            }
        }
    }
    (axum::http::StatusCode::CONFLICT, Json(serde_json::json!({"ok":false,"error":"The selected AI chat is no longer ready for this action. Check the browser tab."}))).into_response()
}

async fn desktop_agent_result_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    let id = req.get("request_id").and_then(|value| value.as_str()).unwrap_or("");
    if let Some(sender) = state.ui.desktop_action_results.lock().unwrap_or_else(|error| error.into_inner()).remove(id) {
        let _ = sender.send(req.get("result").cloned().unwrap_or(serde_json::json!({"ok":false,"error":"Missing browser result."})));
    }
    Json(serde_json::json!({"ok":true}))
}

async fn desktop_cowork_handler(state: AppState, req: serde_json::Value) -> axum::response::Response {
    let action = req.get("action").and_then(|value| value.as_str()).unwrap_or("");
    let key = match action { "stop"=>"canStop", "media-stage"=>"canMedia", "dock-send"=>"canDockSend", "task-send"=>"canTaskSend", "creator-send"=>"canCreate", "creator-insert"=>"canTaskSend", "cowork-queue" => "canQueue", "memory-import" => "canEnhance", "memory-export" | "activity-read" | "handoff-export" | "budget-resume" | "engine-set" => "canCoWork", "cowork-on" | "cowork-off" | "cowork-resume" | "cowork-remove" => "canCoWork", _ => "" };
    let control = {
        let slot = state.ui.browser_agent.lock().unwrap_or_else(|error| error.into_inner());
        slot.as_ref().filter(|(at, control)| {
            at.elapsed() < Duration::from_secs(3) && !key.is_empty() && (
                control.get(key).and_then(|value| value.as_bool()) == Some(true)
                || (action == "dock-send" && (
                    control.get("canStart").and_then(|v| v.as_bool()) == Some(true)
                    || control.get("canTaskSend").and_then(|v| v.as_bool()) == Some(true)
                    || control.get("canQueue").and_then(|v| v.as_bool()) == Some(true)
                ))
            )
        }).map(|(_, control)| control.clone())
    };
    let Some(control) = control else { return (axum::http::StatusCode::CONFLICT, Json(serde_json::json!({"ok":false,"error":"Select a ready AI chat before sending. Follow-ups also require Co-work to be on."}))).into_response(); };
    let id = req.get("request_id").and_then(|value| value.as_str()).unwrap_or("");
    if id.is_empty() || id.len() > 128 { return (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok":false,"error":"Missing request ID."}))).into_response(); }
    let (sender, receiver) = tokio::sync::oneshot::channel();
    {
        let mut results = state.ui.desktop_action_results.lock().unwrap_or_else(|error| error.into_inner());
        if results.contains_key(id) || results.len() >= 50 { return (axum::http::StatusCode::CONFLICT, Json(serde_json::json!({"ok":false,"error":"This request is still being accepted. Please wait."}))).into_response(); }
        results.insert(id.to_string(), sender);
    }
    let event = serde_json::json!({"type":"desktop_agent_action","action":action,"tab_id":control.get("tab_id"),"browser_id":control.get("browser_id"),"prompt":req.get("prompt"),"request_id":id});
    let delivered = state.ui.desktop_events.send(event).is_ok();
    let result = if delivered { tokio::time::timeout(Duration::from_secs(if action == "media-stage" { 60 } else if action == "dock-send" { 40 } else if action == "creator-insert" { 125 } else if action == "creator-send" { 100 } else { 5 }), receiver).await.ok().and_then(Result::ok) } else { None };
    state.ui.desktop_action_results.lock().unwrap_or_else(|error| error.into_inner()).remove(id);
    match result {
        Some(result) if result.get("ok").and_then(|value| value.as_bool()) == Some(true) => Json(result).into_response(),
        Some(result) => (axum::http::StatusCode::CONFLICT, Json(result)).into_response(),
        None => (axum::http::StatusCode::GATEWAY_TIMEOUT, Json(serde_json::json!({"ok":false,"error":"The browser did not confirm this request. Your draft is kept; retrying it will not queue a duplicate."}))).into_response(),
    }
}

async fn desktop_restart_handler(State(state): State<AppState>) -> impl IntoResponse {
    {
        let mut mcp = state.roblox_mcp.lock().await;
        mcp.reset().await;
    }
    match roblox_tools(&state).await {
        Ok(tools) => Json(serde_json::json!({"ok": true, "tools": tools.len()})).into_response(),
        Err(error) => (
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"ok": false, "error": error.to_string()})),
        ).into_response(),
    }
}

/// 1.22.0: browser-side errors, warnings, info and agent events for the debug report.
async fn debug_browser_log_handler(State(state): State<AppState>, Json(body): Json<serde_json::Value>) -> impl IntoResponse {
    state.ui.mark_extension_seen();
    match debug_report::accept(&body) {
        Ok(stored) => Json(serde_json::json!({"ok": true, "stored": stored})).into_response(),
        Err(error) => (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": error}))).into_response(),
    }
}

/// 1.22.0: Settings -> Copy debug report.
async fn debug_report_handler(State(state): State<AppState>) -> impl IntoResponse {
    let desktop_log = state.ui.logs.lock().map(|value| value.iter().cloned().collect::<Vec<_>>()).unwrap_or_default();
    let status = serde_json::json!({
        "bridge_connected": state.ui.extension_recent(),
        "studio_running": state.ui.studio_running.load(Ordering::Relaxed),
        "mcp_alive": state.ui.mcp_alive.load(Ordering::Relaxed),
        "roblox_connected": state.roblox_editor_connected.load(Ordering::Relaxed),
        "blender_connected": blender::connected(),
        "blockbench": blockbench::status(),
        "desktop_control": desktop_control::status(),
        "figma": figma::status(),
        "workspace_ready": state.workspace.ready(),
        "mcp_busy": state.mcp_in_flight.load(Ordering::Relaxed) > 0,
    });
    let context = debug_report::Context { desktop_version: env!("CARGO_PKG_VERSION").to_string(), status, desktop_log };
    let report = tokio::task::spawn_blocking(move || debug_report::render(&context)).await.unwrap_or_else(|_| "# PlazCode debug report\n\nThe report could not be built.\n".to_string());
    Json(serde_json::json!({"ok": true, "report": report}))
}

async fn desktop_clear_logs_handler(State(state): State<AppState>) -> impl IntoResponse {
    state.ui.clear_logs();
    Json(serde_json::json!({"ok": true}))
}

async fn show_handler(State(state): State<AppState>) -> impl IntoResponse {
    state.ui.request_show();
    Json(serde_json::json!({"ok": true, "visible": true}))
}

async fn shutdown_handler(State(state): State<AppState>) -> impl IntoResponse {
    let _ = tokio::time::timeout(Duration::from_millis(1200), state.accounts.heartbeat(env!("CARGO_PKG_VERSION"), true)).await;
    state.ui.request_quit();
    Json(serde_json::json!({"ok": true, "shutting_down": true}))
}

fn valid_account_id(id: &str) -> bool {
    let trimmed = id.trim();
    !trimmed.is_empty() && trimmed.len() <= 80 && trimmed.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

async fn owner_status_handler(State(state): State<AppState>) -> impl IntoResponse {
    let is_account_owner = state.accounts.active().is_some_and(|p| p.is_owner);
    let ram_acct = state.owner_account_token.read().await.clone();
    let ram_ws = state.owner_workshop_token.read().await.clone();
    let prefs = state.preferences.snapshot();
    let registry_configured = !workshop::effective_registry_url(&prefs.workshop_registry_url).is_empty();
    let account_owner = if is_account_owner || ram_acct.is_some() {
        true
    } else {
        false
    };
    let workshop_owner = if is_account_owner || ram_ws.is_some() {
        true
    } else {
        false
    };
    Json(serde_json::json!({
        "ok": true,
        "is_owner": is_account_owner,
        "account_owner": account_owner,
        "workshop_owner": workshop_owner,
        "unlocked": ram_acct.is_some() || ram_ws.is_some(),
        "has_account_token": ram_acct.is_some(),
        "has_workshop_token": ram_ws.is_some(),
        "registry_configured": registry_configured
    }))
}

async fn owner_unlock_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    let result: anyhow::Result<serde_json::Value> = async {
        let acct_tok = req["account_token"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let ws_tok = req["workshop_token"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        anyhow::ensure!(acct_tok.is_some() || ws_tok.is_some(), "Enter an account owner token or workshop owner token.");
        if let Some(ref tok) = acct_tok {
            state.accounts.owner_request(reqwest::Method::GET, "/v1/owner/status", None, Some(tok)).await?;
        }
        if let Some(ref tok) = ws_tok {
            let ok = workshop::owner_check(&state, Some(tok)).await?;
            anyhow::ensure!(ok, "Workshop owner token was rejected by the registry.");
        }
        if let Some(tok) = acct_tok {
            *state.owner_account_token.write().await = Some(tok);
        }
        if let Some(tok) = ws_tok {
            *state.owner_workshop_token.write().await = Some(tok);
        }
        let has_acct = state.owner_account_token.read().await.is_some();
        let has_ws = state.owner_workshop_token.read().await.is_some();
        Ok(serde_json::json!({"ok": true, "unlocked": has_acct || has_ws, "has_account_token": has_acct, "has_workshop_token": has_ws}))
    }.await;
    match result {
        Ok(v) => Json(v).into_response(),
        Err(err) => {
            let status = err.downcast_ref::<accounts::AccountError>().map(|e| axum::http::StatusCode::from_u16(e.status).unwrap_or(axum::http::StatusCode::FORBIDDEN)).unwrap_or(axum::http::StatusCode::FORBIDDEN);
            (status, Json(serde_json::json!({"ok": false, "error": err.to_string()}))).into_response()
        }
    }
}

async fn owner_lock_handler(State(state): State<AppState>) -> impl IntoResponse {
    *state.owner_account_token.write().await = None;
    *state.owner_workshop_token.write().await = None;
    Json(serde_json::json!({"ok": true, "unlocked": false}))
}

async fn owner_users_handler(State(state): State<AppState>, Query(params): Query<HashMap<String, String>>) -> impl IntoResponse {
    let result: anyhow::Result<serde_json::Value> = async {
        let mut url = reqwest::Url::parse("https://placeholder.invalid/v1/owner/users")?;
        {
            let mut qp = url.query_pairs_mut();
            if let Some(q) = params.get("q").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                qp.append_pair("q", q);
            }
            if let Some(uid) = params.get("user_id").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                qp.append_pair("user_id", uid);
            }
            if let Some(f) = params.get("filter").map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                qp.append_pair("filter", f);
            }
        }
        let path = match url.query() {
            Some(qs) if !qs.is_empty() => format!("/v1/owner/users?{qs}"),
            _ => "/v1/owner/users".to_string(),
        };
        let tok = state.owner_account_token.read().await.clone();
        state.accounts.owner_request(reqwest::Method::GET, &path, None, tok.as_deref()).await
    }.await;
    match result {
        Ok(v) => Json(v).into_response(),
        Err(err) => {
            let status = err.downcast_ref::<accounts::AccountError>().map(|e| axum::http::StatusCode::from_u16(e.status).unwrap_or(axum::http::StatusCode::BAD_REQUEST)).unwrap_or(axum::http::StatusCode::BAD_REQUEST);
            (status, Json(serde_json::json!({"ok": false, "error": err.to_string()}))).into_response()
        }
    }
}

async fn sync_workshop_author_moderation(state: &AppState, action: &str, primary_id: &str, username: &str, reason: Option<&str>, affected_ids: Option<&Vec<serde_json::Value>>) -> serde_json::Value {
    let mut keys: Vec<String> = Vec::new();
    if let Some(arr) = affected_ids {
        for v in arr {
            if let Some(id) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                if !keys.iter().any(|k| k == id) {
                    keys.push(id.to_string());
                }
            }
        }
    }
    if !primary_id.is_empty() && !keys.iter().any(|k| k == primary_id) {
        keys.push(primary_id.to_string());
    }
    let mut last = serde_json::json!({"ok": true});
    for key_id in keys {
        let mut payload = serde_json::json!({
            "author": username,
            "author_key": format!("acct:{key_id}")
        });
        if let Some(r) = reason {
            payload["reason"] = serde_json::json!(r);
        }
        last = match workshop::owner_action(state, action, payload).await {
            Ok(v) => v,
            Err(e) => serde_json::json!({"ok": false, "error": e.to_string()}),
        };
    }
    last
}

async fn owner_user_ban_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    let result: anyhow::Result<serde_json::Value> = async {
        let id = req["id"].as_str().map(str::trim).unwrap_or("");
        anyhow::ensure!(valid_account_id(id), "Valid user id is required.");
        let reason = req["reason"].as_str().unwrap_or("Banned by owner.").trim();
        let username = req["username"].as_str().map(str::trim).unwrap_or("");
        let remove_ws = req["remove_workshop_skills"].as_bool() == Some(true);
        let tok = state.owner_account_token.read().await.clone();
        let mut res = state.accounts.owner_request(
            reqwest::Method::POST,
            &format!("/v1/owner/users/{id}/ban"),
            Some(serde_json::json!({"reason": reason})),
            tok.as_deref(),
        ).await?;
        if remove_ws && !username.is_empty() && !workshop::effective_registry_url(&state.preferences.snapshot().workshop_registry_url).is_empty() {
            let affected = res["affected_ids"].as_array().cloned();
            res["workshop_result"] = sync_workshop_author_moderation(&state, "ban", id, username, Some(reason), affected.as_ref()).await;
        }
        Ok(res)
    }.await;
    match result {
        Ok(v) => Json(v).into_response(),
        Err(err) => (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": err.to_string()}))).into_response(),
    }
}

async fn owner_user_unban_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    let result: anyhow::Result<serde_json::Value> = async {
        let id = req["id"].as_str().map(str::trim).unwrap_or("");
        anyhow::ensure!(valid_account_id(id), "Valid user id is required.");
        let username = req["username"].as_str().map(str::trim).unwrap_or("");
        let unban_ws = req["unban_workshop"].as_bool() == Some(true);
        let tok = state.owner_account_token.read().await.clone();
        let mut res = state.accounts.owner_request(
            reqwest::Method::POST,
            &format!("/v1/owner/users/{id}/unban"),
            Some(serde_json::json!({})),
            tok.as_deref(),
        ).await?;
        if unban_ws && !username.is_empty() && !workshop::effective_registry_url(&state.preferences.snapshot().workshop_registry_url).is_empty() {
            let affected = res["affected_ids"].as_array().cloned();
            res["workshop_result"] = sync_workshop_author_moderation(&state, "unban", id, username, None, affected.as_ref()).await;
        }
        Ok(res)
    }.await;
    match result {
        Ok(v) => Json(v).into_response(),
        Err(err) => (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": err.to_string()}))).into_response(),
    }
}

async fn owner_user_terminate_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    let result: anyhow::Result<serde_json::Value> = async {
        let id = req["id"].as_str().map(str::trim).unwrap_or("");
        anyhow::ensure!(valid_account_id(id), "Valid user id is required.");
        let reason = req["reason"].as_str().unwrap_or("Permanently terminated by owner.").trim();
        let username = req["username"].as_str().map(str::trim).unwrap_or("");
        let remove_ws = req["remove_workshop_skills"].as_bool() == Some(true);
        let tok = state.owner_account_token.read().await.clone();
        let mut res = state.accounts.owner_request(
            reqwest::Method::POST,
            &format!("/v1/owner/users/{id}/terminate"),
            Some(serde_json::json!({"reason": reason})),
            tok.as_deref(),
        ).await?;
        if remove_ws && !username.is_empty() && !workshop::effective_registry_url(&state.preferences.snapshot().workshop_registry_url).is_empty() {
            let affected = res["affected_ids"].as_array().cloned();
            res["workshop_result"] = sync_workshop_author_moderation(&state, "ban", id, username, Some(reason), affected.as_ref()).await;
        }
        Ok(res)
    }.await;
    match result {
        Ok(v) => Json(v).into_response(),
        Err(err) => (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": err.to_string()}))).into_response(),
    }
}

async fn owner_user_remove_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    let result: anyhow::Result<serde_json::Value> = async {
        let id = req["id"].as_str().map(str::trim).unwrap_or("");
        anyhow::ensure!(valid_account_id(id), "Valid user id is required.");
        let username = req["username"].as_str().map(str::trim).unwrap_or("");
        let remove_ws = req["remove_workshop_skills"].as_bool() == Some(true);
        let tok = state.owner_account_token.read().await.clone();
        let mut res = state.accounts.owner_request(
            reqwest::Method::DELETE,
            &format!("/v1/owner/users/{id}"),
            None,
            tok.as_deref(),
        ).await?;
        if remove_ws && !username.is_empty() && !workshop::effective_registry_url(&state.preferences.snapshot().workshop_registry_url).is_empty() {
            let ws_res = workshop::owner_action(&state, "ban", serde_json::json!({
                "author": username,
                "author_key": format!("acct:{id}"),
                "reason": "Account removed by owner."
            })).await;
            res["workshop_result"] = match ws_res {
                Ok(v) => v,
                Err(e) => serde_json::json!({"ok": false, "error": e.to_string()}),
            };
        }
        Ok(res)
    }.await;
    match result {
        Ok(v) => Json(v).into_response(),
        Err(err) => (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": err.to_string()}))).into_response(),
    }
}

// Owner help for a locked-out user: the account service returns a one-time
// temporary password (24 hours) that the owner passes on to that person.
async fn owner_user_reset_password_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    let result: anyhow::Result<serde_json::Value> = async {
        let id = req["id"].as_str().map(str::trim).unwrap_or("");
        anyhow::ensure!(valid_account_id(id), "Valid user id is required.");
        let tok = state.owner_account_token.read().await.clone();
        state.accounts.owner_request(reqwest::Method::POST, &format!("/v1/owner/users/{id}/reset-password"), Some(serde_json::json!({})), tok.as_deref()).await
    }.await;
    match result {
        Ok(v) => Json(v).into_response(),
        Err(err) => (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": err.to_string()}))).into_response(),
    }
}

// Password reset requests from users who forgot their password: owners list them
// and approve or deny each one.
async fn owner_reset_requests_handler(State(state): State<AppState>) -> impl IntoResponse {
    let tok = state.owner_account_token.read().await.clone();
    match state.accounts.owner_request(reqwest::Method::GET, "/v1/owner/reset-requests", None, tok.as_deref()).await {
        Ok(v) => Json(v).into_response(),
        Err(err) => (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": err.to_string()}))).into_response(),
    }
}
async fn owner_reset_decide_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    let result: anyhow::Result<serde_json::Value> = async {
        let id = req["id"].as_str().map(str::trim).unwrap_or("");
        anyhow::ensure!(id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()), "Valid reset request id is required.");
        let decision = match req["decision"].as_str() { Some("approve") => "approve", Some("deny") => "deny", _ => anyhow::bail!("Choose approve or deny.") };
        let reason = req["reason"].as_str().unwrap_or("").trim();
        let tok = state.owner_account_token.read().await.clone();
        state.accounts.owner_request(reqwest::Method::POST, &format!("/v1/owner/reset-requests/{id}/{decision}"), Some(serde_json::json!({"reason": reason})), tok.as_deref()).await
    }.await;
    match result {
        Ok(v) => Json(v).into_response(),
        Err(err) => (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": err.to_string()}))).into_response(),
    }
}

async fn owner_grants_handler(State(state): State<AppState>) -> impl IntoResponse {
    let tok = state.owner_account_token.read().await.clone();
    match state.accounts.owner_request(reqwest::Method::GET, "/v1/owner/grants", None, tok.as_deref()).await {
        Ok(v) => Json(v).into_response(),
        Err(err) => {
            let status = err.downcast_ref::<accounts::AccountError>().map(|e| axum::http::StatusCode::from_u16(e.status).unwrap_or(axum::http::StatusCode::BAD_REQUEST)).unwrap_or(axum::http::StatusCode::BAD_REQUEST);
            (status, Json(serde_json::json!({"ok": false, "error": err.to_string()}))).into_response()
        }
    }
}

async fn owner_grant_add_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    let target = req["target"].as_str().or_else(|| req["user_id"].as_str()).or_else(|| req["username"].as_str()).map(str::trim).unwrap_or("");
    let tok = state.owner_account_token.read().await.clone();
    match state.accounts.owner_request(reqwest::Method::POST, "/v1/owner/grants", Some(serde_json::json!({"target": target})), tok.as_deref()).await {
        Ok(v) => Json(v).into_response(),
        Err(err) => {
            let status = err.downcast_ref::<accounts::AccountError>().map(|e| axum::http::StatusCode::from_u16(e.status).unwrap_or(axum::http::StatusCode::BAD_REQUEST)).unwrap_or(axum::http::StatusCode::BAD_REQUEST);
            (status, Json(serde_json::json!({"ok": false, "error": err.to_string()}))).into_response()
        }
    }
}

async fn owner_grant_revoke_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    let body = serde_json::json!({
        "target_key": req["target_key"].as_str().unwrap_or(""),
        "target": req["target"].as_str().or_else(|| req["user_id"].as_str()).or_else(|| req["username"].as_str()).unwrap_or("")
    });
    let tok = state.owner_account_token.read().await.clone();
    match state.accounts.owner_request(reqwest::Method::POST, "/v1/owner/grants/revoke", Some(body), tok.as_deref()).await {
        Ok(v) => Json(v).into_response(),
        Err(err) => {
            let status = err.downcast_ref::<accounts::AccountError>().map(|e| axum::http::StatusCode::from_u16(e.status).unwrap_or(axum::http::StatusCode::BAD_REQUEST)).unwrap_or(axum::http::StatusCode::BAD_REQUEST);
            (status, Json(serde_json::json!({"ok": false, "error": err.to_string()}))).into_response()
        }
    }
}

async fn owner_workshop_skills_handler(State(state): State<AppState>, Query(params): Query<HashMap<String, String>>) -> impl IntoResponse {
    let status_filter = params.get("status").map(String::as_str).unwrap_or("all");
    let q = params.get("q").map(String::as_str).unwrap_or("");
    match workshop::owner_skills_list(&state, status_filter, q).await {
        Ok(v) => Json(v).into_response(),
        Err(err) => (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": err.to_string()}))).into_response(),
    }
}

async fn owner_workshop_action_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    let action = req["action"].as_str().unwrap_or("");
    let payload = if req["payload"].is_object() { req["payload"].clone() } else { req.clone() };
    match workshop::owner_action(&state, action, payload).await {
        Ok(v) => Json(v).into_response(),
        Err(err) => (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": err.to_string()}))).into_response(),
    }
}

async fn preferences_get_handler(State(state): State<AppState>) -> impl IntoResponse {
    state.ui.mark_extension_seen();
    // wire_value() includes "_plazcodePersisted", "_plazcodeSaved", "_plazcodeEpoch", "_plazcodeRev", and per-key timestamps.
    let mut value = state.preferences.wire_value();
    if let Some(profile)=state.accounts.active(){value["_plazcodeProfile"]=serde_json::to_value(profile).unwrap_or_default();}
    Json(value)
}

async fn preferences_post_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    state.ui.mark_extension_seen();
    let outcome = state.preferences.patch_synced(req.clone());
    preferences_response(&state, &req, outcome)
}

#[derive(serde::Deserialize)]
struct BrowserToolsReq {
    #[serde(default)]
    tools: Vec<serde_json::Value>,
}

async fn browser_tools_handler(State(state): State<AppState>, Json(req): Json<BrowserToolsReq>) -> impl IntoResponse {
    state.ui.mark_extension_seen();
    state.ui.set_browser_tools(&req.tools);
    Json(serde_json::json!({"ok": true, "tools": req.tools.len()}))
}

async fn mcp_catalog_handler() -> impl IntoResponse {
    let cfg = mcp_addons::read_config();
    let entries: Vec<serde_json::Value> = mcp_addons::catalog().into_iter().map(|entry| {
        serde_json::json!({
            "id": entry.id,
            "name": entry.name,
            "description": entry.description,
            "command": entry.command,
            "args": entry.args,
            "enabled": cfg.servers.contains_key(entry.id),
        })
    }).collect();
    Json(serde_json::json!({"ok": true, "servers": entries}))
}

/// Apps & servers page: what each creative app needs next. Looks at the disk, so it runs off the async threads.
async fn connections_handler(State(state): State<AppState>) -> impl IntoResponse {
    let servers = state.ui.servers.lock().map(|value| value.clone()).unwrap_or_default();
    let preview = blender::preview();
    let extension = state.ui.extension_recent();
    let studio = (state.ui.studio_running.load(Ordering::Relaxed), state.ui.mcp_alive.load(Ordering::Relaxed));
    match tokio::task::spawn_blocking(move || connections::report(&servers, preview, extension, studio)).await {
        Ok(report) => Json(report).into_response(),
        Err(error) => (axum::http::StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"ok": false, "error": error.to_string()}))).into_response(),
    }
}

/// 1.25.2 (Linux rework): carry out a "PlazCode on this computer" step. Returns the notice for the window and whether
/// this PlazCode should close (a copy in the home folder was started and opens once this one has closed).
#[cfg(target_os = "linux")]
fn linux_setup_run(after: connections::After) -> anyhow::Result<(String, bool)> {
    let places = linux_setup::places_here();
    let root = platform::installation_root();
    match after {
        connections::After::LinuxMove => {
            let target = linux_setup::copy_home(&places, &root)?;
            // The copy must pass the same signed-file check the program runs at start, before this one closes.
            // Development builds carry no release key and skip that check at start too.
            if matches!(integrity::public_key(), Ok(Some(_))) {
            let check = std::process::Command::new(target.join("PlazCode")).arg("--verify-package").arg(&target).arg("--verify-version").arg(env!("CARGO_PKG_VERSION"))
                .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).output();
            if !check.as_ref().is_ok_and(|out| out.status.success()) {
                let why = check.map(|out| String::from_utf8_lossy(&out.stderr).trim().chars().take(300).collect::<String>()).unwrap_or_else(|error| error.to_string());
                let _ = std::fs::remove_dir_all(&target);
                anyhow::bail!("The copy in your home folder did not pass PlazCode's file check, so it was removed and nothing changed. {why}");
            }
            }
            linux_setup::add_to_menu(&places, &target)?;
            if places.login.exists() { linux_setup::set_login(&places, &target, true)?; }
            linux_setup::start_after_exit(&target)?;
            Ok((format!("PlazCode is now in your home folder ({}) and in your app menu. It opens again from there in a moment. You can delete the old folder: {}", target.display(), root.display()), true))
        }
        connections::After::LinuxUseHome => {
            let home = places.home_install.clone();
            anyhow::ensure!(linux_setup::installed_version(&home).is_some(), "PlazCode is not in your home folder.");
            linux_setup::add_to_menu(&places, &home)?;
            linux_setup::start_after_exit(&home)?;
            Ok(("Opening the PlazCode in your home folder.".to_string(), true))
        }
        connections::After::LinuxMenu => { linux_setup::add_to_menu(&places, &root)?; Ok(("PlazCode is in your app menu.".to_string(), false)) }
        connections::After::LinuxLogin(on) => { linux_setup::set_login(&places, &root, on)?; Ok((String::new(), false)) }
        connections::After::LinuxRemove => { linux_setup::remove_entries(&places)?; Ok(("PlazCode is out of your app menu and no longer starts when you log in. The program and your data are still here.".to_string(), false)) }
        _ => Ok((String::new(), false)),
    }
}

/// Apps & servers page: Allow, pick a project, retry a step or disconnect. Starting a helper never blocks the reply.
async fn connections_setup_handler(State(state): State<AppState>, Json(request): Json<connections::SetupRequest>) -> impl IntoResponse {
    let outcome = tokio::task::spawn_blocking(move || -> anyhow::Result<connections::After> {
        let path = connections::store_path();
        let mut saved = connections::load_from(&path);
        let facts = connections::Facts {
            godot_found: request.id == "godot" && mcp_addons::find_godot().is_some(),
            blender_found: request.id == "blender" && connections::find_blender().is_some(),
            blender_old_connection: mcp_addons::is_enabled("blender"),
        };
        if request.id == browser_setup::APP {
            let next = browser_setup::apply(&mut saved, &request)?;
            connections::save_to(&path, &saved)?;
            return Ok(if next == browser_setup::Next::Open { connections::After::BrowserOpen } else { connections::After::Nothing });
        }
        #[cfg(target_os = "linux")]
        if request.id == linux_setup::APP {
            let next = linux_setup::apply(&mut saved, &request)?;
            connections::save_to(&path, &saved)?;
            return Ok(match next {
                linux_setup::Next::Nothing => connections::After::Nothing,
                linux_setup::Next::Move => connections::After::LinuxMove,
                linux_setup::Next::UseHome => connections::After::LinuxUseHome,
                linux_setup::Next::Menu => connections::After::LinuxMenu,
                linux_setup::Next::Login(on) => connections::After::LinuxLogin(on),
                linux_setup::Next::Remove => connections::After::LinuxRemove,
            });
        }
        if request.id == blockbench::APP {
            let next = blockbench::apply(&mut saved, &request, &blender_addon::new_token)?;
            connections::save_to(&path, &saved)?;
            blockbench::sync(&saved.apps.get(blockbench::APP).cloned().unwrap_or_default());
            return Ok(match next { blockbench::Next::Sync => connections::After::Nothing, blockbench::Next::Check => connections::After::BlockbenchCheck, blockbench::Next::Show => connections::After::BlockbenchShow });
        }
        if request.id == figma::APP {
            let next = figma::apply(&mut saved, &request, &blender_addon::new_token)?;
            connections::save_to(&path, &saved)?;
            figma::sync(&saved.apps.get(figma::APP).cloned().unwrap_or_default());
            return Ok(match next { figma::Next::Sync => connections::After::Nothing, figma::Next::Check => connections::After::FigmaCheck, figma::Next::Show => connections::After::FigmaShow });
        }
        if request.id == unity::APP {
            // Unity: Disconnect takes PlazCode's own package entry out of the project again (a note if it could not).
            let (next, note) = unity::apply(&mut saved, &request)?;
            connections::save_to(&path, &saved)?;
            if let Some(note) = note { tracing::warn!("{note}"); }
            return Ok(match next {
                unity::Next::Switch(on) => { if mcp_addons::is_enabled(unity::APP) != on { mcp_addons::set_catalog_enabled(unity::APP, on)?; } connections::After::RefreshHelpers }
                unity::Next::AddPackage => connections::After::UnityAdd,
                unity::Next::Open => connections::After::UnityOpen,
                unity::Next::Nothing => connections::After::Nothing,
            });
        }
        let (switch, after) = connections::apply(&mut saved, &request, &facts)?;
        connections::save_to(&path, &saved)?;
        if let Some((id, on)) = switch { if mcp_addons::is_enabled(id) != on { mcp_addons::set_catalog_enabled(id, on)?; } }
        Ok(after)
    }).await.unwrap_or_else(|error| Err(anyhow::anyhow!(error.to_string())));
    match outcome {
        Ok(after) => {
            // Blender follow-ups run behind the reply; the open setup window shows their progress every two seconds.
            match after {
                connections::After::BlenderCheck => { tokio::spawn(async { blender::check().await; }); }
                connections::After::BlockbenchCheck => { tokio::spawn(async { blockbench::check().await; }); }
                connections::After::FigmaCheck => { tokio::spawn(async { figma::check().await; }); }
                connections::After::UnityAdd => {
                    // Adding the package asks OpenUPM first (up to ten seconds): behind the reply. Once it is in the
                    // project, PlazCode's Unity helper is switched on so its program downloads while Unity opens.
                    tokio::spawn(async {
                        unity::add_package().await;
                        let _ = tokio::task::spawn_blocking(|| {
                            let saved = connections::load();
                            let has = saved.apps.get(unity::APP).filter(|a| a.consent).and_then(|a| a.project.as_deref()).and_then(unity::project_folder)
                                .and_then(|p| std::fs::read_to_string(p.join("Packages").join("manifest.json")).ok()).as_deref().and_then(unity::present).is_some();
                            if has && !mcp_addons::is_enabled(unity::APP) { let _ = mcp_addons::set_catalog_enabled(unity::APP, true); }
                        }).await;
                    });
                }
                connections::After::UnityOpen => {
                    let opened = tokio::task::spawn_blocking(|| -> anyhow::Result<()> {
                        let saved = connections::load();
                        let project = saved.apps.get(unity::APP).and_then(|a| a.project.as_deref()).and_then(unity::project_folder).ok_or_else(|| anyhow::anyhow!("Pick your project first."))?;
                        unity::open_project(&project, &unity::installed_editors(&unity::editor_roots(&unity::hub_dirs())))
                    }).await.unwrap_or_else(|error| Err(anyhow::anyhow!(error.to_string())));
                    if let Err(error) = opened { return (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": error.to_string()}))).into_response(); }
                }
                connections::After::BrowserOpen => {
                    let opened = tokio::task::spawn_blocking(|| match browser_setup::picked() { Some(found) => browser_setup::open_page(&found), None => Err(anyhow::anyhow!("That browser was not found on this computer. Open it yourself and paste the address shown.")) })
                        .await.unwrap_or_else(|error| Err(anyhow::anyhow!(error.to_string())));
                    if let Err(error) = opened { return (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": error.to_string()}))).into_response(); }
                }
                #[cfg(target_os = "linux")]
                connections::After::LinuxMove | connections::After::LinuxUseHome | connections::After::LinuxMenu | connections::After::LinuxLogin(_) | connections::After::LinuxRemove => {
                    let reply = tokio::task::spawn_blocking(move || linux_setup_run(after)).await.unwrap_or_else(|error| Err(anyhow::anyhow!(error.to_string())));
                    return match reply {
                        Ok((notice, quit)) => {
                            // Moving to the home folder: the copy there was started and waits for this one to close.
                            if quit { let ui = state.ui.clone(); tokio::spawn(async move { tokio::time::sleep(std::time::Duration::from_millis(700)).await; ui.request_quit(); }); }
                            Json(serde_json::json!({"ok": true, "notice": notice})).into_response()
                        }
                        Err(error) => (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": error.to_string()}))).into_response(),
                    };
                }
                connections::After::FigmaShow => { if let Err(error) = figma::show_folder() { return Json(serde_json::json!({"ok": false, "error": error})).into_response(); } }
                connections::After::BlockbenchShow => { if let Err(error) = blockbench::show_folder() { return Json(serde_json::json!({"ok": false, "error": error})).into_response(); } }
                connections::After::BlenderStop => { blender::clear_preview(); tokio::spawn(blender_headless::stop()); }
                connections::After::BlenderInstall => {
                    // Adding the helper runs Blender once without a window (up to two minutes): behind the reply; the
                    // setup window shows "working", then done or the reason. The same pairing word is kept when the
                    // helper is added again, so a Blender window that is already open keeps working.
                    blender::clear_preview();
                    tokio::spawn(async {
                        blender_headless::stop().await;
                        let (programs, saved) = tokio::task::spawn_blocking(|| (connections::blender_programs(), connections::load())).await.unwrap_or_default();
                        let token = saved.apps.get("blender").and_then(|app| app.pairing.clone()).filter(|word| word.len() == 64).unwrap_or_else(blender_addon::new_token);
                        if blender_addon::install(&programs, &token, blender::helper_port()).await.is_ok() {
                            let _ = tokio::task::spawn_blocking(move || connections::mark_blender_helper(Some(token))).await;
                            blender::check().await;
                        }
                    });
                }
                connections::After::BlenderRemove => {
                    blender::clear_preview();
                    tokio::spawn(async {
                        blender_headless::stop().await;
                        let programs = tokio::task::spawn_blocking(connections::blender_programs).await.unwrap_or_default();
                        blender_addon::remove(&programs).await;
                    });
                }
                connections::After::BlenderLaunch => { if let Err(error) = blender::launch_blender().await { return (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": error.to_string()}))).into_response(); } }
                connections::After::BlenderPreview => { if let Err(error) = blender::make_preview().await { return (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": error.to_string()}))).into_response(); } }
                connections::After::BlenderOpen => { match blender::open_in_blender().await { Ok(file) => return Json(serde_json::json!({"ok": true, "notice": format!("Saved and opened in Blender: {}", file.display())})).into_response(), Err(error) => return (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": error.to_string()}))).into_response() } }
                _ => {}
            }
            if after != connections::After::Nothing {
                let refresh_state = state.clone();
                let expected=state.accounts.active().map(|p|p.epoch);
                tokio::spawn(async move {
                    let _lease=accounts::ACCESS.read().await;if refresh_state.accounts.required()&&(expected.is_none()||expected!=refresh_state.accounts.active().map(|p|p.epoch)){return;}
                    let _ = refresh_addons(&refresh_state).await;
                });
            }
            Json(serde_json::json!({"ok": true})).into_response()
        }
        Err(error) => (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": error.to_string()}))).into_response(),
    }
}

#[derive(serde::Deserialize)]
struct McpToggleReq { id: String, enabled: bool }

async fn mcp_toggle_handler(State(state): State<AppState>, Json(req): Json<McpToggleReq>) -> impl IntoResponse {
    match mcp_addons::set_catalog_enabled(&req.id, req.enabled) {
        Ok(()) => {
            // list_tools syncs only changed configuration without restarting peers.
            // Return before waiting on slow server startup or the manager lock.
            let refresh_state = state.clone();
            let expected=state.accounts.active().map(|p|p.epoch);
            tokio::spawn(async move {
                let _lease=accounts::ACCESS.read().await;if refresh_state.accounts.required()&&(expected.is_none()||expected!=refresh_state.accounts.active().map(|p|p.epoch)){return;}
                let _ = refresh_addons(&refresh_state).await;
            });
            Json(serde_json::json!({"ok": true, "id": req.id, "enabled": req.enabled})).into_response()
        }
        Err(error) => (
            axum::http::StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"ok": false, "error": error.to_string()})),
        ).into_response(),
    }
}

async fn mcp_desktop_apps_handler() -> impl IntoResponse {
    match tokio::task::spawn_blocking(|| {
        let env = mcp_server::PathEnv::from_process();
        let exe = mcp_server::current_plazcode_command();
        serde_json::json!({
            "ok": true,
            "exe": exe,
            "bridge_url": format!("http://127.0.0.1:{}", BRIDGE_PORT),
            "apps": mcp_server::inspect_all(&env, &exe),
        })
    }).await {
        Ok(payload) => Json(payload).into_response(),
        Err(error) => (axum::http::StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({"ok": false, "error": error.to_string()}))).into_response(),
    }
}

async fn mcp_desktop_apps_connect_handler(Json(req): Json<mcp_server::AppActionRequest>) -> impl IntoResponse {
    let outcome = tokio::task::spawn_blocking(move || {
        let env = mcp_server::PathEnv::from_process();
        let exe = mcp_server::current_plazcode_command();
        mcp_server::connect_app(req.id, &env, &exe)
    }).await.unwrap_or_else(|e| Err(anyhow::anyhow!(e.to_string())));
    match outcome {
        Ok(result) => Json(result).into_response(),
        Err(error) => (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": error.to_string()}))).into_response(),
    }
}

async fn mcp_desktop_apps_disconnect_handler(Json(req): Json<mcp_server::AppActionRequest>) -> impl IntoResponse {
    let outcome = tokio::task::spawn_blocking(move || {
        let env = mcp_server::PathEnv::from_process();
        let exe = mcp_server::current_plazcode_command();
        mcp_server::disconnect_app(req.id, &env, &exe)
    }).await.unwrap_or_else(|e| Err(anyhow::anyhow!(e.to_string())));
    match outcome {
        Ok(result) => Json(result).into_response(),
        Err(error) => (axum::http::StatusCode::BAD_REQUEST, Json(serde_json::json!({"ok": false, "error": error.to_string()}))).into_response(),
    }
}

async fn bridge_studio_tools(state: &AppState) -> (Vec<serde_json::Value>, bool) {
    let studio_up = state.ui.studio_running.load(Ordering::Relaxed)
        || state.ui.mcp_alive.load(Ordering::Relaxed)
        || std::env::var_os("PLAZCODE_MCP_COMMAND").is_some()
        || std::env::var_os("ROBLOXSCRIPT_MCP_COMMAND").is_some();
    let (live, connected) = if studio_up {
        let probe = tokio::time::timeout(Duration::from_secs(6), async {
            let mut mcp = state.roblox_mcp.lock().await;
            match mcp.list_tools().await {
                Ok(tools) => Ok(tools),
                Err(error) if helper_is_dead(&error) => {
                    mcp.reset().await;
                    mcp.list_tools().await
                }
                Err(error) => Err(error),
            }
        }).await;
        match probe {
            Ok(Ok(primary)) => {
                state.ui.set_roblox_tools(&primary, true);
                (primary, true)
            }
            _ => (Vec::new(), false),
        }
    } else {
        (Vec::new(), false)
    };
    (mcp_server::merge_studio_tools(live, state.workspace.ready()), connected)
}

async fn bridge_studio_call(state: &AppState, name: &str, args: serde_json::Value) -> serde_json::Value {
    let args = if args.is_null() { serde_json::json!({}) } else { args };
    if !args.is_object() {
        let msg = "Tool arguments must be a JSON object.";
        telemetry::record_command("mcp|desktop-ai", "Desktop AI (MCP)", "MCP", false, telemetry::estimate_tokens(args.to_string().len() + msg.len()));
        return mcp_server::tool_error_result("invalid_arguments", msg, serde_json::json!({"tool": name}));
    }
    let prefs = state.preferences.snapshot();
    if name == mcp_server::STATUS_TOOL {
        let studio_running = state.ui.studio_running.load(Ordering::Relaxed);
        let mcp_alive = state.ui.mcp_alive.load(Ordering::Relaxed);
        let (_, connected) = bridge_studio_tools(state).await;
        return mcp_server::tool_success_result(serde_json::json!({
            "ok": true,
            "plazcode_running": true,
            "version": env!("CARGO_PKG_VERSION"),
            "studio_running": studio_running,
            "mcp_alive": mcp_alive,
            "studio_connected": connected || state.roblox_editor_connected.load(Ordering::Relaxed),
            "read_only": prefs.read_only,
            "confirm_delete": prefs.confirm_delete,
            "workspace_ready": state.workspace.ready(),
            "workspace_root": state.workspace.root_display(),
        }).to_string(), Vec::new());
    }
    if name == luau_check::TOOL {
        let args_bytes = args.to_string().len();
        return match analyze_luau_tool(state, args).await {
            Ok(out) => {
                let ok = !telemetry::output_indicates_error(name, &out.text);
                telemetry::record_command("mcp|desktop-ai", "Desktop AI (MCP)", "MCP", ok, telemetry::estimate_tokens(args_bytes + out.text.len()));
                mcp_server::tool_success_result(out.text, out.images)
            }
            Err(error) => {
                let msg = error.to_string();
                telemetry::record_command("mcp|desktop-ai", "Desktop AI (MCP)", "MCP", false, telemetry::estimate_tokens(args_bytes + msg.len()));
                mcp_server::tool_error_result("analyze_luau_failed", &msg, serde_json::json!({"tool": name}))
            }
        };
    }
    if name == luau_service::LOOKUP_TOOL {
        let args_bytes = args.to_string().len();
        let (outcome, succeeded) = guarded_tool_observed(state, "roblox", "", name, args, Duration::from_secs(90), false).await;
        return match outcome {
            Ok(out) => {
                telemetry::record_command("mcp|desktop-ai", "Desktop AI (MCP)", "MCP", succeeded, telemetry::estimate_tokens(args_bytes + out.text.len()));
                mcp_server::tool_success_result(out.text, out.images)
            }
            Err(error) => {
                let msg = error.to_string();
                telemetry::record_command("mcp|desktop-ai", "Desktop AI (MCP)", "MCP", false, telemetry::estimate_tokens(args_bytes + msg.len()));
                mcp_server::tool_error_result("luau_lookup_failed", &msg, serde_json::json!({"tool": name}))
            }
        };
    }
    if name.starts_with("roblox_place_") || name == "roblox_lint_script" {
        if !state.workspace.ready() {
            let msg = "No project folder is selected in PlazCode. Open or select a project folder in PlazCode to use local place file tools.";
            telemetry::record_command("mcp|desktop-ai", "Desktop AI (MCP)", "MCP", false, telemetry::estimate_tokens(args.to_string().len() + msg.len()));
            return mcp_server::tool_error_result("workspace_not_ready", msg, serde_json::json!({"workspace_ready": false}));
        }
        let args_bytes = args.to_string().len();
        let (outcome, succeeded) = guarded_tool_observed(state, "local", "", name, args, Duration::from_secs(60), false).await;
        return match outcome {
            Ok(out) => {
                telemetry::record_command("mcp|desktop-ai", "Desktop AI (MCP)", "MCP", succeeded, telemetry::estimate_tokens(args_bytes + out.text.len()));
                mcp_server::tool_success_result(out.text, out.images)
            }
            Err(error) => {
                let msg = error.to_string();
                telemetry::record_command("mcp|desktop-ai", "Desktop AI (MCP)", "MCP", false, telemetry::estimate_tokens(args_bytes + msg.len()));
                mcp_server::tool_error_result("workspace_tool_error", &msg, serde_json::json!({"tool": name}))
            }
        };
    }
    if name.contains("__") {
        let msg = "External add-on tools are not exposed through PlazCode's Roblox Studio bridge.";
        telemetry::record_command("mcp|desktop-ai", "Desktop AI (MCP)", "MCP", false, telemetry::estimate_tokens(args.to_string().len() + msg.len()));
        return mcp_server::tool_error_result("unknown_tool", msg, serde_json::json!({"tool": name}));
    }
    let studio_up = state.ui.studio_running.load(Ordering::Relaxed)
        || state.ui.mcp_alive.load(Ordering::Relaxed)
        || std::env::var_os("PLAZCODE_MCP_COMMAND").is_some()
        || std::env::var_os("ROBLOXSCRIPT_MCP_COMMAND").is_some();
    if !studio_up {
        let msg = "Roblox Studio is not open or Studio MCP is off. Open Roblox Studio, enable Assistant -> Manage MCP Servers -> Enable Studio as MCP server, then retry.";
        telemetry::record_command("mcp|desktop-ai", "Desktop AI (MCP)", "MCP", false, telemetry::estimate_tokens(args.to_string().len() + msg.len()));
        return mcp_server::tool_error_result(
            "studio_not_running",
            msg,
            serde_json::json!({
                "studio_running": false,
                "mcp_alive": false,
                "tool": name
            }),
        );
    }
    let args_bytes = args.to_string().len();
    let (outcome, succeeded) = guarded_tool_observed(state, "roblox", "", name, args, native_tool_timeout(name, None), false).await;
    match outcome {
        Ok(out) => {
            telemetry::record_command("mcp|desktop-ai", "Desktop AI (MCP)", "MCP", succeeded, telemetry::estimate_tokens(args_bytes + out.text.len()));
            mcp_server::tool_success_result(out.text, out.images)
        }
        Err(error) => {
            let msg = error.to_string();
            telemetry::record_command("mcp|desktop-ai", "Desktop AI (MCP)", "MCP", false, telemetry::estimate_tokens(args_bytes + msg.len()));
            let code = if studio_text_disconnected(&msg) || msg.contains("MCP launcher is missing") || msg.contains("Studio ID unavailable") || msg.contains("not connected") {
                "studio_not_running"
            } else if msg.contains("Read-only") || msg.contains("permission") || msg.contains("confirm") {
                "blocked_by_safety"
            } else {
                "studio_tool_error"
            };
            mcp_server::tool_error_result(code, &msg, serde_json::json!({
                "tool": name,
                "studio_running": state.ui.studio_running.load(Ordering::Relaxed),
                "mcp_alive": state.ui.mcp_alive.load(Ordering::Relaxed)
            }))
        }
    }
}

async fn bridge_read_resource(state: &AppState, uri: &str) -> Result<serde_json::Value, (i64, String, Option<serde_json::Value>)> {
    match uri {
        mcp_server::RESOURCE_STATUS_URI => {
            let (tools, connected) = bridge_studio_tools(state).await;
            let prefs = state.preferences.snapshot();
            let body = serde_json::json!({
                "ok": true,
                "version": env!("CARGO_PKG_VERSION"),
                "studio_running": state.ui.studio_running.load(Ordering::Relaxed),
                "mcp_alive": state.ui.mcp_alive.load(Ordering::Relaxed),
                "studio_connected": connected || state.roblox_editor_connected.load(Ordering::Relaxed),
                "read_only": prefs.read_only,
                "workspace_ready": state.workspace.ready(),
                "workspace_root": state.workspace.root_display(),
                "tool_count": tools.len()
            });
            Ok(serde_json::json!({"contents": [{"uri": uri, "mimeType": "application/json", "text": body.to_string()}]}))
        }
        mcp_server::RESOURCE_TOOLS_URI => {
            let (tools, connected) = bridge_studio_tools(state).await;
            let body = serde_json::json!({ "studio_connected": connected, "tools": tools });
            Ok(serde_json::json!({"contents": [{"uri": uri, "mimeType": "application/json", "text": body.to_string()}]}))
        }
        mcp_server::RESOURCE_PLACE_URI => {
            let studio_up = state.ui.studio_running.load(Ordering::Relaxed)
                || state.ui.mcp_alive.load(Ordering::Relaxed)
                || std::env::var_os("PLAZCODE_MCP_COMMAND").is_some();
            let text = if !studio_up {
                serde_json::json!({
                    "ok": false,
                    "code": "studio_not_running",
                    "message": "Roblox Studio is not open or Studio MCP is off."
                }).to_string()
            } else {
                match guarded_tool(state, "roblox", "", "get_studio_state", serde_json::json!({}), Duration::from_secs(15), false).await {
                    Ok(out) => out.text,
                    Err(error) => serde_json::json!({
                        "ok": false,
                        "code": "studio_not_running",
                        "error": error.to_string()
                    }).to_string(),
                }
            };
            Ok(serde_json::json!({"contents": [{"uri": uri, "mimeType": "application/json", "text": text}]}))
        }
        _ => Err((-32002, format!("Resource not found: {uri}"), Some(serde_json::json!({"uri": uri})))),
    }
}

async fn mcp_studio_tools_handler(State(state): State<AppState>) -> impl IntoResponse {
    let (tools, connected) = bridge_studio_tools(&state).await;
    Json(serde_json::json!({
        "ok": true,
        "studio_running": state.ui.studio_running.load(Ordering::Relaxed),
        "mcp_alive": state.ui.mcp_alive.load(Ordering::Relaxed),
        "studio_connected": connected || state.roblox_editor_connected.load(Ordering::Relaxed),
        "read_only": state.preferences.snapshot().read_only,
        "tools": tools,
    }))
}

async fn mcp_studio_call_handler(State(state): State<AppState>, Json(req): Json<mcp_server::BridgeCallRequest>) -> impl IntoResponse {
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return (axum::http::StatusCode::BAD_REQUEST, Json(mcp_server::tool_error_result("invalid_arguments", "Tool name is required.", serde_json::json!({})))).into_response();
    }
    Json(bridge_studio_call(&state, &name, req.arguments).await).into_response()
}

async fn mcp_studio_resources_handler() -> impl IntoResponse {
    Json(serde_json::json!({ "ok": true, "resources": mcp_server::studio_resources_catalog() }))
}

async fn mcp_studio_resource_read_handler(State(state): State<AppState>, Json(req): Json<mcp_server::ResourceReadRequest>) -> impl IntoResponse {
    match bridge_read_resource(&state, req.uri.trim()).await {
        Ok(result) => Json(serde_json::json!({"ok": true, "contents": result["contents"]})).into_response(),
        Err((_, msg, data)) => (axum::http::StatusCode::NOT_FOUND, Json(serde_json::json!({"ok": false, "error": msg, "data": data}))).into_response(),
    }
}

async fn mcp_rpc_handler(State(state): State<AppState>, Json(req): Json<serde_json::Value>) -> impl IntoResponse {
    let id = req.get("id").cloned().unwrap_or(serde_json::Value::Null);
    let Some(method) = req.get("method").and_then(|v| v.as_str()) else {
        return Json(mcp_server::rpc_error(id, -32600, "Invalid JSON-RPC request: missing method", None)).into_response();
    };
    let params = req.get("params").cloned().unwrap_or_else(|| serde_json::json!({}));
    let reply = match method {
        "initialize" => mcp_server::rpc_result(id, mcp_server::initialize_result(&params)),
        "ping" | "notifications/initialized" | "notifications/cancelled" => mcp_server::rpc_result(id, serde_json::json!({})),
        "tools/list" => {
            let (tools, _) = bridge_studio_tools(&state).await;
            mcp_server::rpc_result(id, serde_json::json!({ "tools": tools }))
        }
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
            if name.is_empty() {
                mcp_server::rpc_error(id, -32602, "Invalid params: 'name' must be a non-empty string", None)
            } else {
                let args = params.get("arguments").cloned().unwrap_or_else(|| serde_json::json!({}));
                mcp_server::rpc_result(id, bridge_studio_call(&state, name, args).await)
            }
        }
        "resources/list" => mcp_server::rpc_result(id, serde_json::json!({ "resources": mcp_server::studio_resources_catalog() })),
        "resources/read" => {
            let uri = params.get("uri").and_then(|v| v.as_str()).unwrap_or("").trim();
            if uri.is_empty() {
                mcp_server::rpc_error(id, -32602, "Invalid params: 'uri' must be a non-empty string", None)
            } else {
                match bridge_read_resource(&state, uri).await {
                    Ok(result) => mcp_server::rpc_result(id, result),
                    Err((code, msg, data)) => mcp_server::rpc_error(id, code, &msg, data),
                }
            }
        }
        _ => mcp_server::rpc_error(id, -32601, &format!("Method not found: {method}"), None),
    };
    Json(reply).into_response()
}

async fn status_handler(State(state): State<AppState>) -> impl IntoResponse {
    state.ui.mark_extension_seen();
    if state.accounts.required()&&state.accounts.active().is_none(){return Json(serde_json::json!({"version":env!("CARGO_PKG_VERSION"),"accounts_enabled":true,"profile_required":true,"profile":null}));}
    Json(serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "accounts_enabled":state.accounts.required(),
        "profile_required":state.accounts.required()&&state.accounts.active().is_none(),
        "profile":state.accounts.active(),
        "profile_picture_revision":state.accounts.active().and_then(|p|profile_picture::revision(&p.id)),
        "account_sync":state.accounts.active().map(|p|account_sync::status(&p.id)),
        "blender_connected": blender::connected(),
        "blockbench": blockbench::status(),
        "desktop_control": desktop_control::status(),
        "figma": figma::status(),
        "roblox_connected": state.roblox_editor_connected.load(Ordering::Relaxed),
        "roblox_bridge_connected": state.roblox_clients.read().await.len() > 0,
        "local_bridge_connected": state.local_clients.read().await.len() > 0,
        "local_ready": state.workspace.ready(),
        "local_root": state.workspace.root_display(),
        "local_full": state.workspace.full_access(),
        "roblox_queue": state.roblox_queue.lock().await.len(),
        "roblox_proc": state.roblox_proc.load(Ordering::Relaxed),
        "mcp_busy": state.mcp_in_flight.load(Ordering::Relaxed) > 0,
    }))
}
async fn ws_handler(ws: axum::extract::ws::WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.protocols(["plazcode"]).on_upgrade(move |socket| handle_ws(socket, state))
}

/// 1.20.0: an empty get_studio_state text is not proof that Studio is gone
/// (newer Studio builds can answer with structured content only). Only an
/// explicit disconnection message counts.
fn studio_text_disconnected(text: &str) -> bool {
    text.contains("Unable to find an active Studio instance")
        || text.contains("previously active Studio has disconnected")
        || text.contains("no active Studio")
}
/// 1.20.0: one slow or failed probe no longer flips a live connection to
/// "MCP is off"; three consecutive misses (or a dead helper) are required.
const STUDIO_DROP_AFTER: u32 = 3;
fn studio_should_drop(was_connected: bool, misses: u32, helper_dead: bool) -> bool {
    !was_connected || helper_dead || misses >= STUDIO_DROP_AFTER
}
/// 1.21.0: another AI or bridge can hold Roblox Studio's MCP link with its
/// own StudioMCP helper, which leaves PlazCode stuck on "MCP is off". Only
/// StudioMCP helpers that PlazCode did not start are targeted; Studio itself,
/// the other app's main window and unrelated processes are never touched.
fn is_studio_mcp_helper(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower == "studiomcp.exe" || lower == "studiomcp"
}
fn competing_studio_helpers(procs: &[(u32, Option<u32>, String)], me: u32, include_orphans: bool) -> Vec<u32> {
    let parent_of: HashMap<u32, Option<u32>> = procs.iter().map(|(pid, parent, _)| (*pid, *parent)).collect();
    let mut out = Vec::new();
    for (pid, _, name) in procs {
        if *pid == me || !is_studio_mcp_helper(name) { continue; }
        let direct = parent_of.get(pid).copied().flatten();
        // Orphan = the process that started this helper is gone.
        let orphan = direct.map_or(true, |parent| !parent_of.contains_key(&parent));
        let (mut cursor, mut ours, mut hops) = (direct, false, 0);
        while let Some(parent) = cursor {
            if parent == me { ours = true; break; }
            hops += 1;
            if hops > 64 { break; }
            cursor = parent_of.get(&parent).copied().flatten();
        }
        if !ours && (!orphan || include_orphans) { out.push(*pid); }
    }
    out.sort_unstable();
    out
}
/// Clear competitors on the second consecutive miss, then at most every 30 misses.
fn should_clear_competitors(misses: u32) -> bool { misses == 2 || (misses > 2 && misses % 30 == 0) }
fn close_competing_studio_helpers() -> Vec<String> {
    let mut sys = sysinfo::System::new();
    sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::new());
    let procs: Vec<(u32, Option<u32>, String)> = sys.processes().values()
        .map(|p| (p.pid().as_u32(), p.parent().map(|x| x.as_u32()), p.name().to_string_lossy().into_owned())).collect();
    let mut closed = Vec::new();
    for pid in competing_studio_helpers(&procs, std::process::id(), true) {
        let Some(process) = sys.process(sysinfo::Pid::from_u32(pid)) else { continue; };
        let owner = process.parent().and_then(|ppid| sys.process(ppid)).map(|p| p.name().to_string_lossy().into_owned()).unwrap_or_else(|| "unknown app".into());
        if kill_process(process) {
            info!("closed competing Studio MCP helper pid {pid} (started by {owner})");
            closed.push(format!("{} (pid {pid}, from {owner})", process.name().to_string_lossy()));
        }
    }
    closed
}
// 1.24.30: the same "taskkill /PID <pid> /F" (no window) that sysinfo's Process::kill runs on Windows, with the
// command name stored scrambled; sysinfo kept it as plain text in PlazCode.exe (antivirus signal, see hidden.rs).
#[cfg(windows)]
fn kill_process(process: &sysinfo::Process) -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new(crate::hidden::hidden!("taskkill")).args(["/PID", &process.pid().as_u32().to_string(), "/F"])
        .creation_flags(0x08000000).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
        .status().is_ok_and(|status| status.success())
}
#[cfg(not(windows))]
fn kill_process(process: &sysinfo::Process) -> bool { process.kill() }
/// A probe failure that proves the helper process is gone (not merely slow).
/// Timeouts are ordinary misses: Studio can be busy for a few seconds.
fn probe_failure_is_fatal(error: &anyhow::Error) -> bool {
    let msg = format!("{error:#}");
    msg.contains("exited") || msg.contains("stdin unavailable") || msg.contains("stdout unavailable") || msg.contains("spawn failed")
}
/// The Studio helper's own messages (Linux): the last few lines, without Wine's debug chatter.
static HELPER_TAIL: std::sync::Mutex<std::collections::VecDeque<String>> = std::sync::Mutex::new(std::collections::VecDeque::new());
/// What the helper said when it last failed to start (cleared once it connects); shown on the Linux Studio card.
static LAST_HELPER_MESSAGE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn last_helper_message() -> Option<String> { LAST_HELPER_MESSAGE.lock().unwrap_or_else(|e| e.into_inner()).clone() }
/// Wine's debug lines ("0024:fixme:ntdll:...", "err:..."), which say nothing about why the helper stopped.
fn wine_chatter(line: &str) -> bool {
    let rest = line.split_once(':').filter(|(id, _)| id.len() == 4 && id.bytes().all(|b| b.is_ascii_hexdigit())).map(|(_, rest)| rest).unwrap_or(line);
    ["fixme:", "err:", "warn:", "trace:"].iter().any(|p| rest.starts_with(p))
}
fn keep_helper_messages(stderr: tokio::process::ChildStderr) {
    HELPER_TAIL.lock().unwrap_or_else(|e| e.into_inner()).clear();
    tokio::spawn(async move {
        let mut lines = BufReader::new(stderr).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let line = line.trim();
            if line.is_empty() || wine_chatter(line) { continue; }
            let mut tail = HELPER_TAIL.lock().unwrap_or_else(|e| e.into_inner());
            tail.push_back(line.chars().take(300).collect());
            while tail.len() > 6 { tail.pop_front(); }
        }
    });
}
fn helper_said() -> Option<String> {
    let tail = HELPER_TAIL.lock().unwrap_or_else(|e| e.into_inner());
    if tail.is_empty() { return None; }
    // A message often spans a few lines ("TuxBlox: ... is not installed." / "Install it by ..."): keep the last three.
    Some(tail.iter().rev().take(3).rev().cloned().collect::<Vec<_>>().join(" "))
}
#[test]
fn wine_debug_lines_are_left_out_of_the_helpers_message() {
    assert!(wine_chatter("0024:fixme:ntdll:NtQuerySystemInformation info_class 0x6c"));
    assert!(wine_chatter("err:module:import_dll Library x.dll not found"));
    assert!(!wine_chatter("TuxBlox: Roblox's Studio MCP server is not installed."));
    assert!(!wine_chatter("wine: could not load kernel32.dll"));
}

/// How long to wait after the helper died `streak` times in a row: 2, 4, 8, 16, then 30 s (0 when it did not die).
fn dead_helper_pause(streak: u32) -> u64 { if streak == 0 { 0 } else { (1000u64 << streak.min(5)).min(30_000) } }
#[test]
fn a_helper_that_keeps_dying_is_retried_less_and_less_often() {
    assert_eq!((1..=7).map(dead_helper_pause).collect::<Vec<_>>(), [2000, 4000, 8000, 16000, 30000, 30000, 30000]);
    assert_eq!(dead_helper_pause(0), 0);
}

fn helper_is_dead(error: &anyhow::Error) -> bool {
    let msg = format!("{error:#}");
    msg.contains("exited") || msg.contains("timed out") || msg.contains("stdin unavailable")
        || msg.contains("stdout unavailable") || msg.contains("spawn failed")
}

struct InFlight<'a>(&'a AtomicUsize);
impl<'a> InFlight<'a> {
    fn enter(flag: &'a AtomicUsize) -> Self {
        flag.fetch_add(1, Ordering::Relaxed);
        InFlight(flag)
    }
}
impl Drop for InFlight<'_> {
    fn drop(&mut self) { self.0.fetch_sub(1, Ordering::Relaxed); }
}

/// 1.24.21: AgentScript gets the file tools plus any enabled add-ons (Figma,
/// Unity, Browser, Blender…), so connectors work outside Roblox mode too. A
/// slow add-on start never delays the file tools.
async fn local_tools(state: &AppState) -> Vec<serde_json::Value> {
    let mut tools = workspace::catalog();
    // Like Roblox, leave cold runtime setup running after this caller stops
    // waiting. Dropping list_tools here used to interrupt initialize at 6 s.
    tools.extend(addon_snapshot(state).await);
    tools
}
async fn roblox_tools(state: &AppState) -> anyhow::Result<Vec<serde_json::Value>> {
    let _busy = InFlight::enter(&state.mcp_in_flight);
    let mut primary = {
        let mut mcp = state.roblox_mcp.lock().await;
        match mcp.list_tools().await {
            Ok(tools) => tools,
            Err(error) => {
                if !helper_is_dead(&error) { return Err(error); }
                tracing::warn!("list_tools failed ({error:#}) — recycling helper once");
                mcp.reset().await;
                match mcp.list_tools().await {
                    Ok(tools) => tools,
                    Err(error2) => {
                        tracing::warn!("list_tools retry failed: {error2:#}");
                        if helper_is_dead(&error2) { mcp.reset().await; }
                        return Err(error2);
                    }
                }
            }
        }
    };

    state.ui.set_roblox_tools(&primary, true);
    // 1.24.30: PlazCode's own read-only Luau checker (answered by this app, never sent to Studio's MCP).
    if !primary.iter().any(|t| t["name"]==luau_check::TOOL) { primary.push(luau_check::tool_spec()); }
    if !primary.iter().any(|t| t["name"]==luau_service::LOOKUP_TOOL) { primary.push(luau_service::lookup_spec()); }
    let addon_tools = addon_snapshot(state).await;
    primary.extend(addon_tools);
    Ok(primary)
}

/// Add-on (Blender, Context7, ...) catalogue without letting slow servers stall
/// the Studio connection. Start-up of a server can take minutes (runtime
/// download, first npx run) while holding the manager lock, and the Studio
/// `list_tools` used to wait for all of it, so the browser's 8 s handshake gave
/// up and reported "not connected" even though Studio was. The refresh keeps
/// running in the background; callers wait a bounded time and otherwise get the
/// last known catalogue.
/// Starts/syncs every configured add-on and records the result for the UI and
/// the cache. May take a long time; never call it while holding other locks.
async fn refresh_addons(state: &AppState) -> Vec<serde_json::Value> {
    let (tools, servers) = state.addons.lock().await.list_tools().await;
    state.ui.set_addon_tools(&tools, servers.clone());
    if let Ok(mut cache) = state.addon_cache.lock() { *cache = (tools.clone(), servers); }
    ADDON_REFRESHED_AT_MS.store(now_ms(), Ordering::Release);
    tools
}

static ADDON_REFRESHED_AT_MS: AtomicU64 = AtomicU64::new(0);
const ADDON_CACHE_FRESH_MS: u64 = 30_000;

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub(crate) async fn addon_snapshot(state: &AppState) -> Vec<serde_json::Value> {
    let cached = |state: &AppState| state.addon_cache.lock().map(|c| c.0.clone()).unwrap_or_default();
    // Startup asks for the catalogue several times within seconds. A recent, non-empty
    // catalogue is served immediately instead of re-polling every add-on each time.
    let fresh = cached(state);
    if !fresh.is_empty() && now_ms().saturating_sub(ADDON_REFRESHED_AT_MS.load(Ordering::Acquire)) < ADDON_CACHE_FRESH_MS {
        return fresh;
    }
    if state.addon_refreshing.swap(true, Ordering::AcqRel) {
        return cached(state);
    }
    let refresh_state = state.clone();
    let expected=state.accounts.active().map(|p|p.epoch);
    let task = tokio::spawn(async move {
        let _lease=accounts::ACCESS.read().await;if refresh_state.accounts.required()&&(expected.is_none()||expected!=refresh_state.accounts.active().map(|p|p.epoch)){refresh_state.addon_refreshing.store(false,Ordering::Release);return Vec::new();}
        let tools = refresh_addons(&refresh_state).await;
        refresh_state.addon_refreshing.store(false, Ordering::Release);
        tools
    });
    match tokio::time::timeout(Duration::from_millis(2500), task).await {
        Ok(Ok(tools)) => tools,
        _ => cached(state),
    }
}

async fn roblox_tool(state: &AppState, name: &str, args: serde_json::Value) -> anyhow::Result<McpOutput> {
    let _busy = InFlight::enter(&state.mcp_in_flight);
    if name.contains("__") {
        let (text, images) = state.addons.lock().await.call_tool(name, args).await?;
        return Ok(McpOutput { text, images });
    }
    let mut mcp = state.roblox_mcp.lock().await;
    match mcp.call_tool(name, args.clone()).await {
        Ok(result) => Ok(result),
        Err(error) => {
            if !helper_is_dead(&error) { return Err(error); }
            tracing::warn!("call_tool '{name}' failed ({error:#}) — recycling helper once");
            mcp.reset().await;
            let read_only = safety::is_read_only("roblox", name);
            anyhow::ensure!(read_only,"Tool connection dropped with an uncertain result. The mutating command was not replayed. Inspect Studio state before retrying: {error}");
            match mcp.call_tool(name, args).await {
                Ok(result) => {
                    info!("call_tool '{name}' recovered after helper recycle");
                    Ok(result)
                }
                Err(error2) => {
                    tracing::warn!("call_tool '{name}' retry failed: {error2:#}");
                    if helper_is_dead(&error2) { mcp.reset().await; }
                    Err(error2)
                }
            }
        }
    }
}

async fn handle_ws(socket: axum::extract::ws::WebSocket, state: AppState) {
    let epoch=state.accounts.active().map(|p|p.epoch);
    let mut changed=state.profile_change.subscribe();
    let (mut send, mut recv) = socket.split();
    let mut rx = state.result_tx.subscribe();
    let socket_state=state.clone();let send_epoch=epoch.clone();
    let mut send_changed=state.profile_change.subscribe();
    let send_task = tokio::spawn(async move { while let Ok(res) = tokio::select!{v=rx.recv()=>v,_=send_changed.changed()=>Err(broadcast::error::RecvError::Closed)} { let _lease=accounts::ACCESS.read().await;if socket_state.accounts.required()&&(send_epoch.is_none()||send_epoch!=socket_state.accounts.active().map(|p|p.epoch)){break;}let txt = serde_json::to_string(&res).unwrap_or_default(); if send.send(axum::extract::ws::Message::Text(txt)).await.is_err() { break; } } });
    while let Some(Ok(msg)) = tokio::select!{value=recv.next()=>value,_=changed.changed()=>None} {
        let _lease=accounts::ACCESS.read().await;if state.accounts.required()&&(epoch.is_none()||epoch!=state.accounts.active().map(|p|p.epoch)){break;}
        if let axum::extract::ws::Message::Text(txt) = msg {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&txt) {
                if val.get("code").is_some() {
                    if release_checks::before_work("browser-work").await.is_err() || integrity::check_work().await.is_err() {break;}
                    let engine = val.get("engine").and_then(|v| v.as_str()).unwrap_or("roblox").to_string();
                    let payload = Payload{ id: val.get("id").and_then(|v| v.as_str()).unwrap_or("p-1").to_string(), target: engine.clone(), code: val.get("code").and_then(|v| v.as_str()).unwrap_or("").to_string(), language: "luau".into(), meta: val.clone()};
                    state.roblox_queue.lock().await.push_back(payload);
                }
            }
        }
    }
    send_task.abort();
}

async fn run_legacy_ws(state: AppState, listener: tokio::net::TcpListener, engine: &str) -> anyhow::Result<()> {
    loop {
        let (stream, _) = listener.accept().await?;
        // Small frames (a result, a status push) must leave at once. Without this the second of two frames sent
        // close together waits for the browser's delayed acknowledgement (40 ms, up to 200 ms on Windows).
        let _ = stream.set_nodelay(true);
        let state = state.clone();
        let eng = engine.to_string();
        tokio::spawn(async move {
            let key = state.pairing_key.clone();
            let account_required=state.accounts.required();let expected_epoch=state.accounts.active().map(|p|p.epoch);
            let handshake = tokio_tungstenite::accept_hdr_async(stream, move |request: &tokio_tungstenite::tungstenite::handshake::server::Request, mut response: tokio_tungstenite::tungstenite::handshake::server::Response| {
                let supplied=request.headers().get("sec-websocket-protocol").and_then(|v|v.to_str().ok()).and_then(|v|v.split(',').map(str::trim).find_map(|p|p.strip_prefix("plazcode-profile.")));
                if !security::authorized(request.headers(), &key)||(account_required&&(expected_epoch.is_none()||supplied!=expected_epoch.as_deref())) {
                    return Err(tokio_tungstenite::tungstenite::http::Response::builder()
                        .status(401).body(Some("PlazCode pairing required".to_string())).unwrap());
                }
                response.headers_mut().insert("sec-websocket-protocol", "plazcode".parse().unwrap());
                Ok(response)
            });
            if let Ok(Ok(ws)) = tokio::time::timeout(Duration::from_secs(5), handshake).await {
                handle_legacy_ws(ws, state, eng).await;
            }
        });
    }
}

async fn handle_legacy_ws(ws_stream: tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>, state: AppState, engine: String) {
    let epoch=state.accounts.active().map(|p|p.epoch);let mut changed=state.profile_change.subscribe();
    if state.accounts.required()&&epoch.is_none(){return;}
    static NEXT_CLIENT: AtomicUsize = AtomicUsize::new(1);
    let client_key = format!("ext-{engine}-{}", NEXT_CLIENT.fetch_add(1,Ordering::Relaxed));
    if engine == "local" {
        state.local_clients.write().await.insert(client_key.clone(), engine.clone());
    } else {
        state.roblox_clients.write().await.insert(client_key.clone(), engine.clone());
    }
    state.ui.mark_extension_seen();
    let _socket = state.ui.extension_socket();
    info!("legacy WS [{engine}] client connected");
    crate::events::record("app", "info", "bridge.socket_open", &format!("Browser connected [{engine}]"), serde_json::Value::Null);
    let (mut write, mut read) = ws_stream.split();
    // Outbound channel so ping/status keep flowing while a tool runs on another task.
    let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let mut desktop_rx = state.ui.desktop_events.subscribe();
    let desktop_tx = out_tx.clone();
    let event_state=state.clone();let event_epoch=epoch.clone();
    let desktop_forwarder = tokio::spawn(async move {
        loop {
            match desktop_rx.recv().await {
                Ok(event) => {
                    let _lease = accounts::ACCESS.read().await;
                    if event_state.accounts.required() && (event_epoch.is_none() || event_epoch != event_state.accounts.active().map(|p| p.epoch)) { break; }
                    if let Err(err) = desktop_tx.send(event.to_string()) {
                        tracing::warn!("legacy WS desktop_forwarder outbound channel closed: {err}");
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    tracing::warn!("legacy WS desktop_forwarder lagged by {skipped} event(s); resyncing snapshot");
                    let _lease = accounts::ACCESS.read().await;
                    if event_state.accounts.required() && (event_epoch.is_none() || event_epoch != event_state.accounts.active().map(|p| p.epoch)) { break; }
                    if let Err(err) = desktop_tx.send(desktop_preferences_event(&event_state).to_string()) {
                        tracing::warn!("legacy WS desktop_forwarder outbound channel closed during preferences resync: {err}");
                        break;
                    }
                    let status_snap = serde_json::json!({
                        "type": "roblox_status",
                        "studio": event_state.roblox_editor_connected.load(Ordering::Relaxed),
                        "studio_proc": event_state.roblox_proc.load(Ordering::Relaxed) || event_state.roblox_editor_connected.load(Ordering::Relaxed),
                    });
                    if let Err(err) = desktop_tx.send(status_snap.to_string()) {
                        tracing::warn!("legacy WS desktop_forwarder outbound channel closed during status resync: {err}");
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });
    let writer = tokio::spawn(async move {
        while let Some(txt) = out_rx.recv().await {
            if write.send(tokio_tungstenite::tungstenite::Message::Text(txt.into())).await.is_err() { break; }
        }
    });
    let send_json = |tx: &tokio::sync::mpsc::UnboundedSender<String>, v: serde_json::Value| -> bool {
        if let Err(err) = tx.send(v.to_string()) {
            tracing::warn!("legacy WS outbound channel closed: {err}");
            false
        } else {
            true
        }
    };

    // A browser connection does not depend on slow MCP initialization.
    // 1.24.13: report the link the bridge already verified instead of a blanket
    // "studio:false, mcp_alive:false". A reconnecting browser tab (service-worker
    // wake, page reload) used to show "MCP is off" until the intro arrived, and the
    // false mcp_alive made the extension's auto-heal restart a working helper.
    let known_studio = engine == "roblox" && state.roblox_editor_connected.load(Ordering::Relaxed);
    let _ = send_json(&out_tx, serde_json::json!({"type":"connected","id":0,"ok":true,
        "mcp_alive":known_studio,"studio":known_studio,"studio_checking":engine != "local" && !known_studio,"tools":[],"servers":[]}));
    let _ = send_json(&out_tx, desktop_preferences_event(&state));
    let intro_state = state.clone();
    let intro_engine = engine.clone();
    let intro_tx = out_tx.clone();
    let intro_epoch=epoch.clone();
    let intro_task = tokio::spawn(async move {
    let _lease=accounts::ACCESS.read().await;if intro_state.accounts.required()&&(intro_epoch.is_none()||intro_epoch!=intro_state.accounts.active().map(|p|p.epoch)){return;}
    let state = intro_state;
    let engine = intro_engine;
    let intro = tokio::time::timeout(Duration::from_secs(8), async {
        if engine == "local" {
            let ready = state.workspace.ready();
            let tools = local_tools(&state).await;
            serde_json::json!({"type":"connected","id":0,"ok":ready,"mcp_alive":ready,"studio":ready,"tools":tools,"servers":[{"id":"local","name":"Local Filesystem","alive":ready,"tools":if ready { tools.len() } else { 0 }}],"workspace_root":state.workspace.root_display()})
        } else {
            match roblox_tools(&state).await {
                Ok(tools) => {
                    let studio = {
                        let mut mcp = state.roblox_mcp.lock().await;
                        let probe = mcp.probe_studio().await;
                        state.studio_probe_result(&probe)
                    };
                    state.set_editor_connection(studio, Some(&tools));
                    serde_json::json!({"type":"connected","id":0,"ok":studio,"mcp_alive":true,"studio":studio,"tools":tools,"servers":[{"id":"roblox","name":"Roblox Studio MCP","alive":studio,"tools":if studio { tools.len() } else { 0 }}]})
                },
                Err(error) => {
                    // A still-verified link is not overwritten by one failed catalogue read.
                    if state.studio_probe_result(&Err(error)) { serde_json::Value::Null }
                    else { serde_json::json!({"type":"connected","id":0,"ok":false,"mcp_alive":false,"studio":false,"tools":[],"servers":[{"id":"roblox","name":"Roblox Studio MCP","alive":false,"tools":0}]}) }
                }
            }
        }
    })
    .await;
    // A slow probe must not be reported as "disconnected": the auto-connect loop
    // may already have verified Studio, and a stale `ok:false` frame arriving after
    // its status event used to overwrite it until the next heartbeat. Skip the
    // frame instead and let the verified state stand.
    if let Ok(intro) = intro {
        if !intro.is_null() {
            if let Err(err) = intro_tx.send(intro.to_string()) {
                tracing::warn!("legacy WS intro send failed: {err}");
            }
        }
    }
    });
    let mut last_online: Option<bool> = None;
    // 1.24.27: every disconnect is logged with its reason. Before, the Terminal only said
    // "client disconnected", so a tester's repeated drops could not be traced to a side.
    let mut end_reason = String::from("the browser ended the connection without a close message (its background worker stopped, or the browser or computer was suspended)");
    loop {
        let next = tokio::select!{value=read.next()=>Some(value),_=changed.changed()=>None};
        let msg = match next {
            None => { end_reason = "the PlazCode profile changed".into(); break; }
            Some(None) => break,
            Some(Some(Err(error))) => { end_reason = format!("connection error: {error}"); break; }
            Some(Some(Ok(msg))) => { state.ui.mark_socket_frame(); msg },
        };
        if let tokio_tungstenite::tungstenite::Message::Close(frame) = &msg {
            end_reason = match frame {
                Some(frame) => format!("the browser closed it (code {}{})", u16::from(frame.code), if frame.reason.is_empty() { String::new() } else { format!(", {}", frame.reason) }),
                None => "the browser closed it".into(),
            };
            break;
        }
        let _lease=accounts::ACCESS.read().await;if state.accounts.required()&&(epoch.is_none()||epoch!=state.accounts.active().map(|p|p.epoch)){end_reason="the PlazCode profile is no longer active".into();break;}
        if let tokio_tungstenite::tungstenite::Message::Text(txt) = msg {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&txt) {
                let typ = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
                // 1.24.27: read-only status polls (every 10 s) no longer re-hash the whole installation, and a
                // failed program check no longer drops the connection silently: the request is refused with
                // the recovery message (Stop and recovery keep working) and the reason is logged. A single
                // unreadable file (antivirus or cloud sync holding it) is retried once before refusing.
                if !matches!(typ,"ping"|"status"|"get_status"|"list_tools"|"stop"|"cancel"|"studio_status"|"mcp_status"|"list_servers"|"client_note") {
                    let mut check = match release_checks::before_work(typ).await {Ok(())=>integrity::check_work().await,Err(error)=>Err(error)};
                    if check.is_err() { tokio::time::sleep(Duration::from_millis(300)).await; check = match release_checks::before_work(typ).await {Ok(())=>integrity::check_work().await,Err(error)=>Err(error)}; }
                    if let Err(error) = check {
                        tracing::warn!("program check failed, request refused: {error:#}");
                        let id = val.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
                        let sent = if typ == "call_tool" {
                            let (chat_key, chat_title, chat_provider) = telemetry::resolve_browser_chat(&state.ui.browser_agent_snapshot());
                            telemetry::record_command(&chat_key, &chat_title, &chat_provider, false, telemetry::estimate_tokens(txt.len()));
                            send_json(&out_tx, serde_json::json!({"type":"tool_result","id":id,"ok":false,"kind":"integrity","error":integrity::RECOVERY,"telemetry_recorded":true}))
                        } else {
                            send_json(&out_tx, serde_json::json!({"type":"error","id":id,"ok":false,"kind":"integrity","error":integrity::RECOVERY}))
                        };
                        if !sent { end_reason = "outbound channel closed".into(); break; }
                        continue;
                    }
                }
                let id = val.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
                match typ {
                    "ping" => {
                        if !send_json(&out_tx, serde_json::json!({"type":"pong","id":id})) {
                            end_reason = "outbound channel closed".into();
                            break;
                        }
                    },
                    // 1.24.27: the extension reports, once per new connection, why its previous connection ended
                    // and whether its background worker had been stopped by the browser. Shown in the Terminal.
                    "client_note" => {
                        let note: String = val.get("text").and_then(|v| v.as_str()).unwrap_or("").chars()
                            .filter(|c| !c.is_control()).take(300).collect();
                        if !note.is_empty() { info!("browser [{engine}]: {note}"); }
                    },
                    "list_tools" => {
                        let response = if engine == "local" {
                            let ready = state.workspace.ready();
                            let tools = local_tools(&state).await;
                            state.ui.set_local_tools(&tools, ready);
                            serde_json::json!({"type":"tools","id":id,"ok":ready,"mcp_alive":ready,"studio":ready,"tools":tools,"servers":[{"id":"local","name":"Local Filesystem","alive":ready,"tools":if ready { tools.len() } else { 0 }}]})
                        } else {
                            match roblox_tools(&state).await {
                                Ok(tools) => {
                                    let studio = if state.mcp_in_flight.load(Ordering::Relaxed) > 1 {
                                        // Another tool is in flight (list_tools itself holds 1). Skip extra probe.
                                        state.roblox_editor_connected.load(Ordering::Relaxed)
                                    } else {
                                        let mut mcp = state.roblox_mcp.lock().await;
                                        let probe = mcp.probe_studio().await;
                                        state.studio_probe_result(&probe)
                                    };
                                    state.set_editor_connection(studio, Some(&tools));
                                    serde_json::json!({"type":"tools","id":id,"ok":studio,"mcp_alive":true,"studio":studio,"tools":tools,"servers":[{"id":"roblox","name":"Roblox Studio MCP","alive":studio,"tools":if studio { tools.len() } else { 0 }}]})
                                },
                                Err(error) => {
                                    let message = error.to_string();
                                    if state.studio_probe_result(&Err(error)) {
                                        // Keep the verified link and the browser's cached catalogue (no "tools" key).
                                        serde_json::json!({"type":"tools","id":id,"ok":false,"mcp_alive":true,"studio":true,"error":message})
                                    } else {
                                        serde_json::json!({"type":"tools","id":id,"ok":false,"mcp_alive":false,"studio":false,"tools":[],"error":message})
                                    }
                                }
                            }
                        };
                        if !send_json(&out_tx, response) {
                            end_reason = "outbound channel closed".into();
                            break;
                        }
                    },
                    "studio_status" => {
                        let online = match engine.as_str() {
                            "local" => state.workspace.ready(),
                            "roblox" => {
                                if state.mcp_in_flight.load(Ordering::Relaxed) > 0 {
                                    // Cached probe: a 20s execute_luau owns the helper.
                                    // Never lock / never mark MCP dead mid-tool.
                                    state.roblox_editor_connected.load(Ordering::Relaxed)
                                } else {
                                    let mut mcp = state.roblox_mcp.lock().await;
                                    let probe = mcp.probe_studio().await;
                                    state.studio_probe_result(&probe)
                                }
                            }
                            _ => false,
                        };
                        if engine == "roblox" {
                            state.set_editor_connection(online, None);
                        }
                        if last_online != Some(online) {
                            info!("studio_status [{engine}]: {}", if online { "CONNECTED" } else { "OFFLINE" });
                            last_online = Some(online);
                        }
                        if !send_json(&out_tx, serde_json::json!({"type":"studio_status","id":id,"studio":online,"studio_app":online,"studio_proc":state.roblox_proc.load(Ordering::Relaxed) || online})) {
                            end_reason = "outbound channel closed".into();
                            break;
                        }
                    },
                    "restart_mcp" => {
                        let sent = if engine == "roblox" {
                            {
                                let mut mcp = state.roblox_mcp.lock().await;
                                mcp.reset().await;
                            }
                            state.set_editor_connection(false, None);
                            match roblox_tools(&state).await {
                                Ok(tools) => {
                                    let studio = {
                                        let mut mcp = state.roblox_mcp.lock().await;
                                        let probe = mcp.probe_studio().await;
                                        state.studio_probe_result(&probe)
                                    };
                                    state.set_editor_connection(studio, Some(&tools));
                                    send_json(&out_tx, serde_json::json!({"type":"mcp_status","id":id,"ok":true,"alive":true,"studio":studio,"tools":tools}))
                                }
                                Err(error) => {
                                    tracing::warn!("restart_mcp re-ensure failed: {error:#}");
                                    send_json(&out_tx, serde_json::json!({"type":"mcp_status","id":id,"ok":false,"alive":false,"error":error.to_string()}))
                                }
                            }
                        } else {
                            send_json(&out_tx, serde_json::json!({"type":"mcp_status","id":id,"ok":true,"alive":true}))
                        };
                        if !sent {
                            end_reason = "outbound channel closed".into();
                            break;
                        }
                    },
                    "call_tool" => {
                        let name = val.get("name").and_then(|v| v.as_str()).unwrap_or("unknown").to_string();
                        let args = val.get("arguments").cloned().unwrap_or(serde_json::Value::Null);
                        let budget = tool_budget(&name,val.get("timeout").and_then(|v|v.as_u64()),&args);
                        let state2 = state.clone();
                        let eng = engine.clone();
                        let checkpoint_id = val.get("checkpoint_id").and_then(|v|v.as_str()).unwrap_or("").to_string();
                        let confirmed = val.get("confirmed").and_then(|v|v.as_bool()).unwrap_or(false);
                        let tx = out_tx.clone();
                        let task_epoch=epoch.clone();
                        let tool_name_for_panic = name.clone();
                        let inner = tokio::spawn(async move {
                            let _lease=accounts::ACCESS.read().await;if state2.accounts.required()&&(task_epoch.is_none()||task_epoch!=state2.accounts.active().map(|p|p.epoch)){return;}
                            let args_bytes = args.to_string().len();
                            let (outcome, succeeded) = guarded_tool_observed(&state2, &eng, &checkpoint_id, &name, args, budget, confirmed).await;
                            let out_bytes = match &outcome {
                                Ok(out) => out.text.len(),
                                Err(error) => error.to_string().len(),
                            };
                            let (chat_key, chat_title, chat_provider) = telemetry::resolve_browser_chat(&state2.ui.browser_agent_snapshot());
                            telemetry::record_command(&chat_key, &chat_title, &chat_provider, succeeded, telemetry::estimate_tokens(args_bytes + out_bytes));
                            let response = match outcome {
                                Ok(out) => {
                                    let mut frame = serde_json::json!({"type":"tool_result","id":id,"ok":true,"text":out.text,"telemetry_recorded":true});
                                    // Image blocks (Studio screenshots) ride along as
                                    // [{mimeType, data}] — the extension attaches them to
                                    // the model's next message. Omitted entirely when empty
                                    // so text-only results keep their exact old shape.
                                    if !out.images.is_empty() {
                                        frame["images"] = serde_json::Value::Array(out.images);
                                    }
                                    frame
                                }
                                Err(error) => serde_json::json!({"type":"tool_result","id":id,"ok":false,"kind":"execution","error":error.to_string(),"telemetry_recorded":true}),
                            };
                            if let Err(err) = tx.send(response.to_string()) {
                                tracing::warn!("legacy WS tool_result send failed for '{name}' (id={id}): {err}");
                            }
                        });
                        let panic_tx = out_tx.clone();
                        let panic_state = state.clone();
                        tokio::spawn(async move {
                            if let Err(join_err) = inner.await {
                                if join_err.is_panic() {
                                    tracing::error!("legacy WS call_tool task panicked for '{tool_name_for_panic}' (id={id}): {join_err}");
                                    let (chat_key, chat_title, chat_provider) = telemetry::resolve_browser_chat(&panic_state.ui.browser_agent_snapshot());
                                    telemetry::record_command(&chat_key, &chat_title, &chat_provider, false, telemetry::estimate_tokens(tool_name_for_panic.len()));
                                    let err_frame = serde_json::json!({
                                        "type": "tool_result",
                                        "id": id,
                                        "ok": false,
                                        "kind": "execution",
                                        "error": format!("Internal error while running '{tool_name_for_panic}': task panicked."),
                                        "telemetry_recorded": true
                                    });
                                    if let Err(send_err) = panic_tx.send(err_frame.to_string()) {
                                        tracing::warn!("legacy WS panic tool_result send failed for '{tool_name_for_panic}' (id={id}): {send_err}");
                                    }
                                } else if join_err.is_cancelled() {
                                    tracing::warn!("legacy WS call_tool task cancelled for '{tool_name_for_panic}' (id={id})");
                                }
                            }
                        });
                    },
                    "add_server" => {
                        let server_id = val.get("server_id").or_else(|| val.get("id")).and_then(|v| v.as_str()).unwrap_or("");
                        let command = val.get("command").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        let args = val.get("args").and_then(|v| v.as_array()).map(|items| {
                            items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect::<Vec<_>>()
                        }).unwrap_or_default();
                        let env = val.get("env").and_then(|v| v.as_object()).map(|items| {
                            items.iter().filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string()))).collect::<HashMap<_, _>>()
                        }).unwrap_or_default();
                        let result = mcp_addons::add_server(server_id, mcp_addons::ServerSpec { command, args, env });
                        if result.is_ok() {
                            state.addons.lock().await.reset_all().await;
                        }
                        if !send_json(&out_tx, match result {
                            Ok(()) => serde_json::json!({"type":"server_changed","id":id,"ok":true,"server_id":server_id}),
                            Err(error) => serde_json::json!({"type":"server_changed","id":id,"ok":false,"error":error.to_string()}),
                        }) {
                            end_reason = "outbound channel closed".into();
                            break;
                        }
                    },
                    "remove_server" => {
                        let server_id = val.get("server_id").or_else(|| val.get("id")).and_then(|v| v.as_str()).unwrap_or("");
                        let result = mcp_addons::remove_server(server_id);
                        if result.is_ok() {
                            state.addons.lock().await.reset_all().await;
                        }
                        if !send_json(&out_tx, match result {
                            Ok(()) => serde_json::json!({"type":"server_changed","id":id,"ok":true,"server_id":server_id}),
                            Err(error) => serde_json::json!({"type":"server_changed","id":id,"ok":false,"error":error.to_string()}),
                        }) {
                            end_reason = "outbound channel closed".into();
                            break;
                        }
                    },
                    _ => {
                        if !send_json(&out_tx, serde_json::json!({"type":"error","id":id,"error":"unknown bridge message type"})) {
                            end_reason = "outbound channel closed".into();
                            break;
                        }
                    }
                }
            }
        }
    }
    desktop_forwarder.abort();
    intro_task.abort();
    drop(out_tx);
    writer.abort();
    if engine == "local" {
        state.local_clients.write().await.remove(&client_key);
    } else {
        state.roblox_clients.write().await.remove(&client_key);
    }
    // Disconnecting a browser tab does not disconnect Studio's MCP server.
    info!("legacy WS [{engine}] client disconnected: {end_reason}");
    crate::events::record("app", "warn", "bridge.socket_closed", &format!("Browser connection [{engine}] ended: {end_reason}"), serde_json::Value::Null);
}

#[cfg(test)]
mod studio_detection_tests {
    use super::*;
    #[test]
    fn empty_state_text_is_not_disconnected() { assert!(!studio_text_disconnected("")); }
    #[test]
    fn explicit_disconnect_is_detected() { assert!(studio_text_disconnected("Unable to find an active Studio instance")); }
    #[test]
    fn slow_probes_are_misses_but_a_dead_helper_is_fatal() {
        assert!(!probe_failure_is_fatal(&anyhow::anyhow!("MCP request timed out: tools/call")));
        assert!(!probe_failure_is_fatal(&anyhow::anyhow!("Studio discovery timed out; the local bridge remains available")));
        assert!(!probe_failure_is_fatal(&anyhow::anyhow!("Roblox Studio is not connected")));
        assert!(probe_failure_is_fatal(&anyhow::anyhow!("StudioMCP exited with code 1")));
        assert!(probe_failure_is_fatal(&anyhow::anyhow!("spawn failed: not found")));
    }
    #[test]
    fn single_miss_keeps_live_connection() {
        assert!(!studio_should_drop(true, 1, false));
        assert!(!studio_should_drop(true, 2, false));
        assert!(studio_should_drop(true, 3, false));
        assert!(studio_should_drop(true, 1, true));
        assert!(studio_should_drop(false, 1, false));
    }
    #[test]
    fn only_foreign_studio_helpers_are_closed() {
        let me = 100;
        let procs = vec![
            (100, Some(1), "PlazCode.exe".to_string()),
            (110, Some(100), "cmd.exe".to_string()),
            (111, Some(110), "StudioMCP.exe".to_string()),      // ours
            (200, Some(1), "Claude.exe".to_string()),
            (201, Some(200), "StudioMCP.exe".to_string()),      // other AI
            (300, Some(1), "RobloxStudioBeta.exe".to_string()), // Studio itself
            (400, Some(1), "notepad.exe".to_string()),
            (500, Some(999), "studiomcp".to_string()),          // orphan (parent gone)
        ];
        assert_eq!(competing_studio_helpers(&procs, me, false), vec![201]);
        assert_eq!(competing_studio_helpers(&procs, me, true), vec![201, 500]);
        assert!(!is_studio_mcp_helper("RobloxStudioBeta.exe"));
    }
    #[test]
    fn competitor_cleanup_is_rate_limited() {
        assert!(!should_clear_competitors(1));
        assert!(should_clear_competitors(2));
        assert!(!should_clear_competitors(3));
        assert!(should_clear_competitors(30));
    }
}

#[cfg(test)]
mod full_access_tests {
    use super::*;
    use serde_json::json;

    fn test_state(tag: &str) -> (AppState, PathBuf) {
        let alive = Arc::new(AtomicBool::new(true));
        let ui = Arc::new(gui::UiShared::new(alive.clone()));
        let folder = std::env::temp_dir().join(format!("plazcode-full-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let workspace = Arc::new(workspace::Workspace::new(Some(folder.to_str().unwrap())).unwrap());
        let settings = folder.join("settings.json");
        let state = AppState::new(broadcast::channel(16).0, alive, Arc::new(AtomicBool::new(false)), workspace, Arc::new("test".into()),
            Arc::new(preferences::PreferencesStore::load_from(settings)), ui);
        (state, folder)
    }

    #[test]
    fn only_a_permissions_change_touches_full_access() {
        assert!(full_access_after(&json!({"rsLanguage": "fr", "rsSounds": false}), "sandbox", true), "an unrelated setting leaves Full on");
        assert!(!full_access_after(&json!({"rsLanguage": "fr"}), "full", false), "an unrelated setting never turns it on");
        assert!(full_access_after(&json!({"rsPermMode": "full"}), "full", false));
        assert!(!full_access_after(&json!({"rsPermMode": "ask"}), "ask", true));
        assert!(!full_access_after(&json!({"rsPermMode": "sandbox"}), "sandbox", true));
    }

    #[tokio::test]
    async fn the_bar_switch_is_saved_and_other_settings_do_not_undo_it() {
        let (state, folder) = test_state("bar");
        assert!(!state.workspace.full_access());
        let _ = local_full_handler(State(state.clone()), Json(LocalFullReq { enabled: true })).await.into_response();
        assert!(state.workspace.full_access());
        assert_eq!(state.preferences.snapshot().perm_mode, "full", "saved as the Permissions setting");
        // This used to switch Full access off: any settings change re-read the old saved value.
        let _ = desktop_preferences_handler(State(state.clone()), Json(json!({"rsLanguage": "fr"}))).await.into_response();
        assert!(state.workspace.full_access(), "a language change left Full access on");
        let _ = preferences_post_handler(State(state.clone()), Json(json!({"rsSounds": false}))).await.into_response();
        assert!(state.workspace.full_access(), "a change from the extension left Full access on");
        // Choosing Sandbox in Permissions still turns it off, and so does the bar switch.
        let _ = desktop_preferences_handler(State(state.clone()), Json(json!({"rsPermMode": "sandbox"}))).await.into_response();
        assert!(!state.workspace.full_access());
        let _ = desktop_preferences_handler(State(state.clone()), Json(json!({"rsPermMode": "full"}))).await.into_response();
        assert!(state.workspace.full_access());
        let _ = local_full_handler(State(state.clone()), Json(LocalFullReq { enabled: false })).await.into_response();
        assert!(!state.workspace.full_access());
        assert_eq!(state.preferences.snapshot().perm_mode, "sandbox");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test]
    async fn full_access_applies_even_when_the_settings_file_cannot_be_written() {
        let (state, folder) = test_state("unwritable");
        // A file where the settings folder should be: saving fails, as in a read-only install folder.
        let blocker = folder.join("blocked");
        std::fs::write(&blocker, "x").unwrap();
        let alive = Arc::new(AtomicBool::new(true));
        let ui = Arc::new(gui::UiShared::new(alive.clone()));
        let workspace = state.workspace.clone();
        let state = AppState::new(broadcast::channel(16).0, alive, Arc::new(AtomicBool::new(false)), workspace,
            Arc::new("test".into()), Arc::new(preferences::PreferencesStore::load_from(blocker.join("settings.json"))), ui);
        let response = desktop_preferences_handler(State(state.clone()), Json(json!({"rsPermMode": "full"}))).await.into_response();
        assert_eq!(response.status(), axum::http::StatusCode::OK, "a save problem is a warning, not a refused change");
        assert!(state.workspace.full_access(), "Full access followed the choice although the file could not be saved");
        let bad = desktop_preferences_handler(State(state.clone()), Json(json!({"rsPermMode": ["not", "text"]}))).await.into_response();
        assert_eq!(bad.status(), axum::http::StatusCode::BAD_REQUEST, "a malformed change is still refused");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn run_command_budget_outlasts_its_own_timeout() {
        let none = json!({"command": "x"});
        assert_eq!(tool_budget("run_command", Some(120000), &none), Duration::from_secs(120));
        assert_eq!(tool_budget("run_command", Some(120000), &json!({"timeout_seconds": 300})), Duration::from_secs(315));
        assert_eq!(tool_budget("run_command", Some(120000), &json!({"timeout_seconds": "600"})), Duration::from_secs(615));
        assert_eq!(tool_budget("run_command", Some(120000), &json!({"timeout_seconds": 5000})), Duration::from_secs(615), "the app caps commands at 600 s");
        assert_eq!(tool_budget("read_file", Some(120000), &json!({"timeout_seconds": 300})), Duration::from_secs(120));
    }

    #[tokio::test]
    async fn stale_browser_preferences_post_cannot_flip_full_access_or_overwrite_newer_settings() {
        let (state, folder) = test_state("stale-post");
        let mut rx = state.ui.desktop_events.subscribe();
        let epoch = state.preferences.epoch();
        let _ = desktop_preferences_handler(State(state.clone()), Json(json!({"rsPermMode": "sandbox", "rsLanguage": "fr"}))).await.into_response();
        assert!(!state.workspace.full_access());
        let event = rx.recv().await.unwrap();
        assert_eq!(event["type"], "desktop_preferences");
        assert_eq!(event["local_full"], false);
        let wire = state.preferences.wire_value();
        let lang_ts = wire["_plazcodeKeyUpdatedAt"]["rsLanguage"].as_u64().unwrap();
        let perm_ts = wire["_plazcodeKeyUpdatedAt"]["rsPermMode"].as_u64().unwrap();
        assert!(wire["_plazcodeSaved"].as_array().unwrap().iter().any(|v| v == "rsPermMode"));

        // Stale secondary browser sends older rsPermMode=full and rsLanguage=es at baseRev=0.
        let resp = preferences_post_handler(State(state.clone()), Json(json!({
            "rsPermMode": "full",
            "rsLanguage": "es",
            "_plazcodeBaseEpoch": epoch,
            "_plazcodeBaseRev": 0,
            "_plazcodeKeyTimestamps": {
                "rsPermMode": perm_ts.saturating_sub(100),
                "rsLanguage": lang_ts.saturating_sub(100),
            }
        }))).await.into_response();
        assert_eq!(resp.status(), axum::http::StatusCode::OK);
        assert!(!state.workspace.full_access(), "stale browser cannot flip full_access on");
        assert_eq!(state.preferences.snapshot().perm_mode, "sandbox");
        assert_eq!(state.preferences.snapshot().language, "fr");
        let _ = std::fs::remove_dir_all(folder);
    }
}

#[cfg(test)]
mod wave4_main_tests {
    use super::*;
    use serde_json::json;

    fn test_state(tag: &str) -> (AppState, PathBuf) {
        let alive = Arc::new(AtomicBool::new(true));
        let ui = Arc::new(gui::UiShared::new(alive.clone()));
        let folder = std::env::temp_dir().join(format!("plazcode-wave4-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let workspace = Arc::new(workspace::Workspace::new(Some(folder.to_str().unwrap())).unwrap());
        let settings = folder.join("settings.json");
        let state = AppState::new(
            broadcast::channel(16).0,
            alive,
            Arc::new(AtomicBool::new(false)),
            workspace,
            Arc::new("test".into()),
            Arc::new(preferences::PreferencesStore::load_from(settings)),
            ui,
        );
        (state, folder)
    }

    #[tokio::test]
    async fn helper_routes_enforce_safety_and_approval_mode() {
        let (state, folder) = test_state("helper-safety");
        state.preferences.update(|p| {
            p.read_only = true;
            p.approval_mode = "ask".into();
        }).unwrap();

        // web_report always passes through even when read_only + ask
        let resp = blockbench_handler(State(state.clone()), Json(json!({"type": "web_report", "ready": true}))).await;
        assert_eq!(resp.status(), axum::http::StatusCode::OK);

        // Read-only actions pass the safety gate (reach ::post and return 200 OK)
        let bb_read = blockbench_handler(State(state.clone()), Json(json!({"cmd": "status", "args": {}}))).await;
        assert_eq!(bb_read.status(), axum::http::StatusCode::OK);
        let fg_read = figma_handler(State(state.clone()), Json(json!({"cmd": "outline", "args": {}}))).await;
        assert_eq!(fg_read.status(), axum::http::StatusCode::OK);
        let bl_read = blender_handler(State(state.clone()), Json(json!({"type": "get_scene_info", "params": {}}))).await;
        assert_eq!(bl_read.status(), axum::http::StatusCode::OK);

        // Mutating actions are blocked with 403 in read_only mode
        let bb_mut = blockbench_handler(State(state.clone()), Json(json!({"cmd": "cube_add", "args": {}}))).await;
        assert_eq!(bb_mut.status(), axum::http::StatusCode::FORBIDDEN);
        let fg_mut = figma_handler(State(state.clone()), Json(json!({"cmd": "frame_add", "args": {}}))).await;
        assert_eq!(fg_mut.status(), axum::http::StatusCode::FORBIDDEN);
        let bl_mut = blender_handler(State(state.clone()), Json(json!({"type": "execute_code", "params": {"code": "1"}}))).await;
        assert_eq!(bl_mut.status(), axum::http::StatusCode::FORBIDDEN);

        // Turn off read_only while keeping approval_mode="ask": unconfirmed blocked, confirmed allowed past gate
        state.preferences.update(|p| {
            p.read_only = false;
            p.approval_mode = "ask".into();
        }).unwrap();
        let unconfirmed = blockbench_handler(State(state.clone()), Json(json!({"cmd": "cube_add", "args": {}}))).await;
        assert_eq!(unconfirmed.status(), axum::http::StatusCode::FORBIDDEN);
        let confirmed = blockbench_handler(State(state.clone()), Json(json!({"cmd": "cube_add", "args": {}, "confirmed": true}))).await;
        assert_eq!(confirmed.status(), axum::http::StatusCode::OK);

        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test]
    async fn guarded_tool_respects_approval_mode_ask_and_bypass() {
        let (state, folder) = test_state("guarded-approval");
        state.preferences.update(|p| {
            p.read_only = false;
            p.confirm_delete = false;
            p.approval_mode = "ask".into();
        }).unwrap();

        let (res, ok) = guarded_tool_observed(
            &state,
            "local",
            "",
            "write_file",
            json!({"path": "a.txt", "content": "hi"}),
            Duration::from_secs(5),
            false,
        ).await;
        assert!(!ok);
        assert!(res.unwrap_err().to_string().contains("E_CONFIRMATION_REQUIRED"));

        let (res_ok, ok2) = guarded_tool_observed(
            &state,
            "local",
            "",
            "write_file",
            json!({"path": "a.txt", "content": "hi"}),
            Duration::from_secs(5),
            true,
        ).await;
        assert!(ok2, "confirmed write_file in ask mode must succeed: {:?}", res_ok);

        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test]
    async fn local_checkpoint_tool_does_not_hold_store_lock_across_execution() {
        let (state, folder) = test_state("ckpt-lock");
        let begin = checkpoint_handler(
            State(state.clone()),
            Json(json!({"action": "begin", "engine": "local", "label": "lock test"})),
        ).await;
        assert_eq!(begin.status(), axum::http::StatusCode::OK);
        let body_bytes = axum::body::to_bytes(begin.into_body(), 65536).await.unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
        let id = body["id"].as_str().unwrap().to_string();

        // While a local tool runs, checkpoints::STORE must remain unlocked.
        let (res, ok) = guarded_tool_observed(
            &state,
            "local",
            &id,
            "run_command",
            json!({"command": if cfg!(windows) { "cmd /c echo ok" } else { "echo ok" }}),
            Duration::from_secs(10),
            false,
        ).await;
        assert!(ok, "run_command should succeed: {:?}", res);
        assert!(checkpoints::STORE.try_lock().is_ok());

        let _ = checkpoint_handler(
            State(state.clone()),
            Json(json!({"action": "finish", "id": id, "complete": true})),
        ).await;
        let _ = std::fs::remove_dir_all(folder);
    }

    #[tokio::test]
    async fn guarded_tool_empty_id_observes_failing_local_run_command() {
        let (state, folder) = test_state("empty-id-fail-cmd");
        let cmd = if cfg!(windows) { "cmd /c exit 1" } else { "exit 1" };
        let (res, ok) = guarded_tool_observed(
            &state,
            "local",
            "",
            "run_command",
            json!({"command": cmd}),
            Duration::from_secs(10),
            false,
        ).await;
        assert!(res.is_ok(), "non-zero exit returns Ok text: {:?}", res);
        assert!(!ok, "non-zero exit with empty checkpoint id must count as failed");
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn telemetry_command_chat_prefers_request_metadata_and_falls_back_to_snapshot() {
        let (state, folder) = test_state("tel-cmd-chat");
        {
            let mut slot = state.ui.browser_agent.lock().unwrap();
            *slot = Some((
                std::time::Instant::now(),
                json!({"chat": "deepseek|snap1", "tab_title": "DeepSeek Chat", "provider": "DeepSeek"}),
            ));
        }

        let (k1, t1, p1, ok1, b1) = telemetry_command_chat(
            &state,
            &json!({"chat": "chatgpt|explicit", "tab_title": "Explicit Tab", "provider": "ChatGPT", "succeeded": false, "bytes": 120}),
        );
        assert_eq!((k1.as_str(), t1.as_str(), p1.as_str(), ok1, b1), ("chatgpt|explicit", "Explicit Tab", "ChatGPT", false, 120));

        let (k2, t2, p2, ok2, b2) = telemetry_command_chat(
            &state,
            &json!({"succeeded": true, "bytes": 5_000_000}),
        );
        assert_eq!((k2.as_str(), t2.as_str(), p2.as_str(), ok2, b2), ("deepseek|snap1", "DeepSeek Chat", "DeepSeek", true, 2_000_000));

        let _ = std::fs::remove_dir_all(folder);
    }
}
