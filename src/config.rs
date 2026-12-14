use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    fmt,
    path::{Path, PathBuf},
    str::FromStr,
};

/// 同步模式：
/// - OneWay：默认。只把远端最新内容拉到本地，本地改动会被覆盖
/// - TwoWay：本地改动自动 commit + push，远端改动自动拉回本地
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum SyncMode {
    #[default]
    #[serde(alias = "oneway", alias = "pull", alias = "readonly")]
    OneWay,
    #[serde(alias = "twoway", alias = "sync", alias = "bidirectional")]
    TwoWay,
}

impl fmt::Display for SyncMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SyncMode::OneWay => write!(f, "one-way (remote -> local)"),
            SyncMode::TwoWay => write!(f, "two-way (local <-> remote)"),
        }
    }
}

impl FromStr for SyncMode {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "one-way" | "oneway" | "pull" | "readonly" => Ok(SyncMode::OneWay),
            "two-way" | "twoway" | "sync" | "bidirectional" => Ok(SyncMode::TwoWay),
            other => Err(anyhow!("未知的同步模式: {}，可选 one-way / two-way", other)),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub git: GitConfig,
    pub local: LocalConfig,
    pub sync: SyncConfig,
    pub log: LogConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            git: GitConfig::default(),
            local: LocalConfig::default(),
            sync: SyncConfig::default(),
            log: LogConfig::default(),
        }
    }
}

impl Config {
    pub fn example() -> Self {
        Self {
            git: GitConfig {
                url: "https://github.com/your-org/your-repo.git".into(),
                branch: "main".into(),
                token: Some("your-personal-access-token".into()),
                proxy: None,
            },
            local: LocalConfig {
                path: PathBuf::from("/Users/you/gitfs/repo"),
                link_path: Some(PathBuf::from("/Users/you/gitfs")),
            },
            sync: SyncConfig::default(),
            log: LogConfig::default(),
        }
    }

    /// 校验必填项
    pub fn validate(&self) -> Result<()> {
        if self.git.url.trim().is_empty() {
            return Err(anyhow!("缺少 Git 地址：请设置 git.url 或 GITFS_GIT_URL"));
        }
        if self.git.branch.trim().is_empty() {
            return Err(anyhow!("缺少分支名：请设置 git.branch 或 GITFS_GIT_BRANCH"));
        }
        if self.local.path.as_os_str().is_empty() {
            return Err(anyhow!("缺少本地目录：请设置 local.path 或 GITFS_LOCAL_PATH"));
        }
        if self.sync.interval_secs == 0 {
            return Err(anyhow!("同步间隔 interval_secs 必须大于 0"));
        }
        Ok(())
    }

