# GitFS

English | [简体中文](README.zh.md)

A filesystem sync daemon that maps a Git repository to a local directory, written in Rust.

- **One-way sync (default):** pulls the latest remote content to the local directory; local changes are overwritten.
- **Two-way sync:** local changes are automatically committed and pushed; remote changes are pulled back.
- Token authentication over HTTPS and ssh-agent support over SSH.
- Custom branch and configurable polling interval.
- One-command Docker deployment; autostart via macOS launchd or Linux systemd.
- On macOS, the synced directory can be exposed as a fixed "file address" through a symbolic link.

## One-Click Install

After cloning the repo, a single command handles dependency checks, building, installation, config generation, and autostart registration:

```bash
cd gitfs
./install.sh
```

Docker deployment is also a single command:

```bash
./install.sh --docker
```

`install.sh` will:

1. Detect macOS / Linux and automatically install Rust into the project's `.toolchain/` if missing (using the USTC mirror for speed).
2. Build `target/release/gitfs`.
3. Install the binary to `/usr/local/bin/gitfs` (override with `--prefix`).
4. Register a macOS launchd or Linux systemd service and generate a default config template.

Common options:

```bash
./install.sh --no-service                    # install only, no autostart service
./install.sh --skip-build                    # reuse an existing release binary
./install.sh --prefix ~/.local/bin           # change the install directory
./install.sh --config ~/my-gitfs.toml        # change the config path
./install.sh --help                          # show all options
```

After installation, edit the config with your real `git.url` and `token` to start syncing.

## Manual Installation

### 1. Build

```bash
cd gitfs
cargo build --release
```

The binary is produced at `target/release/gitfs`.

### 2. Generate and edit the config

```bash
./target/release/gitfs init -o gitfs.toml
vim gitfs.toml
```

Minimum required fields:

```toml
[git]
url = "https://github.com/your-org/your-repo.git"
branch = "main"          # custom branch
token = "ghp_xxx"
# proxy = "none"         # force a direct connection if the environment proxy is broken

[local]
path = "/Users/you/gitfs/repo"
link_path = "/Users/you/gitfs"   # optional: fixed file address (symlink)

[sync]
mode = "one-way"         # default; use "two-way" to enable bidirectional sync
interval_secs = 60
```

You can also run entirely through environment variables (useful for Docker):

| Variable | Description |
| --- | --- |
| `GITFS_GIT_URL` | Git repository URL |
| `GITFS_GIT_BRANCH` | Branch, defaults to `main` |
| `GITFS_GIT_TOKEN` / `GIT_TOKEN` | HTTPS token |
| `GITFS_GIT_PROXY` | Proxy: `auto` (default), `none` for a direct connection, or a proxy URL |
| `GITFS_LOCAL_PATH` | Local directory |
| `GITFS_LOCAL_LINK` | Local symlink path (optional) |
| `GITFS_SYNC_MODE` | `one-way` (default) or `two-way` |
| `GITFS_SYNC_INTERVAL` | Polling interval in seconds, defaults to 60 |
| `GITFS_CONFIG` | Explicit config file path |
| `RUST_LOG` | Log level, overrides `log.level` in the config |

Command-line arguments take the highest precedence, for example:

```bash
gitfs once \
  --url https://github.com/org/repo.git \
  --branch dev \
  --token ghp_xxx \
  --path /tmp/repo \
  --mode two-way
```

### 3. Run

```bash
gitfs once          # run a single sync
gitfs run           # run in the foreground
gitfs run -d        # run as a background daemon (recommended)
gitfs stop          # stop the background daemon
gitfs status        # show config, repository, and daemon status
gitfs logs          # show the log file path
```

### Background Mode and Logs

`gitfs run -d` (or `gitfs run --daemon`) detaches from the terminal and writes to:

| File | Default path |
| --- | --- |
| Log | `~/.local/log/gitfs/gitfs.log` |
| PID | `~/.local/log/gitfs/gitfs.pid` |

Change the directory with `--log-dir DIR` or the `GITFS_LOG_DIR` environment variable:

```bash
gitfs run -d --log-dir ~/my-logs/gitfs
tail -f ~/my-logs/gitfs/gitfs.log
gitfs status --log-dir ~/my-logs/gitfs
gitfs stop --log-dir ~/my-logs/gitfs
```

