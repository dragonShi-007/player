# DaoWave

DaoWave 是一款在本机播放视频和音乐、识别字幕与歌词的播放器。名字取意于“上善若水”，Wave 也代表声波。

**桌面版现已切换到 macOS 原生开发，处于迁移预览阶段。** SwiftUI 负责界面，AppKit 管理窗口与视频视图，Rust 负责媒体库、加密、任务和 libmpv 播放。桌面应用不加载 WebView、Vue、Tauri 或 Vite 产物。仅支持 macOS，不再构建或发布 Windows 版。[NAS 网页端](#docker-与-nas-部署)独立保留。

## 在 Mac 上试用

在 M 系列 Mac 上，退出旧版 DaoWave，进入项目根目录运行以下命令。工具要求和正式版打包步骤见 [M 系列 Mac 一键构建](#m-系列-mac-一键构建)。

~~~bash
./build-mac.sh --check
./build-mac.sh --open
~~~

- **视频库**　按 ⌘O 多选本地视频，或点「移入文件夹」批量导入。通过首帧解码验证后会将视频移入视频库，原位置的文件会被移除。首次试用请用测试副本。MKV 等格式优先由 libmpv 直接播放，Cocoa 输出不可用时尝试内存渲染。两条路径都不转码。视频自动保存播放位置，默认按当前列表顺序连播，设置中可修改。
- **我的音乐**　按 ⌘M 可多选音乐，曲库只记录原文件位置。音乐从头播放，支持按时间显示同名 LRC 歌词。
- **本地 AI**　先安装 Whisper 做语音识别。需要翻译时再安装 Gemma。打开普通库视频或音乐，点击「生成字幕」或「识别歌词」。使用本地混合语种识别，原文生成后即可显示，译文随进度刷新。识别结果保存在本机，下次打开会读取缓存。在「本地 AI」页查看后台队列、暂停、继续或取消任务。
- **隐私库**　使用现有密码或首次设置至少 10 个字符的密码。仅支持从普通视频库移入，先完成字幕识别再加密。加密副本验证通过后移除普通库文件。点击开锁图标并再次输入密码可移回普通库，视频和字幕会恢复为明文。隐私库播放禁用 AI。按 ⌘L、切换应用、最小化或离开隐私库会锁定。请自行保管密码，忘记后无法恢复。
- **本机数据**　继续使用 `~/Library/Application Support/com.dao.bilingual-player/`，读取现有媒体库、模型、播放位置和自定义存储位置。不要同时运行两个版本。升级前建议备份整个数据目录和外接盘上的媒体库。

### 视频库管理和画中画

- **批量移入**　文件夹扫描包含子目录，跳过隐藏文件、符号链接和播放器管理的目录。确认数量后入队，每批和队列上限均为 1000 项。单独移入一个视频时，若仍停留在视频库且未切换播放内容，成功后会自动播放。重复视频经文件特征和内容比对确认后沿用库内版本，原位置的副本会保留。解码失败时也会保留原文件。
- **查找和整理**　按名称、分组或标签搜索，按收藏、电影、剧集、失效文件或回收站筛选。列表显示当前结果的数量和占用空间。普通视频缩略图由 FFmpeg 按需提取，保留在内存中。点视频右侧的「…」可修改磁盘文件名和分类。分组仅用于归类。管理正在播放的视频前，请先停止播放。
- **找回视频**　在原来的 `source` 目录内改名后，刷新会尝试自动匹配。未匹配的记录可在「失效」中重新定位，匹配通过后复制回库内。外接盘离线时请先重新连接。
- **保存位置和回收站**　列表顶部的文件夹菜单可更改新视频的保存位置，目标为所选目录下的 `Player Videos`。旧库继续显示，已有文件留在原处。移入回收站的项目可恢复，永久删除会同时删除字幕和播放记录。默认仅手动清理。确认启用 7、30 或 90 天保留期时会立即检查过期项目，之后启动或刷新视频库时每天最多自动检查一次。失效或身份校验失败的文件会跳过。
- **画中画**　普通视频播放时按 ⌘P 打开或收回可缩放的 AppKit 置顶浮窗。浮窗与主窗口共用同一播放会话，支持字幕、暂停、前后跳转 10 秒。按 ⌘1 或点击浮窗的返回按钮可回到主窗口。此功能使用应用内浮窗，未接入系统级画中画。进入隐私库会收回浮窗。

### 内封字幕、全屏和截图

- 在普通视频库首次打开有字幕轨的 MKV、MP4 等视频时，完整引擎会在后台读取文字轨。精简版请先安装配套引擎。无需安装语音模型，优先保留已有的校对稿、导入或生成结果。图像字幕和画面中的硬字幕不参与提取。
- 点击播放器下方的字幕图标，查看全文、切换轨道、搜索原文或译文、点击句子跳转。清空搜索或点击「跟随」恢复同步滚动。同一轨中的中外文分行可合并，也会尝试将时间重叠的中外文双轨配对。匹配不准时可手动选择。单独选择「导入或生成的字幕」会切回原有记录，没有记录时画面无字幕。校对稿优先显示，需还原后才能切换。
- 识别出纯中文或已有译文时直接使用。已安装 Gemma 时会自动补译所选内封轨中的缺失句子，安装前或取消后可在字幕栏点「补译」。选轨随音轨保存，字幕和选轨记录随视频一起移入隐私库。隐私库不执行提取、翻译、截图或悬停预览。
- 双击画面切换沉浸式全屏，移动鼠标显示控制栏，横向滑动触控板调整进度，纵向调整音量。普通视频的进度条支持悬停预览。点击相机图标保存当前时间的原始分辨率 PNG，可叠加当前字幕。截图通过 FFmpeg 重新解码到 8 位 RGB，不包含控件或 HDR 元数据。

### 字幕与歌词校对

播放普通视频或音乐时，点铅笔图标修改原文、中文译文和起止秒数，也可以添加、删除、定位句子，导入 UTF-8 的 LRC、SRT、VTT 或含 `segments` 的 JSON，导出双语 SRT。保存前会检查时间顺序与重叠，最多 30000 句。请先完成或取消当前媒体的识别任务。

视频校对稿按音轨保存在媒体记录目录的 `edited-<音轨>.json`，音乐校对稿在数据目录的 `music/corrections/`。播放时优先显示校对稿，「还原原稿」会移除校对稿，重新显示现有 AI 结果或同名歌词文件。移入隐私库时，视频校对稿和原字幕会随视频加密，移出后恢复。隐私库内仅可查看，禁用识别、编辑和导出。手动导出的 SRT 和其他自行保留的副本仍在用户选择的位置，请自行管理。

### 后台任务队列

视频导入、模型安装和本地识别共用一个队列，每次运行一项。可在「本地 AI」查看进度和最近 30 项结果。跨盘复制或逐字节比对时显示速度和预估剩余时间。任务结束后在窗口内提示，应用处于后台时通过 Dock 提醒。最后写入视频库的短暂阶段不可暂停或取消。

暂停会让出执行位置，后续任务可以继续。重启后未完成的任务保持暂停，恢复导入前会再次确认路径并校验文件。识别可复用有效的进度记录，文件复制会从头开始。取消会清理本次临时目录，已写入媒体库的识别结果仍保留。未完成任务清单保存在数据目录的 `native-queue.json`，临时进度保存在 `native-work/`。更改视频库位置或在普通库与隐私库之间移动视频前，请先完成或取消队列中的任务。

### 音乐库和旧歌单迁移

在「我的音乐」中切换歌曲、歌单、歌手和专辑视图。搜索框可按曲名、歌手和专辑筛选。首次读取歌曲标签时会在后台逐首建立索引，大曲库需要一些时间。再次刷新会检查文件是否发生变化。专辑按名称和专辑歌手分组，按碟号和曲序播放。选择一首歌曲后，播放队列采用当时的列表和搜索结果。

- 通过歌曲右侧的「…」新建歌单或加入已有歌单。在歌单内可以调整顺序、移除歌曲、重命名和删除歌单。删除歌单不会移除音乐库记录或磁盘文件。
- 旧版歌单原先保存在 WebView 中。若有旧版导出的 DaoWave ZIP 备份，在「我的音乐 → 歌单 → 导入旧版备份」选择文件即可。若还需要导出，请先退出原生版，再用旧版生成备份。
- 导入只读取歌单。相同名称的歌单按原顺序合并并去重。备份中的路径不会自动加入音乐库。未匹配的路径仍然保留，重新添加原路径的音乐后即可恢复关联。移动过文件的歌曲需要手动加入。
- 原生歌单保存在数据目录的 `music/playlists.json`。`music/native-tags-v1.json` 是可重建的标签缓存。

### 迷你播放器、桌面歌词与系统控制

| 操作 | 快捷键或入口 |
| --- | --- |
| 音乐播放时进入迷你播放器 | ⌘J 或播放器右下角的小窗按钮 |
| 返回主窗口 | ⌘1、迷你窗右上角的展开按钮，或点击 Dock 图标 |
| 打开或关闭桌面歌词 | ⌘Y 或字幕气泡按钮 |
| 移动浮窗 | 拖动迷你窗封面或歌词文字 |
| 歌词设置 | 指针悬停歌词后点击字体按钮，可选本机字体、字号、底色透明度、单行或双行及进度高亮 |

迷你播放器固定为 414 × 156 点，置顶显示，主窗口在小窗显示成功后隐藏。支持封面、进度拖动、上一首、下一首和暂停。优先显示已缓存的识别结果，也可读取与歌曲同名的 UTF-8 LRC、SRT、VTT 或带 segments 的 JSON 文件。双行模式优先显示当前句与译文，单语时第二行预告下一句，间奏没有歌词时留空。进度高亮按句子的起止时间推进。

普通视频和音乐接入 macOS 控制中心和媒体键。切入隐私库会关闭音乐浮窗、清除系统播放信息并撤销媒体键处理。真机验证时请测试播放中切换大小窗、双屏切换、耳机按键、隐私库锁定与控制中心信息清理。

### 原生播放控制和系统设置

点击左侧「系统设置」或按 ⌘, 打开设置中心。控制栏右侧的倍速菜单和滑杆图标用于调节当前媒体。

| 操作 | 使用方式 |
| --- | --- |
| 倍速与快进 | 视频和音乐支持 0.5 至 3 倍速。打开新视频使用设置中的默认倍速，音乐从 1 倍速开始。快进与后退可设为 5、10、15 或 30 秒。⌘U 静音或恢复。 |
| 区间循环 | 依次按 ⌘B 设定起点 A、终点 B，再按一次清除。两点间至少 0.5 秒。播放工具的「控制」页也能操作。 |
| 切换音轨 | 在「控制」中选择音轨，同步切换字幕和校对稿。普通库记住所选音轨，后续识别使用这条音轨。隐私库仅在本次播放切换。 |
| 信息与画面 | 「信息」页每秒查询 libmpv 的编码、分辨率、码率、帧率、硬件解码、掉帧和音频参数。没有数据时显示短横线。Cocoa 原生输出时可调整亮度、对比度、饱和度和锐度。含章节的文件可从「章节」直接定位。 |
| 连播与定时 | 视频可选播完停止、当前列表，或仅在相邻条目均为同一非空分组的剧集时连播。音乐支持顺序、列表循环、单曲循环和随机。睡眠定时可设 1 至 120 分钟，到时停止播放并保留后台任务，正在校对时暂停播放。 |
| 音频与均衡器 | 使用平直、人声、低音、摇滚、古典预设，或手动调整十个频段和前置增益。均衡器仅用于音乐，松开滑块后应用并保存。可在播放时切换输出设备。无缝播放与交叉淡化会沿用当前输出设备，手动重新打开歌曲时使用系统默认。 |
| 字幕与歌词 | 可设置主画面字号、底部安全距离、背景透明度及显示开关。播放工具可按 0.1 秒调整当前字幕的显示延迟，范围为 ±10 秒。不会改写字幕时间轴。桌面歌词由独立浮窗设置控制。 |
| 隐私与存储 | 可关闭系统媒体控制。打开设置会锁定已解锁的隐私库。普通视频库的新保存位置仍从视频库顶部菜单选择。 |

### 音乐衔接和自动响度均衡

打开 **系统设置 → 音频与均衡器**，或直接点音乐播放页的「音效」。歌曲衔接有三种模式，选择后自动保存。响度均衡可以独立开关，所有调整只影响播放，不改写歌曲文件。

| 模式 | 播放效果 |
| --- | --- |
| 无缝播放（默认） | libmpv 预载下一首，同一播放会话自动切换，适合连续录音和现场专辑。保留源文件本身的静音。切换采样率、编码或音频设备时，实际衔接效果取决于设备和解码器。 |
| 交叉淡化 | 在当前曲尾预载第二个解码器，按播放进度让两首歌交叠。可设 1 到 8 秒，默认 3 秒，最多使用任一首歌播放时长的一半。暂停和静音同时作用于两首歌，拖动进度会结束正在进行的淡化。 |
| 普通切换 | 当前歌曲结束后再打开下一首，不预载。 |

自动衔接遵循当前歌单和播放顺序。手动切歌立即切换。设置 A–B 区间、编辑歌词期间会暂停后续自动衔接，清除循环或关闭编辑器后重新安排下一首。

**自动响度均衡默认关闭。** 快速模式通过 FFmpeg 分析前 60 秒的平均音量和峰值。全曲模式测量综合响度，以 −16 LUFS 为目标，并为真峰值预留 1.5 dB 余量。修正范围为 −12 至 +6 dB，近乎静音的曲目不放大。首次播放可在分析结束前先听原音量，分析失败也可继续播放。后台每次只分析一首歌，结果按文件路径、大小、修改时间和分析模式缓存到本机数据目录的 `music/loudness-v1/`，不缓存解码音频。十段均衡器、前置增益和主音量仍可独立调节。

**原生界面**　音乐库支持浏览封面和一键播放当前筛选结果。播放页显示封面、歌词与下一首提示，可从右上角切换衔接模式。视频库空闲时会优先展示有播放进度的可用视频，可点「播放」续看。底部进度条支持点按、拖动和 A–B 标记。

**听歌统计**　在左侧或设置中打开「听歌统计」，查看今天、最近七天、每日明细和分年歌曲及歌手排行。计时按本地日历和实际播放时间计算，倍速按实际耗时折算，暂停、跳转、视频及隐私库均不计入。默认开启，关闭后保留已有记录，也可确认清空所有年份。按标题和歌手合并统计，记录写入数据目录的 `music/listening-v1.json`，不保存媒体路径。正常退出会保存，异常退出可能损失最近约 15 秒的统计。旧 WebView 内的统计不会自动迁入。

**迁移已有隐私库**　先停止播放并完成或取消队列任务。打开「系统设置 → 存储空间」，点击「迁移到其他目录」，选择外接硬盘上的上级目录并输入隐私库密码。程序在目标下创建 `DaoWave Private`，复制并校验已有加密文件，切换位置后清理原目录。请给目标盘留出完整副本所需空间，完成前不要拔盘。不会覆盖或合并同名目录。若硬盘挂载路径改变，选择「重新定位」并指定原加密目录本身，校验标识和密码后即可重新连接。已连接的自定义隐私库也可迁回默认位置。

### 迁移范围

原生版已提供视频库、后台队列、字幕与歌词校对、视频浮窗、播放工具、音乐均衡器、听歌统计和系统设置，仍处于迁移预览阶段。旧版 WebView 的界面偏好和仅存于浏览器本地存储中的编辑记录不会自动导入。旧版源码保留供迁移参考。需要这些功能时可继续使用之前的安装包，参阅[旧版文档](https://github.com/dragonShi-007/player/blob/f1bb5aa8976bef0a5475213468d3123d81c21cb7/README.md)。

## 原生开发与验证

- 界面位于 `macos/DaoWave/`。`macos/Core.h` 定义 Swift 和 Rust 的进程内接口。`macos/Core/` 编译为独立动态库，直接复用 `src-tauri/src/` 中与窗口框架无关的模块。
- `npm run desktop:build` 或 `npm run build` 按当前 Mac 的架构构建完整应用和 DMG。`npm run dev` 在 M 系列 Mac 上快速构建并启动原生应用。支持 Apple Silicon 与 Intel Mac。`npm run desktop:lite` 单独分发同次构建的 `src-tauri/binaries/learning-engine-*-apple-darwin`，首次使用需从「本地 AI」选择配套文件，应用核对摘要后安装。
- `scripts/build-native-mac.mjs` 通过 `xcrun swiftc` 编译桌面应用。Rust 核心和 libmpv 位于 `Contents/Frameworks/`，FFmpeg 和完整版推理引擎位于 `Contents/MacOS/`。默认采用本机临时签名。对外分发前仍需完成开发者签名、公证并核对[组件许可](LICENSE-THIRD-PARTY.md)。
- GitHub Actions 手动运行 `DaoWave native macOS`，分别构建 Apple Silicon 和 Intel Mac 包。工作流不在推送后自动启动。
- `npm run test:rust` 测试媒体、隐私库和任务模块。`npm run test:native` 在 Mac 上检查 Swift 类型并测试 Swift 与 Rust 的调用。`npm test`、`npm run test:python` 和 `npm run build:nas` 分别验证共用脚本与旧界面、Python 引擎以及 NAS 前端。
- 真机验收时使用一份 MKV 副本和一首带 LRC 的音乐，检查窗口缩放、全屏、暂停、定位、断点恢复和音量。再测试 ⌘P 切换画中画、批量导入时暂停和重启恢复、重命名、回收站恢复及双语字幕校对。再用测试视频验证字幕缓存、移入隐私库、锁定时隐藏画面、解锁后续播，以及移出后的原文件与字幕。用双音轨视频检查切换音轨与字幕、⌘B 循环、章节跳转和实时播放信息。连接耳机后验证均衡器、切换输出设备、媒体键和睡眠定时，重启检查统计持久化。用两首连续录音测试无缝衔接，用音量差异较大的歌曲测试快速和全曲均衡。将交叉淡化设为 3 秒，检查最小化窗口、暂停、拖动进度和自动衔接时的封面、歌词与控制中心。应用自检涵盖音视频解码和软件渲染，无法替代实际屏幕与音频设备测试。

## M 系列 Mac 一键构建

在原生 arm64 终端进入项目根目录。首次使用需要安装 Xcode 命令行工具（`xcode-select --install`）、[Rust stable](https://rustup.rs/)（1.94+，含 Cargo）、Node.js 22.15+、CMake 和 arm64 Python 3.11。已使用 Homebrew 时可执行 `brew install node@22 cmake python@3.11`。已有 uv 管理的 Python 3.11 也可以直接使用。

**在本机测试**，先按 ⌘Q 退出正在运行的 DaoWave，再运行下面的命令。它只生成并打开 `.app`，无需挂载 DMG 或拖到应用程序目录。

```bash
./build-mac.sh --open
```

快速模式使用独立的 Rust 增量编译目录，关闭跨模块链接优化。首次使用需要编译依赖，会额外占用磁盘空间。后续构建会复用该目录。桌面构建不需要安装前端依赖，Node.js 仅用于构建脚本。终端会显示各阶段耗时。测试版与正式版共用本机媒体库和设置，已有实例运行时脚本只打印打开新版本的命令。

如果代码没有改动，可以直接打开上次生成的应用。使用默认输出目录时，快速版和正式版分别位于以下路径。

```bash
open src-tauri/target/fast/release/bundle/macos/DaoWave.app
# 或打开上次正式构建的应用
open src-tauri/target/release/bundle/macos/DaoWave.app
```

**制作正式安装包**时运行以下命令，会同时生成应用和 DMG。

```bash
./build-mac.sh
```

脚本检查架构、工具版本及现有依赖，准备 libmpv、FFmpeg 和本地 AI 引擎，调用桌面打包脚本并校验签名、音频运行库和产物。脚本不会安装系统工具或自动拉取 Git 更新。macOS 14 及以上默认启用 MLX，macOS 12 和 13 默认使用标准版。两种版本都需要另外安装模型权重。

| 命令 | 用途 |
| --- | --- |
| `./build-mac.sh --open` | 快速构建并自动打开应用，已包含 `--fast` |
| `./build-mac.sh --fast` | 仅生成本机测试用的 `.app`，不启动、不生成 DMG |
| `./build-mac.sh --check` | 仅检查本机构建环境 |
| `./build-mac.sh --verify-only` | 检查现有应用的 arm64 架构、代码签名和 DMG 完整性，不重新构建 |
| `./build-mac.sh --no-mlx` | 在新版 Mac 上构建兼容 macOS 12+ 的标准版 |
| `./build-mac.sh --mlx` | 要求启用 MLX，系统低于 macOS 14 时停止 |
| `./build-mac.sh --lite` | 将配套引擎单独分发，可与上述 MLX 选项组合 |
| `PYTHON="$(uv python find 3.11)" ./build-mac.sh` | 新建构建环境时使用 uv 的 Python 解释器 |

如果旧版脚本在最后打印 `lipo` 用法并提示“未找到 arm64 应用程序”，先运行 `./build-mac.sh --verify-only`。校验通过即可使用现有安装包。若上次指定了 `CARGO_TARGET_DIR`，校验时请使用同一路径。

正式构建成功后终端会打印 `.app` 和 `.dmg` 路径，默认可执行 `open src-tauri/target/release/bundle/dmg/` 查看安装包。精简版还会打印配套引擎路径。

首次构建通常需要联网。下载模型配置或 libmpv 遇到临时网络错误时最多尝试三次。若出现 `SSL: UNEXPECTED_EOF_WHILE_READING`，请检查终端能否访问日志中显示的镜像地址，以及 `HTTPS_PROXY` 配置，再运行同一条命令。无需关闭证书校验或清空项目缓存。

## 构建缓存与磁盘空间

在仓库根目录执行以下命令。先停止构建、开发服务器和运行中的测试版本。

```sh
npm run cache:status
npm run cache:clean
npm run cache:clean -- work --yes
./build-mac.sh --cache
./build-mac.sh --clean-cache rust
./build-mac.sh --clean-cache rust --yes
```

未加 `--yes` 仅列出预计占用，不执行清理。只检查仓库内的固定路径，跳过自定义构建目录，不处理用户媒体、AI 模型、系统级缓存或正式版 `src-tauri/target/release`。遇到指向其他目录的链接会停止。逻辑文件大小与实际回收的空间可能不同。

| 分组 | 影响 |
| --- | --- |
| work（默认） | 清理 PyInstaller 工作目录、Vite 预构建和本机 Rust 增量文件 |
| downloads | 清理 libmpv 下载包、解包缓存和构建引擎所需的辅助资源，下次构建可能重新下载 |
| python | 清理打包用 Python 环境，下次需要重装依赖 |
| rust | 清理 debug 和 fast 整个目录，包括本机快速构建的 .app |
| all | 清理上述全部目录 |

## 重复打包时复用本机文件

直接重跑原来的命令即可。无需手动执行 `npm ci` 或删除缓存。日志会标明复用了哪些组件。

- **前端依赖**　NAS 脚本核对 `node_modules`、锁文件、当前平台和依赖入口。匹配时跳过安装，缺失或不匹配时才用 `npm ci` 按锁文件恢复，优先读取 npm 本机缓存。
- **Python**　按架构区分标准版和 MLX 的构建环境。已有兼容的 Python 3.11 虚拟环境时直接复用，在本地检查依赖，满足要求就跳过安装。打包环境与系统全局包隔离。
- **AI 引擎与 FFmpeg**　仅修改界面时可复用已校验的引擎。切换架构、MLX、签名身份、模型分发地址，或修改引擎源码、依赖版本、构建参数时会重新打包引擎。FFmpeg 内容一致时跳过复制。正式打包仍执行完整的引擎和转码自检。Mac 快速模式复用已验证的引擎和 FFmpeg 时省去重复的打包前测试，仍检查生成的应用签名、内置组件和音频播放。
- **libmpv**　构建时先检查自备目录或本机缓存 `.runtime-cache/mpv/`。已准备好的文件通过完整性检查后直接复用，缺失或损坏时重新解包。下载包通过固定 SHA-256 校验后才解压。
- **模型配置**　按固定版本和校验值复用 `worker/whisper/` 与 `.runtime-cache/model-support/` 中的文件，切换镜像无需重新下载相同内容。普通桌面打包不下载模型权重。

需要强制重新编译引擎时，删除 `.runtime-cache/` 下对应平台的 `learning-engine-*.json` 构建记录即可。保留其他缓存可以避免重新下载依赖。

## 构建下载镜像

在仓库根目录运行原有打包命令即可使用国内镜像，适用于 macOS、NAS 和桌面版 GitHub Actions。配置只影响本项目及其构建进程，不修改电脑全局设置。

| 下载内容 | 默认来源 | 如何调整 |
| --- | --- | --- |
| npm 依赖 | npmmirror | 项目 `.npmrc`，临时切换用 `npm_config_registry` |
| Rust 依赖和工具链 | rsproxy.cn | Cargo 读取根目录 `.cargo/config.toml`，rustup 读取 `RUSTUP_DIST_SERVER` 和 `RUSTUP_UPDATE_ROOT` |
| 桌面引擎 Python 依赖（含 MLX） | 清华 TUNA | `PIP_INDEX_URL` |
| 模型配置和权重清单 | HF Mirror | `HF_ENDPOINT`，需支持固定版本的 raw 和 resolve 路径 |
| 离线模型包权重 | 优先使用已配置的 `MODEL_CDN`，然后使用 HF Mirror | `MODEL_CDN` 会写入引擎，供用户安装模型时使用 |
| libmpv | 上海交大 SJTUG，失败后尝试上游 GitHub Releases | `DAOWAVE_MPV_MIRROR` 指向存放同名压缩包的 HTTPS 目录，优先于默认源 |
| NAS Python 基础镜像和容器内 pip | DaoCloud 和清华 TUNA | `scripts/build-nas.sh` 读取 `DAOWAVE_PYTHON_IMAGE` 和 `DAOWAVE_NAS_PIP_INDEX`，直接构建时用构建参数 `PYTHON_IMAGE` 和 `PIP_INDEX_URL` |
| NAS 可选 Ollama 容器 | DaoCloud | 在 Compose 的 `.env` 中设置 `OLLAMA_IMAGE` |

例如，只为本次 Mac 构建切换 Python 依赖下载源。

```bash
PIP_INDEX_URL=https://mirrors.aliyun.com/pypi/simple/ ./build-mac.sh
```

请使用可信的 HTTPS 镜像，地址中不要携带凭据。切换镜像不改变校验值。升级 libmpv 时需同步更新 `scripts/install-mpv.mjs` 的版本和各架构压缩包的摘要。

## Docker 与 NAS 部署

NAS 版提供独立的浏览器播放器，支持目录搜索、音视频分段读取与拖动、混合语种识别、逐句中文翻译、点击字幕跳转和 SRT 导出。视频进度保存在当前浏览器，音乐重新打开从头播放。媒体只读，识别结果由 NAS 保存，换设备也能看。播放不会触发模型调用。一次处理一个 AI 任务，切换文件或关闭页面后任务继续。

浏览器负责解码，建议使用 H.264 + AAC 的 MP4。MKV、HEVC 等能否播放取决于浏览器。NAS 网页端不提供 libmpv 和隐私库。**只挂载可共享的普通媒体目录**。所有登录者共用一个账号、媒体库和本机推理资源，字幕和缓存以明文保存在 data 下。请勿挂载私密资料、系统根目录或未受信任的上传目录。

### 1. 在电脑上构建并导出镜像

在 NAS 的 SSH 终端执行 `uname -m`。Intel 或 AMD 的 `x86_64` 选 `amd64`，64 位 ARM 的 `aarch64` 选 `arm64`。按 **NAS** 的架构选，即使用 M 系列 Mac 给 Intel NAS 打包也选 `amd64`。暂不支持 32 位 NAS。

电脑安装 Node.js 22、npm、Docker Desktop（或 Docker Engine + Buildx）。在仓库根目录执行以下命令中的一条，首次构建需要联网。脚本先检查前端依赖，再构建网页并加载镜像，最后用 `docker image save` 导出压缩包。使用本机 Docker 驱动时，脚本还会检查是否已有摘要和目标架构都匹配的 Python 基础镜像。手动指定的 `DAOWAVE_PYTHON_IMAGE` 优先。跨架构构建需要 Docker Desktop 的模拟支持，Linux 上可用 `docker buildx inspect --bootstrap` 检查目标平台。

```bash
bash scripts/build-nas.sh amd64
# 或
bash scripts/build-nas.sh arm64
```

镜像 `daowave-nas:local` 包含 CPU 版 faster-whisper，不包含媒体或模型权重。以 x86_64 本地版为例，把以下三个文件放到 NAS 同一目录，例如 `/volume1/docker/daowave`。可用 SMB、File Station 或 scp 复制，无需推送到镜像仓库。

- 构建生成的 `daowave-nas-amd64-local.tar.gz`
- 仓库里的 [compose.yaml](nas/compose.yaml) 与 [ai.example.json](nas/ai.example.json)

### 2. 导入镜像与设置目录

通过 SSH 进入 NAS。下面用具备 Docker 权限的账号执行，需要时在 Docker 命令前加 sudo。使用 Compose v2。替换示例路径、IP 和运行身份。

```bash
cd /volume1/docker/daowave
docker load -i daowave-nas-amd64-local.tar.gz
docker image inspect daowave-nas:local --format '{{.Os}}/{{.Architecture}}'
# 以下初始化仅在首次部署执行
umask 077
mkdir -p config models data
cp ai.example.json config/ai.json
openssl rand -hex 24 > config/password
cat config/password
cat > .env <<ENV
MEDIA_DIR=/volume1/media
NAS_UID=$(id -u)
NAS_GID=$(id -g)
LISTEN_IP=127.0.0.1
NAS_PORT=8787
ENV
```

- 将 `NAS_UID`、`NAS_GID` 改为运行服务的普通用户和用户组的数字 ID，使用 `id 用户名` 查看。如果用 root 初始化，需将 config、models、data 的所有者改为该普通用户。它要能读取媒体、配置和模型，能写入 data。只给该账号读取 password 文件的权限。不要用 777。
- `MEDIA_DIR` 填已有媒体目录的绝对路径，递归扫描子目录。容器路径依次为 `/media`、`/config`、`/models`（均只读）、`/data`（可写）。避免把后三者放在媒体目录下。
- 默认仅 NAS 本机能访问。建议用 NAS 反向代理将独立 HTTPS 域名根路径转发到 `http://127.0.0.1:8787`，保留 Authorization 和 Range 头。只在可信局域网直接测试时，可把 `LISTEN_IP` 改为 NAS 的局域网地址，例如 `192.168.1.30`。HTTP Basic 的密码在 HTTP 上没有加密，切勿直接映射到公网。
- 图形界面也可导入。群晖 Container Manager 在「映像 → 新增 → 从文件添加」导入，威联通 Container Station 在 Images 中选择 Import。若只接受 tar，先在电脑上用 `gzip -dk daowave-nas-amd64-local.tar.gz` 解压。再用「项目」或「应用程序」导入 Compose，将工作目录指到上面的目录。若界面不读 .env，手动填入对应变量或替换 YAML 中的变量。没有 Compose 的界面可直接用已导入镜像创建容器，按上述镜像标签、上面的四个挂载和用户设置，将 TCP 8787 指向容器 8080，保留默认启动命令，启用自动重启。使用本机翻译时请使用下节的 Compose 配置。

### 3. 本地 AI（可完全离线运行）

默认视频和音乐都选 `small`，翻译为 `null`，只识别原文。单纯播放可以跳过模型安装。要离线识别，请在能联网的电脑下载完整的 **CTranslate2 格式多语言模型**，例如使用 Python 3.11 执行以下命令。

```bash
python3 -m venv .venv
.venv/bin/python -m pip install -i https://pypi.tuna.tsinghua.edu.cn/simple huggingface_hub
HF_ENDPOINT=https://hf-mirror.com .venv/bin/hf download Systran/faster-whisper-small --local-dir small
```

将整个 small 目录复制到 NAS 的 `models/small/`，检查其中有 model.bin、config.json、tokenizer.json、词表等配套文件，不要多套一层目录。内存紧张可换成 faster-whisper-tiny，同时把 ai.json 中 对应的 speech 改为实际子目录名。容器不会自动下载模型。NAS 使用 CPU int8 分窗识别，弱 CPU 处理长视频会较慢。

### 4. 配置 NAS 本机翻译和两类任务

`config/ai.json` 分别控制视频和音乐。speech 填 `/models` 下单个本地目录名，translation 填已安装的本机 Ollama 模型名和标签，或填 `null` 只保留原文。中文句子跳过翻译。识别和翻译不会使用网络模型，服务地址和密钥字段不受支持。

使用翻译时，在 NAS 上启动可选的 Ollama 容器。它和播放器共享网络命名空间，仅监听 `127.0.0.1:11434`，关闭云端功能，不发布推理端口。首次拉取容器和权重需要联网，运行时只使用本机已安装且通过检查的权重。

```bash
docker compose --profile ollama up -d
docker compose exec ollama ollama pull qwen2.5:3b
docker compose exec ollama ollama list
```

例如，若视频和音乐都用 small，但只为视频翻译，将 `config/ai.json` 完整替换为以下内容，再执行 `docker compose restart daowave`。

```json
{
  "video": { "speech": "small", "translation": "qwen2.5:3b" },
  "music": { "speech": "small", "translation": null }
}
```

**升级旧配置**。先备份配置，再用新版 compose.yaml 和 ai.example.json 替换模板，执行 `cp ai.example.json config/ai.json` 并按需修改。旧版提供商配置会被拒绝，原有 data 缓存和媒体不用删除。若旧版保存过凭据，可自行在 NAS 配置目录、macOS 钥匙串或 Windows 凭据管理器中清理。新版不会读取或自动删除旧凭据。

### 5. 启动、验证与升级

```bash
docker compose config -q
docker compose up -d daowave
docker compose ps
docker compose logs --tail 50 daowave
curl http://127.0.0.1:8787/healthz
```

健康检查应返回 ok。若改了监听 IP 或端口，请相应替换 curl 地址。在浏览器打开 HTTPS 反代域名，或局域网测试地址 `http://192.168.1.30:8787/`。用户名为 **dao**，密码为 config/password 的内容（至少 12 个 ASCII 字符）。选择一段短视频或音乐，试播并拖动进度条，检查模型名称，点击「生成字幕」或「生成歌词」。刷新后应仍能看到结果。新增媒体后点击「刷新媒体库」。

- 修改配置或密码后执行 `docker compose restart daowave` 并刷新页面。修改 .env 或导入新版镜像后执行 `docker compose up -d --force-recreate daowave`。已启用翻译时改用 `docker compose --profile ollama up -d --force-recreate` 同时重建两个容器。升级前备份 config、models 和 data，使用 Ollama 时也保留其命名卷。不要重复初始化或使用 `down -v`。
- 列表空时检查 MEDIA_DIR、目录权限和文件扩展名。启动失败检查 JSON、密码文件权限、端口冲突及镜像架构。翻译失败检查 Ollama 容器和本地模型标签。无法播放时先核实浏览器编解码支持以及反代是否允许 206 分段请求。
- 缓存位于 `data/<媒体ID>/`，包括 transcript.json 和 bilingual.srt 等。路径、大小或修改时间变化会生成新 ID。重新生成会复用匹配的结果。需要彻底重算时先停止服务，将对应缓存目录移到备份位置，再启动并重新生成。删除原片不会自动清除缓存。
- 开发测试可在仓库根目录运行 `npm run build:nas`，在虚拟环境安装 `python -m pip install -i https://pypi.tuna.tsinghua.edu.cn/simple -r nas/requirements.txt`，再运行 `python -m unittest discover -s tests -p nas_test.py`。测试覆盖本地模型配置、字幕缓存复用和文件访问权限。
