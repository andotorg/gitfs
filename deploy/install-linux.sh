#!/usr/bin/env bash
# 在 Linux 上安装 gitfs 并注册 systemd 开机自启
set -euo pipefail

BIN="${GITFS_BIN:-./target/release/gitfs}"
PREFIX="${PREFIX:-/usr/local/bin}"
CONFIG_DIR="/etc/gitfs"

command -v systemctl >/dev/null 2>&1 || { echo "需要 systemd 环境" >&2; exit 1; }
[[ -x "${BIN}" ]] || { echo "找不到 ${BIN}，请先 cargo build --release" >&2; exit 1; }

install -d "${CONFIG_DIR}"
install -m 755 "${BIN}" "${PREFIX}/gitfs"
if [[ ! -f "${CONFIG_DIR}/config.toml" ]]; then
  "${PREFIX}/gitfs" init -o "${CONFIG_DIR}/config.toml"
  echo ">>> 请先编辑 ${CONFIG_DIR}/config.toml，然后重新运行本脚本" >&2
fi

id -u gitfs >/dev/null 2>&1 || useradd --system --create-home gitfs
install -m 644 "$(dirname "$0")/gitfs.service" /etc/systemd/system/gitfs.service

systemctl daemon-reload
systemctl enable gitfs
systemctl restart gitfs

systemctl status gitfs --no-pager || true
echo "  查看日志 : journalctl -u gitfs -f"
