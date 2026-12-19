#!/usr/bin/env bash
# xfileviewer 一键编译安装（Windows / Git Bash / MSYS2）
if [ -z "${BASH_VERSION:-}" ]; then
  exec bash "$0" "$@"
fi
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"

BUILD_ONLY=0

usage() {
  cat <<'EOF'
用法: ./install.sh [选项]  （Windows 上会执行本脚本）

  检查 Node / pnpm / Rust MSVC，下载 libmpv，编译 NSIS 安装包并安装。

  --build-only, -BuildOnly   只编译，不安装
  -h, --help, -Help           显示帮助

Windows 不提供 --bump-version；请用 Linux/macOS 的 ./install.sh 升版本。
EOF
}

log() { printf '\n==> %s\n' "$*"; }
die() { printf '错误: %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

while [[ $# -gt 0 ]]; do
  case "$1" in
    --build-only | -BuildOnly) BUILD_ONLY=1; shift ;;
    -h | --help | -Help) usage; exit 0 ;;
    --bump-version | --print-version | --skip-deps)
      die "Windows 不支持 $1（仅 Linux/macOS 的 ./install.sh 提供）"
      ;;
    *) die "未知选项: $1" ;;
  esac
done

node_major() {
  node -p "Number(process.versions.node.split('.')[0])"
}

ensure_node() {
  have node || die "未找到 node。请安装 Node.js 22+ 并重新打开终端"
  local major
  major="$(node_major)"
  (( major >= 22 )) || die "需要 Node.js 22+，当前: $(node -v)"
  log "Node $(node -v)"
}

ensure_pnpm() {
  local pin
  pin="$(node -p "JSON.parse(require('fs').readFileSync('package.json','utf8')).packageManager?.split('@')[1] || '10.18.3'")"
  if ! have pnpm; then
    have corepack || die "未找到 pnpm。请运行: corepack enable"
    log "通过 corepack 启用 pnpm@${pin}"
    corepack enable
    corepack prepare "pnpm@${pin}" --activate
  fi
  have pnpm || die "pnpm 不可用"
  log "pnpm $(pnpm -v)"
}

ensure_rust_msvc() {
  have rustc && have cargo || die "未找到 Rust MSVC 工具链（cargo / rustc）"
  if have rustup; then
    local tc
    tc="$(cd src-tauri && rustup show active-toolchain | awk '{print $1}')"
    [[ -n "$tc" ]] || die "无法解析 src-tauri 的 Rust 工具链"
    tc="${tc/-pc-windows-gnullvm/-pc-windows-msvc}"
    tc="${tc/-pc-windows-gnu/-pc-windows-msvc}"
    export RUSTUP_TOOLCHAIN="$tc"
    rustup run "$tc" rustc --version >/dev/null 2>&1 || rustup toolchain install "$tc" --profile minimal
    log "Rust 工具链: $RUSTUP_TOOLCHAIN"
  else
    log "NOTE: 未找到 rustup，使用 PATH 中的 rustc（需与 rust-toolchain.toml 一致时请安装 rustup）"
    rustc --version
  fi
  local target arch
  target="$(rustc -vV | awk '/^host:/{print $2}')"
  case "$target" in
    x86_64-pc-windows-msvc) arch=x64 ;;
    aarch64-pc-windows-msvc) arch=arm64 ;;
    i686-pc-windows-msvc) arch=x86 ;;
    *) die "需要 Windows MSVC 主机三元组，当前: ${target:-未知}" ;;
  esac
  export CARGO_TARGET_DIR="$ROOT/src-tauri/target"
  WIN_TARGET="$target"
  WIN_ARCH="$arch"
}

install_deps() {
  [[ -f pnpm-lock.yaml ]] || die "缺少 pnpm-lock.yaml"
  log "安装前端依赖"
  CI=true pnpm install --frozen-lockfile
  unset CI
}

build_installer() {
  log "编译 Windows 安装包"
  pnpm run tauri build --target "$WIN_TARGET" --bundles nsis
  local version installer
  version="$(node -p "JSON.parse(require('fs').readFileSync('src-tauri/tauri.conf.json','utf8')).version")"
  installer="$CARGO_TARGET_DIR/$WIN_TARGET/release/bundle/nsis/xfileviewer_${version}_${WIN_ARCH}-setup.exe"
  [[ -f "$installer" ]] || die "未找到安装包: $installer"
  printf '%s\n' "$installer"
}

run_nsis_silent() {
  local installer="$1"
  local win
  if command -v cygpath >/dev/null 2>&1; then
    win="$(cygpath -w "$installer")"
  else
    win="$(cd "$(dirname "$installer")" && pwd -W)"
    win="${win//\//\\}\\$(basename "$installer")"
  fi
  log "静默安装（请先关闭正在运行的 xfileviewer）"
  cmd.exe //c "start /wait \"\" \"$win\" /S"
}

ensure_node
ensure_pnpm
ensure_rust_msvc
log "准备内置视频解码器"
node scripts/prepare-native.mjs
install_deps
installer="$(build_installer)"
echo "Installer: $installer"
if [[ "$BUILD_ONLY" -eq 1 ]]; then
  log "已跳过安装（--build-only）"
  exit 0
fi
run_nsis_silent "$installer"
log "安装完成，可从开始菜单打开 xfileviewer"