#!/bin/bash
# Run a locally built app with anonymous playback metrics. No media paths,
# titles, command lines, subtitle text, or automatic file imports.
set -eu
cd "$(dirname "$0")/.."
target="${CARGO_TARGET_DIR:-$PWD/src-tauri/target}"
app="${1:-$target/fast/release/bundle/macos/DaoWave.app}"
if [[ ! -x "$app/Contents/MacOS/DaoWave" ]]; then
  echo "请先运行 ./build-mac.sh，或传入 DaoWave.app 的绝对路径" >&2
  exit 1
fi
if pgrep -x DaoWave >/dev/null; then
  echo "请先退出已打开的 DaoWave，再启动性能采样" >&2
  exit 1
fi
"$app/Contents/MacOS/DaoWave" --playback-metrics &
pid=$!
while kill -0 "$pid" 2>/dev/null; do
  ps -p "$pid" -o %cpu=,rss= | awk 'NF == 2 { printf "主进程 CPU %.1f%%  RSS %.1f MiB\n", $1, $2/1024 }'
  sleep 2
done
wait "$pid"
