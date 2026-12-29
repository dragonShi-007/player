#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
arch=${1:-amd64}
case "$arch" in amd64|arm64) ;; *) echo '请选择 amd64 或 arm64' >&2; exit 2;; esac
if [[ ${2:-local} != local ]]; then echo '仅支持本地模型镜像' >&2; exit 2; fi
tag="daowave-nas:local"
archive="daowave-nas-$arch-local.tar.gz"
options=()
if [[ -n "${BUILD_CA:-}" ]]; then options+=(--secret "id=build_ca,src=$BUILD_CA"); fi
npm ci
npm run build:nas
docker buildx build --platform "linux/$arch" \
  ${options[@]+"${options[@]}"} --load -t "$tag" .
docker image save "$tag" | gzip -1 > "$archive.tmp"
mv "$archive.tmp" "$archive"
echo "已生成 $archive，请一并复制 nas/compose.yaml 和 nas/ai.example.json"
