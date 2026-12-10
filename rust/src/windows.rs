use std::io;
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

#[derive(Debug, PartialEq, Eq)]
pub struct ActiveCursorScheme {
    pub name: Option<String>,
    pub base_size: Option<u32>,
}

pub fn active_cursor_scheme() -> io::Result<ActiveCursorScheme> {
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Control Panel\Cursors")?;
    Ok(ActiveCursorScheme {
        name: optional(key.get_value(""))?,
        base_size: optional(key.get_value("CursorBaseSize"))?,
    })
}

fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}
