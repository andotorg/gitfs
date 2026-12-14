//! 同步引擎：单向 / 双向 + 守护进程循环。

use crate::{
    config::{sanitize_url, Config, SyncMode},
    git as g,
};
use anyhow::{anyhow, Context, Result};
use git2::{Repository, StatusOptions};
use std::{
    fs,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};
use tracing::{error, info, warn};

#[derive(Debug)]
pub struct SyncReport {
    pub message: String,
}

/// 自动代理模式下，网络操作失败后尝试禁用代理直连（应对失效的环境代理）
fn proxy_for_attempt<'a>(proxy: Option<&'a str>, attempt: usize) -> Option<&'a str> {
    if proxy.is_none() && attempt > 0 {
        Some("none")
    } else {
        proxy
    }
}

/// 执行一次同步
pub fn sync_once(cfg: &Config) -> Result<SyncReport> {
    let branch = cfg.git.branch.as_str();
    let token = cfg.git.token.as_deref();
    let proxy = cfg.git.proxy.as_deref();
    let path = cfg.local.path.as_path();

    let repo = g::with_retry("clone/打开仓库", 3, |attempt| {
        g::open_or_clone(
            &cfg.git.url,
            path,
            branch,
            token,
            proxy_for_attempt(proxy, attempt),
        )
    })?;

    // mac 上把本地目录映射成一个更友好的“文件地址”
    if let Some(link) = &cfg.local.link_path {
        ensure_symlink(path, link)?;
    }

    g::with_retry("拉取远端", 3, |attempt| {
        g::fetch(&repo, branch, token, proxy_for_attempt(proxy, attempt))
    })?;

    match cfg.sync.mode {
        SyncMode::OneWay => sync_one_way(&repo, cfg),
        SyncMode::TwoWay => sync_two_way(&repo, cfg),
    }
}

/// 单向：远端 -> 本地，本地任何改动都会被远端覆盖
fn sync_one_way(repo: &Repository, cfg: &Config) -> Result<SyncReport> {
    if g::has_changes(repo)? {
        warn!(
            "单向模式下检测到本地改动，将被远端内容覆盖：{}",
            cfg.local.path.display()
        );
    }

    let before = g::local_head_oid(repo).ok();
    let after = g::reset_to_remote(repo, cfg.git.branch.as_str())?;
    let changed = before != Some(after);

    Ok(SyncReport {
        message: if changed {
            format!("已拉取远端最新内容 -> {}", &after.to_string()[..8])
        } else {
            "本地已是最新".into()
        },
    })
}

/// 双向：本地改动自动提交并推送，远端改动自动拉回
fn sync_two_way(repo: &Repository, cfg: &Config) -> Result<SyncReport> {
    let branch = cfg.git.branch.as_str();
    let token = cfg.git.token.as_deref();
    let proxy = cfg.git.proxy.as_deref();

    // 1. 把本地改动提交为一个 commit
    let committed = g::commit_all(
        repo,
        &cfg.sync.author_name,
        &cfg.sync.author_email,
        &cfg.sync.commit_message,
    )?;

    let local = g::local_head_oid(repo)?;
    let remote = g::remote_head_oid(repo, branch)?;
    let (ahead, behind) = g::ahead_behind(repo, local, remote)?;

    // 2. 本地有领先提交 -> 推送
    if committed.is_some() || ahead > 0 {
        let mut pushed = false;

        if g::with_retry("推送", 3, |attempt| {
            g::push(repo, branch, token, proxy_for_attempt(proxy, attempt))
        })
        .is_ok()
        {
            pushed = true;
        } else {
            // 远端可能在 fetch 之后又被更新：重新拉取，确认服务器是否已接受我们的提交
            warn!("推送被拒绝，重新拉取远端后重试");
            g::with_retry("拉取远端", 3, |attempt| {
                g::fetch(repo, branch, token, proxy_for_attempt(proxy, attempt))
            })?;
            let new_remote = g::remote_head_oid(repo, branch)?;

            if repo.graph_descendant_of(new_remote, local)? || g::remote_contains(repo, branch, local)? {
                // 服务端实际已接受（例如网络抖动导致的假失败）
                pushed = true;
            } else if g::with_retry("推送（重试）", 2, |attempt| {
                g::push(repo, branch, token, proxy_for_attempt(proxy, attempt))
            })
            .is_ok()
            {
                pushed = true;
            }
        }

        if !pushed {
            return Err(anyhow!(
                "本地与远端分支已分叉，自动推送失败。请在 {} 中手动处理冲突后再启动 gitfs",
                cfg.local.path.display()
            ));
        }

        // 3. 推送成功后，把工作区对齐到远端最新状态
        g::with_retry("拉取远端", 3, |attempt| {
            g::fetch(repo, branch, token, proxy_for_attempt(proxy, attempt))
        })?;
        let tip = g::reset_to_remote(repo, branch)?;
        return Ok(SyncReport {
            message: format!("本地改动已推送，工作区同步至 {}", &tip.to_string()[..8]),
        });
    }

    // 4. 仅远端领先 -> 快进更新
    if behind > 0 {
        let tip = g::reset_to_remote(repo, branch)?;
        return Ok(SyncReport {
            message: format!("已拉取远端更新 {}", &tip.to_string()[..8]),
        });
    }

    Ok(SyncReport {
        message: "双向同步完成，无变更".into(),
    })
}

