#!/usr/bin/env bash
# gitfs 一键安装脚本：自动检查依赖、构建、安装、生成配置并注册开机自启。
# 用法：./install.sh [选项]
#   无参数        本地原生安装（macOS / Linux）
#   --docker      Docker 部署（构建镜像 + 启动容器）
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
OS="$(uname -s | tr '[:upper:]' '[:lower:]')"

PREFIX="${PREFIX:-/usr/local/bin}"
CONFIG_PATH="${CONFIG_PATH:-}"
NO_SERVICE=0
SKIP_BUILD=0
DOCKER_MODE=0
BIN=""

log()  { printf '\033[0;36m[gitfs]\033[0m %s\n' "$*"; }
ok()   { printf '\033[0;32m[gitfs]\033[0m %s\n' "$*"; }
warn() { printf '\033[0;33m[gitfs]\033[0m %s\n' "$*" >&2; }
die()  { printf '\033[0;31m[gitfs]\033[0m %s\n' "$*" >&2; exit 1; }

usage() {
  cat <<'EOF'
gitfs 一键安装脚本

用法:
  ./install.sh [选项]

选项:
  --docker              使用 Docker 部署（构建镜像并后台启动容器）
  --no-service          只安装二进制和配置，不注册开机自启
  --skip-build          跳过构建，使用已有的 target/release/gitfs
  --prefix DIR          二进制安装目录（默认 /usr/local/bin）
  --config FILE         配置文件路径（默认：mac ~/.config/gitfs/config.toml，Linux /etc/gitfs/config.toml）
  -h, --help            显示帮助

示例:
  ./install.sh                                  # 本地一键安装 + 开机自启
  ./install.sh --docker                         # Docker 一键部署
  ./install.sh --no-service --prefix ~/.local/bin  # 只安装，不注册服务

环境变量:
  PREFIX, CONFIG_PATH   等价于同名命令行选项
  RUSTUP_DIST_SERVER    自定义 Rust 镜像源（默认 USTC 镜像）
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --docker)     DOCKER_MODE=1; shift ;;
    --no-service) NO_SERVICE=1; shift ;;
    --skip-build) SKIP_BUILD=1; shift ;;
    --prefix)     PREFIX="${2:?--prefix 需要参数}"; shift 2 ;;
    --config)     CONFIG_PATH="${2:?--config 需要参数}"; shift 2 ;;
    -h|--help)    usage; exit 0 ;;
    *)            die "未知参数: $1（使用 --help 查看用法）" ;;
  esac
done

# ---------- 通用工具 ----------

mkdir_p() {
  local dir="$1"
  [[ -d "$dir" ]] && return 0
  mkdir -p "$dir" 2>/dev/null && return 0
  sudo mkdir -p "$dir"
}

install_file() {
  local src="$1" dst="$2" mode="$3"
  install -m "$mode" "$src" "$dst" 2>/dev/null && return 0
  sudo install -m "$mode" "$src" "$dst"
}

find_cargo() {
  if command -v cargo >/dev/null 2>&1; then
    command -v cargo
    return 0
  fi
  if [[ -x "$ROOT/.toolchain/cargo/bin/cargo" ]]; then
    echo "$ROOT/.toolchain/cargo/bin/cargo"
    return 0
  fi
  return 1
}

rust_target_arch() {
  case "$(uname -m)" in
    x86_64|amd64)
      [[ "$OS" == darwin ]] && echo x86_64-apple-darwin || echo x86_64-unknown-linux-gnu ;;
    arm64|aarch64)
      [[ "$OS" == darwin ]] && echo aarch64-apple-darwin || echo aarch64-unknown-linux-gnu ;;
    *) die "不支持的 CPU 架构: $(uname -m)" ;;
  esac
}

ensure_rust() {
  if CARGO_BIN="$(find_cargo)"; then
    log "使用 Rust: $($CARGO_BIN --version)"
    if [[ "$CARGO_BIN" == "$ROOT/.toolchain/cargo/bin/cargo" ]]; then
      export CARGO_HOME="$ROOT/.toolchain/cargo"
      export RUSTUP_HOME="$ROOT/.toolchain/rustup"
    fi
    return
  fi

  log "未检测到 Rust，开始自动安装到项目目录 .toolchain/"
  local toolchain="$ROOT/.toolchain"
  local dist="${RUSTUP_DIST_SERVER:-https://mirrors.ustc.edu.cn/rust-static}"
  local tmpdir
  tmpdir="$(mktemp -d)"

  if ! curl -fsSL "${dist}/rustup/dist/$(rust_target_arch)/rustup-init" -o "$tmpdir/rustup-init"; then
    rm -rf "$tmpdir"
    die "下载 Rust 安装器失败，请检查网络或设置 RUSTUP_DIST_SERVER"
  fi

  chmod +x "$tmpdir/rustup-init"
  if ! CARGO_HOME="$toolchain/cargo" \
       RUSTUP_HOME="$toolchain/rustup" \
       RUSTUP_DIST_SERVER="$dist" \
       RUSTUP_UPDATE_ROOT="${RUSTUP_UPDATE_ROOT:-${dist}/rustup}" \
       "$tmpdir/rustup-init" -y --profile minimal --default-toolchain stable --no-modify-path; then
    rm -rf "$tmpdir"
    die "Rust 安装失败"
  fi
  rm -rf "$tmpdir"

  export CARGO_HOME="$toolchain/cargo"
  export RUSTUP_HOME="$toolchain/rustup"
  CARGO_BIN="$toolchain/cargo/bin/cargo"
  ok "Rust 安装完成: $($CARGO_BIN --version)"
}

