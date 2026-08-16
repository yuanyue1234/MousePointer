from __future__ import annotations

from PySide6.QtWidgets import QAbstractButton, QLabel, QWidget

CN_TO_EN = {
    "鼠标指针配置管理器": "Mouse Pointer Manager",
    "鼠标指针配置生成器": "Mouse Pointer Builder",
    "鼠标方案": "Schemes",
    "资源库": "Library",
    "方案切换": "Switching",
    "设置": "Settings",
    "推荐": "推荐",
    "时间切换": "Time switching",
    "计时切换": "Timer switching",
    "星期切换": "Weekday switching",
    "中英文切换": "Input language switching",
    "时间切换、计时切换、星期切换、中英文切换只能启用一种。开启或修改后会自动保存。": "Only one switching mode can be enabled. Changes are saved automatically.",
    "亮色模式": "Light mode",
    "暗色模式": "Dark mode",
    "每": "Every",
    "秒": "Seconds",
    "分钟": "Minutes",
    "随机": "Random",
    "顺序": "Sequential",
    "随机方案": "Random scheme",
    "中文输入": "Chinese input",
    "英文输入": "English input",
    "大写锁定": "Caps Lock",
    "后台根据当前前台窗口输入状态切换；大写锁定优先。": "The background service switches by the active input state. Caps Lock has priority.",
    "打开 Auto Dark Mode": "Open Auto Dark Mode",
    "打开 InputTip": "Open InputTip",
    "中英文切换鼠标指针资源（InputTip）": "InputTip cursor resources",
    "打开指针资源": "Open cursor resources",
    "鼠标文件存放位置": "Cursor file location",
    "选择": "Choose",
    "打开文件夹": "Open folder",
    "添加桌面快捷方式": "Add desktop shortcut",
    "自启动后台": "Start with Windows",
    "修复自启动": "Repair startup",
    "自启动状态：未开启": "Startup: Off",
    "自启动状态：正常": "Startup: OK",
    "任务计划受限，已使用普通自启动方式": "Task Scheduler is restricted; regular startup is being used.",
    "隐藏任务栏": "Hide tray",
    "关闭后驻留托盘": "Keep running in tray after closing",
    "开启后开机只保留后台进程；关闭窗口也不会显示托盘图标。": "When enabled, only the background service is kept and no tray icon is shown after closing.",
    "语言：英文": "Language: English",
    "保存设置": "Save settings",
    "检测更新": "Check updates",
    "GitHub 源地址": "GitHub source",
    "打开": "Open",
    "退出": "Exit",
    "新建": "New",
    "重命名": "Rename",
    "删除": "Delete",
    "导入": "Import",
    "导入压缩包": "Import archive",
    "导入文件夹": "Explorer",
    "保存": "Save",
    "截图导出": "Export screenshot",
    "方案预览截图": "Scheme preview",
    "导出完成": "Export complete",
    "已导出": "Exported",
    "没有可导出的方案内容。": "There is no scheme content to export.",
    "没有可导出的鼠标指针资源。": "There are no cursor resources to export.",
    "请选择导出位置": "Choose export location",
    "是否在桌面添加快捷方式？": "Add a desktop shortcut?",
    "后续也可以在设置里添加桌面快捷方式。": "You can also add it later from Settings.",
    "创建快捷方式": "Create shortcut",
    "快捷方式已创建": "Shortcut created",
    "自动保存": "Auto save",
    "已自动保存": "Auto saved",
    "版本：": "Version: ",
    "当前配置：": "Current: ",
    "下次切换：": "Next: ",
    "调整鼠标焦点": "Adjust cursor hotspot",
    " 焦点位置": " hotspot",
    "红色十字就是鼠标真正点击的位置。箭头一般在左上角，文本选择通常在中线附近。": "The red cross is the real click point. Arrows usually use the top-left area; text cursors are usually near the center line.",
    "焦点：X ": "Hotspot: X ",
    "已载入：": "Loaded: ",
    "载入失败": "Load failed",
    "添加可替换指针资源": "Add replacement cursor resources",
    "替换鼠标指针[": "Replacement cursors [",
    "已替换：": "Replaced: ",
    "已设置焦点：": "Hotspot saved: ",
    "选择鼠标文件": "Choose cursor file",
    "导入安装包、压缩包或光标文件": "Import installers, archives, or cursor files",
    "导入鼠标指针文件夹": "Import cursor folder",
    "批量导入": "Batch import",
    "识别到 ": "Detected ",
    " 份鼠标指针，正在批量添加。": " cursor schemes. Importing them now.",
    "发现重复方案": "Duplicate scheme",
    " 已存在，是否继续导入为新副本？\n选择“否”将跳过该方案。": " already exists. Import as a new copy?\nChoose No to skip it.",
    "已跳过": "Skipped",
    " 已存在，未重复导入。": " already exists and was skipped.",
    "导入失败": "Import failed",
    "导入完成": "Import complete",
    "已添加：": "Added: ",
    "请至少选择一个鼠标状态文件。": "Choose at least one cursor state file.",
    "文件不存在：": "File does not exist: ",
    "还不能保存": "Cannot save yet",
    "保存完成": "Save complete",
    "已保存：": "Saved: ",
    "保存失败": "Save failed",
    "还不能应用": "Cannot apply yet",
    "应用完成": "Apply complete",
    "正在应用鼠标方案": "Applying cursor scheme",
    "还不能生成": "Cannot build yet",
    "选择安装包保存位置": "Choose installer output folder",
    "生成完成": "Build complete",
    "正在生成安装包": "Building installer",
    "已恢复": "Restored",
    "已恢复应用前鼠标方案": "Restored the previous cursor scheme",
    "正在恢复鼠标方案": "Restoring cursor scheme",
    "删除完成": "Delete complete",
    "已删除：": "Deleted: ",
    "删除失败": "Delete failed",
    "操作失败": "Operation failed",
    "完成": "Complete",
    "失败": "Failed",
    "九宫格": "Grid",
    "资源已添加": "Resources added",
    "已导入 ": "Imported ",
    " 个方案": " schemes",
    " 个鼠标状态": " cursor states",
    "导入资源包或安装器": "Import resource package or installer",
    "导入资源文件夹": "Import resource folder",
    "点击时间框可选择时间，也可以手写具体时间。留空则不切换。": "Click a time field to choose a time, or type one manually. Leave blank to skip.",
    "应用时间切换": "Apply time switching",
    "时间切换已保存并开启后台自启动": "Time switching was saved and background startup was enabled.",
    "按固定间隔自动切换方案。选择“随机方案”时每次从方案库随机挑选。": "Switch at a fixed interval. Random scheme picks from the library each time.",
    "启用计时切换": "Enable timer switching",
    "应用计时切换": "Apply timer switching",
    "计时切换已保存并开启后台自启动": "Timer switching was saved and background startup was enabled.",
    "切换设置已保存": "Switching settings saved",
    "切换设置已保存并按当前状态应用": "Switching settings saved and applied to the current state.",
    "星期切换已保存并开启后台自启动": "Weekday switching was saved and background startup was enabled.",
    "选择鼠标文件存放位置": "Choose cursor file location",
    "设置已应用": "Settings applied",
    "没有可用的 GitHub Release": "No available GitHub Release",
    "仓库暂无 Release，不能自动下载。最新提交：": "The repository has no Release for automatic download. Latest commit: ",
    "当前已是最新版本：": "You are already on the latest version: ",
    "已下载：": "Downloaded: ",
    "。源码模式不会自动替换。": ". Source mode will not replace the app automatically.",
    "恢复鼠标方案": "Restore cursor scheme",
    "程序：": "App: ",
    "版本：": "Version: ",
    "当前提交：": "Commit: ",
    "程序目录：": "App folder: ",
    "数据目录：": "Data folder: ",
    "鼠标文件目录：": "Cursor folder: ",
    "安装包目录：": "Installer folder: ",
    "自启动启用：": "Startup enabled: ",
    "Run 项：": "Run entry: ",
    "启动快捷方式：": "Startup shortcut: ",
    "任务计划：": "Scheduled task: ",
    "诊断信息已复制到剪贴板": "Diagnostic info copied to clipboard.",
    "替换鼠标指针": "Replacement cursors",
    "添加资源": "Add resource",
    "清空资源": "Clear resources",
    "实时预览": "Live preview",
    "鼠标移入左侧配置行时同步切换": "Hover rows on the left to preview them here.",
    "预览大小": "Preview size",
    "鼠标大小": "Cursor size",
    "实时更新鼠标大小": "Live cursor size",
    "拖动可实时调整系统鼠标大小，应用和安装包会包含当前大小。": "Drag to update Windows cursor size live. Apply and installers include this size.",
    "正常选择": "Normal select",
    "帮助选择": "Help select",
    "后台运行": "Working in background",
    "忙": "Busy",
    "精确选择": "Precision select",
    "文本选择": "Text select",
    "手写": "Handwriting",
    "不可用": "Unavailable",
    "垂直调整大小": "Vertical resize",
    "水平调整大小": "Horizontal resize",
    "沿对角线调整大小 1": "Diagonal resize 1",
    "沿对角线调整大小 2": "Diagonal resize 2",
    "移动": "Move",
    "候选": "Alternate select",
    "链接选择": "Link select",
    "位置选择": "Location select",
    "个人选择": "Person select",
    "普通箭头": "Default pointer",
    "帮助提示": "Help pointer",
    "系统忙碌": "System busy",
    "准星": "Crosshair",
    "文本输入": "Text input",
    "手写笔": "Pen",
    "禁止": "Blocked",
    "上下拖动": "Vertical drag",
    "左右拖动": "Horizontal drag",
    "左上右下": "Top-left to bottom-right",
    "右上左下": "Top-right to bottom-left",
    "四向移动": "Four-way move",
    "候选选择": "Alternate choice",
    "链接": "Link",
    "位置": "Location",
    "个人": "Person",
    "鼠标大小设置": "Cursor size settings",
    "应用": "Apply",
    "生成安装包": "Build installer",
    "恢复": "Restore",
    "恢复应用前方案": "Restore previous scheme",
    "选择、导入、预览并应用鼠标指针方案": "Choose, import, preview, and apply cursor schemes.",
    "拖入 zip/rar/7z/exe 或文件夹开始导入鼠标方案": "Drop a zip/rar/7z/exe file or folder to import cursor schemes.",
    "导入后会告诉你哪些是可直接应用的方案，哪些只是资源包。": "After import, the app will show which items can be applied and which are resource packs.",
    "打开在线资源库下载更多鼠标方案。": "Open the online library to download more cursor schemes.",
    "打开在线资源库下载文件，放入鼠标文件目录后点击刷新。": "Open the online library, download files into the cursor folder, then refresh.",
    "在线资源库": "Online library",
    "导入资源": "Import resources",
    "刷新": "Refresh",
    "恢复上一份鼠标方案": "Restore previous scheme",
    "暂无资源": "No resources",
    "拖动鼠标资源到此可以快速替换鼠标文件": "Drop cursor resources here to replace files quickly.",
    "拖入文件即可导入或替换当前选中项": "Drop files to import or replace the selected item.",
    "支持拖入 .cur / .ani / 图片 / zip / rar / 7z / exe": "Supports .cur / .ani / images / zip / rar / 7z / exe.",
    "拖入压缩包、安装器或文件夹添加到资源库": "Drop archives, installers, or folders to add to the library.",
    "未选择": "Not selected",
    "星期一": "Monday",
    "星期二": "Tuesday",
    "星期三": "Wednesday",
    "星期四": "Thursday",
    "星期五": "Friday",
    "星期六": "Saturday",
    "星期日": "Sunday",
    "根据星期自动应用对应方案。留空则当天不切换。": "Apply schemes by weekday. Leave empty to skip that day.",
    "应用星期切换": "Apply weekday switching",
}


