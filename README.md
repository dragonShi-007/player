# 双语视频播放器

使用 Vue 和 Tauri 播放本地视频与音乐。视频字幕和播放状态只保留在当前会话中；关闭视频前可导出 SRT。音乐使用随桌面版提供的 LibVLC 本地解码，不提供在线搜索或下载。

## 识别和翻译

视频字幕和音乐歌词在语音识别完成后立即显示全部原文，可以点击句子跳转。中文（含粤语）只显示原文，不调用翻译模型。其他语言按句翻译为中文，每完成一句就在原文下方显示中文。画面字幕、歌词和导出的 SRT 都保留原始语言。

语言以整条音轨的自动识别结果或手动选择为准。识别有误时可在「本地 AI」里指定原声语言后重新提取。翻译中途取消或模型不可用时，原文和已完成的译文会保留在当前会话。配置好翻译模型后，可在字幕栏点击「重试未完成翻译」，或在歌词栏点击「补译」。

## 视频格式与兼容播放

完整桌面版可打开 MP4、WebM、MKV、MOV、AVI、WMV、FLV、MPEG、TS、M2TS、RMVB 等本地视频。播放器先尝试用系统 WebView 直接播放原片。原片和兼容文件通过仅监听本机 `127.0.0.1` 的临时地址分段读取，切换或关闭视频时地址失效。如果系统阻止本机连接，会尝试使用应用内的 `preview` 协议。播放无需下载 AI 模型，不上传或修改原文件。

直放失败时，播放器会尝试用内置 FFmpeg 生成临时 MP4。对兼容的 H.264 画面优先保留原始视频流，只换封装或转换音频。转换时会将 5.1 等多声道音轨混为双声道 AAC，保留中置声道的对白。

如果原片有音轨，且系统提供的解码信息显示连续播放约 3 秒仍无音频，播放器会尝试修复音轨并恢复播放位置。主动静音或原片没有音轨时不会触发。如果仍听不到对白，点击「兼容播放」手动修复。兼容文件仍有问题时，可点击「完整转码」重新编码画面和声音。

转换完成后才能播放，长视频需要等待并占用额外临时磁盘空间。可随时取消，切换或关闭视频时会清理临时文件。实际支持取决于文件中的编码，不能解密受保护的视频。

多音轨视频可在控制栏选择音轨。等转换完成后再生成字幕，语音识别将读取原视频中选定的音轨。切换到不同音轨后如需对应的字幕，请重新生成。只重试翻译时会检查音轨是否与上次识别一致。

## 本地音乐

桌面版可打开 MP3、M4A、AAC、FLAC、OGG、Opus、WAV、AIFF、APE、WMA、DSF、DFF、MIDI 等本地音乐。可批量导入到「我的歌单」；导入后音乐会移动到应用本地数据目录的 `music/` 文件夹，同名 LRC/SRT/VTT/JSON 歌词会一起移动，原文件不会在应用目录外额外保留副本。歌单在重启后仍可使用，删除歌曲会删除应用音乐库中的文件。LibVLC 解码，支持播放、暂停、进度跳转、自动播放下一首和音量；读取文件中的标题、艺人、专辑与小于 8 MiB 的本地嵌入封面，不访问在线曲库或网络元数据。浏览器预览版使用浏览器音频解码，歌单只在当前会话有效。

桌面版会自动载入同名的 `.lrc`、`.srt`、`.vtt` 或歌词 JSON，并随播放同步。没有配套歌词时，可点击「自动识别歌词」，使用本地 Whisper 语音转写。识别结果和导出的歌词 SRT 保留原文，外语歌词配中文翻译。复杂伴奏、合唱或混音可能造成错词，建议校对。播放中的镜像频谱由实际音频实时分析驱动，暂停后收回。

同名的不同格式音乐会分配独立文件名，避免互相覆盖歌词。若识别过程中自动切到下一首，可切回原歌曲查看结果。应用只在当前会话缓存最近一次生成的歌词，长期保留请导出 SRT。

