use crate::config::{Config, SwitchMode};
use serde::Serialize;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE};
use winreg::{RegKey, RegValue};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const USER_ENV_KEY: &str = "Environment";
const MACHINE_ENV_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchReport {
    pub mode: SwitchMode,
    pub message: String,
    pub warning: Option<String>,
    /// 系统级 PATH 中仍有 Java，且当前没有管理员权限
    pub need_admin: bool,
    pub elevated: bool,
}

/// 当前生效的 JDK 目录
/// 优先级：Junction 链接目标 -> 生效的 JAVA_HOME -> PATH 中第一个 java.exe 所在 JDK
pub fn current_target(cfg: &Config) -> Option<PathBuf> {
    if cfg.mode == SwitchMode::Junction {
        let link = PathBuf::from(&cfg.junction_path);
        if let Ok(target) = std::fs::read_link(&link) {
            return Some(normalize(&target));
        }
    }
    if let Some(home) = effective_java_home() {
        return Some(normalize(Path::new(&home)));
    }
    first_java_in(&combined_path_entries(), None).and_then(|bin| bin.parent().map(normalize))
}

/// 生效中的 JAVA_HOME：用户级注册表优先，其次进程环境变量（已展开）
pub fn effective_java_home() -> Option<String> {
    read_user_env("JAVA_HOME")
        .map(|v| expand_env(&v))
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            std::env::var("JAVA_HOME")
                .ok()
                .map(|v| expand_env(&v))
                .filter(|v| !v.trim().is_empty())
        })
}

pub fn same_path(a: &Path, b: &str) -> bool {
    normalize(a) == normalize(Path::new(b))
}

/// 是否具备写系统环境变量的权限（HKCU 外的 HKLM Environment 可写即视为提权）
pub fn is_elevated() -> bool {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(MACHINE_ENV_KEY, KEY_READ | KEY_WRITE)
        .is_ok()
}

pub fn switch_to(cfg: &Config, jdk: &Path) -> Result<SwitchReport, String> {
    if !jdk.join("bin").join("java.exe").exists() {
        return Err(format!("目标 JDK 不存在或已被删除：{}", jdk.display()));
    }

    let elevated = is_elevated();
    let mut warnings: Vec<String> = Vec::new();

    let entry = match cfg.mode {
        SwitchMode::Junction => {
            let link = PathBuf::from(&cfg.junction_path);
            create_junction(&link, jdk)?;
            write_user_env("JAVA_HOME", &link.to_string_lossy(), false)?;
            "%JAVA_HOME%\\bin".to_string()
        }
        SwitchMode::Direct => {
            write_user_env("JAVA_HOME", &jdk.to_string_lossy(), false)?;
            jdk.join("bin").to_string_lossy().to_string()
        }
    };

    // 目标 JAVA_HOME：Junction 模式是链接路径，直连模式是真实路径
    // 注意不能用进程环境变量里的 JAVA_HOME（它是启动时的旧值）
    let java_home_path = match cfg.mode {
        SwitchMode::Junction => PathBuf::from(&cfg.junction_path),
        SwitchMode::Direct => jdk.to_path_buf(),
    };
    let target_bin = java_home_path.join("bin");

    // 用户级 PATH：清掉其它 JDK 的 bin，并把目标放到最前
    let mut user_entries = user_path_entries();
    strip_java_bins(&mut user_entries, &target_bin, &java_home_path);
    user_entries.retain(|e| !e.eq_ignore_ascii_case(&entry));
    user_entries.insert(0, entry.clone());
    write_user_env("PATH", &user_entries.join(";"), true)?;

    // 系统级 PATH 优先级高于用户级，必须一起清理，否则 java 仍然先命中旧版本
    let mut need_admin = false;
    match machine_env_key() {
        Ok(key) => {
            if let Some(machine_path) = read_env_from(&key, "Path") {
                let mut entries = split_entries(&machine_path);
                let removed = strip_java_bins(&mut entries, &target_bin, &java_home_path);
                if removed > 0 {
                    write_env_to(&key, "Path", &entries.join(";"), true)?;
                }
            }
        }
        Err(_) => {
            let remaining = machine_java_bins();
            if !remaining.is_empty() {
                need_admin = true;
                warnings.push(format!(
                    "系统级 PATH 中仍有 Java：{}，需要管理员权限才能移除",
                    remaining
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join("、")
                ));
            }
        }
    }

    broadcast_env_change();

    // 用「系统 + 用户」合并后的 PATH 校验最终生效顺序
    if let Some(dir) = first_java_in(&combined_path_entries(), Some(&java_home_path))
        .filter(|d| normalize(d) != normalize(&target_bin))
    {
        warnings.push(format!(
            "PATH 中仍有更靠前的 Java：{}，新开终端可能仍指向该版本",
            dir.display()
        ));
    }

    let message = match cfg.mode {
        SwitchMode::Junction => format!(
            "已切换：{} -> {}（JAVA_HOME 指向 {}）",
            cfg.junction_path,
            jdk.display(),
            cfg.junction_path
        ),
        SwitchMode::Direct => format!("已切换：JAVA_HOME = {}", jdk.display()),
    };

    Ok(SwitchReport {
        mode: cfg.mode,
        message,
        warning: if warnings.is_empty() {
            None
        } else {
            Some(warnings.join("；"))
        },
        need_admin,
        elevated,
    })
}

