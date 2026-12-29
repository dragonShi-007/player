#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
arch=${1:-amd64}
mode=${2:-local}
case "$arch" in amd64|arm64) ;; *) echo '请选择 amd64 或 arm64' >&2; exit 2;; esac
case "$mode" in local) local_ai=1;; remote) local_ai=0;; *) echo '请选择 local 或 remote' >&2; exit 2;; esac
tag="daowave-nas:$mode"
archive="daowave-nas-$arch-$mode.tar.gz"
options=()
if [[ -n "${BUILD_CA:-}" ]]; then options+=(--secret "id=build_ca,src=$BUILD_CA"); fi
npm ci
npm run build:nas
docker buildx build --platform "linux/$arch" --build-arg "LOCAL_AI=$local_ai" \
  ${options[@]+"${options[@]}"} --load -t "$tag" .
docker image save "$tag" | gzip -1 > "$archive.tmp"
mv "$archive.tmp" "$archive"
echo "已生成 $archive，请一并复制 nas/compose.yaml 和 nas/ai.example.json"
