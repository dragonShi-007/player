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
# Defaults live in Dockerfile so direct Buildx invocations use the same mirrors.
if [[ -n "${DAOWAVE_PYTHON_IMAGE:-}" ]]; then options+=(--build-arg "PYTHON_IMAGE=$DAOWAVE_PYTHON_IMAGE"); fi
if [[ -n "${DAOWAVE_NAS_PIP_INDEX:-}" ]]; then options+=(--build-arg "PIP_INDEX_URL=$DAOWAVE_NAS_PIP_INDEX"); fi
npm ci --prefer-offline --fetch-retries=4 --no-audit --no-fund
npm run build:nas
docker buildx build --platform "linux/$arch" \
  ${options[@]+"${options[@]}"} --load -t "$tag" .
docker image save "$tag" | gzip -1 > "$archive.tmp"
mv "$archive.tmp" "$archive"
echo "已生成 $archive，请一并复制 nas/compose.yaml 和 nas/ai.example.json"
