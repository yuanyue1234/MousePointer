# Rust 迁移验收

合并基线为 0f8f231。v2.7 的 Windows 应用、数据与交互是功能基准。旧稳定分支的 WinUI 工程保存在 master 的合并提交里，迁移分支在 e509f86 移除了该原型。冲突文件采用 v2.7，发布前需逐项核对旧修复分支的独有行为。

## 性能和代码量

- 使用相同机器、相同输入和 release 构建。分别记录冷启动、预览首帧、批量库读取、滚动、动画解析、系统应用和托盘驻留内存。
- 解析基准测量已经读入内存的 CUR/ANI 元数据，结果计数必须相同。首轮优化后的 Windows 样本为 aero_arrow.cur、aero_busy.ani 和 aero_working.ani，每轮 5,000 次遍历，5 轮中位数为 Python 4890.63 ms、Rust 6.40 ms。该数据只覆盖解析。
- 预览进程启动对照使用 aero_busy.ani，从进程启动计时到可见窗口句柄出现。首次七轮在并行构建期间运行，Python 源码与 Rust 调试构建的中位数分别为 6449.2 ms 和 5555.1 ms，约 1.16 倍。后续需要用空闲机器上的 Rust release 构建复测首帧。
- 同一 ANI 的七轮 release 复测中，Python 源码中位数 3264.9 ms，Rust release 648.8 ms，约 5.03 倍。计时终点仍是可见窗口句柄，首帧与完整工作流需另测。
- 基线 Git 跟踪的 Python、PowerShell、C# 和 JavaScript 共 21,410 个物理行，含测试及已合入的 WinUI 原型。用相同口径加入 Rust 源码并将生产和测试另外列账。生成的锁文件、文档和资源单独统计。
- Python 与 Rust 并存期间，同口径实测为 39,387 行（包含属性测试）。达到减半需要完成入口对照、移出旧运行时代码，并继续合并重复的已迁移实现。

```powershell
cargo build --locked --release --manifest-path rust/Cargo.toml --example codec_bench
py scripts/compare_codec_performance.py --rust rust/target/release/examples/codec_bench.exe C:/Windows/Cursors/aero_arrow.cur C:/Windows/Cursors/aero_busy.ani C:/Windows/Cursors/aero_working.ani
```

## 功能验收

在 Windows 的 MSVC 开发环境中使用 Rust 1.100.1 和 CMake 构建桌面。

```powershell
cargo +1.100.1 build --locked --manifest-path rust/Cargo.toml --features desktop
cargo +1.100.1 test --locked --manifest-path rust/Cargo.toml --features preview
```

真实文件验收已从隔离用户目录使用 `--import-inf` 导入系统 CUR 样本，窗口可见，落盘清单中的 Arrow 映射与 revision 1 均存在。Win32 注册表应用、恢复与关联的自动测试使用 mock。

更新检查按已安装的应用文件名区分安装包与便携包。下载在同目录暂存，校验大小和 SHA-256 后提交。测试覆盖篡改、原文件保留和清理暂存文件。发布工作流准备同时上传 Rust 工件及其校验文件，现有 Python 工件继续提供。真实更新、安装升级与卸载还需在隔离 Windows 环境中走完。

| 功能 | 证据 |
| --- | --- |
| 旧数据 | 默认和自定义存储目录、历史清单、原图关联、顺序、revision、资源池与回收站 |
| 导入与安装包 | CUR、ANI、图片、INF、多方案包、ZIP/RAR/7z/EXE、目录拖拽、同名冲突、错误与取消 |
| 编辑器 | 新建、重命名、删除、撤销、替换、热点、大小、逐角色预览与 GIF 导出 |
| Windows 系统层 | 局部应用、默认角色、持久备份与恢复、SPI 和回退路径、锁竞争、失败注入 |
| 后台 | 定时、日、周、输入法每条路径，托盘唤回、开机启动与单实例 |
| 发布 | 绿色版、安装版、静默安装、升级、卸载、资源包关联和更新校验 |
| UI | Windows 10 和 11、高 DPI、多窗口、中文 IME、无闪现启动 |
| Pages | 网站资源与发布入口的历史修复随当前站点一并验收 |

## 属性及模型

| 历史源 | 属性或待验证的不变量 |
| --- | --- |
| 79d9807 | 多分辨率 CUR 热点始终在帧内且归一化重写幂等。ANI 重写仅改变热点字节，帧顺序、重复帧、时序、未知块及补齐字节都保留。 |
| ed79045、8b493e2 | INF 匹配保留顺序、空槽、CopyFiles 重命名、编码及排除回退选项。生成 INF 后再解析得到等价的映射。 |
| 85925f8 | 替换移动旧资源到资源池，移除传入资源并清理相应热点，资源内容的集合守恒。 |
| 82ca31a、9272168 | 过期 revision 无法覆盖已提交版本，已发布清单只指向完整资源，重命名保留存储键，未知字段和原图关联在提交后仍可解读。 |
| 20e05e2、451f292 | 已应用资源独立于编辑器文件，可回滚的失败恢复原值，回滚失败标记状态未知，后续失败回滚保留未知状态。 |
| 0dfdc60、8d8d491、0b26bbf、f0c5ff6 | 大小归一化落在允许的格点，实时更新只影响相符的方案世代，正常刷新先重载方案后应用大小。 |
| 7719870 | 定时应用失败时顺序索引和去重键保持原值。发行校验对 SHA-256 变更敏感，已验证工件原子发布。 |
| f04ead8、afebafd | 初次安装保留用户关联，静默参数有效，卸载清理安装实例所属条目。 |

当前有限状态模型穷举 1,920 个初始状态及失败组合。它把系统 API 当成会成功或失败的原子步骤，并排除第三方并发写注册表。模型与宿主行为仍需通过故障注入和 Windows 端到端测试核对。
