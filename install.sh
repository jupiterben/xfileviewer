#!/usr/bin/env bash
# 一键安装入口 → install-unix.sh（Linux/macOS）或 install_windows.sh（Windows bash）
if [ -z "${BASH_VERSION:-}" ]; then
  if command -v bash >/dev/null 2>&1; then
    exec bash "$0" "$@"
  fi
  echo "错误: 需要 bash" >&2
  exit 1
fi

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

case "$(uname -s)" in
  Darwin | Linux) exec bash "$ROOT/install-unix.sh" "$@" ;;
  MINGW* | MSYS* | CYGWIN*) exec bash "$ROOT/install_windows.sh" "$@" ;;
  *)
    if [[ "${OS:-}" == "Windows_NT" ]] && command -v cmd.exe >/dev/null 2>&1; then
      exec bash "$ROOT/install_windows.sh" "$@"
    fi
    echo "错误: 不支持的操作系统: $(uname -s)" >&2
    exit 1
    ;;
esac