Log locations when running as a service:

- macOS launchd: `~/.local/log/gitfs.err.log` (stdout goes to `gitfs.out.log`)
- Linux systemd: `journalctl -u gitfs -f`
- Docker: `docker compose logs -f gitfs`

## Docker Deployment

```bash
cd gitfs
export GIT_TOKEN=ghp_xxx
docker compose up -d --build
```

- The host `./data` directory is mounted to `/data` in the container, so synced files appear directly on the host.
- `restart: unless-stopped` provides container-level autostart.
- Set `GITFS_SYNC_MODE` to `two-way` to enable bidirectional sync.
- On a Linux host, if you hit permission errors on `/data`, run `mkdir -p data && sudo chown -R 1000:1000 data` first.

You can also skip Compose:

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

## Autostart on macOS

Configure `~/.config/gitfs/config.toml` first (you can generate a template with the install script), then:

```bash
chmod +x deploy/install-macos.sh
./deploy/install-macos.sh
```

The script:

1. Installs the binary to `/usr/local/bin/gitfs`.
2. Creates `~/Library/LaunchAgents/com.gitfs.sync.plist` with `RunAtLoad` and `KeepAlive`.
3. Loads the service immediately.

Useful commands:

```bash
launchctl list | grep com.gitfs.sync              # check status
tail -f ~/.local/log/gitfs.err.log                # follow logs
launchctl unload ~/Library/LaunchAgents/com.gitfs.sync.plist   # stop the service
```

If `local.link_path` is set, e.g. `/Users/you/gitfs-link`, it becomes a fixed path pointing at the synced directory. Do **not** set it to a parent of `local.path`, since that would create a loop.

## Autostart on Linux (systemd)

```bash
chmod +x deploy/install-linux.sh
sudo ./deploy/install-linux.sh
journalctl -u gitfs -f
```

## Sync Behavior

| Scenario | one-way (default) | two-way |
| --- | --- | --- |
| Remote has new commits | Pulled and applied locally | Pulled and applied locally |
| Local tracked file is modified | Overwritten by remote content (with a warning) | Committed and pushed |
| New untracked local file | Kept (not deleted) | Committed and pushed |
| Same file changed on both sides | Remote wins | Push is rejected; resolve the conflict manually |

One-way mode is suited to read-only mirrors of a remote repository. Two-way mode is suited to directories that are both edited locally and synced remotely.

Use a Personal Access Token with the minimum required permissions (the `repo` scope is needed for private repositories). Tokens can be supplied via `git.token`, an environment variable, or the URL itself (`https://TOKEN@github.com/org/repo.git`); they are automatically masked in logs.

## Troubleshooting

### `Broken pipe` or `error receiving data from socket` during clone/fetch

gitfs automatically reads `HTTP_PROXY` / `HTTPS_PROXY` from the environment. If that proxy cannot reach the remote (for example, it returns 502), libgit2 loses the connection mid-clone.

Pick one of these fixes:

```bash
# 1. Force a direct connection in the config
#    gitfs.toml -> [git] -> proxy = "none"
gitfs run --config gitfs.toml --proxy none

# 2. Start without proxy environment variables
env -u HTTP_PROXY -u HTTPS_PROXY -u http_proxy -u https_proxy gitfs run

# 3. Specify a working proxy
gitfs run --proxy http://127.0.0.1:7890
```

In automatic proxy mode, gitfs retries failed network operations with 1s / 2s / 4s backoff and automatically tries a direct connection on later attempts. A partially cloned directory does not need to be deleted; the next sync completes it.

## Project Structure

```
gitfs/
├── Cargo.toml
├── src/
│   ├── main.rs           # CLI entry point, daemon mode, logs
│   ├── config.rs         # config, env vars, CLI overrides
│   ├── git.rs            # git2 wrapper: clone/fetch/commit/push/reset
│   └── sync.rs           # one-way/two-way engine, daemon loop, status
├── config.example.toml
├── install.sh            # one-click install (local / Docker)
├── Dockerfile
├── docker-compose.yml
└── deploy/               # launchd / systemd install scripts
```
