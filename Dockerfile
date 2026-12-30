ARG PYTHON_IMAGE=docker.m.daocloud.io/library/python:3.11-slim-bookworm@sha256:239247b4474bd06f64928957080b8b3f0e6b889288c1d1c9cbe77ad489628254
FROM ${PYTHON_IMAGE}
ARG PIP_INDEX_URL=https://pypi.tuna.tsinghua.edu.cn/simple
ENV PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1 HOME=/tmp HF_HUB_OFFLINE=1
WORKDIR /app
COPY nas/requirements.txt nas/local.txt nas/
RUN --mount=type=secret,id=build_ca \
    set -eu; if [ -f /run/secrets/build_ca ]; then export PIP_CERT=/run/secrets/build_ca; fi; \
    python -m pip install --disable-pip-version-check --retries 4 --no-cache-dir --no-compile --only-binary=:all: -r nas/requirements.txt -r nas/local.txt; \
    python -c 'import faster_whisper'
RUN --mount=type=bind,target=/source cp -r /source/dist-nas /source/worker /source/nas . && chmod -R a+rX dist-nas worker nas

USER 1000:1000
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s CMD python -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:8080/healthz',timeout=3)"
CMD ["python", "-m", "nas.server"]
