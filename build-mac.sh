#!/bin/bash
# Compatible with /bin/bash 3.2 shipped with macOS.
set -euo pipefail
cd "$(dirname "$0")"

fail() { printf '构建失败，%s\n' "$*" >&2; exit 1; }
usage() {
  cat <<'HELP'
用法  ./build-mac.sh [--check] [--fast] [--open] [--mlx | --no-mlx] [--lite]
      ./build-mac.sh --verify-only
  默认         在 Apple Silicon 上构建原生 DaoWave.app 和 DMG，macOS 14+ 启用 MLX
  --fast       本机快速构建，仅生成 .app，使用独立的 Rust 增量编译目录
  --open       快速构建并直接打开 .app，已包含 --fast
  --cache      统计构建缓存磁盘占用
  --clean-cache [work|downloads|python|rust|all] [--yes] 默认预览 work，追加 --yes 执行清理
  --check      仅检查本机工具，不安装依赖或打包
  --verify-only 检查现有应用架构、签名和 DMG，不安装依赖或重新打包
  --mlx        强制启用 MLX，需要 macOS 14+
  --no-mlx     构建标准版，支持 macOS 12+
  --lite       引擎单独分发，仍会构建并校验引擎
  -h, --help   显示帮助
可设置 PYTHON 指定原生 arm64 Python 3.11 的路径。
HELP
}

case "${1:-}" in
  --cache) shift; exec node scripts/build-cache.mjs status "$@" ;;
  --clean-cache) shift; exec node scripts/build-cache.mjs clean "$@" ;;
esac

check=0
fast=0
launch=0
verify_only=0
SECONDS=0
task=desktop:build
mlx=auto
for arg in "$@"; do
  case "$arg" in
    -h|--help) usage; exit 0 ;;
    --check) check=1 ;;
    --fast) fast=1 ;;
    --open) fast=1; launch=1 ;;
    --verify-only) verify_only=1 ;;
    --lite) task=desktop:lite ;;
    --mlx|--no-mlx)
      [[ "$mlx" = auto ]] || fail '请只指定一次 --mlx 或 --no-mlx'
      if [[ "$arg" = --mlx ]]; then mlx=1; else mlx=0; fi ;;
    *) usage >&2; fail "无法识别参数 $arg" ;;
  esac
done

