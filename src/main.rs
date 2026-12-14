mod config;
mod git;
mod sync;

use anyhow::{anyhow, Result};
use clap::{Parser, Subcommand};
use config::Config;
use std::{
    ffi::CString,
    fs,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};
use tracing::info;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(
    name = "gitfs",
    version = "0.1.0",
    about = "Git 仓库映射到本地磁盘的同步守护进程"
)]
struct Cli {
    /// 配置文件路径（默认自动搜索）
    #[arg(short = 'c', long, global = true, env = "GITFS_CONFIG", value_name = "FILE")]
    config: Option<PathBuf>,

    /// Git 仓库地址
    #[arg(long, global = true, env = "GITFS_GIT_URL")]
    url: Option<String>,

    /// 分支名
    #[arg(long, global = true, env = "GITFS_GIT_BRANCH")]
    branch: Option<String>,

    /// 访问 Token
    #[arg(long, global = true, env = "GITFS_GIT_TOKEN")]
    token: Option<String>,

    /// 代理：auto/none/代理URL（none 可绕过失效的环境代理）
    #[arg(long, global = true, env = "GITFS_GIT_PROXY")]
    proxy: Option<String>,

    /// 本地目录
    #[arg(long, global = true, env = "GITFS_LOCAL_PATH")]
    path: Option<PathBuf>,

    /// 本地软链接映射地址
    #[arg(long, global = true, env = "GITFS_LOCAL_LINK")]
    link: Option<PathBuf>,

    /// 同步模式：one-way 或 two-way
    #[arg(long, global = true, env = "GITFS_SYNC_MODE", value_name = "MODE")]
    mode: Option<String>,

    /// 同步间隔（秒）
    #[arg(long, global = true, env = "GITFS_SYNC_INTERVAL")]
    interval: Option<u64>,

    /// 以后台守护进程方式运行（仅对 run 有效）
    #[arg(short = 'd', long, global = true)]
    daemon: bool,

    /// 日志与 PID 目录（默认 ~/.local/log/gitfs）
    #[arg(long, global = true, env = "GITFS_LOG_DIR")]
    log_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand, Debug, Clone)]
enum Commands {
    /// 启动常驻同步进程（默认命令）
    Run,
    /// 只执行一次同步
    Once,
    /// 生成示例配置文件
    Init {
        #[arg(short = 'o', long, default_value = "gitfs.toml")]
        output: PathBuf,
        #[arg(long)]
        force: bool,
    },
    /// 查看当前配置与本地仓库状态
    Status,
    /// 停止后台运行的 gitfs
    Stop,
    /// 显示日志文件路径
    Logs,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let command = cli.command.clone().unwrap_or(Commands::Run);

    let log_dir = resolve_log_dir(cli.log_dir.as_deref());
    let (log_path, pid_path) = log_paths(&log_dir);

    if cli.daemon && !matches!(command, Commands::Run) {
        return Err(anyhow!("--daemon 只能用于 run 命令"));
    }

    // Stop / Logs 不需要加载配置，便于在配置损坏时也能操作
    match command {
        Commands::Stop => return stop_daemon(&pid_path),
        Commands::Logs => {
            println!("日志文件: {}", log_path.display());
            println!("PID 文件 : {}", pid_path.display());
            println!("实时查看: tail -f {}", log_path.display());
            return Ok(());
        }
        _ => {}
    }

    let is_init = matches!(command, Commands::Init { .. });
    let mut cfg = if is_init {
        Config::example()
    } else {
        config::load(cli.config.as_deref())?
    };

    apply_cli(&mut cfg, &cli)?;
    if !is_init {
        cfg.validate()?;
    }

    init_tracing(&cfg.log.level);

    match command {
        Commands::Init { output, force } => {
            if output.exists() && !force {
                return Err(anyhow!(
                    "配置文件 {} 已存在，如需覆盖请加 --force",
                    output.display()
                ));
            }
            if let Some(parent) = output.parent() {
                fs::create_dir_all(parent)?;
            }
            let content = toml::to_string_pretty(&cfg)?;
            fs::write(&output, content)?;
            println!("已生成示例配置：{}", output.display());
            println!("请编辑其中的 git.url / git.token / local.path 后再启动 gitfs");
            Ok(())
        }
        Commands::Run => {
            if cli.daemon {
                daemonize(&log_dir, &log_path, &pid_path)?;
            }
            sync::run_daemon(&cfg)?;
            let _ = fs::remove_file(&pid_path);
            Ok(())
        }
        Commands::Once => {
            let report = sync::sync_once(&cfg)?;
            info!("同步完成: {}", report.message);
            Ok(())
        }
        Commands::Status => {
            sync::status(&cfg)?;
            println!("  后台状态  : {}", daemon_status(&pid_path));
            println!("  日志文件  : {}", log_path.display());
            Ok(())
        }
        Commands::Stop | Commands::Logs => unreachable!(),
    }
}

