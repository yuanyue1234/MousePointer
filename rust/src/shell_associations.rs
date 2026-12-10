//! Windows 文件关联（`.cur` / `.ani` / `.inf`）注册、旧处理器恢复与命令构造。
//!
//! 迁移自 `cursor_core/windows.py` 与 `main.py` 中的关联命令与 CLI 处理约定：
//! - `.cur` -> `MousePointer.CursorFile`（`"Mouse Pointer Cursor File"`），命令带 `--preview-cursor "%1"`
//! - `.ani` -> `MousePointer.AnimatedCursorFile`（`"Mouse Pointer Animated Cursor File"`），命令带 `--preview-cursor "%1"`
//! - `.inf` -> `MousePointer.CursorSchemeInf`（`"Mouse Pointer Scheme INF File"`），命令带 `--import-inf "%1"`
//!
//! # 安全边界
//!
//! - 本模块**不会**在加载、构造或 `Drop` 时自动修改任何注册表或操作系统关联；
//!   所有写入、删除与 `SHChangeNotify` 仅在调用方显式调用对应方法时触发。
//! - 所有测试均使用内存态 `MockClassRegistry` 与 `InMemorySettingsStore`，绝不触碰宿主真实注册表或文件关联。

use serde_json::{Map, Value};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
};

pub const CUR_FILE_PROG_ID: &str = "MousePointer.CursorFile";
pub const ANI_FILE_PROG_ID: &str = "MousePointer.AnimatedCursorFile";
pub const INF_FILE_PROG_ID: &str = "MousePointer.CursorSchemeInf";

pub const CUR_FILE_LABEL: &str = "Mouse Pointer Cursor File";
pub const ANI_FILE_LABEL: &str = "Mouse Pointer Animated Cursor File";
pub const INF_FILE_LABEL: &str = "Mouse Pointer Scheme INF File";

pub const SETTING_CURSOR_FILE_ASSOCIATION_ENABLED: &str = "cursor_file_association_enabled";
pub const SETTING_INF_FILE_ASSOCIATION_ENABLED: &str = "inf_file_association_enabled";
pub const SETTING_BACKUP_CUR: &str = "file_assoc_backup_cur";
pub const SETTING_BACKUP_CUR_ICON: &str = "file_assoc_backup_cur_icon";
pub const SETTING_BACKUP_ANI: &str = "file_assoc_backup_ani";
pub const SETTING_BACKUP_ANI_ICON: &str = "file_assoc_backup_ani_icon";
pub const SETTING_BACKUP_INF: &str = "file_assoc_backup_inf";
pub const SETTING_BACKUP_INF_ICON: &str = "file_assoc_backup_inf_icon";

pub const CLI_PREVIEW_CURSOR_FLAG: &str = "--preview-cursor";
pub const CLI_IMPORT_INF_FLAG: &str = "--import-inf";

#[derive(Debug, Clone, Copy)]
struct AssociationSpec {
    ext: &'static str,
    prog_id: &'static str,
    label: &'static str,
    backup_key: &'static str,
    icon_backup_key: &'static str,
}

const CURSOR_ASSOC_SPECS: [AssociationSpec; 2] = [
    AssociationSpec {
        ext: ".cur",
        prog_id: CUR_FILE_PROG_ID,
        label: CUR_FILE_LABEL,
        backup_key: SETTING_BACKUP_CUR,
        icon_backup_key: SETTING_BACKUP_CUR_ICON,
    },
    AssociationSpec {
        ext: ".ani",
        prog_id: ANI_FILE_PROG_ID,
        label: ANI_FILE_LABEL,
        backup_key: SETTING_BACKUP_ANI,
        icon_backup_key: SETTING_BACKUP_ANI_ICON,
    },
];

const INF_ASSOC_SPEC: [AssociationSpec; 1] = [AssociationSpec {
    ext: ".inf",
    prog_id: INF_FILE_PROG_ID,
    label: INF_FILE_LABEL,
    backup_key: SETTING_BACKUP_INF,
    icon_backup_key: SETTING_BACKUP_INF_ICON,
}];

// ---------------------------------------------------------------------------
// 命令行构造与 CLI 参数解析
// ---------------------------------------------------------------------------

/// 按 Windows `CommandLineToArgvW` / Python `subprocess.list2cmdline` 规则转义单个参数。
pub fn quote_windows_cmdline_arg(arg: &str) -> String {
    let needs_quotes = arg.is_empty() || arg.chars().any(|ch| matches!(ch, ' ' | '\t' | '"'));
    let mut out = String::with_capacity(arg.len() + 4);
    if needs_quotes {
        out.push('"');
    }
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
            out.push('"');
            backslashes = 0;
        } else {
            out.extend(std::iter::repeat_n('\\', backslashes));
            out.push(ch);
            backslashes = 0;
        }
    }
    if backslashes > 0 {
        out.extend(std::iter::repeat_n(
            '\\',
            if needs_quotes {
                backslashes * 2
            } else {
                backslashes
            },
        ));
    }
    if needs_quotes {
        out.push('"');
    }
    out
}

fn format_association_command(exe_path: &Path, flag: &str) -> String {
    let exe = quote_windows_cmdline_arg(&exe_path.to_string_lossy());
    format!("{exe} {flag} \"%1\"")
}

