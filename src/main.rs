mod config;
mod git;
mod sync;

use anyhow::{anyhow, Result};
use clap::{Parser, Subcommand};
use config::Config;
use std::{fs, path::PathBuf};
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
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let command = cli.command.clone().unwrap_or(Commands::Run);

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
            sync::run_daemon(&cfg)?;
            Ok(())
        }
        Commands::Once => {
            let report = sync::sync_once(&cfg)?;
            info!("同步完成: {}", report.message);
            Ok(())
        }
        Commands::Status => {
            sync::status(&cfg)?;
            Ok(())
        }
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
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new(level));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_writer(std::io::stderr)
        .init();
}