/// 命令行参数优先级高于配置文件与环境变量
fn apply_cli(cfg: &mut Config, cli: &Cli) -> Result<()> {
    if let Some(v) = &cli.url {
        cfg.git.url = v.clone();
    }
    if let Some(v) = &cli.branch {
        cfg.git.branch = v.clone();
    }
    if let Some(v) = &cli.token {
        cfg.git.token = Some(v.clone());
    }
    if let Some(v) = &cli.proxy {
        cfg.git.proxy = Some(v.clone());
    }
    if let Some(v) = &cli.path {
        cfg.local.path = v.clone();
    }
    if let Some(v) = &cli.link {
        cfg.local.link_path = Some(v.clone());
    }
    if let Some(v) = &cli.mode {
        cfg.sync.mode = v.parse()?;
    }
    if let Some(v) = cli.interval {
        cfg.sync.interval_secs = v;
    }

    // 再次清理 URL 中可能内嵌的 token
    let (clean, embedded) = config::split_url_userinfo(&cfg.git.url);
    cfg.git.url = clean;
    if cfg.git.token.is_none() {
        cfg.git.token = embedded;
    }
    Ok(())
}

fn init_tracing(level: &str) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(level));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_writer(std::io::stderr)
        .init();
}

fn resolve_log_dir(explicit: Option<&Path>) -> PathBuf {
    if let Some(dir) = explicit {
        return dir.to_path_buf();
    }
    dirs::home_dir()
        .map(|h| h.join(".local").join("log").join("gitfs"))
        .unwrap_or_else(|| PathBuf::from("/tmp/gitfs/log"))
}

fn log_paths(log_dir: &Path) -> (PathBuf, PathBuf) {
    (
        log_dir.join("gitfs.log"),
        log_dir.join("gitfs.pid"),
    )
}

#[cfg(unix)]
fn daemonize(log_dir: &Path, log_path: &Path, pid_path: &Path) -> Result<()> {
    fs::create_dir_all(log_dir)?;

    let pid = unsafe { libc::fork() };
    if pid > 0 {
        println!("gitfs 已在后台运行");
        println!("日志: {}", log_path.display());
        println!("PID : {}", pid_path.display());
        println!("停止: gitfs stop");
        std::process::exit(0);
    }
    if pid < 0 {
        return Err(anyhow!(" fork 失败，无法进入后台"));
    }

    unsafe {
        // 脱离终端会话，避免 shell 退出时收到 SIGHUP
        libc::setsid();

        let devnull = CString::new("/dev/null").unwrap();
        let fd_null = libc::open(devnull.as_ptr(), libc::O_RDWR);
        if fd_null >= 0 {
            libc::dup2(fd_null, 0);
            libc::close(fd_null);
        }

        let log_name = CString::new(log_path.to_string_lossy().as_bytes())
            .map_err(|_| anyhow!("日志路径包含 NUL 字节"))?;
        let fd_log = libc::open(
            log_name.as_ptr(),
            libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND,
            0o644,
        );
        if fd_log < 0 {
            return Err(anyhow!("打开日志文件失败: {}", log_path.display()));
        }
        libc::dup2(fd_log, 1);
        libc::dup2(fd_log, 2);
        libc::close(fd_log);
    }

    fs::write(pid_path, std::process::id().to_string())?;
    Ok(())
}

#[cfg(not(unix))]
fn daemonize(_log_dir: &Path, _log_path: &Path, _pid_path: &Path) -> Result<()> {
    Err(anyhow!("后台模式目前仅支持 Unix 系统"))
}

#[cfg(unix)]
fn daemon_status(pid_path: &Path) -> String {
    let pid = match fs::read_to_string(pid_path)
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .filter(|p| *p > 0)
    {
        Some(pid) => pid,
        None => return "未运行".into(),
    };
    let alive = unsafe { libc::kill(pid, 0) == 0 };
    if alive {
        format!("运行中（PID {}）", pid)
    } else {
        "未运行（存在过期 PID 文件）".into()
    }
}

#[cfg(not(unix))]
fn daemon_status(_pid_path: &Path) -> String {
    "后台模式不支持当前系统".into()
}

#[cfg(unix)]
fn stop_daemon(pid_path: &Path) -> Result<()> {
    let pid = match fs::read_to_string(pid_path)
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .filter(|p| *p > 0)
    {
        Some(pid) => pid,
        None => {
            println!("gitfs 未在运行（没有有效的 PID 文件）");
            return Ok(());
        }
    };

    if unsafe { libc::kill(pid, 0) } != 0 {
        let _ = fs::remove_file(pid_path);
        println!("gitfs 未在运行（清理了过期 PID 文件）");
        return Ok(());
    }

    unsafe {
        libc::kill(pid, libc::SIGTERM);
    }

    for _ in 0..50 {
        if unsafe { libc::kill(pid, 0) } != 0 {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }

    let _ = fs::remove_file(pid_path);
    println!("已向 gitfs 发送停止信号（PID {}）", pid);
    Ok(())
}

#[cfg(not(unix))]
fn stop_daemon(_pid_path: &Path) -> Result<()> {
    Err(anyhow!("停止后台进程目前仅支持 Unix 系统"))
}
