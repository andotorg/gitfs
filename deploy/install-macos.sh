#!/usr/bin/env bash
# 在 macOS 上安装 gitfs 并注册 launchd 开机自启
set -euo pipefail

BIN="${GITFS_BIN:-./target/release/gitfs}"
PREFIX="${PREFIX:-/usr/local/bin}"
CONFIG_DIR="${HOME}/.config/gitfs"
CONFIG_PATH="${CONFIG_PATH:-${CONFIG_DIR}/config.toml}"
LOG_DIR="${HOME}/.local/log"
LABEL="com.gitfs.sync"
PLIST="${HOME}/Library/LaunchAgents/${LABEL}.plist"

if [[ ! -x "${BIN}" ]]; then
  echo "找不到可执行文件 ${BIN}，请先运行: cargo build --release" >&2
  exit 1
fi

install -d "${PREFIX}" "$(dirname "${CONFIG_PATH}")" "${LOG_DIR}" "${HOME}/Library/LaunchAgents"
install -m 755 "${BIN}" "${PREFIX}/gitfs"

if [[ ! -f "${CONFIG_PATH}" ]]; then
  "${PREFIX}/gitfs" init -o "${CONFIG_PATH}"
  echo
  echo ">>> 请先编辑 ${CONFIG_PATH} 填写 git.url / git.token / local.path"
  echo ">>> 编辑完成后执行: launchctl unload ${PLIST} && launchctl load ${PLIST}"
  echo
fi

cat > "${PLIST}" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>${LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>${PREFIX}/gitfs</string>
        <string>run</string>
        <string>--config</string>
        <string>${CONFIG_PATH}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <true/>
    <key>EnvironmentVariables</key>
    <dict>
        <key>RUST_LOG</key>
        <string>info</string>
    </dict>
    <key>StandardOutPath</key>
    <string>${LOG_DIR}/gitfs.out.log</string>
    <key>StandardErrorPath</key>
    <string>${LOG_DIR}/gitfs.err.log</string>
</dict>
</plist>
EOF

launchctl unload "${PLIST}" 2>/dev/null || true
launchctl load "${PLIST}"

echo "gitfs 已安装并设置为开机自启"
echo "  二进制   : ${PREFIX}/gitfs"
echo "  配置     : ${CONFIG_PATH}"
echo "  日志     : ${LOG_DIR}/gitfs.err.log"
echo "  查看状态 : launchctl list | grep ${LABEL}"
echo "  停止服务 : launchctl unload ${PLIST}"
