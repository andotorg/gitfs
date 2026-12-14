//! 基于 git2 的底层 Git 操作封装，不依赖系统 git 命令。

use anyhow::{anyhow, Context, Result};
use git2::{
    build::{CheckoutBuilder, RepoBuilder},
    AutotagOption, Commit, Cred, FetchOptions, IndexAddOption, Oid, ProxyOptions, PushOptions,
    RemoteCallbacks, Repository, ResetType, Signature, StatusOptions,
};
use std::{path::Path, thread, time::Duration};
use tracing::warn;

/// 构造认证回调：
/// - HTTPS：优先使用 token 作为密码（用户名 x-access-token）
/// - SSH：使用 ssh-agent
pub fn callbacks<'a>(token: Option<&'a str>) -> RemoteCallbacks<'a> {
    let mut cb = RemoteCallbacks::new();
    cb.credentials(move |url, username_from_url, _allowed| {
        if url.starts_with("http://") || url.starts_with("https://") {
            if let Some(tok) = token {
                let user = username_from_url
                    .filter(|u| !u.is_empty())
                    .unwrap_or("x-access-token");
                Cred::userpass_plaintext(user, tok)
            } else {
                Cred::default()
            }
        } else {
            let user = username_from_url
                .ok_or_else(|| git2::Error::from_str("SSH URL 缺少用户名"))?;
            Cred::ssh_key_from_agent(user)
        }
    });
    cb
}

/// proxy = None -> 自动检测（环境变量 / git 配置）
/// proxy = none/off/direct -> 强制禁用代理
/// proxy = 其他 -> 作为代理 URL
fn proxy_options(proxy: Option<&str>) -> ProxyOptions<'static> {
    let mut opts = ProxyOptions::new();
    match proxy {
        None => {
            opts.auto();
        }
        Some(v)
            if matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "none" | "off" | "direct" | "disabled" | ""
            ) => {}
        Some(url) => {
            opts.url(url);
        }
    }
    opts
}

fn fetch_options<'a>(token: Option<&'a str>, proxy: Option<&'a str>) -> FetchOptions<'a> {
    let mut opts = FetchOptions::new();
    opts.remote_callbacks(callbacks(token));
    opts.download_tags(AutotagOption::None);
    opts.proxy_options(proxy_options(proxy));
    opts
}

fn push_options<'a>(token: Option<&'a str>, proxy: Option<&'a str>) -> PushOptions<'a> {
    let mut opts = PushOptions::new();
    opts.remote_callbacks(callbacks(token));
    opts.proxy_options(proxy_options(proxy));
    opts
}

/// 网络操作重试：失败后按 1s / 2s / 4s 退避重试
pub fn with_retry<T>(
    label: &str,
    attempts: usize,
    mut op: impl FnMut(usize) -> Result<T>,
) -> Result<T> {
    let mut last_error = None;
    for i in 0..attempts {
        match op(i) {
            Ok(value) => return Ok(value),
            Err(err) => {
                if i + 1 < attempts {
                    let delay = Duration::from_secs(1u64 << i);
                    warn!(
                        "{} 失败，{}s 后重试（第 {}/{} 次）: {:#}",
                        label,
                        delay.as_secs(),
                        i + 2,
                        attempts,
                        err
                    );
                    thread::sleep(delay);
                }
                last_error = Some(err);
            }
        }
    }
    Err(last_error.unwrap_or_else(|| anyhow!("{} 失败", label)))
}

/// 打开已有仓库，或 clone 一个新仓库
pub fn open_or_clone(
    url: &str,
    path: &Path,
    branch: &str,
    token: Option<&str>,
    proxy: Option<&str>,
) -> Result<Repository> {
    if path.join(".git").exists() {
        return Repository::open(path)
            .with_context(|| format!("打开本地仓库 {} 失败", path.display()));
    }

    if path.exists() {
        let mut entries = std::fs::read_dir(path)
            .with_context(|| format!("读取目录 {} 失败", path.display()))?;
        if entries.next().is_some() {
            return Err(anyhow!(
                "本地目录 {} 非空且不是 Git 仓库，为避免覆盖数据已停止",
                path.display()
            ));
        }
    } else {
        std::fs::create_dir_all(path)
            .with_context(|| format!("创建目录 {} 失败", path.display()))?;
    }

    let mut builder = RepoBuilder::new();
    builder.branch(branch);
    builder.fetch_options(fetch_options(token, proxy));
    let repo = builder.clone(url, path).with_context(|| {
        format!(
            "clone {} 到 {} 失败（请检查地址/分支/token/网络连接）",
            url,
            path.display()
        )
    })?;
    Ok(repo)
}

