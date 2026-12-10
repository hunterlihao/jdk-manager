use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SwitchMode {
    /// JAVA_HOME 指向 junction，切换只改链接目标
    #[default]
    Junction,
    /// JAVA_HOME 直接指向真实 JDK 目录
    Direct,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub mode: SwitchMode,
    pub current_id: Option<String>,
    /// 需要管理员权限才能完成的切换目标，提权重启后自动重试
    pub pending_id: Option<String>,
    pub junction_path: String,
    pub scan_dirs: Vec<String>,
    pub ignored_paths: Vec<String>,
    pub auto_launch: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: SwitchMode::Junction,
            current_id: None,
            pending_id: None,
            junction_path: default_junction_path(),
            scan_dirs: Vec::new(),
            ignored_paths: Vec::new(),
            auto_launch: false,
        }
    }
}

fn default_junction_path() -> String {
    let base = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("C:\\"));
    base.join("JdkManager").join("current").to_string_lossy().to_string()
}

const PORTABLE_CONFIG_NAME: &str = "jdk-manager.config.json";

fn dir_writable(dir: &Path) -> bool {
    let probe = dir.join(".jdk-manager-write-test");
    match fs::write(&probe, b"") {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// 便携版：配置与 exe 同目录（目录不可写时返回 None）
fn portable_config_file() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    if !dir_writable(dir) {
        return None;
    }
    Some(dir.join(PORTABLE_CONFIG_NAME))
}

/// 旧版 / 回退位置：%APPDATA%\jdk-manager\config.json
fn legacy_config_file() -> Option<PathBuf> {
    std::env::var("APPDATA")
        .ok()
        .map(|base| PathBuf::from(base).join("jdk-manager").join("config.json"))
}

fn config_file() -> PathBuf {
    portable_config_file()
        .or_else(legacy_config_file)
        .unwrap_or_else(|| PathBuf::from(PORTABLE_CONFIG_NAME))
}

pub fn load() -> Config {
    if let Some(path) = portable_config_file() {
        if let Ok(text) = fs::read_to_string(&path) {
            return serde_json::from_str(&text).unwrap_or_default();
        }
        // 首次运行：把旧的 %APPDATA% 配置迁移到便携目录
        if let Some(legacy) = legacy_config_file() {
            if let Ok(text) = fs::read_to_string(&legacy) {
                if let Ok(config) = serde_json::from_str::<Config>(&text) {
                    let _ = save(&config);
                    return config;
                }
            }
        }
        return Config::default();
    }

    match legacy_config_file() {
        Some(path) => match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
            Err(_) => Config::default(),
        },
        None => Config::default(),
    }
}

pub fn save(config: &Config) -> Result<(), String> {
    let path = config_file();
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            fs::create_dir_all(dir).map_err(|e| format!("创建配置目录失败：{e}"))?;
        }
    }
    let text = serde_json::to_string_pretty(config).map_err(|e| format!("序列化配置失败：{e}"))?;
    fs::write(&path, text).map_err(|e| format!("写入配置失败：{e}"))
}