EN_TO_CN = {value: key for key, value in CN_TO_EN.items()}


def ui_english_enabled(backend) -> bool:
    return backend.load_settings().get("english_enabled", "false").lower() in {"1", "true", "yes", "on"}


def tr_text(text: str, english: bool) -> str:
    if not english:
        return text
    if text in CN_TO_EN:
        return CN_TO_EN[text]
    if text == "让新手小白也能用，让鼠标指针制作者能方便编辑和生成。":
        return "Mission: make cursor management simple for beginners and practical for cursor creators."
    if text.startswith("当前配置："):
        return text.replace("当前配置：", "Current: ", 1)
    if text.startswith("下次切换："):
        return text.replace("下次切换：", "Next: ", 1)
    if text.startswith("自启动状态：未开启"):
        return text.replace("自启动状态：未开启", "Startup: Off", 1)
    if text.startswith("自启动状态：正常"):
        return text.replace("自启动状态：正常", "Startup: OK", 1).replace("注册表", "Registry").replace("启动文件夹", "Startup folder").replace("任务计划", "Task Scheduler").replace("任务计划受限，已使用普通自启动方式", "Task Scheduler is restricted; regular startup is being used.")
    if text.startswith("版本："):
        return text.replace("版本：", "Version: ", 1).replace("当前提交：", "Commit: ")
    return text


def set_translated_text(widget, text: str, backend) -> None:
    widget.setProperty("_zh_text", text)
    widget.setText(tr_text(text, ui_english_enabled(backend)))


def restore_cn_text(text: str) -> str:
    return EN_TO_CN.get(text, text)


def apply_widget_language(root: QWidget, english: bool) -> None:
    widgets = list(root.findChildren(QLabel)) + list(root.findChildren(QAbstractButton))
    for widget in widgets:
        text = widget.text()
        if not text:
            continue
        original = widget.property("_zh_text")
        if original is None:
            original = restore_cn_text(text)
            widget.setProperty("_zh_text", original)
        widget.setText(tr_text(str(original), english))

