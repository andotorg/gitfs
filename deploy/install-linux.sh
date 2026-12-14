#!/usr/bin/env bash
# 在 Linux 上安装 gitfs 并注册 systemd 开机自启
set -euo pipefail

BIN="${GITFS_BIN:-./target/release/gitfs}"
PREFIX="${PREFIX:-/usr/local/bin}"
CONFIG_DIR="/etc/gitfs"
CONFIG_PATH="${CONFIG_PATH:-${CONFIG_DIR}/config.toml}"

command -v systemctl >/dev/null 2>&1 || { echo "需要 systemd 环境" >&2; exit 1; }
[[ -x "${BIN}" ]] || { echo "找不到 ${BIN}，请先 cargo build --release" >&2; exit 1; }

install -d "${CONFIG_DIR}" "$(dirname "${CONFIG_PATH}")"
install -m 755 "${BIN}" "${PREFIX}/gitfs"
if [[ ! -f "${CONFIG_PATH}" ]]; then
  "${PREFIX}/gitfs" init -o "${CONFIG_PATH}"
  echo ">>> 请先编辑 ${CONFIG_PATH}，修改后执行: sudo systemctl restart gitfs" >&2
fi

id -u gitfs >/dev/null 2>&1 || useradd --system --create-home gitfs

# 根据实际安装路径与配置路径生成 unit（gitfs.service 仅为模板参考）
UNIT_TMP="$(mktemp)"
cat > "${UNIT_TMP}" <<EOF
[Unit]
Description=gitfs - Git backed filesystem sync daemon
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=gitfs
Group=gitfs
Environment=RUST_LOG=info
ExecStart=${PREFIX}/gitfs run --config ${CONFIG_PATH}
Restart=always
RestartSec=5
KillSignal=SIGTERM

[Install]
WantedBy=multi-user.target
EOF
install -m 644 "${UNIT_TMP}" /etc/systemd/system/gitfs.service
rm -f "${UNIT_TMP}"

systemctl daemon-reload
systemctl enable gitfs
systemctl restart gitfs

systemctl status gitfs --no-pager || true
echo "  查看日志 : journalctl -u gitfs -f"