    /// 从 URL 的 userinfo 中提取 token，并返回干净的 URL，避免日志泄露 token
    fn normalize_url(&mut self) {
        let (clean, embedded) = split_url_userinfo(&self.git.url);
        self.git.url = clean;
        if self.git.token.is_none() {
            self.git.token = embedded;
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct GitConfig {
    /// HTTPS 仓库地址，例如 https://github.com/org/repo.git
    /// 也支持把 token 直接写在 URL 中：https://TOKEN@github.com/org/repo.git
    pub url: String,
    /// 自定义分支，默认 main
    pub branch: String,
    /// Personal Access Token。HTTPS 下通过 basic auth 传入；SSH 下忽略该项并使用 ssh-agent
    pub token: Option<String>,
    /// 代理：未设置=自动检测（环境变量/git 配置）；none/off/direct=禁用代理；其他值作为代理 URL
    pub proxy: Option<String>,
}

impl Default for GitConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            branch: "main".into(),
            token: None,
            proxy: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalConfig {
    /// 本地磁盘目录，Git 仓库内容会同步到这里
    pub path: PathBuf,
    /// 可选的软链接地址：在 mac 上可以映射为一个更友好的“文件地址”
    pub link_path: Option<PathBuf>,
}

impl Default for LocalConfig {
    fn default() -> Self {
        Self {
            path: PathBuf::from("/data"),
            link_path: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncConfig {
    pub mode: SyncMode,
    /// 轮询同步间隔（秒）
    pub interval_secs: u64,
    pub author_name: String,
    pub author_email: String,
    pub commit_message: String,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            mode: SyncMode::OneWay,
            interval_secs: 60,
            author_name: "gitfs".into(),
            author_email: "gitfs@localhost".into(),
            commit_message: "gitfs: auto sync".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LogConfig {
    pub level: String,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            level: "info".into(),
        }
    }
}

/// 配置文件搜索顺序：显式路径 -> GITFS_CONFIG -> ./gitfs.toml -> ~/.config/gitfs/config.toml -> /etc/gitfs/config.toml
pub fn load(explicit: Option<&Path>) -> Result<Config> {
    let path = explicit
        .map(|p| p.to_path_buf())
        .or_else(|| env::var("GITFS_CONFIG").ok().map(PathBuf::from))
        .or_else(|| {
            let p = PathBuf::from("gitfs.toml");
            if p.exists() {
                Some(p)
            } else {
                None
            }
        })
        .or_else(|| dirs::config_dir().map(|d| d.join("gitfs").join("config.toml")).filter(|p| p.exists()))
        .or_else(|| {
            let p = PathBuf::from("/etc/gitfs/config.toml");
            if p.exists() {
                Some(p)
            } else {
                None
            }
        });

    let mut cfg = match path {
        Some(p) => {
            let text = fs::read_to_string(&p)
                .map_err(|e| anyhow!("读取配置文件 {} 失败: {}", p.display(), e))?;
            toml::from_str::<Config>(&text)
                .map_err(|e| anyhow!("解析配置文件 {} 失败: {}", p.display(), e))?
        }
        None => Config::default(),
    };

    apply_env(&mut cfg);
    cfg.normalize_url();
    Ok(cfg)
}

fn apply_env(cfg: &mut Config) {
    set_string("GITFS_GIT_URL", &mut cfg.git.url);
    set_string("GITFS_GIT_BRANCH", &mut cfg.git.branch);

    if let Ok(v) = env::var("GITFS_GIT_TOKEN") {
        cfg.git.token = Some(v);
    } else if let Ok(v) = env::var("GIT_TOKEN") {
        cfg.git.token = Some(v);
    }

    if let Ok(v) = env::var("GITFS_GIT_PROXY") {
        cfg.git.proxy = Some(v);
    }

    if let Ok(v) = env::var("GITFS_LOCAL_PATH") {
        cfg.local.path = PathBuf::from(v);
    }
    if let Ok(v) = env::var("GITFS_LOCAL_LINK") {
        cfg.local.link_path = Some(PathBuf::from(v));
    }
    if let Ok(v) = env::var("GITFS_SYNC_MODE") {
        if let Ok(mode) = v.parse::<SyncMode>() {
            cfg.sync.mode = mode;
        }
    }
    if let Ok(v) = env::var("GITFS_SYNC_INTERVAL") {
        if let Ok(n) = v.parse::<u64>() {
            cfg.sync.interval_secs = n;
        }
    }
    set_string("GITFS_SYNC_AUTHOR_NAME", &mut cfg.sync.author_name);
    set_string("GITFS_SYNC_AUTHOR_EMAIL", &mut cfg.sync.author_email);
    set_string("GITFS_SYNC_COMMIT_MESSAGE", &mut cfg.sync.commit_message);
    set_string("GITFS_LOG_LEVEL", &mut cfg.log.level);
}

fn set_string(key: &str, target: &mut String) {
    if let Ok(v) = env::var(key) {
        if !v.trim().is_empty() {
            *target = v;
        }
    }
}

/// 把 https://TOKEN@host/path 拆成 (https://host/path, Some(TOKEN))
pub(crate) fn split_url_userinfo(url: &str) -> (String, Option<String>) {
    if let Some(pos) = url.find("://") {
        let scheme = &url[..pos + 3];
        let rest = &url[pos + 3..];
        if let Some(at) = rest.find('@') {
            let userinfo = &rest[..at];
            let host_and_path = &rest[at + 1..];
            let token = userinfo
                .split_once(':')
                .map(|(_, pwd)| pwd)
                .unwrap_or(userinfo);
            if !token.is_empty() {
                return (format!("{}{}", scheme, host_and_path), Some(token.to_string()));
            }
        }
    }
    (url.to_string(), None)
}

pub fn sanitize_url(url: &str) -> String {
    split_url_userinfo(url).0
}
