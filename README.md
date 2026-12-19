<br />
<div align="center">
  <a href="https://github.com/yuanyue1234/MousePointer">
    <img src="icon.png" alt="Logo" width="128" height="128">
  </a>

  <h1 align="center" style="margin-top: 0.2em;">鼠标指针配置管理器</h1>

  [![Python][python-badge]][python-url]
  [![PySide6][pyside-badge]][pyside-url]
  [![Fluent Widgets][fluent-badge]][fluent-url]
  [![Windows][windows-badge]][windows-url]

  <p align="center">
    <h3>给新手用户和鼠标指针制作者的图形化管理工具</h3>
    <br />
    <a href="https://github.com/yuanyue1234/MousePointer/releases/latest/download/MousePointer_Installer.exe"><strong>下载最新版 Windows 安装器 &raquo;</strong></a>
    <br />
    <br />
    <a href="README.en.md">English</a>
    &middot;
    <a href="README.md">简体中文</a>
    &middot;
    <a href="https://github.com/yuanyue1234/MousePointer/issues/new?labels=bug">报告 Bug</a>
    &middot;
    <a href="https://github.com/yuanyue1234/MousePointer/issues/new?labels=enhancement">功能建议</a>
  </p>
</div>

<details>
  <summary>目录</summary>
  <ol>
    <li><a href="#功能特性">功能特性</a></li>
    <li><a href="#软件截图">软件截图</a></li>
    <li><a href="#快速开始">快速开始</a></li>
    <li><a href="#运行源码">运行源码</a></li>
    <li><a href="#打包">打包</a></li>
    <li><a href="#参考">参考</a></li>
  </ol>
</details>

## 2.7 更新摘要

- 替换、拖入、移回替换区统一为同一条安全编辑流程，被替换资源可撤销且不会被吞掉。
- CUR/ANI 使用真实热点、动画顺序和帧时长；预览与 Windows 应用采用同一份资源语义。
- 资源库改为可见范围加载，编辑器支持撤销/重做、稳定点选预览、可拖动和展开的替换区。
- 系统应用使用独立不可变快照、完整备份和失败回滚；Windows 拒绝常规光标刷新时自动使用兼容回退。
- 导出的 ZIP/EXE 共享可校验包格式，方案 EXE 会先加入资源库再应用。
- 安装器提供标准向导、进度、应用/卸载快捷方式和 Windows 卸载登记；更新下载校验大小与 SHA-256。

## 功能特性

- **方案管理**：新建、重命名、删除、导入和自动保存鼠标指针方案。
- **多格式导入**：支持 `.cur`、`.ani`、常见图片、`.zip`、`.rar`、`.7z`、`.exe` 和文件夹导入。
- **INF 识别**：导入资源包时自动识别 `.inf`，支持一个压缩包内包含多份鼠标指针方案。
- **局部替换**：只配置部分鼠标状态时，也可以直接应用，不会被未配置项阻断。
- **动态预览**：右侧实时预览支持静态和动态鼠标指针，`.ani` 会直接播放。
- **大小调节**：鼠标大小使用 `- / +` 和分段进度条调整，避免滑块误触。
- **精确大小**：支持 1–256px，`CursorBaseSize` 保留实际像素值，设置页档位单独同步为 1–15。
- **命令行大小**：`MousePointer_Rust_Portable.exe --get` 读取当前值，`--set 32`、`--set 64` 或 `--set 128` 设置大小。
- **截图导出**：方案截图导出为 `.gif`，动态指针会保留动画帧。
- **后台驻留**：支持自启动后台、隐藏任务栏、托盘保留和启动修复。
- **安装与更新**：安装版会登记到 Windows“已安装的应用”，后台检查 GitHub Release，并在有新版本时显示更新说明。
- **面向小白**：用图形界面完成导入、编辑、应用和打包，不依赖命令行。

## 软件截图

<p align="center">
  <img src="docs/screenshots/screenshot-1.png" alt="鼠标方案管理" width="300">
  <img src="docs/screenshots/screenshot-2.png" alt="资源库" width="300">
  <img src="docs/screenshots/screenshot-3.png" alt="设置页面" width="300">
</p>

## 快速开始

### Step 1：下载安装

- GitHub Releases：
  [下载 Windows 安装器](https://github.com/yuanyue1234/MousePointer/releases/latest/download/MousePointer_Installer.exe)
  · [下载单文件绿色版](https://github.com/yuanyue1234/MousePointer/releases/latest/download/MousePointer_Portable.exe)
- Windows 安装器提供标准安装向导、路径确认、解压进度、桌面与开始菜单的主程序/卸载快捷方式，以及系统卸载入口；安装后的程序使用快速启动结构。
- 在线资源库：
  [打开鼠标指针资源库](https://yuanyue1234.github.io/MousePointer/resources/)

### Step 2：导入方案

- 支持拖入 `.cur`、`.ani`、图片、压缩包、`exe` 或文件夹。
- 资源包内如果存在 `.inf`，程序会自动识别并建立方案。
- 也可以在应用的资源库页面打开在线资源库下载资源包。

### Step 3：编辑与应用

- 在鼠标方案页为各个状态选择资源。
- 右侧实时预览会显示当前方案效果。
- 点击应用后写入系统鼠标指针配置。

### Step 4：生成安装包

- 在方案页点击生成安装包。
- 软件自身的安装器和绿色版通过 GitHub Release 发布；鼠标方案安装包仍可在方案页生成。

## 运行源码

```powershell
.\.venv\Scripts\python.exe -m pip install -r requirements.txt
.\.venv\Scripts\python.exe main.py
```

## 打包

```powershell
.\scripts\build_portable.ps1 -PackageMode Both
```

输出位置：

```text
release-assets\鼠标指针配置生成器_绿色程序.exe
release-assets\鼠标指针配置生成器_安装程序.exe
release-assets\鼠标指针配置生成器_绿色程序_快速启动版\
release-assets\鼠标指针配置生成器_绿色程序_快速启动版.zip
release-assets\SHA256SUMS.txt
```

日常使用优先选择安装版或快速启动版；单文件版更便于临时传输，但首次启动需要先解压运行时。

## 参考

- 中英文切换逻辑参考了 InputTip 的实现思路：  
  https://inputtip.abgox.com/zh-CN/
- InputTip 扩展鼠标指针资源：  
  https://inputtip.abgox.com/zh-CN/download/extra
- 界面框架风格参考了 PyQt-Fluent-Widgets：  
  https://github.com/zhiyiYo/PyQt-Fluent-Widgets
- 像素指针指南文章：  
  https://mp.weixin.qq.com/s/DyO-dBMKf7RrMetCqji4jg
- 工具制作 BY ASUNNY：  
  https://asunny.top/

[python-badge]: https://img.shields.io/badge/Python-3.14-3776AB?style=for-the-badge&logo=python&logoColor=white
[python-url]: https://www.python.org/
[pyside-badge]: https://img.shields.io/badge/PySide6-Qt-41CD52?style=for-the-badge&logo=qt&logoColor=white
[pyside-url]: https://doc.qt.io/qtforpython-6/
[fluent-badge]: https://img.shields.io/badge/PyQt--Fluent--Widgets-UI-009688?style=for-the-badge
[fluent-url]: https://github.com/zhiyiYo/PyQt-Fluent-Widgets
[windows-badge]: https://img.shields.io/badge/Windows-10%2B-0078D6?style=for-the-badge&logo=windows&logoColor=white
[windows-url]: https://www.microsoft.com/windows/