/// 构造 `.cur` / `.ani` 关联的预览命令（纯函数，不访问环境或注册表）。
pub fn preview_cursor_command_for(exe_path: &Path) -> String {
    format_association_command(exe_path, CLI_PREVIEW_CURSOR_FLAG)
}

/// 构造 `.inf` 关联的导入命令（纯函数，不访问环境或注册表）。
pub fn import_inf_command_for(exe_path: &Path) -> String {
    format_association_command(exe_path, CLI_IMPORT_INF_FLAG)
}

/// 构造 `.cur` / `.ani` 关联命令；`exe_path` 为 `None` 时解析当前可执行文件路径。
pub fn preview_cursor_command(exe_path: Option<&Path>) -> io::Result<String> {
    match exe_path {
        Some(path) => Ok(preview_cursor_command_for(path)),
        None => Ok(preview_cursor_command_for(&env::current_exe()?)),
    }
}

/// 构造 `.inf` 关联命令；`exe_path` 为 `None` 时解析当前可执行文件路径。
pub fn import_inf_command(exe_path: Option<&Path>) -> io::Result<String> {
    match exe_path {
        Some(path) => Ok(import_inf_command_for(path)),
        None => Ok(import_inf_command_for(&env::current_exe()?)),
    }
}

/// 由文件关联拉起进程时对应的 CLI 动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssociationCliAction {
    PreviewCursor(PathBuf),
    ImportInf(PathBuf),
}

/// 解析文件关联相关的 CLI 参数（不含程序名 `argv[0]`），使用真实文件系统判断拆分路径是否存在。
pub fn parse_association_cli_args<I, S>(args: I) -> Result<Option<AssociationCliAction>, String>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
{
    parse_association_cli_args_with_exists(args, |path| path.exists())
}

/// 解析文件关联相关的 CLI 参数，可注入 `path_exists` 以便纯内存单元测试。
///
/// 覆盖参数：
/// - `--preview-cursor <path>`：支持路径被拆分为多个参数片时按空格回拼验证（与 `main.py` 一致）
/// - `--import-inf <path>`：提取待导入 `.inf` 文件路径
pub fn parse_association_cli_args_with_exists<I, S, F>(
    args: I,
    mut path_exists: F,
) -> Result<Option<AssociationCliAction>, String>
where
    I: IntoIterator<Item = S>,
    S: Into<OsString>,
    F: FnMut(&Path) -> bool,
{
    let items: Vec<OsString> = args.into_iter().map(Into::into).collect();
    for (index, item) in items.iter().enumerate() {
        if item == OsStr::new(CLI_PREVIEW_CURSOR_FLAG) {
            let target = resolve_cli_path(&items[index + 1..], true, &mut path_exists)
                .ok_or_else(|| "缺少指针路径".to_owned())?;
            return Ok(Some(AssociationCliAction::PreviewCursor(target)));
        }
        if item == OsStr::new(CLI_IMPORT_INF_FLAG) {
            let target = resolve_cli_path(&items[index + 1..], false, &mut path_exists)
                .ok_or_else(|| "缺少 INF 文件路径".to_owned())?;
            return Ok(Some(AssociationCliAction::ImportInf(target)));
        }
    }
    Ok(None)
}

fn resolve_cli_path<F>(
    rest: &[OsString],
    allow_space_join: bool,
    path_exists: &mut F,
) -> Option<PathBuf>
where
    F: FnMut(&Path) -> bool,
{
    let first = rest.first()?;
    if first.is_empty() {
        return None;
    }
    let direct = PathBuf::from(first);
    if allow_space_join && !path_exists(&direct) && rest.len() > 1 {
        let mut joined = OsString::new();
        for (i, part) in rest.iter().enumerate() {
            if i > 0 {
                joined.push(" ");
            }
            joined.push(part);
        }
        let joined_path = PathBuf::from(joined);
        if path_exists(&joined_path) {
            return Some(joined_path);
        }
    }
    Some(direct)
}

// ---------------------------------------------------------------------------
// 平台抽象 Trait（生产走 winreg，测试全走 Mock/内存）
// ---------------------------------------------------------------------------

pub trait ClassRegistry {
    /// 读取 `HKCU\Software\Classes\{path}` 下指定值（`""` 为默认值），不存在返回 `Ok(None)`。
    fn read_hkcu_class_value(&self, path: &str, value_name: &str) -> io::Result<Option<String>>;
    /// 先读 `HKCU\Software\Classes\{path}`，缺失时回退读 `HKCR\{path}`。
    fn read_class_value(&self, path: &str, value_name: &str) -> io::Result<Option<String>>;
    /// 读取 `HKLM\Software\Classes\{path}` 下指定值，不存在返回 `Ok(None)`。
    fn read_machine_class_value(&self, path: &str, value_name: &str) -> io::Result<Option<String>>;
    /// 写入 `HKCU\Software\Classes\{path}` 下的 `REG_SZ` 字符串值。
    fn write_hkcu_class_value(&self, path: &str, value_name: &str, value: &str) -> io::Result<()>;
    /// 递归删除 `HKCU\Software\Classes\{path}` 键树；不存在时视为成功。
    fn delete_hkcu_class_tree(&self, path: &str) -> io::Result<()>;
    /// 通知 Windows Shell 刷新文件关联缓存（`SHChangeNotify(SHCNE_ASSOCCHANGED, ...)`）。
    fn notify_associations_changed(&self);
}

