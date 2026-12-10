use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JdkInfo {
    pub id: String,
    pub path: String,
    pub version: String,
    pub major: u32,
    pub vendor: String,
    pub arch: String,
    pub is_jdk: bool,
    pub source: String,
    pub is_current: bool,
}

const SKIP_DIRS: [&str; 10] = [
    "bin", "lib", "conf", "jmods", "include", "legal", "man", "docs", "src", "jre",
];

/// 多路扫描：环境变量 / 已知安装目录 / 注册表 / 用户自定义目录
pub fn scan(extra_dirs: &[String], ignored: &[String]) -> Vec<JdkInfo> {
    let mut roots: Vec<(PathBuf, &'static str)> = Vec::new();

    if let Ok(home) = std::env::var("JAVA_HOME") {
        if !home.trim().is_empty() {
            roots.push((PathBuf::from(home), "env"));
        }
    }
    if let Ok(path) = std::env::var("PATH") {
        for entry in std::env::split_paths(&path) {
            if is_bin_dir(&entry) {
                if let Some(parent) = entry.parent() {
                    roots.push((parent.to_path_buf(), "env"));
                }
            }
        }
    }

    for raw in known_roots() {
        roots.push((PathBuf::from(raw), "known"));
    }
    for raw in extra_dirs {
        roots.push((PathBuf::from(raw), "user"));
    }
    for raw in registry_roots() {
        roots.push((raw, "registry"));
    }

    let mut found: Vec<(PathBuf, &'static str)> = Vec::new();
    for (root, source) in &roots {
        let mut dirs = Vec::new();
        collect_jdk_dirs(root, 0, &mut dirs);
        for dir in dirs {
            found.push((dir, source));
        }
    }

    let ignored_lower: Vec<String> = ignored.iter().map(|s| s.to_lowercase()).collect();
    let mut seen: HashMap<String, JdkInfo> = HashMap::new();

    for (dir, source) in found {
        let real = canonical(&dir);
        let key = real.to_string_lossy().to_lowercase();
        if seen.contains_key(&key) {
            continue;
        }
        if ignored_lower.iter().any(|i| !i.is_empty() && key.starts_with(i)) {
            continue;
        }
        let info = build_info(&real, source);
        seen.insert(key, info);
    }

    let mut list: Vec<JdkInfo> = seen.into_values().collect();
    list.sort_by(|a, b| {
        b.major
            .cmp(&a.major)
            .then_with(|| version_key(&b.version).cmp(&version_key(&a.version)))
            .then_with(|| a.path.cmp(&b.path))
    });
    list
}

fn version_key(v: &str) -> Vec<u32> {
    v.split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u32>().ok())
        .collect()
}

fn is_bin_dir(p: &Path) -> bool {
    p.file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case("bin"))
        .unwrap_or(false)
        && p.join("java.exe").exists()
}

fn is_jdk_home(p: &Path) -> bool {
    p.join("bin").join("java.exe").exists()
}

fn collect_jdk_dirs(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 3 || !dir.is_dir() {
        return;
    }
    if is_jdk_home(dir) {
        out.push(dir.to_path_buf());
        return;
    }
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if SKIP_DIRS.contains(&name.as_str()) {
            continue;
        }
        collect_jdk_dirs(&path, depth + 1, out);
    }
}

fn known_roots() -> Vec<String> {
    let mut list = Vec::new();
    let vars = [
        (
            "ProgramFiles",
            vec![
                "Java",
                "Eclipse Adoptium",
                "Microsoft",
                "Amazon Corretto",
                "Zulu",
                "BellSoft",
                "IBM",
                "Semeru",
                "GraalVM",
            ],
        ),
        ("ProgramFiles(x86)", vec!["Java"]),
        ("ProgramW6432", vec!["Java"]),
        (
            "LOCALAPPDATA",
            vec!["Programs\\Eclipse Adoptium", "Programs\\Microsoft"],
        ),
        (
            "USERPROFILE",
            vec![".jdks", ".sdkman\\candidates\\java", "scoop\\apps"],
        ),
        ("ProgramData", vec!["chocolatey\\lib"]),
    ];
    for (var, subs) in vars {
        if let Ok(base) = std::env::var(var) {
            if base.trim().is_empty() {
                continue;
            }
            for sub in subs {
                list.push(format!("{base}\\{sub}"));
            }
        }
    }
    list
}

