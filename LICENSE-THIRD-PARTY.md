# 第三方组件许可

源码仓库不附带推理程序或大模型权重。完整桌面版在构建时使用 Python、PyInstaller、faster-whisper、CTranslate2、ONNX Runtime、Silero VAD、PyAV（包含 FFmpeg 库）、llama-cpp-python、llama.cpp 以及相关依赖。Windows 版还包含 WebView2 离线安装程序。

模型来源为 `dropbox-dash/faster-whisper-large-v3-turbo`（基于 OpenAI Whisper 的 CTranslate2 转换，MIT）和 Google 开发的 `unsloth/gemma-3-12b-it-GGUF`。具体锁定版本、文件名和校验值见 `worker/model-pack.json`。Gemma 3 受 Google Gemma Terms of Use 约束；若分发模型或其衍生物，需附上条款副本和要求的 Notice，并将用途限制纳入适用协议。正式分发安装包、离线模型包或自建下载镜像前，应核对并满足模型条款、上游模型卡和其他依赖的许可要求。本文件不是完整的分发许可清单。