pub trait AssociationSettingsStore {
    fn load_settings(&self) -> io::Result<Map<String, Value>>;
    fn save_settings(&self, settings: &Map<String, Value>) -> io::Result<()>;
}

// ---------------------------------------------------------------------------
// Win32 注册表实现（winreg，仅显式调用时触碰 HKCU\Software\Classes）
// ---------------------------------------------------------------------------

#[cfg(windows)]
#[derive(Debug, Default, Clone, Copy)]
pub struct Win32ClassRegistry;

#[cfg(windows)]
impl Win32ClassRegistry {
    fn classes_subkey(path: &str) -> String {
        let trimmed = path.trim_start_matches('\\');
        if trimmed.is_empty() {
            r"Software\Classes".to_owned()
        } else {
            format!(r"Software\Classes\{trimmed}")
        }
    }

    fn read_string_value(
        root: winreg::HKEY,
        subkey: &str,
        value_name: &str,
        ignore_access_or_type_errors: bool,
    ) -> io::Result<Option<String>> {
        use winreg::{RegKey, enums::KEY_READ};

        let key = match RegKey::predef(root).open_subkey_with_flags(subkey, KEY_READ) {
            Ok(key) => key,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) if ignore_access_or_type_errors => return Ok(None),
            Err(err) => return Err(err),
        };
        match key.get_value::<String, _>(value_name) {
            Ok(val) => Ok(Some(val)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(_) if ignore_access_or_type_errors => Ok(None),
            Err(err) => Err(err),
        }
    }
}

#[cfg(windows)]
impl ClassRegistry for Win32ClassRegistry {
    fn read_hkcu_class_value(&self, path: &str, value_name: &str) -> io::Result<Option<String>> {
        Self::read_string_value(
            winreg::enums::HKEY_CURRENT_USER,
            &Self::classes_subkey(path),
            value_name,
            false,
        )
    }

    fn read_class_value(&self, path: &str, value_name: &str) -> io::Result<Option<String>> {
        if let Some(val) = Self::read_string_value(
            winreg::enums::HKEY_CURRENT_USER,
            &Self::classes_subkey(path),
            value_name,
            true,
        )? {
            return Ok(Some(val));
        }
        Self::read_string_value(
            winreg::enums::HKEY_CLASSES_ROOT,
            path.trim_start_matches('\\'),
            value_name,
            true,
        )
    }

    fn read_machine_class_value(&self, path: &str, value_name: &str) -> io::Result<Option<String>> {
        Self::read_string_value(
            winreg::enums::HKEY_LOCAL_MACHINE,
            &Self::classes_subkey(path),
            value_name,
            true,
        )
    }

    fn write_hkcu_class_value(&self, path: &str, value_name: &str, value: &str) -> io::Result<()> {
        use winreg::{
            RegKey,
            enums::{HKEY_CURRENT_USER, KEY_SET_VALUE},
        };

        let subkey = Self::classes_subkey(path);
        let (key, _) =
            RegKey::predef(HKEY_CURRENT_USER).create_subkey_with_flags(&subkey, KEY_SET_VALUE)?;
        key.set_value(value_name, &value)
    }

    fn delete_hkcu_class_tree(&self, path: &str) -> io::Result<()> {
        use winreg::{RegKey, enums::HKEY_CURRENT_USER};

        let subkey = Self::classes_subkey(path);
        match RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&subkey) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
        }
    }

    fn notify_associations_changed(&self) {
        const SHCNE_ASSOCCHANGED: i32 = 0x0800_0000;
        const SHCNF_IDLIST: u32 = 0x0000;
        unsafe {
            win32_shell::SHChangeNotify(
                SHCNE_ASSOCCHANGED,
                SHCNF_IDLIST,
                std::ptr::null(),
                std::ptr::null(),
            );
        }
    }
}

#[cfg(windows)]
mod win32_shell {
    use std::ffi::c_void;

    #[link(name = "shell32")]
    unsafe extern "system" {
        pub fn SHChangeNotify(
            w_event_id: i32,
            u_flags: u32,
            dw_item1: *const c_void,
            dw_item2: *const c_void,
        );
    }
}

// ---------------------------------------------------------------------------
// settings.json 持久化实现
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct JsonAssociationSettingsStore {
    settings_file: PathBuf,
}

impl JsonAssociationSettingsStore {
    pub fn new(settings_file: impl Into<PathBuf>) -> Self {
        Self {
            settings_file: settings_file.into(),
        }
    }

    pub fn settings_file(&self) -> &Path {
        &self.settings_file
    }
}

impl AssociationSettingsStore for JsonAssociationSettingsStore {
    fn load_settings(&self) -> io::Result<Map<String, Value>> {
        if !self.settings_file.exists() {
            return Ok(Map::new());
        }
        let raw = fs::read(&self.settings_file)?;
        let clean = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&raw);
        let parsed: Value = serde_json::from_slice(clean)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        match parsed {
            Value::Object(map) => Ok(map),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "settings.json 顶层必须是 JSON 对象",
            )),
        }
    }

    fn save_settings(&self, settings: &Map<String, Value>) -> io::Result<()> {
        crate::atomic_file::write_json(&self.settings_file, settings)
    }
}

// ---------------------------------------------------------------------------
// 核心文件关联服务
// ---------------------------------------------------------------------------

pub struct ShellAssociationService<R, S> {
    registry: R,
    settings: S,
}