fn registry_roots() -> Vec<PathBuf> {
    use winreg::enums::{HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY};
    use winreg::RegKey;

    let mut out = Vec::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let paths = [
        "SOFTWARE\\JavaSoft\\JDK",
        "SOFTWARE\\JavaSoft\\Java Development Kit",
        "SOFTWARE\\JavaSoft\\JRE",
        "SOFTWARE\\JavaSoft\\Java Runtime Environment",
    ];
    for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        for p in paths {
            let Ok(key) = hklm.open_subkey_with_flags(p, KEY_READ | view) else {
                continue;
            };
            for name in key.enum_keys().flatten() {
                if let Ok(sub) = key.open_subkey(&name) {
                    if let Ok(home) = sub.get_value::<String, _>("JavaHome") {
                        if !home.trim().is_empty() {
                            out.push(PathBuf::from(home));
                        }
                    }
                }
            }
        }
    }
    out
}

fn canonical(p: &Path) -> PathBuf {
    match fs::canonicalize(p) {
        Ok(c) => PathBuf::from(strip_verbatim(&c.to_string_lossy())),
        Err(_) => p.to_path_buf(),
    }
}

pub fn strip_verbatim(s: &str) -> String {
    s.strip_prefix("\\\\?\\").unwrap_or(s).to_string()
}

fn read_release(dir: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(text) = fs::read_to_string(dir.join("release")) else {
        return map;
    };
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let value = v.trim().trim_matches('"').to_string();
        if !k.trim().is_empty() {
            map.insert(k.trim().to_string(), value);
        }
    }
    map
}

fn build_info(dir: &Path, source: &str) -> JdkInfo {
    let release = read_release(dir);
    let path_str = dir.to_string_lossy().to_string();

    let version = release
        .get("JAVA_VERSION")
        .cloned()
        .or_else(|| release.get("JAVA_RUNTIME_VERSION").cloned())
        .unwrap_or_else(|| version_from_name(dir));

    let major = parse_major(&version);
    let arch = release
        .get("OS_ARCH")
        .map(|a| normalize_arch(a))
        .unwrap_or_else(|| "unknown".to_string());
    let vendor = release
        .get("IMPLEMENTOR")
        .filter(|v| !v.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| vendor_from_path(&path_str));

    let is_jdk = dir.join("bin").join("javac.exe").exists();

    JdkInfo {
        id: path_id(&path_str),
        path: path_str,
        version,
        major,
        vendor,
        arch,
        is_jdk,
        source: source.to_string(),
        is_current: false,
    }
}

fn version_from_name(dir: &Path) -> String {
    let name = dir.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let mut current = String::new();
    let mut best = String::new();
    for ch in name.chars() {
        if ch.is_ascii_digit() || ch == '.' || ch == '_' || ch == '-' {
            current.push(if ch == '-' { '.' } else { ch });
        } else {
            if current.chars().filter(|c| c.is_ascii_digit()).count() >= 2
                && current.chars().next().is_some_and(|c| c.is_ascii_digit())
            {
                best = current.clone();
                break;
            }
            current.clear();
        }
    }
    if best.is_empty()
        && current.chars().filter(|c| c.is_ascii_digit()).count() >= 2
        && current.chars().next().is_some_and(|c| c.is_ascii_digit())
    {
        best = current;
    }
    best.trim_matches(['.', '_']).to_string()
}

fn parse_major(version: &str) -> u32 {
    let v = version.trim();
    if let Some(rest) = v.strip_prefix("1.") {
        return rest
            .split(|c: char| !c.is_ascii_digit())
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
    }
    v.split(|c: char| !c.is_ascii_digit())
        .next()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

fn normalize_arch(a: &str) -> String {
    match a.trim().to_ascii_lowercase().as_str() {
        "x86_64" | "amd64" | "x64" => "x64",
        "aarch64" | "arm64" => "arm64",
        "x86" | "i386" | "i586" | "i686" => "x86",
        other => other,
    }
    .to_string()
}

fn vendor_from_path(path: &str) -> String {
    let lower = path.to_lowercase();
    let table = [
        ("adoptium", "Eclipse Adoptium"),
        ("temurin", "Eclipse Adoptium"),
        ("zulu", "Azul Zulu"),
        ("corretto", "Amazon Corretto"),
        ("microsoft", "Microsoft"),
        ("graalvm", "GraalVM"),
        ("semeru", "IBM Semeru"),
        ("ibm", "IBM"),
        ("dragonwell", "Alibaba Dragonwell"),
        ("jetbrains", "JetBrains"),
        ("oracle", "Oracle"),
        ("jbr", "JetBrains Runtime"),
    ];
    for (key, name) in table {
        if lower.contains(key) {
            return name.to_string();
        }
    }
    "Unknown".to_string()
}

fn path_id(path: &str) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    path.to_lowercase().hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}
