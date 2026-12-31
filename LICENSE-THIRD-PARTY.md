# 第三方组件许可

源码仓库不附带推理程序或大模型权重。完整桌面版在构建时使用 Python、PyInstaller、faster-whisper、CTranslate2、ONNX Runtime、Silero VAD、PyAV（包含 FFmpeg 库）、llama-cpp-python、llama.cpp 以及相关依赖。Windows 版包含 WebView2 引导程序，离线安装包改为包含完整的 WebView2 安装程序。

桌面版播放器还通过国内镜像获取 VideoLAN 发布的 VLC/libVLC 二进制文件和插件，并在构建时校验锁定的官方 SHA-256。libVLC 按 LGPLv2.1-or-later 提供；VLC 插件及其依赖可能采用不同许可证。发布前须保留随具体发布包提供的版权和许可文件，并按实际包含的插件及编解码器履行对应源码提供、修改说明和再链接要求。安装脚本记录所用版本、镜像包地址和摘要，具体分发义务应按该版本的官方许可材料核对。

兼容播放另行打包 `imageio-ffmpeg` 提供的 FFmpeg 可执行文件。Python 包的许可不替代 FFmpeg 及其编解码库的许可。发布前应逐平台检查 `ffmpeg -version` 和 `ffmpeg -L`，核对 libx264 等组件及 GPL 构建选项，并按实际许可附上相应声明、许可证和对应源码或合规的源码获取方式。

模型来源为 `dropbox-dash/faster-whisper-large-v3-turbo`（基于 OpenAI Whisper 的 CTranslate2 转换，MIT）和 Google 开发的 `unsloth/gemma-3-12b-it-GGUF`。具体锁定版本、文件名和校验值见 `worker/model-pack.json`。Gemma 3 受 Google Gemma Terms of Use 约束；若分发模型或其衍生物，需附上条款副本和要求的 Notice，并将用途限制纳入适用协议。正式分发安装包、离线模型包或自建下载镜像前，应核对并满足模型条款、上游模型卡和其他依赖的许可要求。本文件不是完整的分发许可清单。

可选人声分离权重 [UVR-MDX-NET-Voc_FT.onnx](https://github.com/TRvlvr/model_repo/releases/tag/all_public_uvr_models) 由用户从 UVR 模型仓库单独下载或从本机导入，校验值见 `worker/model_setup.py`。频谱参数参照 [UVR 模型数据](https://github.com/TRvlvr/application_data/blob/main/mdx_model_data/model_data.json)。仓库、桌面安装程序和基础离线包均不附带此权重。使用或另行分发模型前请核对相应权重的许可和使用条件。

## Mediabunny 1.66.8

Copyright (c) 2026-present, Vanilagy and contributors.

桌面端 MKV 直放使用未修改的 Mediabunny，受 [Mozilla Public License 2.0](https://mozilla.org/MPL/2.0/) 许可。对应版本的[源码及许可证](https://registry.npmjs.org/mediabunny/-/mediabunny-1.66.8.tgz)位于发布包的 `src/` 和 `LICENSE`。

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

普通库支持动态加载 [libmpv](https://github.com/mpv-player/mpv)。默认安装包未附带此运行库。使用 DAOWAVE_MPV_BUNDLE 自行分发时，请核实所选 mpv、FFmpeg、编解码器和其他依赖的具体编译选项及许可。mpv 默认构建适用 GPL，部分专门配置的构建可适用 LGPL。应按所用版本履行许可文本、版权声明、对应源代码及其他分发义务。参阅 [mpv 许可说明](https://github.com/mpv-player/mpv/blob/master/Copyright)。
