# QA 与发布检查规格

## 自动检查

- `.\.venv\Scripts\python.exe -m compileall main.py fluent_ui.py cursor_preview_light.py cursor_core ui_pages tests`
- `.\.venv\Scripts\python.exe -m unittest tests.test_cursor_metadata`
- `git diff --check`
- `.\scripts\build_portable.ps1 -PackageMode Both`
- 单文件版和快速启动版分别执行 `--runtime-check`，确认内嵌 Python、PyInstaller、7-Zip 和运行目录写入均为 `OK`。
- `.\scripts\measure_preview_startup.ps1 -Mode OneFile` 与 `-Mode OneDir` 均应出现预览窗口且不超时。

## 手动 UI 检查

- 资源库列表视图：单选、应用、删除、刷新后状态正确。
- 资源库宫格视图：选择和底部操作与列表一致。
- 方案编辑页：`.ani` 和 `.cur` 标识不遮挡图标。
- 替换资源池：单文件拖入、删除、拖到角色行都正常。
- 资源库预览：小图不显示逐个动静标识，方案名旁只显示汇总。
- 首次进入资源库时卡片先出现，预览分批补齐，滚动和窗口交互不应长时间冻结。
- 实时预览栏保持 360px 固定宽度；普通窗口与最大化时角色列表不被遮挡。
- 方案切换页只显示当前模式配置；关闭、定时、间隔、每周、输入状态五种模式互斥。
- 默认侧边栏收起；最大化或全屏后自动展开，恢复普通窗口后再次收起。

## 真机检查

- Windows 10 x64 与 Windows 11 x64。
- 普通启动、后台启动、托盘启动。
- 无自动规则且未开启“关闭后驻留托盘”时，关闭窗口后确认同名进程为 0。
- 开启“关闭后驻留托盘”后确认托盘存在；开启自动规则后确认后台仍能切换。
- 开机自启动、隐藏任务栏、托盘打开主窗口和托盘退出。
- 应用方案、恢复应用前方案、系统鼠标大小。
- ZIP/RAR/7z/EXE/文件夹、多 INF、中文路径、无 INF 图片资源包导入。
- 导出 ZIP 后确认包含 `install.inf` 与资源；生成安装器后从干净目录安装。
- 单文件版与快速启动版都从干净目录启动；优先把快速启动版作为日常版本验收。

## 记录要求

- 每次发布记录 Windows 版本、是否管理员、是否安装安全软件。
- 真实 `.ani`、加密 RAR、多 INF 包、中文路径包必须记录样本来源。
- 未拿到真实素材的项目只能标记为待验证，不能标记通过。
