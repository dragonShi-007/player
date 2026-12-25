# 双语视频播放器

使用 Vue 和 Tauri 播放本地视频。视频直接从原文件读取，不导入媒体库。字幕和播放状态只保留在当前会话中；关闭视频前可导出 SRT。

## 安装和使用（完整桌面版）

1. Windows x64 运行 `.exe` 安装包；Mac 选择 Apple Silicon 或 Intel 对应的 `.dmg`，把应用拖到「应用程序」。Windows 安装包包含 WebView2 离线安装器。
2. 打开播放器，点击顶栏「本地 AI → 一键安装」。完整包已内置推理引擎和音频解码器；macOS 使用 Metal 加速。用户不用装 Python、FFmpeg、Ollama，也不用配置环境变量。
3. 首次安装下载约 10.1 GB（Whisper Large V3 Turbo + Google Gemma 3 12B Q5_K_M），建议至少留出 13 GB 磁盘空间。32 GB 内存足以运行这组本地模型。Gemma 3 12B 比轻量模型更适合高质量字幕翻译和句子解析；首次加载较慢。Windows 使用 CPU，macOS 使用 Metal，生成速度取决于设备。安装后打开视频，点「生成 → 开始生成」。播放和导入现成字幕无需安装 AI。

**国内网络**：一键安装使用海外模型；自动模式优先使用发行方配置的 HTTPS 镜像和 HF Mirror 下载，失败后切换到 Hugging Face 官方源。也可只用国内下载镜像或只用官方源；国内镜像只是传输加速，不改变模型来源。公网镜像的可用性取决于当地网络。安装可以暂停并重新点击继续；若服务器不支持 Range，会从头下载当前文件。每份权重均校验 SHA-256，安装成功前会分别尝试加载两个模型。

**完全离线安装**：将发布方提供的 `offline-models` 压缩包解压，点「本地 AI → 离线安装」，选择直接包含 `model.bin` 和 `gemma-3-12b-it-Q5_K_M.gguf` 的目录。三种平台共用同一份权重，离线安装不请求下载源。模型保存在应用本地数据目录的 `models/learning-v1/` 中。

## 开发启动

使用 Node.js 22.15+。首次运行先执行 `npm ci`，再选择一种方式：

- `npm run dev`：浏览器版，打开终端显示的本机地址。支持播放、导入、导出和逐句复听。
- `npm run tauri dev`：桌面版，需要 Rust 1.94+ 和 Tauri 的系统构建依赖。额外支持本机生成、重试翻译和 AI 解析。不要同时启动上述两条命令，它们共用 1420 端口。

拖入一个 MP4、M4V、MOV 或 WebM 视频，也可以同时拖入一份 UTF-8 的 SRT、VTT 或 `transcript.json`。能否解码取决于浏览器或系统 WebView，优先使用 H.264 / AAC 的 MP4。字幕文件上限 16 MiB，时间轴最多 8 小时、3 万句。双语文本请将中英文分行放在同一时间段内。逐词高亮需要 JSON 中包含原声词级时间，导出的 SRT 只保留句级时间。

空格播放或暂停，左右方向键快退或快进 5 秒，上下方向键调整音量，`M` 静音，`F` 全屏。点击字幕跳转，点击「原句复听」播放到句尾自动暂停。

## 构建完整安装包（仅开发者）

在对应平台准备好 Tauri 构建工具、同架构的 Python 3.11、CMake 和 C++ 工具链。运行 `npm ci` 后：

- `npm run desktop:build`：创建独立构建环境，编译并自检内置推理引擎，然后打包 Windows NSIS 或 macOS DMG，产物位于 `src-tauri/target/release/bundle/`。不跨架构混用二进制。
- `npm run engine:build`：仅准备当前平台的引擎，之后 `npm run tauri dev` 即可调试安装界面。未构建引擎的开发版不会显示不可用的一键安装按钮。直接运行 `tauri build` 不会携带这个引擎。
- `python scripts/smoke-engine.py`：在只构建过一个目标的目录中运行，下载真实权重并验证离线导入和翻译。仅需准备离线权重时可直接运行 `python worker/model_setup.py --source auto`，输出 `offline-models/`。
- 在 GitHub Actions 手动运行 `Desktop installers` 可分别构建 Windows x64、Mac Intel、Mac Apple Silicon。勾选 `offline` 额外在每个平台验证真实模型并上传一份共用离线权重包。当前工作流产物用于测试，正式分发需另做签名、公证和第三方许可核对。

开发端可用 `PYTHON` 指定 Python 3.11 路径，用 `PIP_INDEX_URL` 指定可信包索引。构建机需能访问上游仓库获取并核对固定版本的模型元数据和语音配置，不会在普通打包时下载大权重。面向国内发布，建议同步两份经校验的权重到支持 Range 的 HTTPS 静态目录，构建前设置 `MODEL_CDN` 环境变量（或同名仓库变量）为目录地址，不附带凭据。未配置时直接使用公共源。地址写入发行包，不要在其中放密钥。

## 可选：沿用外部 Ollama 和手动配置的开发环境

1. 准备可执行的 `ffmpeg`、`ffprobe`，在项目根目录创建 Python 虚拟环境：`python3 -m venv .venv`，执行 `.venv/bin/python -m pip install -r worker/requirements.txt`。Windows 使用 `python -m venv .venv` 和 `.venv\Scripts\python.exe`。
2. 运行 `npm run runtime` 检查本地程序和 Python 依赖。该命令不会下载或安装任何内容。
3. 启动本机 Ollama（默认 `http://127.0.0.1:11434`），准备一个已完整安装、支持中英文的本地文本模型。只对导入字幕做句子解析时，不需要 Python、FFmpeg 或 Whisper。
4. 将完整的 faster-whisper 模型目录（含 `model.bin`、`config.json`、`tokenizer.json` 等）放到应用本地数据目录下的 `models/faster-whisper-medium`，再打开「生成」弹窗选择 Ollama 模型。已安装内置 AI 时优先使用安装好的语音模型。

开发模式优先使用 `.venv`，缺少打包运行时时会查找系统程序。发布版不查找系统 Python 或 FFmpeg。如需将生成能力随应用分发，请自行准备 `src-tauri/runtime/python/`（含依赖）和 `src-tauri/runtime/ffmpeg/`（含两个可执行文件），执行 `npm run runtime -- --bundled` 检查，并在分发前补全第三方许可。工作脚本由 Tauri 直接从 `worker/pipeline.py` 打包。

## 验证

- `npm run build`：构建前端。
- `npm test`：字幕解析、同步和学习交互测试。
- `npm run test:python`：Python 管线测试，可通过 `PYTHON` 指定解释器；部分测试需要 FFmpeg 和 ffprobe。
- `npm run test:rust`：桌面端模块及进程生命周期测试。