if (( verify_only && $# > 1 )); then fail '--verify-only 请单独使用'; fi
[[ "$(uname -s)" = Darwin ]] || fail '请在 M 系列 Mac 上运行'
[[ "$(uname -m)" = arm64 ]] || fail '需要 arm64 终端，请关闭 Rosetta 后重试'
version=$(sw_vers -productVersion)
major=${version%%.*}
(( major >= 12 )) || fail '需要 macOS 12 或更高版本'
if [[ "$mlx" = auto ]]; then
  if (( major >= 14 )); then mlx=1; else mlx=0; fi
fi
if [[ "$mlx" = 1 ]] && (( major < 14 )); then fail 'MLX 需要 macOS 14+，可使用 --no-mlx'; fi
export PLAYER_MLX="$mlx"

# Homebrew's versioned Node is keg-only. Respect an existing compatible Node first.
export PATH="$PATH:/opt/homebrew/bin:$HOME/.cargo/bin"
valid_node() {
  node -e 'const [major, minor] = process.versions.node.split(".").map(Number)
    process.exit(process.arch === "arm64" && (major > 22 || major === 22 && minor >= 15) ? 0 : 1)' 2>/dev/null
}
if ! valid_node; then
  export PATH="/opt/homebrew/opt/node@22/bin:$PATH"
  valid_node || fail '需要 arm64 Node.js 22.15+，请执行 brew install node@22'
fi
# Resolve relative paths once so Cargo and the post-build checks use the same output.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/src-tauri/target}"
if [[ "$CARGO_TARGET_DIR" != /* ]]; then export CARGO_TARGET_DIR="$PWD/$CARGO_TARGET_DIR"; fi

# Keep the test app and its Cargo profile separate from release artifacts.
if (( fast )); then
  export CARGO_TARGET_DIR="$CARGO_TARGET_DIR/fast"
  export CARGO_PROFILE_RELEASE_LTO=off
  export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
  export CARGO_PROFILE_RELEASE_OPT_LEVEL=1
  export CARGO_PROFILE_RELEASE_INCREMENTAL=true
fi

app_path="$CARGO_TARGET_DIR/release/bundle/macos/DaoWave.app"
verify_bundle() {
  local bundle="$CARGO_TARGET_DIR/release/bundle"
  local app="$app_path"
  local executable="$app/Contents/MacOS/DaoWave"
  local archs app_version dmg
  [[ -f "$executable" && -s "$executable" && -x "$executable" ]] || fail "应用主程序缺失、为空或不可执行：$executable"
  # Apple lipo interprets every argument after -verify_arch as an architecture.
  if ! lipo "$executable" -verify_arch arm64; then
    archs=$(lipo -archs "$executable") || fail "无法读取应用架构：$executable"
    fail "应用不包含 arm64，实际架构为 $archs：$executable"
  fi
  if (( fast )); then
    printf '本机快速构建完成，未制作 DMG\n%s\n' "$app"
    return
  fi
  app_version=$(node -p "require('./src-tauri/tauri.conf.json').version")
  dmg="$bundle/dmg/DaoWave_${app_version}_aarch64.dmg"
  [[ -f "$dmg" && -s "$dmg" ]] || fail "安装包缺失或为空：$dmg"
  if (( verify_only )); then
    codesign --verify --deep --strict "$app" || fail "应用签名校验失败：$app"
    hdiutil verify "$dmg" || fail "磁盘映像校验失败：$dmg"
    echo '已有 arm64 应用和 DMG 校验通过'
  else
    echo '构建完成'
  fi
  printf '%s\n%s\n' "$app" "$dmg"
}
if (( verify_only )); then verify_bundle; exit 0; fi

xcrun --find swiftc >/dev/null 2>&1 && xcrun --find clang++ >/dev/null 2>&1 && xcrun --sdk macosx --show-sdk-path >/dev/null 2>&1 ||
  fail '未找到 macOS SDK、Swift 或 clang++，请执行 xcode-select --install'
command -v cmake >/dev/null || fail '请执行 brew install cmake'
command -v npm >/dev/null || fail '未找到 npm，请检查 Node.js 安装'
export RUSTUP_DIST_SERVER="${RUSTUP_DIST_SERVER:-https://rsproxy.cn}"
export RUSTUP_UPDATE_ROOT="${RUSTUP_UPDATE_ROOT:-https://rsproxy.cn/rustup}"
rust=$(rustc -vV 2>/dev/null) || fail '请通过 https://rustup.rs 安装 Rust stable'
command -v cargo >/dev/null || fail '未找到 cargo，请检查 Rust 安装'
[[ "$rust" = *'host: aarch64-apple-darwin'* ]] || fail '请使用原生 aarch64-apple-darwin Rust 工具链'
rust_version=$(printf '%s\n' "$rust" | awk '/^release: / {print $2}')
IFS=. read -r rust_major rust_minor rest <<< "$rust_version"
(( rust_major > 1 || (rust_major == 1 && rust_minor >= 94) )) || fail '需要 Rust 1.94+，请执行 rustup update stable'

valid_python() {
  "$1" -c 'import sys, platform, venv; sys.exit(sys.version_info[:2] != (3, 11) or platform.machine() != "arm64")' 2>/dev/null
}
if [[ -z "${PYTHON:-}" ]]; then
  cached_python=".runtime-cache/python-arm64"
  if [[ "$mlx" = 1 ]]; then cached_python="$cached_python-mlx"; fi
  if valid_python "$cached_python/bin/python"; then
    PYTHON="$PWD/$cached_python/bin/python"
  elif valid_python python3.11; then
    PYTHON=$(command -v python3.11)
  elif command -v uv >/dev/null; then
    PYTHON=$(uv python find --no-python-downloads 3.11 2>/dev/null || true)
  fi
fi
valid_python "${PYTHON:-}" || fail '需要 arm64 Python 3.11。请执行 brew install python@3.11，或用 PYTHON 指定解释器'
export PYTHON
printf 'macOS %s arm64 · Node %s · Rust %s · Python %s\n' "$version" "$(node -v)" "$rust_version" "$PYTHON"
printf '构建任务 %s · PLAYER_MLX=%s\n' "$task" "$mlx"
if (( check )); then echo '环境检查通过'; exit 0; fi

export PIP_INDEX_URL="${PIP_INDEX_URL:-https://pypi.tuna.tsinghua.edu.cn/simple}"
export PIP_RETRIES="${PIP_RETRIES:-4}"
export CARGO_NET_RETRY="${CARGO_NET_RETRY:-5}"
export NODE_USE_ENV_PROXY="${NODE_USE_ENV_PROXY:-1}"
printf '环境检查完成，用时 %s 秒\n' "$SECONDS"
if (( fast )); then
  echo '本机快速模式，首次使用需编译 Rust 依赖，之后复用增量缓存。'
  npm run "$task" -- --fast
else
  npm run "$task"
fi

verify_bundle
printf '总用时 %s 分 %s 秒\n' "$((SECONDS / 60))" "$((SECONDS % 60))"
if [[ "$task" = desktop:lite ]]; then
  printf '配套引擎  %s/src-tauri/binaries/learning-engine-aarch64-apple-darwin\n' "$PWD"
fi
if (( launch )); then
  # A second instance would just focus the running copy, hiding the new build.
  if pgrep -u "$UID" -x DaoWave >/dev/null 2>&1; then
    printf 'DaoWave 已在运行。请按 ⌘Q 退出后执行以下命令打开新版本。\nopen %q\n' "$app_path"
  else
    open "$app_path" || fail "构建已完成，无法自动打开 $app_path"
  fi
fi