/// 拉取指定分支，并更新 refs/remotes/origin/<branch>
pub fn fetch(
    repo: &Repository,
    branch: &str,
    token: Option<&str>,
    proxy: Option<&str>,
) -> Result<()> {
    let mut remote = repo
        .find_remote("origin")
        .context("本地仓库没有 origin 远端")?;
    let refspec = format!("+refs/heads/{0}:refs/remotes/origin/{0}", branch);
    let mut opts = fetch_options(token, proxy);
    remote
        .fetch(&[refspec.as_str()], Some(&mut opts), None)
        .with_context(|| {
            format!(
                "拉取分支 {} 失败（请检查 token 权限、分支是否存在或网络连接）",
                branch
            )
        })?;
    Ok(())
}

/// 把工作区和 HEAD 强制重置到远端分支最新提交
pub fn reset_to_remote(repo: &Repository, branch: &str) -> Result<Oid> {
    let oid = remote_head_oid(repo, branch)?;
    reset_to_oid(repo, oid)?;
    Ok(oid)
}

pub fn reset_to_oid(repo: &Repository, oid: Oid) -> Result<()> {
    let obj = repo.find_object(oid, None)?;
    let mut checkout = CheckoutBuilder::new();
    checkout.force();
    repo.reset(&obj, ResetType::Hard, Some(&mut checkout))?;
    Ok(())
}

pub fn local_head_oid(repo: &Repository) -> Result<Oid> {
    Ok(repo.head()?.peel_to_commit()?.id())
}

pub fn remote_head_oid(repo: &Repository, branch: &str) -> Result<Oid> {
    let refname = format!("refs/remotes/origin/{}", branch);
    repo.refname_to_id(&refname)
        .with_context(|| format!("找不到远端引用 {}", refname))
}

/// 是否存在未提交改动（含未跟踪文件）
pub fn has_changes(repo: &Repository) -> Result<bool> {
    let mut opts = StatusOptions::new();
    opts.include_untracked(true).recurse_untracked_dirs(true);
    let statuses = repo.statuses(Some(&mut opts))?;
    Ok(statuses.iter().next().is_some())
}

/// 提交所有本地改动；无改动时返回 None
pub fn commit_all(
    repo: &Repository,
    author_name: &str,
    author_email: &str,
    message: &str,
) -> Result<Option<Oid>> {
    if !has_changes(repo)? {
        return Ok(None);
    }

    let mut index = repo.index()?;
    index.add_all(std::iter::once("*"), IndexAddOption::DEFAULT, None)?;
    index.write()?;
    let tree_id = index.write_tree()?;
    let tree = repo.find_tree(tree_id)?;
    let signature = Signature::now(author_name, author_email)?;

    let parent = match repo.head() {
        Ok(head) => Some(head.peel_to_commit()?),
        Err(_) => None, // 空仓库的首次提交
    };
    let parents: Vec<&Commit> = parent.iter().collect();

    let oid = repo.commit(Some("HEAD"), &signature, &signature, message, &tree, &parents)?;
    Ok(Some(oid))
}

/// 推送本地分支到远端同名分支
pub fn push(
    repo: &Repository,
    branch: &str,
    token: Option<&str>,
    proxy: Option<&str>,
) -> Result<()> {
    let mut remote = repo
        .find_remote("origin")
        .context("本地仓库没有 origin 远端")?;
    let refspec = format!("refs/heads/{0}:refs/heads/{0}", branch);
    let mut opts = push_options(token, proxy);
    remote
        .push(&[refspec.as_str()], Some(&mut opts))
        .with_context(|| format!("推送分支 {} 失败", branch))?;
    Ok(())
}

/// ahead = 本地比远端多的提交数，behind = 本地落后远端的提交数
pub fn ahead_behind(repo: &Repository, local: Oid, remote: Oid) -> Result<(usize, usize)> {
    Ok(repo.graph_ahead_behind(local, remote)?)
}

/// remote 是否包含指定提交（用于判断 push 是否真的成功了）
pub fn remote_contains(repo: &Repository, branch: &str, oid: Oid) -> Result<bool> {
    let tip = remote_head_oid(repo, branch)?;
    Ok(repo.graph_descendant_of(tip, oid)?)
}
