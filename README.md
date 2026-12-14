# gitfs

用 Rust 实现的 Git 仓库本地磁盘映射同步守护进程。

- 单向同步（默认）：只把远端最新内容拉到本地，本地改动会被覆盖
- 双向同步：本地改动自动 commit + push，远端改动自动拉回
- Token 认证（HTTPS）与 ssh-agent（SSH）
- 自定义分支、可配置轮询间隔
- Docker 一键部署、macOS launchd / Linux systemd 开机自启
- macOS 上可把同步目录映射成固定的“文件地址”（软链接）

## 快速开始

### 1. 编译

```bash
cd gitfs
cargo build --release
```

产物：`target/release/gitfs`

### 2. 生成并编辑配置

```bash
./target/release/gitfs init -o gitfs.toml
vim gitfs.toml
```

最少需要填写：

```toml
[git]
url = "https://github.com/your-org/your-repo.git"
branch = "main"          # 自定义分支
token = "ghp_xxx"

[local]
path = "/Users/you/gitfs/repo"
link_path = "/Users/you/gitfs"   # 可选：映射为固定文件地址

[sync]
mode = "one-way"         # 默认；改成 "two-way" 开启双向同步
interval_secs = 60
```

也可以完全通过环境变量运行（Docker 场景）：

| 环境变量 | 说明 |
| --- | --- |
| `GITFS_GIT_URL` | Git 仓库地址 |
| `GITFS_GIT_BRANCH` | 分支，默认 `main` |
| `GITFS_GIT_TOKEN` / `GIT_TOKEN` | HTTPS Token |
| `GITFS_LOCAL_PATH` | 本地目录 |
| `GITFS_LOCAL_LINK` | 本地软链接地址（可选） |
| `GITFS_SYNC_MODE` | `one-way`（默认）或 `two-way` |
| `GITFS_SYNC_INTERVAL` | 轮询秒数，默认 60 |
| `GITFS_CONFIG` | 指定配置文件路径 |
| `RUST_LOG` | 日志级别，覆盖配置中的 `log.level` |

命令行参数优先级最高，例如：

```bash
gitfs once \
  --url https://github.com/org/repo.git \
  --branch dev \
  --token ghp_xxx \
  --path /tmp/repo \
  --mode two-way
```

### 3. 运行

```bash
gitfs once          # 只同步一次
gitfs run           # 常驻守护进程
gitfs status        # 查看配置与仓库状态
```

## Docker 部署

```bash
cd gitfs
export GIT_TOKEN=ghp_xxx
docker compose up -d --build
```

- 宿主机 `./data` 目录映射到容器内 `/data`，Git 内容会实时出现在宿主机上
- `restart: unless-stopped` 实现容器级开机自启
- 修改 `GITFS_SYNC_MODE` 为 `two-way` 即开启双向同步
- 若宿主机是 Linux 且遇到 `/data` 权限问题，先执行 `mkdir -p data && sudo chown -R 1000:1000 data`

也可以不用 compose：

```bash
docker build -t gitfs:latest .
docker run -d --name gitfs --restart unless-stopped \
  -v /Users/you/gitfs-data:/data \
  -e GITFS_GIT_URL="https://github.com/org/repo.git" \
  -e GITFS_GIT_BRANCH="main" \
  -e GITFS_GIT_TOKEN="ghp_xxx" \
  -e GITFS_SYNC_MODE="one-way" \
  gitfs:latest
```

## macOS 开机自启

需要先配置好 `~/.config/gitfs/config.toml`（可先运行安装脚本生成模板），然后：

```bash
chmod +x deploy/install-macos.sh
./deploy/install-macos.sh
```

脚本会：
1. 安装二进制到 `/usr/local/bin/gitfs`
2. 生成 `~/Library/LaunchAgents/com.gitfs.sync.plist`（`RunAtLoad` + `KeepAlive`）
3. 立即加载服务

常用操作：

```bash
launchctl list | grep com.gitfs.sync              # 查看状态
tail -f ~/.local/log/gitfs.err.log                # 查看日志
launchctl unload ~/Library/LaunchAgents/com.gitfs.sync.plist   # 停止
```

如果配置了 `local.link_path`，例如 `/Users/you/gitfs`，它就是指向实际同步目录的固定文件地址，可以直接用文件路径访问仓库中的文件。

## Linux 开机自启（systemd）

```bash
chmod +x deploy/install-linux.sh
sudo ./deploy/install-linux.sh
journalctl -u gitfs -f
```

## 同步行为说明

| 场景 | one-way（默认） | two-way |
| --- | --- | --- |
| 远端有新提交 | 自动拉取覆盖本地 | 自动拉取 |
| 本地文件被修改 | 下次同步时被远端覆盖（有警告日志） | 自动 commit + push |
| 本地新增的未跟踪文件 | 保留（不会被删除） | 自动 commit + push |
| 本地与远端同时修改同一文件 | 以远端为准 | 分叉时记录错误并停止自动推送，需手动解决冲突 |

单向模式适合“只读取远端内容到本地”的场景；双向模式适合“本地目录既是工作目录也是备份源”的场景。

Token 推荐使用最小权限的 Personal Access Token（需要仓库读写权限时开启 `repo` scope）。token 支持写在 `git.token`、环境变量，或 URL 中（`https://TOKEN@github.com/org/repo.git`），日志中会自动脱敏。

## 项目结构

```
gitfs/
├── Cargo.toml
├── src/
│   ├── main.rs       # CLI 入口
│   ├── config.rs       # 配置、环境变量、CLI 覆盖
│   ├── git.rs          # git2 封装：clone/fetch/commit/push/reset
│   └── sync.rs         # 单向/双向同步引擎、守护进程、状态输出
├── config.example.toml
├── Dockerfile
├── docker-compose.yml
└── deploy/             # launchd / systemd 安装脚本
```
