# MousePointer 3.0.0

[English](README.en.md) · [下载发布版](https://github.com/yuanyue1234/MousePointer/releases) · [在线资源库](https://yuanyue1234.github.io/MousePointer/resources/) · [验收记录](docs/validation/v3.0.0.md)

适用于 Windows x64 的鼠标指针方案管理器。用 Rust 和 GPUI 实现，支持导入方案、编辑 17 个鼠标角色、调整点击位置以及定时切换方案。

![鼠标方案页](docs/screenshots/v3-scheme.png)

## 开始使用

1. 下载便携版或安装版。使用便携版时，先放到固定目录，再启用开机启动或文件关联。
2. 在「鼠标方案」中导入文件夹、压缩包或 INF。拖到具体角色上可以单独替换指针。
3. 悬停预览，点击选中。点击 ⊕ 可拖动十字调整热点。保存后点击「应用」写入 Windows。
4. 实时更新开启时，调整大小会立即影响系统。需要回退时点击「恢复」。

在「设置」中可关联 CUR、ANI 和 INF。预览窗口支持 Ctrl+C 复制路径、Esc 关闭。主界面默认播放动画，可在「设置」中关闭本次运行的动画。窗口失焦时播放可能暂停。

旧版配置目录为 %APPDATA%\MouseCursorThemeBuilder。升级前请备份该目录和自定义方案目录，避免同时运行两个版本。

## 构建与测试

需要 Windows x64、Rustup、Visual Studio C++ 构建工具、Windows SDK 和 PowerShell 7。在仓库根目录执行以下命令。

~~~powershell
cargo test --locked --release --manifest-path rust/Cargo.toml --features desktop
./scripts/build_rust_portable.ps1
~~~

构建结果位于 release-assets。带版本号的便携版与更新服务使用的 MousePointer_Rust_Portable.exe 内容一致。安装包构建步骤见 [Windows 工作流](.github/workflows/release.yml)。

[更新记录](CHANGELOG.md)