/// 创建/修复软链接，使本地目录可以通过一个固定“文件地址”访问
fn ensure_symlink(target: &Path, link: &Path) -> Result<()> {
    match fs::symlink_metadata(link) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                let current = fs::read_link(link)?;
                if current == target {
                    return Ok(());
                }
                fs::remove_file(link)?;
            } else {
                return Err(anyhow!(
                    "映射地址 {} 已存在且不是软链接，为避免覆盖数据已停止",
                    link.display()
                ));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }

    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent)?;
    }

    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link)
        .with_context(|| format!("创建软链接 {} 失败", link.display()))?;
    Ok(())
}

/// 守护进程：按间隔循环同步，响应 Ctrl-C / SIGTERM
pub fn run_daemon(cfg: &Config) -> Result<()> {
    let running = Arc::new(AtomicBool::new(true));
    let flag = running.clone();
    ctrlc::set_handler(move || {
        flag.store(false, Ordering::SeqCst);
    })?;

    info!(
        "gitfs 已启动 | 模式={} | 远端={} | 分支={} | 本地={} | 间隔={}s",
        cfg.sync.mode,
        sanitize_url(&cfg.git.url),
        cfg.git.branch,
        cfg.local.path.display(),
        cfg.sync.interval_secs
    );

    let interval = Duration::from_secs(cfg.sync.interval_secs);
    let tick = Duration::from_millis(500);

    while running.load(Ordering::SeqCst) {
        match sync_once(cfg) {
            Ok(report) => info!("同步完成: {}", report.message),
            Err(e) => error!("同步失败: {:#}", e),
        }

        let mut waited = Duration::ZERO;
        while waited < interval && running.load(Ordering::SeqCst) {
            thread::sleep(tick);
            waited += tick;
        }
    }

    info!("gitfs 已停止");
    Ok(())
}

/// 打印当前配置与仓库状态
pub fn status(cfg: &Config) -> Result<()> {
    println!("gitfs status");
    println!("  模式        : {}", cfg.sync.mode);
    println!("  远端        : {}", sanitize_url(&cfg.git.url));
    println!("  分支        : {}", cfg.git.branch);
    println!("  Token       : {}", mask(&cfg.git.token));
    println!(
        "  代理        : {}",
        cfg.git.proxy.as_deref().unwrap_or("auto（继承环境，失败时自动尝试直连）")
    );
    println!("  本地目录    : {}", cfg.local.path.display());
    if let Some(link) = &cfg.local.link_path {
        println!("  映射地址    : {}", link.display());
    }
    println!("  同步间隔    : {}s", cfg.sync.interval_secs);

    let git_dir = cfg.local.path.join(".git");
    if !git_dir.exists() {
        println!("  仓库状态    : 尚未初始化，首次同步时会自动 clone");
        return Ok(());
    }

    let repo = Repository::open(&cfg.local.path)?;
    let head = match repo.head() {
        Ok(head) => head,
        Err(_) => {
            println!("  仓库状态    : 未完成首次 clone，下次同步会自动补齐");
            return Ok(());
        }
    };
    let commit = head.peel_to_commit()?;
    println!("  仓库状态    : 已初始化");
    println!("  当前分支    : {}", head.shorthand().unwrap_or("(detached)"));
    println!("  最新提交    : {}", &commit.id().to_string()[..8]);
    println!("  提交信息    : {}", commit.summary().unwrap_or(""));

    let mut opts = StatusOptions::new();
    opts.include_untracked(true).recurse_untracked_dirs(true);
    let dirty = repo.statuses(Some(&mut opts))?.iter().count();
    println!("  未提交文件  : {}", dirty);
    Ok(())
}

fn mask(token: &Option<String>) -> String {
    match token {
        None => "未设置".into(),
        Some(t) if t.is_empty() => "未设置".into(),
        Some(t) => {
            let first = t.chars().next().unwrap_or('*');
            let last = t.chars().last().unwrap_or('*');
            format!("{}***{}", first, last)
        }
    }
}