#[cfg(windows)]
impl ShellAssociationService<Win32ClassRegistry, JsonAssociationSettingsStore> {
    /// 构造基于 Win32 `winreg` 与磁盘 `settings.json` 的服务实例。
    /// 构造本身不执行任何注册表读写。
    pub fn new_win32(settings_file: impl Into<PathBuf>) -> Self {
        Self::new(
            Win32ClassRegistry,
            JsonAssociationSettingsStore::new(settings_file),
        )
    }
}

impl<R, S> ShellAssociationService<R, S>
where
    R: ClassRegistry,
    S: AssociationSettingsStore,
{
    pub fn new(registry: R, settings: S) -> Self {
        Self { registry, settings }
    }

    pub fn registry(&self) -> &R {
        &self.registry
    }

    pub fn settings(&self) -> &S {
        &self.settings
    }

    /// 查找指定扩展名原先的默认图标（跳过本程序自管 ProgID）。
    pub fn default_icon_for_cursor_extension(
        &self,
        ext: &str,
        current_prog_id: &str,
    ) -> io::Result<String> {
        let machine_prog_id = self
            .registry
            .read_machine_class_value(ext, "")?
            .unwrap_or_default();
        let class_prog_id = self.registry.read_class_value(ext, "")?.unwrap_or_default();

        for prog_id in [current_prog_id, &machine_prog_id, &class_prog_id] {
            if prog_id.is_empty() || is_managed_prog_id(prog_id) {
                continue;
            }
            let icon_subkey = format!(r"{prog_id}\DefaultIcon");
            let icon = self
                .registry
                .read_class_value(&icon_subkey, "")?
                .unwrap_or_default();
            if !icon.is_empty() {
                return Ok(icon);
            }
            let machine_icon = self
                .registry
                .read_machine_class_value(&icon_subkey, "")?
                .unwrap_or_default();
            if !machine_icon.is_empty() {
                return Ok(machine_icon);
            }
        }
        Ok(String::new())
    }

    /// 注册 `.cur` 与 `.ani` 文件关联（写入 HKCU\Software\Classes 并备份旧处理器）。
    pub fn register_cursor_file_associations(&self, exe_path: Option<&Path>) -> io::Result<()> {
        let command = preview_cursor_command(exe_path)?;
        let mut data = self.settings.load_settings()?;
        self.register_specs(
            &CURSOR_ASSOC_SPECS,
            &command,
            SETTING_CURSOR_FILE_ASSOCIATION_ENABLED,
            &mut data,
        )?;
        self.settings.save_settings(&data)?;
        self.registry.notify_associations_changed();
        Ok(())
    }

    /// 注销 `.cur` 与 `.ani` 文件关联并恢复先前备份的处理器。
    pub fn unregister_cursor_file_associations(&self) -> io::Result<()> {
        let mut data = self.settings.load_settings()?;
        self.unregister_specs(
            &CURSOR_ASSOC_SPECS,
            SETTING_CURSOR_FILE_ASSOCIATION_ENABLED,
            &mut data,
        )?;
        self.settings.save_settings(&data)?;
        self.registry.notify_associations_changed();
        Ok(())
    }

    /// 按开关应用 `.cur` / `.ani` 文件关联设置。
    pub fn apply_cursor_file_association_setting(
        &self,
        enabled: bool,
        exe_path: Option<&Path>,
    ) -> io::Result<()> {
        if enabled {
            self.register_cursor_file_associations(exe_path)
        } else {
            self.unregister_cursor_file_associations()
        }
    }

    /// 注册 `.inf` 文件关联（写入 HKCU\Software\Classes 并备份旧处理器）。
    pub fn register_inf_file_association(&self, exe_path: Option<&Path>) -> io::Result<()> {
        let command = import_inf_command(exe_path)?;
        let mut data = self.settings.load_settings()?;
        self.register_specs(
            &INF_ASSOC_SPEC,
            &command,
            SETTING_INF_FILE_ASSOCIATION_ENABLED,
            &mut data,
        )?;
        self.settings.save_settings(&data)?;
        self.registry.notify_associations_changed();
        Ok(())
    }

    /// 注销 `.inf` 文件关联并恢复先前备份的处理器。
    pub fn unregister_inf_file_association(&self) -> io::Result<()> {
        let mut data = self.settings.load_settings()?;
        self.unregister_specs(
            &INF_ASSOC_SPEC,
            SETTING_INF_FILE_ASSOCIATION_ENABLED,
            &mut data,
        )?;
        self.settings.save_settings(&data)?;
        self.registry.notify_associations_changed();
        Ok(())
    }

    /// 按开关应用 `.inf` 文件关联设置。
    pub fn apply_inf_file_association_setting(
        &self,
        enabled: bool,
        exe_path: Option<&Path>,
    ) -> io::Result<()> {
        if enabled {
            self.register_inf_file_association(exe_path)
        } else {
            self.unregister_inf_file_association()
        }
    }

    pub fn is_cursor_file_association_enabled(&self) -> io::Result<bool> {
        let data = self.settings.load_settings()?;
        Ok(setting_enabled(
            &data,
            SETTING_CURSOR_FILE_ASSOCIATION_ENABLED,
        ))
    }

    pub fn is_inf_file_association_enabled(&self) -> io::Result<bool> {
        let data = self.settings.load_settings()?;
        Ok(setting_enabled(&data, SETTING_INF_FILE_ASSOCIATION_ENABLED))
    }

    fn register_specs(
        &self,
        specs: &[AssociationSpec],
        command: &str,
        enabled_key: &str,
        data: &mut Map<String, Value>,
    ) -> io::Result<()> {
        for spec in specs {
            let current = self
                .registry
                .read_hkcu_class_value(spec.ext, "")?
                .unwrap_or_default();
            if current != spec.prog_id && !data.contains_key(spec.backup_key) {
                data.insert(spec.backup_key.to_owned(), Value::String(current.clone()));
            }
            if current != spec.prog_id && !data.contains_key(spec.icon_backup_key) {
                let icon = self.default_icon_for_cursor_extension(spec.ext, &current)?;
                data.insert(spec.icon_backup_key.to_owned(), Value::String(icon));
            }
            self.registry
                .write_hkcu_class_value(spec.ext, "", spec.prog_id)?;
            self.registry
                .write_hkcu_class_value(spec.prog_id, "", spec.label)?;
            let icon_value = setting_nonempty_string(data, spec.icon_backup_key)
                .map(Ok)
                .unwrap_or_else(|| self.default_icon_for_cursor_extension(spec.ext, &current))?;
            let default_icon_key = format!(r"{}\DefaultIcon", spec.prog_id);
            if !icon_value.is_empty() {
                self.registry
                    .write_hkcu_class_value(&default_icon_key, "", &icon_value)?;
            } else {
                self.registry.delete_hkcu_class_tree(&default_icon_key)?;
            }
            let command_key = format!(r"{}\shell\open\command", spec.prog_id);
            self.registry
                .write_hkcu_class_value(&command_key, "", command)?;
        }
        data.insert(enabled_key.to_owned(), Value::String("1".to_owned()));
        Ok(())
    }

    fn unregister_specs(
        &self,
        specs: &[AssociationSpec],
        enabled_key: &str,
        data: &mut Map<String, Value>,
    ) -> io::Result<()> {
        for spec in specs {
            self.restore_extension_association(spec.ext, spec.prog_id, spec.backup_key, data)?;
            self.registry.delete_hkcu_class_tree(spec.prog_id)?;
            data.remove(spec.backup_key);
            data.remove(spec.icon_backup_key);
        }
        data.insert(enabled_key.to_owned(), Value::String("0".to_owned()));
        Ok(())
    }

    fn restore_extension_association(
        &self,
        ext: &str,
        prog_id: &str,
        backup_key: &str,
        data: &Map<String, Value>,
    ) -> io::Result<()> {
        let current = self
            .registry
            .read_hkcu_class_value(ext, "")?
            .unwrap_or_default();
        let saved = setting_string(data, backup_key);
        if current == prog_id {
            if !saved.is_empty() {
                self.registry.write_hkcu_class_value(ext, "", &saved)?;
            } else {
                self.registry.delete_hkcu_class_tree(ext)?;
            }
        }
        Ok(())
    }
}

