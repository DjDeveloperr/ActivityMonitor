#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="${HOME}/.local/bin"
APP_DIR="${HOME}/.local/share/applications"
ICON_DIR="${HOME}/.local/share/icons/hicolor/scalable/apps"

echo "Building Activity Monitor (release)..."
cargo build --release --manifest-path "${ROOT_DIR}/Cargo.toml"

mkdir -p "${BIN_DIR}" "${APP_DIR}" "${ICON_DIR}"
install -m 755 "${ROOT_DIR}/target/release/activity-monitor" "${BIN_DIR}/activity-monitor"
install -m 644 "${ROOT_DIR}/packaging/activity-monitor.desktop" "${APP_DIR}/com.djdeveloperr.ActivityMonitor.desktop"
install -m 644 "${ROOT_DIR}/packaging/activity-monitor.svg" "${ICON_DIR}/com.djdeveloperr.ActivityMonitor.svg"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "${APP_DIR}" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "${HOME}/.local/share/icons/hicolor" >/dev/null 2>&1 || true
fi

echo "Installed:"
echo "  Binary:  ${BIN_DIR}/activity-monitor"
echo "  Desktop: ${APP_DIR}/com.djdeveloperr.ActivityMonitor.desktop"
echo "  Icon:    ${ICON_DIR}/com.djdeveloperr.ActivityMonitor.svg"
