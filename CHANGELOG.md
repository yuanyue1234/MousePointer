# MousePointer v3.0.0

[在线资源库](https://asunny.top/MousePointer/resources/) · [项目主页](https://asunny.top/MousePointer/)

在 Windows 上预览动态指针、调整点击位置并切换整套方案。下载 **MousePointer_Rust_Installer.exe** 安装使用，或直接运行 **MousePointer_Rust_Portable.exe**。对应的 .sha256 文件用于校验下载内容。

## 本版更新

- Windows x64 桌面端迁移至 Rust 和 GPUI，保留旧版配置目录和方案文件格式。
- 双击关联的 CUR 或 ANI 打开 640 × 480 预览窗口，支持复制路径和 Esc 关闭。
- ANI 预览和缩略图按文件记录的顺序与时长播放。静态指针保持单帧。
- 精简方案页和资源库说明，压缩角色行，突出当前选中项和「应用」。
- 保留拖动热点、角色试用和 Windows 全局大小控制。实时更新开启时，调整大小会立即生效。
- 提供单文件便携版和安装版，附 SHA-256 校验文件。

升级前请备份 %APPDATA%\MouseCursorThemeBuilder 和自定义方案目录。便携版更换存放位置后，请重新设置文件关联。