fn is_managed_prog_id(prog_id: &str) -> bool {
    matches!(
        prog_id,
        CUR_FILE_PROG_ID | ANI_FILE_PROG_ID | INF_FILE_PROG_ID
    )
}

fn setting_string(data: &Map<String, Value>, key: &str) -> String {
    match data.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn setting_nonempty_string(data: &Map<String, Value>, key: &str) -> Option<String> {
    let val = setting_string(data, key);
    if val.is_empty() { None } else { Some(val) }
}

fn setting_enabled(data: &Map<String, Value>, key: &str) -> bool {
    match data.get(key) {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(n)) => n.as_i64() == Some(1),
        Some(Value::String(s)) => {
            matches!(
                s.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            ) || matches!(s.trim(), "是" | "开启")
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// 单元测试（仅使用内存 Mock 注册表与内存设置存储，不触碰真实系统）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        collections::BTreeMap,
        sync::{
            Mutex,
            atomic::{AtomicUsize, Ordering},
        },
    };
    use tempfile::TempDir;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum RegistryOp {
        WriteHkcu {
            path: String,
            value_name: String,
            value: String,
        },
        DeleteHkcuTree {
            path: String,
        },
        NotifyChanged,
    }

    #[derive(Default)]
    struct MockClassRegistry {
        hkcu: Mutex<BTreeMap<(String, String), String>>,
        hkcr: Mutex<BTreeMap<(String, String), String>>,
        hklm: Mutex<BTreeMap<(String, String), String>>,
        ops: Mutex<Vec<RegistryOp>>,
        notify_count: AtomicUsize,
        fail_write_path: Mutex<Option<String>>,
    }

    impl MockClassRegistry {
        fn norm(path: &str) -> String {
            path.trim_start_matches('\\').to_owned()
        }

        fn set_hkcu(&self, path: &str, value: &str) {
            self.hkcu
                .lock()
                .unwrap()
                .insert((Self::norm(path), String::new()), value.to_owned());
        }

        fn set_hkcr(&self, path: &str, value: &str) {
            self.hkcr
                .lock()
                .unwrap()
                .insert((Self::norm(path), String::new()), value.to_owned());
        }

        fn set_hklm(&self, path: &str, value: &str) {
            self.hklm
                .lock()
                .unwrap()
                .insert((Self::norm(path), String::new()), value.to_owned());
        }

        fn get_hkcu(&self, path: &str) -> Option<String> {
            self.hkcu
                .lock()
                .unwrap()
                .get(&(Self::norm(path), String::new()))
                .cloned()
        }

        fn has_hkcu_prefix(&self, prefix: &str) -> bool {
            let norm = Self::norm(prefix);
            let child_prefix = format!(r"{norm}\");
            self.hkcu
                .lock()
                .unwrap()
                .keys()
                .any(|(path, _)| path == &norm || path.starts_with(&child_prefix))
        }

        fn ops(&self) -> Vec<RegistryOp> {
            self.ops.lock().unwrap().clone()
        }

        fn notify_count(&self) -> usize {
            self.notify_count.load(Ordering::SeqCst)
        }
    }

    impl ClassRegistry for MockClassRegistry {
        fn read_hkcu_class_value(
            &self,
            path: &str,
            value_name: &str,
        ) -> io::Result<Option<String>> {
            Ok(self
                .hkcu
                .lock()
                .unwrap()
                .get(&(Self::norm(path), value_name.to_owned()))
                .cloned())
        }

        fn read_class_value(&self, path: &str, value_name: &str) -> io::Result<Option<String>> {
            let key = (Self::norm(path), value_name.to_owned());
            if let Some(val) = self.hkcu.lock().unwrap().get(&key).cloned() {
                return Ok(Some(val));
            }
            Ok(self.hkcr.lock().unwrap().get(&key).cloned())
        }

        fn read_machine_class_value(
            &self,
            path: &str,
            value_name: &str,
        ) -> io::Result<Option<String>> {
            Ok(self
                .hklm
                .lock()
                .unwrap()
                .get(&(Self::norm(path), value_name.to_owned()))
                .cloned())
        }

        fn write_hkcu_class_value(
            &self,
            path: &str,
            value_name: &str,
            value: &str,
        ) -> io::Result<()> {
            let norm = Self::norm(path);
            if self.fail_write_path.lock().unwrap().as_deref() == Some(norm.as_str()) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "injected registry write failure",
                ));
            }
            self.hkcu
                .lock()
                .unwrap()
                .insert((norm.clone(), value_name.to_owned()), value.to_owned());
            self.ops.lock().unwrap().push(RegistryOp::WriteHkcu {
                path: norm,
                value_name: value_name.to_owned(),
                value: value.to_owned(),
            });
            Ok(())
        }

        fn delete_hkcu_class_tree(&self, path: &str) -> io::Result<()> {
            let norm = Self::norm(path);
            let child_prefix = format!(r"{norm}\");
            self.hkcu
                .lock()
                .unwrap()
                .retain(|(k, _), _| k != &norm && !k.starts_with(&child_prefix));
            self.ops
                .lock()
                .unwrap()
                .push(RegistryOp::DeleteHkcuTree { path: norm });
            Ok(())
        }

        fn notify_associations_changed(&self) {
            self.notify_count.fetch_add(1, Ordering::SeqCst);
            self.ops.lock().unwrap().push(RegistryOp::NotifyChanged);
        }
    }

    #[derive(Default)]
    struct InMemorySettingsStore {
        data: Mutex<Map<String, Value>>,
        save_count: AtomicUsize,
    }

    impl InMemorySettingsStore {
        fn snapshot(&self) -> Map<String, Value> {
            self.data.lock().unwrap().clone()
        }

        fn insert(&self, key: &str, val: Value) {
            self.data.lock().unwrap().insert(key.to_owned(), val);
        }

        fn get_str(&self, key: &str) -> Option<String> {
            self.data
                .lock()
                .unwrap()
                .get(key)
                .and_then(|v| v.as_str())
                .map(ToOwned::to_owned)
        }
    }

    impl AssociationSettingsStore for InMemorySettingsStore {
        fn load_settings(&self) -> io::Result<Map<String, Value>> {
            Ok(self.data.lock().unwrap().clone())
        }

        fn save_settings(&self, settings: &Map<String, Value>) -> io::Result<()> {
            *self.data.lock().unwrap() = settings.clone();
            self.save_count.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    #[test]
    fn constructing_service_does_not_touch_registry_or_settings() {
        let registry = MockClassRegistry::default();
        let settings = InMemorySettingsStore::default();
        let service = ShellAssociationService::new(registry, settings);
        assert!(service.registry().ops().is_empty());
        assert_eq!(service.registry().notify_count(), 0);
        assert_eq!(service.settings().save_count.load(Ordering::SeqCst), 0);
        assert!(!service.is_cursor_file_association_enabled().unwrap());
        assert!(!service.is_inf_file_association_enabled().unwrap());
    }

    #[test]
    fn association_commands_quote_spaces_and_chinese_paths_like_list2cmdline() {
        assert_eq!(
            preview_cursor_command_for(Path::new(r"C:\Tools\Mouse.exe")),
            r#"C:\Tools\Mouse.exe --preview-cursor "%1""#
        );
        assert_eq!(
            preview_cursor_command_for(Path::new(r"C:\Program Files\鼠标指针\Mouse.exe")),
            r#""C:\Program Files\鼠标指针\Mouse.exe" --preview-cursor "%1""#
        );
        assert_eq!(
            import_inf_command_for(Path::new(r"C:\Tools\Mouse.exe")),
            r#"C:\Tools\Mouse.exe --import-inf "%1""#
        );
        assert_eq!(
            import_inf_command_for(Path::new(r"C:\My Tools\Mouse Pointer.exe")),
            r#""C:\My Tools\Mouse Pointer.exe" --import-inf "%1""#
        );
        assert_eq!(
            quote_windows_cmdline_arg(r#"C:\dir with space\sub\"#),
            r#""C:\dir with space\sub\\""#
        );
    }

    #[test]
    fn cli_parser_covers_preview_cursor_and_import_inf_including_split_paths() {
        let preview = parse_association_cli_args_with_exists(
            ["--preview-cursor", r"C:\My", r"Cursors\aero arrow.cur"],
            |p| p == Path::new(r"C:\My Cursors\aero arrow.cur"),
        )
        .unwrap();
        assert_eq!(
            preview,
            Some(AssociationCliAction::PreviewCursor(PathBuf::from(
                r"C:\My Cursors\aero arrow.cur"
            )))
        );

        let import = parse_association_cli_args_with_exists(
            ["--import-inf", r"C:\Themes\Install.inf"],
            |_| true,
        )
        .unwrap();
        assert_eq!(
            import,
            Some(AssociationCliAction::ImportInf(PathBuf::from(
                r"C:\Themes\Install.inf"
            )))
        );

        assert_eq!(
            parse_association_cli_args_with_exists(["--background"], |_| false).unwrap(),
            None
        );
        assert!(parse_association_cli_args_with_exists(["--preview-cursor"], |_| false).is_err());
        assert!(parse_association_cli_args_with_exists(["--import-inf"], |_| false).is_err());
    }

    #[test]
    fn cursor_file_associations_preserve_and_restore_previous_handlers_and_icons() {
        let registry = MockClassRegistry::default();
        registry.set_hkcu(".cur", "Legacy.CurHandler");
        registry.set_hkcr(r"Legacy.CurHandler\DefaultIcon", r"%SystemRoot%\cur.ico");
        registry.set_hklm(".ani", "anifile");
        registry.set_hklm(r"anifile\DefaultIcon", r"%SystemRoot%\ani.ico");

        let settings = InMemorySettingsStore::default();
        settings.insert("storage_root", Value::String(r"D:\Cursors".to_owned()));
        let service = ShellAssociationService::new(registry, settings);

        let exe = Path::new(r"C:\Program Files\MousePointer\mousepointer.exe");
        service
            .register_cursor_file_associations(Some(exe))
            .unwrap();

        assert!(service.is_cursor_file_association_enabled().unwrap());
        assert_eq!(
            service.settings().get_str(SETTING_BACKUP_CUR).as_deref(),
            Some("Legacy.CurHandler")
        );
        assert_eq!(
            service
                .settings()
                .get_str(SETTING_BACKUP_CUR_ICON)
                .as_deref(),
            Some(r"%SystemRoot%\cur.ico")
        );
        assert_eq!(
            service.settings().get_str(SETTING_BACKUP_ANI).as_deref(),
            Some("")
        );
        assert_eq!(
            service
                .settings()
                .get_str(SETTING_BACKUP_ANI_ICON)
                .as_deref(),
            Some(r"%SystemRoot%\ani.ico")
        );
        assert_eq!(
            service.settings().get_str("storage_root").as_deref(),
            Some(r"D:\Cursors")
        );
        assert_eq!(
            service.registry().get_hkcu(".cur").as_deref(),
            Some(CUR_FILE_PROG_ID)
        );
        assert_eq!(
            service.registry().get_hkcu(".ani").as_deref(),
            Some(ANI_FILE_PROG_ID)
        );
        assert_eq!(
            service
                .registry()
                .get_hkcu(&format!(r"{CUR_FILE_PROG_ID}\DefaultIcon"))
                .as_deref(),
            Some(r"%SystemRoot%\cur.ico")
        );
        assert_eq!(
            service
                .registry()
                .get_hkcu(&format!(r"{ANI_FILE_PROG_ID}\shell\open\command"))
                .as_deref(),
            Some(r#""C:\Program Files\MousePointer\mousepointer.exe" --preview-cursor "%1""#)
        );
        assert_eq!(service.registry().notify_count(), 1);

        // 重复注册不得覆盖初次保存的旧处理器备份
        service
            .register_cursor_file_associations(Some(exe))
            .unwrap();
        assert_eq!(
            service.settings().get_str(SETTING_BACKUP_CUR).as_deref(),
            Some("Legacy.CurHandler")
        );
        assert_eq!(
            service.settings().get_str(SETTING_BACKUP_ANI).as_deref(),
            Some("")
        );

        // 注销恢复：.cur 恢复为 Legacy.CurHandler，.ani 原先无 HKCU 键故删除
        service.unregister_cursor_file_associations().unwrap();
        assert!(!service.is_cursor_file_association_enabled().unwrap());
        assert_eq!(
            service.registry().get_hkcu(".cur").as_deref(),
            Some("Legacy.CurHandler")
        );
        assert!(!service.registry().has_hkcu_prefix(".ani"));
        assert!(!service.registry().has_hkcu_prefix(CUR_FILE_PROG_ID));
        assert!(!service.registry().has_hkcu_prefix(ANI_FILE_PROG_ID));
        let snap = service.settings().snapshot();
        assert!(!snap.contains_key(SETTING_BACKUP_CUR));
        assert!(!snap.contains_key(SETTING_BACKUP_ANI));
        assert!(!snap.contains_key(SETTING_BACKUP_CUR_ICON));
        assert!(!snap.contains_key(SETTING_BACKUP_ANI_ICON));
        assert_eq!(
            snap.get("storage_root").and_then(Value::as_str),
            Some(r"D:\Cursors")
        );
        assert_eq!(service.registry().notify_count(), 3);
    }

    #[test]
    fn unregister_does_not_clobber_third_party_override() {
        let registry = MockClassRegistry::default();
        registry.set_hkcu(".cur", "OldHandler");
        let service = ShellAssociationService::new(registry, InMemorySettingsStore::default());

        service
            .register_cursor_file_associations(Some(Path::new(r"C:\Tools\Mouse.exe")))
            .unwrap();
        // 第三方软件后续接管了 .cur
        service.registry().set_hkcu(".cur", "ThirdParty.CurEditor");

        service.unregister_cursor_file_associations().unwrap();
        assert_eq!(
            service.registry().get_hkcu(".cur").as_deref(),
            Some("ThirdParty.CurEditor")
        );
        assert!(!service.registry().has_hkcu_prefix(CUR_FILE_PROG_ID));
    }

    #[test]
    fn inf_file_association_preserves_and_restores_previous_handler_independently() {
        let registry = MockClassRegistry::default();
        registry.set_hkcu(".inf", "inffile");
        registry.set_hklm(r"inffile\DefaultIcon", "shell32.dll,1");
        let service = ShellAssociationService::new(registry, InMemorySettingsStore::default());

        service
            .apply_inf_file_association_setting(true, Some(Path::new(r"C:\Tools\Mouse.exe")))
            .unwrap();

        assert!(service.is_inf_file_association_enabled().unwrap());
        assert!(!service.is_cursor_file_association_enabled().unwrap());
        assert_eq!(
            service.settings().get_str(SETTING_BACKUP_INF).as_deref(),
            Some("inffile")
        );
        assert_eq!(
            service
                .settings()
                .get_str(SETTING_BACKUP_INF_ICON)
                .as_deref(),
            Some("shell32.dll,1")
        );
        assert_eq!(
            service.registry().get_hkcu(".inf").as_deref(),
            Some(INF_FILE_PROG_ID)
        );
        assert_eq!(
            service
                .registry()
                .get_hkcu(&format!(r"{INF_FILE_PROG_ID}\shell\open\command"))
                .as_deref(),
            Some(r#"C:\Tools\Mouse.exe --import-inf "%1""#)
        );

        service
            .apply_inf_file_association_setting(false, None)
            .unwrap();
        assert!(!service.is_inf_file_association_enabled().unwrap());
        assert_eq!(
            service.registry().get_hkcu(".inf").as_deref(),
            Some("inffile")
        );
        assert!(!service.registry().has_hkcu_prefix(INF_FILE_PROG_ID));
    }

    #[test]
    fn default_icon_lookup_ignores_managed_prog_ids_and_deletes_stale_icon() {
        let registry = MockClassRegistry::default();
        registry.set_hkcu(".cur", CUR_FILE_PROG_ID);
        registry.set_hkcu(&format!(r"{CUR_FILE_PROG_ID}\DefaultIcon"), "stale.ico");
        registry.set_hkcr(".cur", CUR_FILE_PROG_ID);
        let service = ShellAssociationService::new(registry, InMemorySettingsStore::default());

        let icon = service
            .default_icon_for_cursor_extension(".cur", CUR_FILE_PROG_ID)
            .unwrap();
        assert_eq!(icon, "");

        service
            .register_cursor_file_associations(Some(Path::new(r"C:\Tools\Mouse.exe")))
            .unwrap();
        assert!(
            !service
                .registry()
                .has_hkcu_prefix(&format!(r"{CUR_FILE_PROG_ID}\DefaultIcon"))
        );
    }

    #[test]
    fn registry_write_failure_aborts_before_persisting_enabled_flag() {
        let registry = MockClassRegistry::default();
        *registry.fail_write_path.lock().unwrap() =
            Some(format!(r"{CUR_FILE_PROG_ID}\shell\open\command"));
        let service = ShellAssociationService::new(registry, InMemorySettingsStore::default());

        let err = service
            .register_cursor_file_associations(Some(Path::new(r"C:\Tools\Mouse.exe")))
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(!service.is_cursor_file_association_enabled().unwrap());
        assert_eq!(service.registry().notify_count(), 0);
    }

    #[test]
    fn json_settings_store_preserves_unrelated_keys_and_handles_bom() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("settings.json");
        let mut content = b"\xef\xbb\xbf".to_vec();
        content.extend_from_slice(br#"{"storage_root":"E:\\Cursors","close_to_tray":"1"}"#);
        fs::write(&path, content).unwrap();

        let service = ShellAssociationService::new(
            MockClassRegistry::default(),
            JsonAssociationSettingsStore::new(&path),
        );
        service
            .register_inf_file_association(Some(Path::new(r"C:\Tools\Mouse.exe")))
            .unwrap();

        let saved: Map<String, Value> = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            saved.get("storage_root").and_then(Value::as_str),
            Some(r"E:\Cursors")
        );
        assert_eq!(
            saved.get("close_to_tray").and_then(Value::as_str),
            Some("1")
        );
        assert_eq!(
            saved
                .get(SETTING_INF_FILE_ASSOCIATION_ENABLED)
                .and_then(Value::as_str),
            Some("1")
        );
    }
}
