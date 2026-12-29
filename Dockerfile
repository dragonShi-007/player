FROM python:3.11-slim-bookworm
ENV PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1 HOME=/tmp HF_HUB_OFFLINE=1
WORKDIR /app
ARG LOCAL_AI=1
COPY nas/requirements.txt nas/local.txt nas/
RUN --mount=type=secret,id=build_ca \
    set -eu; if [ -f /run/secrets/build_ca ]; then export PIP_CERT=/run/secrets/build_ca; fi; \
    case "$LOCAL_AI" in 1) set -- -r nas/local.txt ;; 0) set -- ;; *) exit 2 ;; esac; \
    python -m pip install --no-cache-dir --no-compile --only-binary=:all: -r nas/requirements.txt "$@"; \
    if [ "$LOCAL_AI" = 1 ]; then python -c 'import faster_whisper'; fi
RUN --mount=type=bind,target=/source cp -r /source/dist-nas /source/worker /source/nas . && chmod -R a+rX dist-nas worker nas

USER 1000:1000
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s CMD python -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:8080/healthz',timeout=3)"
CMD ["python", "-m", "nas.server"]
