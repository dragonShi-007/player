# 第三方组件许可

源码仓库不附带推理程序或大模型权重。完整桌面版在构建时使用 Python、PyInstaller、faster-whisper、CTranslate2、ONNX Runtime、Silero VAD、PyAV（包含 FFmpeg 库）、llama-cpp-python、llama.cpp 以及相关依赖。

桌面 AI 引擎内置 Google [YAMNet](https://github.com/tensorflow/models/tree/master/research/audioset/yamnet) 音频分类模型，采用 Apache License 2.0。使用 [Audio Magic 的 ONNX 转换版本](https://huggingface.co/audiomagic/yamnet-onnx/tree/f25b741c2f0bdc6d7e6db24b5fddda23347dbafd)，未进一步修改权重。许可和转换说明见 `licenses/YAMNet.txt`。

桌面版内置 [libmpv](https://github.com/mpv-player/mpv)，版权归 mpv、MPlayer、mplayer2 作者及贡献者所有。macOS 默认使用 [media-kit/libmpv-darwin-build v0.7.5](https://github.com/media-kit/libmpv-darwin-build/releases/tag/v0.7.5) 的 video-default 构建。压缩包名称和校验值见 `scripts/install-mpv.mjs`。

mpv 默认采用 GPL，特定构建可采用 LGPL。常用许可文本随包保存在 `licenses/mpv/`。请参阅 [mpv 许可说明](https://github.com/mpv-player/mpv/blob/master/Copyright)、[GPL v2](https://www.gnu.org/licenses/old-licenses/gpl-2.0.html) 和 [LGPL v2.1](https://www.gnu.org/licenses/old-licenses/lgpl-2.1.html)。发布安装包前，需核实实际构建及其中 FFmpeg 和其他编解码器的许可与项目分发方式是否兼容，保留所需声明、许可证全文，提供对应源码、修改和构建说明并履行适用的再链接等义务。自备运行库也需独立核实。

兼容播放另行打包 `imageio-ffmpeg` 提供的 FFmpeg 可执行文件。Python 包的许可不替代 FFmpeg 及其编解码库的许可。发布前应逐平台检查 `ffmpeg -version` 和 `ffmpeg -L`，核对 libx264 等组件及 GPL 构建选项，并按实际许可附上相应声明、许可证和对应源码或合规的源码获取方式。

模型来源为 `dropbox-dash/faster-whisper-large-v3-turbo`（基于 OpenAI Whisper 的 CTranslate2 转换，MIT）和 Google 开发的 `unsloth/gemma-3-12b-it-GGUF`。具体锁定版本、文件名和校验值见 `worker/model-pack.json`。Gemma 3 受 Google Gemma Terms of Use 约束；若分发模型或其衍生物，需附上条款副本和要求的 Notice，并将用途限制纳入适用协议。正式分发安装包、离线模型包或自建下载镜像前，应核对并满足模型条款、上游模型卡和其他依赖的许可要求。本文件不是完整的分发许可清单。

可选人声分离权重 [UVR-MDX-NET-Voc_FT.onnx](https://github.com/TRvlvr/model_repo/releases/tag/all_public_uvr_models) 由用户从 UVR 模型仓库单独下载或从本机导入，校验值见 `worker/model_setup.py`。频谱参数参照 [UVR 模型数据](https://github.com/TRvlvr/application_data/blob/main/mdx_model_data/model_data.json)。仓库、桌面安装程序和基础离线包均不附带此权重。使用或另行分发模型前请核对相应权重的许可和使用条件。

## Mediabunny 1.66.8

Copyright (c) 2026-present, Vanilagy and contributors.

桌面端 MKV 系统兼容直放使用未修改的 Mediabunny，受 [Mozilla Public License 2.0](https://mozilla.org/MPL/2.0/) 许可。对应版本的[源码及许可证](https://registry.npmjs.org/mediabunny/-/mediabunny-1.66.8.tgz)位于发布包的 `src/` 和 `LICENSE`。

## dialog-polyfill 0.5.6

Copyright (c) 2013 The Chromium Authors. All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are
met:

* Redistributions of source code must retain the above copyright
notice, this list of conditions and the following disclaimer.
* Redistributions in binary form must reproduce the above
copyright notice, this list of conditions and the following disclaimer
in the documentation and/or other materials provided with the
distribution.
* Neither the name of Google Inc. nor the names of its
contributors may be used to endorse or promote products derived from
this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