开发桌面版可先运行 `npm run media:runtime` 准备当前架构的官方 LibVLC，再运行 `npm run tauri dev`。若暂时无法下载，可设置 `PLAYER_VLC_LIBRARY`、`PLAYER_VLC_CORE_LIBRARY` 和 `PLAYER_VLC_PLUGIN_PATH` 指向本机 VLC 3.x 的主库、核心库与插件目录。此设置只在调试构建中生效，发布版始终使用安装包内的运行库。

### 分离人声和按语言选择识别模型

安装基础模型后，打开一首歌，点击「本地 AI」或歌词区的「人声分离与语言设置」。两项功能可独立使用，仅影响歌词识别。

1. **人声分离**默认关闭。完整桌面版可点「下载并启用」单独下载 [UVR-MDX-NET-Voc_FT.onnx](https://github.com/TRvlvr/model_repo/releases/download/all_public_uvr_models/UVR-MDX-NET-Voc_FT.onnx)（约 67 MB），也可点「离线导入」选择包含该文件的文件夹。安装和使用前会校验 SHA-256。开启后，ONNX Runtime 在本机 CPU 上分块分离人声，将 16 kHz 单声道音频交给识别模型。播放仍用原曲，分离过程不改写原曲或保存独立音轨。分离耗时可能超过歌曲时长，遇到人声被削弱可取消勾选后重新提取。
2. **第二个语音模型**可绑定一种语言。在「第二个语音模型」中选语言，再选可信的本地 faster-whisper（CTranslate2）目录。需要 `model.bin`、`config.json`、`tokenizer.json` 和 `vocabulary.json` 或 `vocabulary.txt`，保留上游的 `preprocessor_config.json` 等配套文件。绑定只记录路径，取消绑定不删除文件。模型需自行准备，例如可给英语绑定英语专用的 faster-whisper 模型。仅接受语音识别模型，翻译和解析仍独立使用 Gemma 或 Ollama。
3. **歌词语言**默认自动识别。默认模型先判断整首歌的主要语言，匹配绑定语言且置信度至少为 0.5 时，释放默认模型后再用第二个模型转写。其他语言或模型目录缺失时沿用默认模型。手动指定绑定语言可以跳过自动检测。切歌后恢复自动识别。自动判断可能受长前奏和多语言混唱影响，同一首歌不会逐句切换模型。

## 安装和使用（完整桌面版）

1. Windows x64 运行 `.exe` 安装包；Mac 选择 Apple Silicon 或 Intel 对应的 `.dmg`，把应用拖到「应用程序」。Windows 安装包包含 WebView2 离线安装器。
2. 打开播放器，点击顶栏「本地 AI → 一键安装」。完整包已内置推理引擎和音频解码器。Whisper 语音识别使用 CPU。Gemma 翻译和解析在 macOS 上优先使用 Metal，初始化失败时尝试 CPU。用户不用装 Python、FFmpeg、Ollama，也不用配置环境变量。
3. 首次安装下载约 10.1 GB（Whisper Large V3 Turbo + Google Gemma 3 12B Q5_K_M），建议至少留出 13 GB 磁盘空间。建议使用 32 GB 内存。Gemma 权重约 8.45 GB，运行时还需要上下文缓存和系统内存，8 GB 或 16 GB 设备可能出现明显换页或加载失败。Gemma 3 12B 比轻量模型更适合高质量字幕翻译和句子解析；首次加载较慢。Windows 使用 CPU，macOS 使用 Metal，生成速度取决于设备。安装后打开视频，点「生成 → 开始生成」。播放和导入现成字幕无需安装 AI。

**国内网络**：一键安装使用海外模型；自动模式优先使用发行方配置的 HTTPS 镜像和 HF Mirror 下载，失败后切换到 Hugging Face 官方源。也可只用国内下载镜像或只用官方源；国内镜像只是传输加速，不改变模型来源。公网镜像的可用性取决于当地网络。安装可以暂停并重新点击继续；若服务器不支持 Range，会从头下载当前文件。每份权重均校验 SHA-256，安装成功前会分别尝试加载两个模型。

**完全离线安装**：将发布方提供的 `offline-models` 压缩包解压，点「本地 AI → 离线安装」，选择直接包含 `model.bin` 和 `gemma-3-12b-it-Q5_K_M.gguf` 的目录。三种平台共用同一份权重，离线安装不请求下载源。模型保存在应用本地数据目录的 `models/learning-v1/` 中。

**旧版升级**：生成字幕时若曾出现 `expected ... (1, 128, 3000) ... got ... (1, 80, 3000)`，请使用新版重新生成。播放器会在识别前为已安装的 Whisper Large V3 Turbo 补齐 `preprocessor_config.json`，无需重新下载模型。手动配置的其他语音模型目录不会被修改。

## 开发启动

使用 Node.js 22.15+。首次运行先执行 `npm ci`，再选择一种方式：

- `npm run dev`：浏览器版，打开终端显示的本机地址。支持播放、导入、导出和逐句复听，仅能播放浏览器原生支持的编码，不提供本机转码。
- `npm run tauri dev`：桌面版，需要 Rust 1.94+ 和 Tauri 的系统构建依赖。额外支持兼容播放、本机生成、重试翻译和 AI 解析。调试兼容播放前可执行 `npm run engine:build`，否则需本机可用的 Python 3、FFmpeg 和 ffprobe。不要同时启动上述两条命令，它们共用 1420 端口。
- 如果本机已构建过旧版引擎，更新处理脚本后请重新执行 `npm run engine:build`，再启动桌面版，让引擎支持逐句显示译文和音频修复。

拖入一个视频，也可以同时拖入一份 UTF-8 的 SRT、VTT 或 `transcript.json`。字幕文件上限 16 MiB，时间轴最多 8 小时、3 万句。双语文本请将中英文分行放在同一时间段内。逐词高亮需要 JSON 中包含原声词级时间，导出的 SRT 只保留句级时间。

空格播放或暂停，左右方向键快退或快进 5 秒，上下方向键调整音量，`M` 静音，`F` 全屏。点击字幕跳转，点击「原句复听」播放到句尾自动暂停。

## 构建完整安装包（仅开发者）

在对应平台准备好 Tauri 构建工具、同架构的 Python 3.11、CMake 和 C++ 工具链。运行 `npm ci` 后：

- `npm run desktop:build`：创建独立构建环境，编译内置引擎并从 `imageio-ffmpeg` 提取对应平台的 FFmpeg，通过 WebM 转 H.264/AAC 的自检后打包 Windows NSIS 或 macOS DMG，产物位于 `src-tauri/target/release/bundle/`。不跨架构混用二进制。
- macOS 通过 `macOS.files` 将引擎原样复制到 `Contents/MacOS`，保留 PyInstaller 对引擎和内嵌 Python 库的一致签名。不要改用 Windows 的 `externalBin` 配置，否则临时签名的引擎会因 Team ID 校验而无法启动。打包后会验证 `.app` 签名并运行包内引擎自检，无需下载模型。正式签名时先将证书导入构建机钥匙串，再设置 `APPLE_SIGNING_IDENTITY`，让 PyInstaller 和 Tauri 使用同一身份。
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

完整构建会在不加载模型权重的情况下检查 Whisper 预处理输出是否为 128 × 3000，并用播放器加载内置 LibVLC、解析文件名带有中文和特殊字符的静音 WAV。Windows 检查构建目录内的发布程序，macOS 检查应用包内的程序。仅运行前端构建不会执行这些检查。

发布前请分别在 Apple Silicon Mac 和 Windows x64 上用安装包验收。用双音轨样片切换语言后生成字幕，确认原文、词级高亮与当前声音一致。用测试副本导入同名的不同格式音乐，验证自动切歌、歌词回看和导出。再离线重启，确认无需系统 Python 或外部 Ollama 即可识别与翻译。

- `npm run build`：构建前端。
- `npm test`：字幕解析、同步和学习交互测试。
- `npm run test:python`：Python 管线测试，可通过 `PYTHON` 指定解释器；部分测试需要 FFmpeg 和 ffprobe。
- `npm run test:rust`：桌面端模块及进程生命周期测试。