fn create_junction(link: &Path, target: &Path) -> Result<(), String> {
    if let Some(parent) = link.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建父目录失败：{e}"))?;
    }
    if std::fs::symlink_metadata(link).is_ok() {
        std::fs::remove_dir(link)
            .map_err(|e| format!("无法替换目标目录（可能被占用或非空）：{e}"))?;
    }
    let output = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("调用 mklink 失败：{e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(format!(
            "创建 junction 失败：{}",
            format!("{stderr}{stdout}").trim()
        ));
    }
    Ok(())
}

fn user_env_key() -> Result<RegKey, String> {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(USER_ENV_KEY, KEY_READ | KEY_WRITE)
        .map_err(|e| format!("打开注册表 HKCU\\{USER_ENV_KEY} 失败：{e}"))
}

fn machine_env_key() -> Result<RegKey, String> {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(MACHINE_ENV_KEY, KEY_READ | KEY_WRITE)
        .map_err(|e| format!("需要管理员权限：{e}"))
}

fn machine_env_read_key() -> Result<RegKey, String> {
    RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(MACHINE_ENV_KEY, KEY_READ)
        .map_err(|e| format!("读取系统环境变量失败：{e}"))
}

fn read_env_from(key: &RegKey, name: &str) -> Option<String> {
    key.get_value::<String, _>(name)
        .ok()
        .filter(|v| !v.trim().is_empty())
}

fn write_env_to(key: &RegKey, name: &str, value: &str, expand: bool) -> Result<(), String> {
    if expand {
        let mut bytes: Vec<u8> = Vec::with_capacity(value.len() * 2 + 2);
        for unit in value.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes.extend_from_slice(&[0, 0]);
        key.set_raw_value(
            name,
            &RegValue {
                bytes,
                vtype: winreg::enums::RegType::REG_EXPAND_SZ,
            },
        )
        .map_err(|e| format!("写入环境变量 {name} 失败：{e}"))
    } else {
        key.set_value(name, &value)
            .map_err(|e| format!("写入环境变量 {name} 失败：{e}"))
    }
}

fn read_user_env(name: &str) -> Option<String> {
    read_env_from(&user_env_key().ok()?, name)
}

fn write_user_env(name: &str, value: &str, expand: bool) -> Result<(), String> {
    write_env_to(&user_env_key()?, name, value, expand)
}

fn split_entries(value: &str) -> Vec<String> {
    value
        .split(';')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn user_path_entries() -> Vec<String> {
    read_user_env("PATH")
        .map(|v| split_entries(&v))
        .unwrap_or_default()
}

fn machine_path_entries() -> Vec<String> {
    machine_env_read_key()
        .ok()
        .and_then(|k| read_env_from(&k, "Path"))
        .map(|v| split_entries(&v))
        .unwrap_or_default()
}

/// 系统级 PATH 中所有能解析出 java.exe 的目录
fn machine_java_bins() -> Vec<PathBuf> {
    machine_path_entries()
        .into_iter()
        .map(|e| PathBuf::from(expand_env(&e)))
        .filter(|dir| dir.join("java.exe").exists())
        .collect()
}

fn combined_path_entries() -> Vec<String> {
    let mut entries = machine_path_entries();
    entries.extend(user_path_entries());
    entries
}

fn first_java_in(entries: &[String], java_home: Option<&Path>) -> Option<PathBuf> {
    for entry in entries {
        let dir = expand_entry(entry, java_home);
        if dir.join("java.exe").exists() {
            return Some(dir);
        }
    }
    None
}

/// 展开 PATH 项；%JAVA_HOME% 用传入的（新写入的）值替换，避免用到进程里的旧值
fn expand_entry(entry: &str, java_home: Option<&Path>) -> PathBuf {
    let mut value = entry.to_string();
    if let Some(home) = java_home {
        let home = home.to_string_lossy();
        value = value
            .replace("%JAVA_HOME%", &home)
            .replace("%java_home%", &home);
    }
    PathBuf::from(expand_env(&value))
}

/// 移除所有能解析出 java.exe 的 PATH 项（保留 keep 自身），返回移除数量
/// 包含 JDK/JRE 的 bin 目录，以及 Oracle 的 javapath 之类的 shim 目录
fn strip_java_bins(entries: &mut Vec<String>, keep_bin: &Path, java_home: &Path) -> usize {
    let keep = normalize(keep_bin);
    let before = entries.len();
    entries.retain(|entry| {
        let dir = expand_entry(entry, Some(java_home));
        let has_java = dir.join("java.exe").exists();
        !(has_java && normalize(&dir) != keep)
    });
    before - entries.len()
}

pub fn expand_env(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    let chars: Vec<char> = value.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' {
            if let Some(end) = chars[i + 1..].iter().position(|c| *c == '%') {
                let name: String = chars[i + 1..i + 1 + end].iter().collect();
                if let Ok(v) = std::env::var(&name) {
                    result.push_str(&v);
                    i += end + 2;
                    continue;
                }
            }
        }
        result.push(chars[i]);
        i += 1;
    }
    result
}

fn normalize(p: &Path) -> PathBuf {
    match std::fs::canonicalize(p) {
        Ok(c) => PathBuf::from(crate::scanner::strip_verbatim(&c.to_string_lossy())),
        Err(_) => {
            let s = crate::scanner::strip_verbatim(&p.to_string_lossy());
            PathBuf::from(s)
        }
    }
}

pub fn broadcast_env_change() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
    };

    let param: Vec<u16> = "Environment".encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut result: usize = 0;
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            param.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            1000,
            &mut result,
        );
    }
}