build_binary() {
  cd "$ROOT"
  if [[ $SKIP_BUILD -eq 1 && -x target/release/gitfs ]]; then
    log "跳过构建，使用已有二进制"
  else
    log "正在构建 release 二进制（首次构建需要几分钟）..."
    "$CARGO_BIN" build --release || die "构建失败"
  fi
  BIN="$ROOT/target/release/gitfs"
  [[ -x "$BIN" ]] || die "未找到构建产物: $BIN"
  ok "二进制就绪: $BIN"
}

default_config_path() {
  if [[ "$OS" == darwin ]]; then
    echo "$HOME/.config/gitfs/config.toml"
  else
    echo "/etc/gitfs/config.toml"
  fi
}

prepare_config() {
  if [[ -z "$CONFIG_PATH" ]]; then
    CONFIG_PATH="$(default_config_path)"
  fi

  if [[ -f "$CONFIG_PATH" ]]; then
    log "配置文件已存在，保留原配置: $CONFIG_PATH"
  else
    mkdir_p "$(dirname "$CONFIG_PATH")"
    "$BIN" init -o "$CONFIG_PATH" || die "生成配置文件失败: $CONFIG_PATH"
    ok "已生成配置模板: $CONFIG_PATH"
    CONFIG_CREATED=1
  fi
}

register_service() {
  [[ $NO_SERVICE -eq 1 ]] && { log "已跳过服务注册（--no-service）"; return; }

  local script env_args
  if [[ "$OS" == darwin ]]; then
    script="$ROOT/deploy/install-macos.sh"
  elif [[ "$OS" == linux ]]; then
    script="$ROOT/deploy/install-linux.sh"
  else
    warn "不支持的系统 $OS，跳过开机自启注册"
    return
  fi
  [[ -f "$script" ]] || die "找不到部署脚本: $script"
  chmod +x "$script"

  env_args=(env GITFS_BIN="$BIN" PREFIX="$PREFIX" CONFIG_PATH="$CONFIG_PATH")
  log "注册开机自启服务..."
  if [[ "$OS" == linux && "$(id -u)" -ne 0 ]]; then
    sudo "${env_args[@]}" "$script" || die "服务注册失败（可尝试用 sudo 运行本脚本）"
  else
    "${env_args[@]}" "$script" || die "服务注册失败"
  fi
  SERVICE_REGISTERED=1
  ok "开机自启已注册"
}

install_local() {
  log "平台: $OS / $(uname -m)"
  ensure_rust
  build_binary

  log "安装二进制到 $PREFIX"
  mkdir_p "$PREFIX"
  install_file "$BIN" "$PREFIX/gitfs" 755

  prepare_config
  register_service

  echo
  ok "gitfs 安装完成"
  echo "  二进制   : $PREFIX/gitfs"
  echo "  配置     : $CONFIG_PATH"
  if [[ "${CONFIG_CREATED:-0}" -eq 1 ]]; then
    echo
    warn "请先编辑配置，填写真实的仓库地址与 Token："
    echo "    $CONFIG_PATH"
    if [[ "${SERVICE_REGISTERED:-0}" -eq 1 ]]; then
      echo "  修改后重启服务使配置生效："
      if [[ "$OS" == darwin ]]; then
        echo "    launchctl unload ~/Library/LaunchAgents/com.gitfs.sync.plist"
        echo "    launchctl load ~/Library/LaunchAgents/com.gitfs.sync.plist"
      else
        echo "    sudo systemctl restart gitfs"
      fi
    fi
  fi
  echo
  echo "  常用命令 : gitfs once / gitfs run / gitfs status"
}

install_docker() {
  command -v docker >/dev/null 2>&1 || die "未安装 Docker，请先安装 Docker Desktop"
  docker compose version >/dev/null 2>&1 || die "需要 Docker Compose v2（docker compose）"

  cd "$ROOT"

  if [[ ! -f .env ]]; then
    cat > .env <<'EOF'
# 把下面的占位符替换成真实的 Personal Access Token
GIT_TOKEN=your-personal-access-token
EOF
    ok "已生成 .env 模板（请填写 GIT_TOKEN）"
  fi

  mkdir -p data
  if [[ "$OS" == linux ]]; then
    if command -v sudo >/dev/null 2>&1; then
      sudo chown -R 1000:1000 data 2>/dev/null || warn "请手动确保 data 目录对 uid 1000 可写"
    fi
  fi

  log "正在构建并启动 Docker 容器..."
  docker compose up -d --build || die "Docker 部署失败"
  docker compose ps

  echo
  ok "gitfs 已在 Docker 中启动"
  echo "  宿主机目录 : $ROOT/data"
  echo "  环境变量   : $ROOT/.env（请填写 GIT_TOKEN）"
  echo "  编辑仓库   : $ROOT/docker-compose.yml 中的 GITFS_GIT_URL / GITFS_GIT_BRANCH"
  echo "  修改后执行 : cd $ROOT && docker compose up -d"
  echo "  查看日志   : docker compose logs -f gitfs"
}

if [[ $DOCKER_MODE -eq 1 ]]; then
  install_docker
else
  install_local
fi
