# Oxeye

[English](README.md) | [简体中文](README.zh-CN.md) | [日本語](README.ja.md)

一个用 Rust 与 GPUI 构建的轻量桌面看图与编辑工具。它专注于快速浏览文件夹、显示大图、轻量裁剪/旋转/翻转、拼图，以及简洁的跨平台界面。

## 功能

- 快速浏览文件夹，底部带预览条。
- 以虚拟文件夹方式读取 CBZ/ZIP、CBR/RAR 和 CB7/7z，无需解压。
- 大图通过分块显示，保留原始细节。
- 缩放、平移、适应窗口、原始尺寸、90° 旋转和全屏。
- 轻量非破坏编辑：裁剪（含比例预设）、旋转、翻转与撤销；写盘前先预览结果。
- 覆盖原文件前必须显式确认；也可用“另存为”写出 PNG/JPEG/WebP/BMP/GIF。写入原子化，失败不会破坏原文件。
- 编辑动画 GIF：裁剪、旋转、翻转一次作用于所有帧，保留时长与循环次数。
- 删除、重排 GIF 的帧，调整每帧时长，或用图片制作 GIF。
- 拼图：2、3、4 格或自定义列，可调间距与背景，每张图可单独适应、缩放、移动和旋转。排列可以保存，以后重新打开。
- 读取 AVIF，包括 10 位和 HDR 图片。
- 重命名文件、移到回收站，并按名称、日期或大小排列文件夹。
- 将当前图片复制到剪贴板。
- 从右到左的双页书本模式，支持自动宽页检测和 `W` 手动覆盖。
- 在压缩包中记录并恢复阅读进度。
- 预载相邻图片，切换更顺畅。
- 简洁清爽的界面。

## 编辑与保存

- 可编辑 PNG、JPEG、WebP、BMP 和 GIF，包括压缩包成员（只能另存为）。AVIF 也可以编辑，但只能存成其他格式。TIFF、ICO 保持只读；Oxeye 会直接拒绝编辑，而不是把多页文件静默压成一页。
- 对动画 GIF 的编辑作用于每一帧。每帧最多保留 255 种颜色，超出时会减色，半透明会变成全透明或不透明；保存对话框会说明。
- 按 `G` 用当前图片及其后的图片拼图。拖动可移动格内图片，滚轮缩放。拼图总是保存为新文件。“保存排列”会写入 `.oxeye-collage` 文件，其中记录图片位置，可像图片一样打开。
- 按 `A` 把 GIF 显示为一排帧，或以当前图片开始制作。点击预览图会加到所选帧之后；按住 `Shift` 可多选。结果总是新的 GIF。
- 按 `C` 进入编辑；当前显示旋转会在进入时烘焙一次，退出编辑会恢复原图与方向。裁剪比例预设：自由、1:1、4:3、3:2、16:9、原图。
- `Ctrl`/`Cmd`+`S` 在确认框（显示完整路径与目标格式）之后覆盖原文件；`Ctrl`/`Cmd`+`Shift`+`S` 另存为。未知扩展名会报错，不会猜测格式。
- 覆盖写盘使用同目录临时文件 + `fsync` + 原子 rename；取消或失败时原文件字节与权限不变。
- PNG、JPEG、WebP 会保留色彩配置、EXIF 和 XMP；方向信息会更正，可能仍显示被裁内容的内嵌预览图会移除。也可在设置中选择移除 EXIF 和 XMP（相机、日期、位置）。BMP 和 GIF 无法保存这些信息，颜色会转换为 sRGB。
- JPEG 沿编码块网格（8 或 16 像素）旋转、翻转或裁剪时完全无损，保存对话框会说明是否适用；其他 JPEG 编辑会重新编码（默认质量 90）。WebP 只能无损写出，文件可能变大。

## 路线图

0.7.0 及之前的内容均已完成，尚未发布。详见 [docs/roadmap.md](docs/roadmap.md)。

## 下载

安装包见 [GitHub Releases](https://github.com/wang1zhen/oxeye/releases)。
Windows MSI 未签名，可能触发 SmartScreen。macOS DMG（0.4.0 起需 macOS 12 或更新）仅作 ad-hoc 签名，未经公证；
若被 Gatekeeper 拦截，请右键选择“打开”，或在系统设置中允许。
Linux x86_64 以 Ubuntu 22.04 / glibc 2.35 为最低基线；AppImage 仍需主机提供
Vulkan 驱动（或 EGL + OpenGL ES）、X11/Wayland 库及桌面 portal。
第三方声明：[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。

## 快速开始

```sh
cargo run --release --locked -- path/to/image.png
```

不带路径时会打开空窗口。可以用 Open 按钮、`Ctrl`/`Cmd`+`O`，或把文件拖进窗口。

## 格式

- 编辑后可写出：PNG、JPEG、WebP、BMP、GIF（含动画）。把动画存成静态格式前会先询问。
- 可编辑，但须存成其他格式：AVIF。
- 只读：TIFF、ICO。
- 压缩包：CBZ/ZIP、CBR/RAR 和 CB7/7z 按虚拟文件夹读取，不释放到磁盘。成员可通过“另存为”导出编辑结果，但不能原地覆盖。
- 固实 RAR/7z 页面可能需要先解码前面的页面。阅读进度按压缩包路径、长度和修改时间生成指纹；若替换后二者不变，可能无法识别。

## 操作

| 操作 | 按键 |
| --- | --- |
| 打开 | `Ctrl`+`O` / `Cmd`+`O` |
| 上一张 / 下一张 | `PgUp` / `PgDn` |
| 前后跳 10 个文件 | `Up` / `Down` |
| 切换书本模式 | `M` |
| 切换宽页 | `W` |
| 适应窗口 / 原始尺寸 | `1` 或 `9` / `0` |
| 缩放 | `+`、`-` 或滚轮 |
| 复制图片 | `Ctrl`+`C` / `Cmd`+`C` |
| 旋转 | `Ctrl`+`R` / `Ctrl`+`L`（macOS 用 `Cmd`）；查看时为显示旋转，编辑时为图像旋转 |
| 进入编辑并裁剪 | `C` |
| 应用 / 取消裁剪 | `Enter` / `Esc` |
| 水平 / 垂直翻转 | `X` / `Y` |
| 打开 / 关闭拼图 | `G` |
| GIF 帧 | `A` |
| 重命名 | `F2` |
| 移到回收站（需确认） | `Delete`（macOS 也可用 `Cmd`+`Backspace`） |
| 撤销编辑 | `Ctrl`+`Z` / `Cmd`+`Z` |
| 保存（覆盖，需确认） | `Ctrl`+`S` / `Cmd`+`S` |
| 另存为 | `Ctrl`+`Shift`+`S` / `Cmd`+`Shift`+`S` |
| 全屏 | `F11` 或 `Alt`+`Enter` |
| 设置 | `Ctrl`+`,` / `Cmd`+`,` |
| 退出 | `Ctrl`+`W` 或 `Ctrl`+`Q`（macOS 用 `Cmd`） |

`Esc` 依次关闭设置、取消裁剪选区、退出编辑、取消排队导航、退出全屏。完整快捷键见 [docs/development.md](docs/development.md#keyboard-map)。

## 构建

需要 Rust 1.98 或更新版本；首次构建会从 GitHub 获取 GPUI。Oxeye 支持 Linux、macOS 12+ 和 Windows。平台依赖与构建详情见 [docs/development.md](docs/development.md#platform-prerequisites)。
