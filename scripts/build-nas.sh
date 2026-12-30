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
base="${DAOWAVE_PYTHON_IMAGE:-}"
# The Docker driver can use an existing Docker Hub pull of the exact same manifest.
if [[ -z "$base" ]] && docker buildx inspect 2>/dev/null | grep -Eq '^Driver:[[:space:]]+docker$'; then
  digest=$(sed -n 's/^ARG PYTHON_IMAGE=.*@\(sha256:[0-9a-f]*\)$/\1/p' Dockerfile)
  if [[ -n "$digest" && "$(docker image inspect "python@$digest" --format '{{.Os}}/{{.Architecture}}' 2>/dev/null || true)" = "linux/$arch" ]]; then
    echo "复用本机已校验的 Python 基础镜像 linux/$arch"
    base="python@$digest"
  fi
fi
if [[ -n "$base" ]]; then options+=(--build-arg "PYTHON_IMAGE=$base"); fi
if [[ -n "${DAOWAVE_NAS_PIP_INDEX:-}" ]]; then options+=(--build-arg "PIP_INDEX_URL=$DAOWAVE_NAS_PIP_INDEX"); fi
node scripts/ensure-node.mjs
npm run build:nas
docker buildx build --platform "linux/$arch" \
  ${options[@]+"${options[@]}"} --load -t "$tag" .
docker image save "$tag" | gzip -1 > "$archive.tmp"
mv "$archive.tmp" "$archive"
echo "已生成 $archive，请一并复制 nas/compose.yaml 和 nas/ai.example.json"
