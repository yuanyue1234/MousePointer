//! Pure Rust INF parsing, text decoding, and cursor scheme role mapping.
//!
//! Reference implementations:
//!   - `cursor_core/inf.py`
//!   - `cursor_core/cursors.py` (`CURSOR_SCHEME_ORDER`, `ROLE_BY_REG`)
//!   - `cursor_core/matching.py` (`MAPPABLE_CURSOR_EXTS`, `map_files_to_roles`)
//!   - `tests/test_cursor_metadata.py` and commit `ed79045`
//!
//! Zero external dependencies (`std` only). UTF-16 LE/BE (BOM and NUL-byte
//! heuristic), UTF-8 (BOM and strict), CP1252, and Latin-1 are decoded
//! directly. Legacy non-UTF-8 GB18030/GBK files fall through to CP1252/Latin-1
//! unless an external GB18030 decoder (such as `encoding_rs`) is wired in.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

/// Registry role order used by Windows `Control Panel\Cursors\Schemes`.
pub const CURSOR_SCHEME_ORDER: [&str; 17] = [
    "Arrow",
    "Help",
    "AppStarting",
    "Wait",
    "Crosshair",
    "IBeam",
    "NWPen",
    "No",
    "SizeNS",
    "SizeWE",
    "SizeNWSE",
    "SizeNESW",
    "SizeAll",
    "UpArrow",
    "Hand",
    "Pin",
    "Person",
];

/// File extensions eligible for cursor-role mapping and filename fallback.
pub const MAPPABLE_CURSOR_EXTS: [&str; 9] = [
    ".cur", ".ani", ".png", ".jpg", ".jpeg", ".bmp", ".gif", ".webp", ".ico",
];

/// Detected text encoding for decoded INF payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InfEncoding {
    Utf16LeBom,
    Utf16BeBom,
    Utf8Bom,
    Utf16LeHeuristic,
    Utf16BeHeuristic,
    Utf8,
    Gb18030,
    Cp1252,
    Latin1,
}

/// Decoded INF text together with the encoding path that succeeded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedInfText {
    pub text: String,
    pub encoding: InfEncoding,
}

/// Parsed INF sections preserving first-seen section order (lowercased names).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InfSections {
    ordered: Vec<(String, Vec<String>)>,
}

impl InfSections {
    fn ensure_section(&mut self, name: &str) -> usize {
        if let Some(idx) = self.ordered.iter().position(|(key, _)| key == name) {
            return idx;
        }
        self.ordered.push((name.to_owned(), Vec::new()));
        self.ordered.len() - 1
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &[String])> {
        self.ordered
            .iter()
            .map(|(name, lines)| (name.as_str(), lines.as_slice()))
    }

    pub fn get(&self, name: &str) -> Option<&[String]> {
        let target = name.trim().to_ascii_lowercase();
        self.ordered
            .iter()
            .find(|(section, _)| *section == target)
            .map(|(_, lines)| lines.as_slice())
    }
}

/// In-memory INF document paired with its source identifier for deterministic parsing.
#[derive(Debug, Clone, Copy)]
pub struct InfSource<'a> {
    pub name: &'a str,
    pub bytes: &'a [u8],
}

/// Windows-1252 mapping for bytes `0x80..=0x9F`; `None` marks undefined code points
/// so strict CP1252 rejects them and falls back to Latin-1 just like Python `cp1252`.
const CP1252_HIGH_C1: [Option<char>; 32] = [
    Some('\u{20AC}'), // 0x80
    None,             // 0x81
    Some('\u{201A}'), // 0x82
    Some('\u{0192}'), // 0x83
    Some('\u{201E}'), // 0x84
    Some('\u{2026}'), // 0x85
    Some('\u{2020}'), // 0x86
    Some('\u{2021}'), // 0x87
    Some('\u{02C6}'), // 0x88
    Some('\u{2030}'), // 0x89
    Some('\u{0160}'), // 0x8A
    Some('\u{2039}'), // 0x8B
    Some('\u{0152}'), // 0x8C
    None,             // 0x8D
    Some('\u{017D}'), // 0x8E
    None,             // 0x8F
    None,             // 0x90
    Some('\u{2018}'), // 0x91
    Some('\u{2019}'), // 0x92
    Some('\u{201C}'), // 0x93
    Some('\u{201D}'), // 0x94
    Some('\u{2022}'), // 0x95
    Some('\u{2013}'), // 0x96
    Some('\u{2014}'), // 0x97
    Some('\u{02DC}'), // 0x98
    Some('\u{2122}'), // 0x99
    Some('\u{0161}'), // 0x9A
    Some('\u{203A}'), // 0x9B
    Some('\u{0153}'), // 0x9C
    None,             // 0x9D
    Some('\u{017E}'), // 0x9E
    Some('\u{0178}'), // 0x9F
];

/// Decode raw `.inf` bytes following the precedence in `cursor_core/inf.py`:
/// UTF-16 BOM -> UTF-8 BOM -> NUL-heuristic UTF-16 -> UTF-8 -> GB18030 -> CP1252 -> Latin-1.
pub fn decode_inf_text(raw: &[u8]) -> DecodedInfText {
    if let Some(rest) = raw.strip_prefix(&[0xFF, 0xFE])
        && let Some(text) = decode_utf16_strict(rest, true)
    {
        return DecodedInfText {
            text,
            encoding: InfEncoding::Utf16LeBom,
        };
    }
    if let Some(rest) = raw.strip_prefix(&[0xFE, 0xFF])
        && let Some(text) = decode_utf16_strict(rest, false)
    {
        return DecodedInfText {
            text,
            encoding: InfEncoding::Utf16BeBom,
        };
    }
    if let Some(rest) = raw.strip_prefix(&[0xEF, 0xBB, 0xBF])
        && let Ok(text) = std::str::from_utf8(rest)
    {
        return DecodedInfText {
            text: text.to_owned(),
            encoding: InfEncoding::Utf8Bom,
        };
    }

    let nul_count = raw.iter().filter(|&&b| b == 0).count();
    if nul_count > 2.max(raw.len() / 8) {
        if let Some(text) = decode_utf16_strict(raw, true) {
            return DecodedInfText {
                text,
                encoding: InfEncoding::Utf16LeHeuristic,
            };
        }
        if let Some(text) = decode_utf16_strict(raw, false) {
            return DecodedInfText {
                text,
                encoding: InfEncoding::Utf16BeHeuristic,
            };
        }
    }

    if let Ok(text) = std::str::from_utf8(raw) {
        return DecodedInfText {
            text: text.to_owned(),
            encoding: InfEncoding::Utf8,
        };
    }

    if let Some(text) =
        encoding_rs::GB18030.decode_without_bom_handling_and_without_replacement(raw)
    {
        return DecodedInfText {
            text: text.into_owned(),
            encoding: InfEncoding::Gb18030,
        };
    }

    if let Some(text) = decode_cp1252_strict(raw) {
        return DecodedInfText {
            text,
            encoding: InfEncoding::Cp1252,
        };
    }

    DecodedInfText {
        text: raw.iter().map(|&b| char::from(b)).collect(),
        encoding: InfEncoding::Latin1,
    }
}

fn decode_utf16_strict(bytes: &[u8], little_endian: bool) -> Option<String> {
    if bytes.len() % 2 != 0 {
        return None;
    }
    let units = bytes.chunks_exact(2).map(|pair| {
        if little_endian {
            u16::from_le_bytes([pair[0], pair[1]])
        } else {
            u16::from_be_bytes([pair[0], pair[1]])
        }
    });
    let mut out = String::with_capacity(bytes.len() / 2);
    for decoded in char::decode_utf16(units) {
        out.push(decoded.ok()?);
    }
    Some(out)
}

fn decode_cp1252_strict(bytes: &[u8]) -> Option<String> {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        let ch = match b {
            0x80..=0x9F => CP1252_HIGH_C1[usize::from(b - 0x80)]?,
            _ => char::from(b),
        };
        out.push(ch);
    }
    Some(out)
}

/// Strip an INF `;` comment outside double-quoted segments.
pub fn strip_inf_comment(line: &str) -> &str {
    let mut in_quote = false;
    for (idx, ch) in line.char_indices() {
        if ch == '"' {
            in_quote = !in_quote;
        } else if ch == ';' && !in_quote {
            return &line[..idx];
        }
    }
    line
}

/// Split comma-separated INF fields while preserving commas inside quotes and removing quotes.
pub fn split_inf_fields(value: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut buffer = String::new();
    let mut in_quote = false;
    for ch in value.chars() {
        if ch == '"' {
            in_quote = !in_quote;
            continue;
        }
        if ch == ',' && !in_quote {
            fields.push(buffer.trim().to_owned());
            buffer.clear();
            continue;
        }
        buffer.push(ch);
    }
    fields.push(buffer.trim().to_owned());
    fields
}

/// Split lines matching Python `str.splitlines()` semantics (`\r\n`, `\n`, and `\r`).
fn split_lines_compat(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\r' => {
                lines.push(&text[start..i]);
                if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    i += 2;
                } else {
                    i += 1;
                }
                start = i;
            }
            b'\n' => {
                lines.push(&text[start..i]);
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
    }
    if start < bytes.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// Parse decoded INF text into sections with backslash line continuation and comment removal.
pub fn parse_inf_sections(text: &str) -> InfSections {
    let mut sections = InfSections::default();
    let mut current_idx = sections.ensure_section("");

    let mut logical_lines = Vec::new();
    let mut pending = String::new();
    for raw_line in split_lines_compat(text) {
        let stripped = raw_line.trim_end();
        if let Some(without_slash) = stripped.strip_suffix('\\') {
            pending.push_str(without_slash.trim_end());
            pending.push(' ');
            continue;
        }
        if pending.is_empty() {
            logical_lines.push(raw_line.to_owned());
        } else {
            pending.push_str(raw_line);
            logical_lines.push(std::mem::take(&mut pending));
        }
    }
    if !pending.is_empty() {
        logical_lines.push(pending.trim_end().to_owned());
    }

    for raw_line in logical_lines {
        let line = strip_inf_comment(&raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(after_open) = line.strip_prefix('[')
            && let Some(close) = after_open.find(']')
        {
            let name = after_open[..close].trim().to_lowercase();
            current_idx = sections.ensure_section(&name);
            continue;
        }
        sections.ordered[current_idx].1.push(line.to_owned());
    }
    sections
}

/// Collect `[Strings]` and `[Strings.*]` key-value definitions (keys lowercased, `%` stripped).
pub fn collect_inf_strings(sections: &InfSections) -> HashMap<String, String> {
    let mut strings = HashMap::new();
    for (name, lines) in sections.iter() {
        if name != "strings" && !name.starts_with("strings.") {
            continue;
        }
        for line in lines {
            let Some((raw_key, raw_value)) = line.split_once('=') else {
                continue;
            };
            let key = raw_key.trim().trim_matches('%').to_lowercase();
            let parts = split_inf_fields(raw_value);
            let value = parts
                .first()
                .map(String::as_str)
                .unwrap_or(raw_value)
                .trim()
                .trim_matches('"')
                .to_owned();
            strings.insert(key, value);
        }
    }
    strings
}

/// Recursively expand `%VAR%` placeholders up to depth 8; numeric dirids (`%10%`) become empty.
pub fn expand_inf_vars(value: &str, strings: &HashMap<String, String>) -> String {
    expand_inf_vars_inner(value, strings, 0)
}

fn expand_inf_vars_inner(value: &str, strings: &HashMap<String, String>, depth: usize) -> String {
    if depth > 8 || !value.contains('%') {
        return value.to_owned();
    }
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after_start = &rest[start + 1..];
        let Some(rel_end) = after_start.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        if rel_end == 0 {
            // Match `re.sub(r"%([^%]+)%", ...)` behavior: `%%` leaves the first `%` and scans from the second.
            out.push('%');
            rest = after_start;
            continue;
        }
        let inner = &after_start[..rel_end];
        let key = inner.trim().to_lowercase();
        if !key.is_empty() && key.chars().all(|c| c.is_ascii_digit()) {
            // INF directory IDs such as `%10%` strip to relative asset lookup.
        } else if let Some(replacement) = strings.get(&key) {
            out.push_str(&expand_inf_vars_inner(replacement, strings, depth + 1));
        } else {
            out.push_str(&rest[start..=start + 1 + rel_end]);
        }
        rest = &after_start[rel_end + 1..];
    }
    out.push_str(rest);
    out
}

/// Normalize a role alias by stripping whitespace/`%`/`"`, lowercasing, and keeping `[0-9a-z\u4e00-\u9fff]`.
pub fn normalize_inf_alias(value: &str) -> String {
    value
        .trim()
        .trim_matches('%')
        .trim_matches('"')
        .to_lowercase()
        .chars()
        .filter(|&c| {
            c.is_ascii_digit() || c.is_ascii_lowercase() || ('\u{4e00}'..='\u{9fff}').contains(&c)
        })
        .collect()
}

/// Map an INF role key or alias (English or Chinese) to its canonical Windows registry role name.
pub fn inf_alias_to_reg(value: &str) -> Option<&'static str> {
    let normalized = normalize_inf_alias(value);
    if normalized.is_empty() {
        return None;
    }
    for reg in CURSOR_SCHEME_ORDER {
        if normalize_inf_alias(reg) == normalized {
            return Some(reg);
        }
    }
    match normalized.as_str() {
        "arrow" | "normal" | "default" | "leftptr" | "pointer" | "cursor" | "normalselect"
        | "normalcursor" | "正常选择" => Some("Arrow"),
        "help" | "helpsel" | "helpselect" | "question" | "帮助选择" => Some("Help"),
        "work" | "working" | "appstarting" | "background" | "busywait" | "后台运行" => {
            Some("AppStarting")
        }
        "busy" | "wait" | "waiting" | "等待" => Some("Wait"),
        "cross" | "crosshair" | "precision" | "precisionselect" | "精确选择" => {
            Some("Crosshair")
        }
        "text" | "ibeam" | "beam" | "textselect" | "文本选择" => Some("IBeam"),
        "pen" | "nwpen" | "handwriting" | "handwrite" | "write" | "ink" | "手写" => Some("NWPen"),
        "unavailable" | "unavailiable" | "forbidden" | "blocked" | "no" | "不可用" => Some("No"),
        "vert" | "vertical" | "sizens" | "ns" | "上下" => Some("SizeNS"),
        "horz" | "horiz" | "horizontal" | "sizewe" | "we" | "左右" => Some("SizeWE"),
        "dgn1" | "nwse" | "sizenwse" | "对角线1" => Some("SizeNWSE"),
        "dgn2" | "nesw" | "sizenesw" | "对角线2" => Some("SizeNESW"),
        "move" | "all" | "sizeall" | "移动" => Some("SizeAll"),
        "alternate" | "up" | "uparrow" | "候选" => Some("UpArrow"),
        "hand" | "link" | "pointerhand" | "pointinghand" | "handcursor" | "链接选择" => {
            Some("Hand")
        }
        "pin" | "location" | "locate" | "position" | "geo" | "place" | "位置选择" | "位置" => {
            Some("Pin")
        }
        "person" | "people" | "user" | "contact" | "individual" | "个人选择" | "个人" => {
            Some("Person")
        }
        _ => None,
    }
}

fn inf_basename(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    trimmed.rsplit('/').next().unwrap_or("")
}

fn inf_extension_lower(name: &str) -> Option<String> {
    let dot = name.rfind('.')?;
    if dot == 0 {
        return None;
    }
    Some(name[dot..].to_ascii_lowercase())
}

fn is_mappable_extension(name: &str) -> bool {
    inf_extension_lower(name).is_some_and(|ext| MAPPABLE_CURSOR_EXTS.contains(&ext.as_str()))
}

fn collect_inf_copy_aliases<T: Clone>(
    sections: &InfSections,
    by_name: &HashMap<String, T>,
    strings: &HashMap<String, String>,
) -> HashMap<String, T> {
    let mut aliases = HashMap::new();
    for (section_name, lines) in sections.iter() {
        if matches!(
            section_name,
            "version" | "destinationdirs" | "sourcedisksnames" | "sourcedisksfiles"
        ) || section_name.starts_with("strings")
        {
            continue;
        }
        for line in lines {
            if line.contains('=') {
                continue;
            }
            let fields = split_inf_fields(line);
            let Some(first) = fields.first() else {
                continue;
            };
            let destination = expand_inf_vars(first, strings)
                .trim()
                .trim_start_matches('@')
                .replace('\\', "/");
            let dest_name = inf_basename(&destination).to_lowercase();
            if !is_mappable_extension(&dest_name) {
                continue;
            }
            let source = if fields.get(1).is_some_and(|s| !s.trim().is_empty()) {
                expand_inf_vars(&fields[1], strings)
                    .trim()
                    .replace('\\', "/")
            } else {
                destination
            };
            let source_name = inf_basename(&source).to_lowercase();
            if let Some(source_val) = by_name.get(&source_name) {
                aliases.insert(dest_name, source_val.clone());
            }
        }
    }
    aliases
}

fn looks_like_scheme_cursor_entry(value: &str) -> bool {
    if value.contains('%') {
        return true;
    }
    let lower = value.to_ascii_lowercase();
    for suffix in [".cur", ".ani"] {
        let mut search_from = 0;
        while let Some(pos) = lower[search_from..].find(suffix) {
            let end = search_from + pos + suffix.len();
            let boundary = lower[end..]
                .chars()
                .next()
                .is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'));
            if boundary {
                return true;
            }
            search_from += pos + 1;
        }
    }
    false
}

fn resolve_inf_cursor_candidate<T: Clone>(
    value: &str,
    by_name: &HashMap<String, T>,
    by_relative: &HashMap<String, T>,
    strings: &HashMap<String, String>,
    disk_probe: Option<&dyn Fn(&str) -> Option<T>>,
) -> Option<T> {
    let expanded = expand_inf_vars(value.trim().trim_matches('"'), strings);
    if expanded.is_empty() {
        return None;
    }
    let mut candidates = split_inf_fields(&expanded);
    candidates.push(expanded);
    for candidate in candidates {
        let cleaned = candidate.trim().trim_matches('"').replace('\\', "/");
        if cleaned.is_empty() {
            continue;
        }
        let relative_key = cleaned.trim_start_matches('/').to_lowercase();
        if let Some(found) = by_relative.get(&relative_key) {
            return Some(found.clone());
        }
        let name = inf_basename(&cleaned).to_lowercase();
        if let Some(found) = by_name.get(&name) {
            return Some(found.clone());
        }
        let lower = cleaned.to_ascii_lowercase();
        if (lower.ends_with(".cur") || lower.ends_with(".ani"))
            && let Some(probe) = disk_probe
            && let Some(found) = probe(&cleaned)
        {
            return Some(found);
        }
    }
    None
}

fn apply_inf_scheme_list<T: Clone>(
    value: &str,
    by_name: &HashMap<String, T>,
    by_relative: &HashMap<String, T>,
    strings: &HashMap<String, String>,
    disk_probe: Option<&dyn Fn(&str) -> Option<T>>,
    mapping: &mut BTreeMap<String, T>,
) {
    let expanded = expand_inf_vars(value.trim().trim_matches('"'), strings);
    let entries = split_inf_fields(&expanded);
    for (index, role_name) in CURSOR_SCHEME_ORDER.iter().enumerate() {
        let Some(entry) = entries.get(index) else {
            break;
        };
        if let Some(resolved) =
            resolve_inf_cursor_candidate(entry, by_name, by_relative, strings, disk_probe)
        {
            mapping.insert((*role_name).to_owned(), resolved);
        }
    }
}

fn parse_inf_sections_into_mapping<T: Clone>(
    sections: &InfSections,
    base_by_name: &HashMap<String, T>,
    by_relative: &HashMap<String, T>,
    disk_probe: Option<&dyn Fn(&str) -> Option<T>>,
    mapping: &mut BTreeMap<String, T>,
) {
    let strings = collect_inf_strings(sections);
    let mut inf_by_name = base_by_name.clone();
    inf_by_name.extend(collect_inf_copy_aliases(sections, base_by_name, &strings));

    for (_, lines) in sections.iter() {
        for line in lines {
            let fields = split_inf_fields(line);
            for (index, raw_field) in fields.iter().enumerate() {
                let field = raw_field.replace('/', "\\").to_lowercase();
                if field.contains("control panel\\cursors\\schemes") {
                    let mut value_parts: Vec<&str> = fields
                        .get(index + 3..)
                        .unwrap_or(&[])
                        .iter()
                        .map(String::as_str)
                        .filter(|part| !part.is_empty())
                        .collect();
                    if value_parts.len() > 1 && !looks_like_scheme_cursor_entry(value_parts[0]) {
                        value_parts.remove(0);
                    }
                    if !value_parts.is_empty() {
                        let joined = value_parts.join(",");
                        apply_inf_scheme_list(
                            &joined,
                            &inf_by_name,
                            by_relative,
                            &strings,
                            disk_probe,
                            mapping,
                        );
                    }
                    continue;
                }
                if !field.contains("control panel\\cursors") {
                    continue;
                }
                let Some(role_field) = fields.get(index + 1) else {
                    continue;
                };
                let Some(reg) = inf_alias_to_reg(&expand_inf_vars(role_field, &strings)) else {
                    continue;
                };
                for candidate in fields.get(index + 2..).unwrap_or(&[]).iter().rev() {
                    if let Some(resolved) = resolve_inf_cursor_candidate(
                        candidate,
                        &inf_by_name,
                        by_relative,
                        &strings,
                        disk_probe,
                    ) {
                        mapping.insert(reg.to_owned(), resolved);
                        break;
                    }
                }
            }

            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let Some(reg) = inf_alias_to_reg(&expand_inf_vars(key, &strings)) else {
                continue;
            };
            if let Some(resolved) =
                resolve_inf_cursor_candidate(value, &inf_by_name, by_relative, &strings, disk_probe)
            {
                mapping.insert(reg.to_owned(), resolved);
            }
        }
    }
}

/// Split a stem into lowercase alphanumeric/CJK tokens and a concatenated compact form.
fn cursor_name_parts(stem: &str) -> (HashSet<String>, String) {
    let lower = stem.to_lowercase();
    let mut tokens = HashSet::new();
    let mut compact = String::new();
    let mut current = String::new();
    for ch in lower.chars() {
        if ch.is_ascii_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(&ch) {
            current.push(ch);
        } else if !current.is_empty() {
            compact.push_str(&current);
            tokens.insert(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        compact.push_str(&current);
        tokens.insert(current);
    }
    (tokens, compact)
}

fn normalize_keyword(keyword: &str) -> String {
    keyword
        .to_lowercase()
        .chars()
        .filter(|&c| c.is_ascii_alphanumeric() || ('\u{4e00}'..='\u{9fff}').contains(&c))
        .collect()
}

fn cursor_name_matches(tokens: &HashSet<String>, compact: &str, keywords: &[&str]) -> bool {
    for keyword in keywords {
        let normalized = normalize_keyword(keyword);
        if normalized.is_empty() {
            continue;
        }
        if tokens.contains(&normalized) || normalized == compact {
            return true;
        }
        if normalized.chars().count() >= 4 && compact.contains(&normalized) {
            return true;
        }
    }
    false
}

/// Match `^0*(\d{1,2})(?:[^0-9].*)?$` on a filename stem.
fn parse_leading_two_digit_index(stem: &str) -> Option<usize> {
    let bytes = stem.as_bytes();
    let mut idx = 0;
    let mut zero_count = 0usize;
    while idx < bytes.len() && bytes[idx] == b'0' {
        zero_count += 1;
        idx += 1;
    }
    let digit_start = idx;
    while idx < bytes.len() && bytes[idx].is_ascii_digit() && idx - digit_start < 2 {
        idx += 1;
    }
    if idx < bytes.len() && bytes[idx].is_ascii_digit() {
        return None;
    }
    if idx == digit_start {
        return if zero_count > 0 { Some(0) } else { None };
    }
    stem[digit_start..idx].parse().ok()
}

const FALLBACK_RULES: [(&str, &[&str]); 17] = [
    (
        "Hand",
        &[
            "hand",
            "link",
            "pointer_hand",
            "pointerhand",
            "pointing_hand",
            "pointinghand",
            "手指",
            "链接",
            "链接选择",
        ],
    ),
    (
        "NWPen",
        &["pen", "nwpen", "handwriting", "ink", "hand_write", "手写"],
    ),
    (
        "Crosshair",
        &[
            "cross",
            "crosshair",
            "precision",
            "precise",
            "precision_select",
            "precisionselect",
            "十字",
            "精确选择",
        ],
    ),
    (
        "Pin",
        &[
            "pin",
            "location",
            "locate",
            "position",
            "geo",
            "地图",
            "位置",
            "位置选择",
        ],
    ),
    (
        "Person",
        &[
            "person",
            "people",
            "user",
            "contact",
            "individual",
            "个人",
            "个人选择",
        ],
    ),
    (
        "Arrow",
        &[
            "arrow",
            "normal",
            "default",
            "left_ptr",
            "leftptr",
            "pointer_default",
            "正常选择",
        ],
    ),
    (
        "Help",
        &["help", "question", "help_select", "helpsel", "帮助选择"],
    ),
    (
        "AppStarting",
        &[
            "appstarting",
            "app_starting",
            "working",
            "starting",
            "后台运行",
        ],
    ),
    ("Wait", &["busy", "wait", "waiting", "忙", "等待"]),
    (
        "IBeam",
        &[
            "beam",
            "ibeam",
            "text",
            "text_select",
            "textselect",
            "文本",
            "文本选择",
        ],
    ),
    (
        "No",
        &[
            "no",
            "unavailable",
            "forbidden",
            "blocked",
            "禁用",
            "不可用",
        ],
    ),
    ("SizeNS", &["sizens", "size_ns", "vert", "vertical", "上下"]),
    (
        "SizeWE",
        &["sizewe", "size_we", "horiz", "horizontal", "左右"],
    ),
    ("SizeNWSE", &["nwse", "size_nwse"]),
    ("SizeNESW", &["nesw", "size_nesw"]),
    (
        "SizeAll",
        &["all", "move", "sizeall", "move_cursor", "移动"],
    ),
    (
        "UpArrow",
        &["up", "uparrow", "alternate", "up_arrow", "向上"],
    ),
];

/// Map candidate cursor/image files to Windows cursor roles by filename keywords,
/// then fill unmapped roles using 1-based numeric filename prefixes (`01`..`17`).
pub fn map_files_to_roles<P: AsRef<Path>>(files: &[P]) -> BTreeMap<String, PathBuf> {
    let mut candidates: Vec<PathBuf> = files
        .iter()
        .map(|p| p.as_ref().to_path_buf())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(is_mappable_extension)
        })
        .collect();
    candidates.sort_by(|a, b| {
        let a_name = a
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_lowercase();
        let b_name = b
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_lowercase();
        let a_full = a.to_string_lossy().to_lowercase();
        let b_full = b.to_string_lossy().to_lowercase();
        (a_name, a_full).cmp(&(b_name, b_full))
    });

    let stems: Vec<(HashSet<String>, String)> = candidates
        .iter()
        .map(|path| {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            cursor_name_parts(stem)
        })
        .collect();

    let mut mapping: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut used_indices = HashSet::new();

    for (reg, keys) in FALLBACK_RULES {
        for (idx, path) in candidates.iter().enumerate() {
            if used_indices.contains(&idx) {
                continue;
            }
            let (tokens, compact) = &stems[idx];
            if cursor_name_matches(tokens, compact, keys) {
                mapping.insert(reg.to_owned(), path.clone());
                used_indices.insert(idx);
                break;
            }
        }
    }

    let mut numbered: BTreeMap<usize, usize> = BTreeMap::new();
    for (idx, path) in candidates.iter().enumerate() {
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        if let Some(num) = parse_leading_two_digit_index(stem) {
            numbered.entry(num).or_insert(idx);
        }
    }

    for (index, reg_name) in CURSOR_SCHEME_ORDER.iter().enumerate() {
        let role_num = index + 1;
        if mapping.contains_key(*reg_name) {
            continue;
        }
        if let Some(&cand_idx) = numbered.get(&role_num)
            && !used_indices.contains(&cand_idx)
        {
            mapping.insert((*reg_name).to_owned(), candidates[cand_idx].clone());
            used_indices.insert(cand_idx);
        }
    }

    mapping
}

/// Pure in-memory INF + asset relative-path parser returning `role -> relative_path`.
pub fn parse_inf_mapping_in_memory(
    infs: &[InfSource<'_>],
    asset_relative_paths: &[&str],
    use_filename_fallback: bool,
) -> BTreeMap<String, String> {
    let mut sorted_assets: Vec<String> = asset_relative_paths
        .iter()
        .map(|s| s.replace('\\', "/").trim_start_matches('/').to_owned())
        .filter(|rel| is_mappable_extension(inf_basename(rel)))
        .collect();
    sorted_assets.sort_by_key(|rel| rel.to_lowercase());

    if infs.is_empty() {
        if !use_filename_fallback {
            return BTreeMap::new();
        }
        return map_files_to_roles(&sorted_assets)
            .into_iter()
            .map(|(role, path)| (role, path.to_string_lossy().replace('\\', "/")))
            .collect();
    }

    let mut sorted_infs: Vec<InfSource<'_>> = infs.to_vec();
    sorted_infs.sort_by_key(|inf| inf.name.to_lowercase());

    let mut by_name: HashMap<String, String> = HashMap::new();
    let mut by_relative: HashMap<String, String> = HashMap::new();
    for rel in &sorted_assets {
        by_name.insert(inf_basename(rel).to_lowercase(), rel.clone());
        by_relative.insert(rel.to_lowercase(), rel.clone());
    }

    let mut mapping = BTreeMap::new();
    for inf in sorted_infs {
        let decoded = decode_inf_text(inf.bytes);
        let sections = parse_inf_sections(&decoded.text);
        parse_inf_sections_into_mapping(&sections, &by_name, &by_relative, None, &mut mapping);
    }

    if use_filename_fallback {
        for (reg_name, path) in map_files_to_roles(&sorted_assets) {
            mapping
                .entry(reg_name)
                .or_insert_with(|| path.to_string_lossy().replace('\\', "/"));
        }
    }

    mapping
}

fn collect_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    let mut entries: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        entries.push(entry.path());
    }
    entries.sort();
    for path in entries {
        let meta = fs::symlink_metadata(&path)?;
        if meta.file_type().is_symlink() {
            // Avoid directory symlink cycles while still allowing file symlinks if valid.
            if let Ok(target_meta) = fs::metadata(&path)
                && target_meta.is_file()
            {
                out.push(path);
            }
            continue;
        }
        if meta.is_dir() {
            collect_files_recursive(&path, out)?;
        } else if meta.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !matches!(
                    out.components().next_back(),
                    None | Some(Component::ParentDir | Component::RootDir | Component::Prefix(_))
                ) {
                    out.pop();
                } else if !out.has_root() {
                    out.push(comp);
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Scan a directory tree for `.inf` files and mappable cursor/image assets,
/// returning `role -> resolved PathBuf` matching `cursor_core.inf.parse_inf_mapping`.
pub fn parse_inf_mapping(
    root: &Path,
    use_filename_fallback: bool,
) -> io::Result<BTreeMap<String, PathBuf>> {
    if !root.exists() {
        return Ok(BTreeMap::new());
    }
    let mut all_files = Vec::new();
    collect_files_recursive(root, &mut all_files)?;

    let mut infs = Vec::new();
    let mut files = Vec::new();
    for path in all_files {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        if ext.as_deref() == Some("inf") {
            infs.push(path);
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(is_mappable_extension)
        {
            files.push(path);
        }
    }
    infs.sort();
    files.sort();

    if infs.is_empty() {
        return Ok(if use_filename_fallback {
            map_files_to_roles(&files)
        } else {
            BTreeMap::new()
        });
    }

    let mut by_name = HashMap::new();
    let mut by_relative = HashMap::new();
    for path in &files {
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            by_name.insert(name.to_lowercase(), path.clone());
        }
        if let Ok(rel) = path.strip_prefix(root) {
            let rel_key = rel.to_string_lossy().replace('\\', "/").to_lowercase();
            by_relative.insert(rel_key, path.clone());
        }
    }

    let probe = |cleaned: &str| -> Option<PathBuf> {
        let rel_cleaned = cleaned.trim_start_matches('/');
        let candidate = normalize_lexical(&root.join(rel_cleaned));
        if candidate.is_file() {
            Some(candidate)
        } else {
            None
        }
    };

    let mut mapping = BTreeMap::new();
    for inf in infs {
        let raw = fs::read(&inf)?;
        let decoded = decode_inf_text(&raw);
        let sections = parse_inf_sections(&decoded.text);
        parse_inf_sections_into_mapping(
            &sections,
            &by_name,
            &by_relative,
            Some(&probe),
            &mut mapping,
        );
    }

    if use_filename_fallback {
        for (reg_name, path) in map_files_to_roles(&files) {
            mapping.entry(reg_name).or_insert(path);
        }
    }

    Ok(mapping)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(prefix: &str) -> Self {
            static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "mousepointer_inf_test_{prefix}_{}_{}_{}",
                std::process::id(),
                nanos,
                seq
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    /// Minimal deterministic SplitMix64 PRNG for zero-dependency property-style tests.
    struct Rng(u64);

    impl Rng {
        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn usize(&mut self, bound: usize) -> usize {
            (self.next_u64() as usize) % bound
        }

        fn bool(&mut self) -> bool {
            (self.next_u64() & 1) == 1
        }

        fn shuffle<T>(&mut self, slice: &mut [T]) {
            for i in (1..slice.len()).rev() {
                let j = self.usize(i + 1);
                slice.swap(i, j);
            }
        }
    }

    fn encode_utf16(text: &str, little_endian: bool, with_bom: bool) -> Vec<u8> {
        let mut out = Vec::with_capacity(text.len() * 2 + 2);
        if with_bom {
            out.extend_from_slice(if little_endian {
                &[0xFF, 0xFE]
            } else {
                &[0xFE, 0xFF]
            });
        }
        for unit in text.encode_utf16() {
            let bytes = if little_endian {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            };
            out.extend_from_slice(&bytes);
        }
        out
    }

    fn encode_cp1252(text: &str) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(text.len());
        for ch in text.chars() {
            if let Ok(b) = u8::try_from(u32::from(ch))
                && !(0x80..=0x9F).contains(&b)
            {
                out.push(b);
                continue;
            }
            let pos = CP1252_HIGH_C1.iter().position(|entry| *entry == Some(ch))?;
            out.push(0x80 + pos as u8);
        }
        Some(out)
    }

    fn file_name_str(path: &Path) -> &str {
        path.file_name().unwrap().to_str().unwrap()
    }

    // --- Direct regression tests matching tests/test_cursor_metadata.py & ed79045 ---

    #[test]
    fn core_inf_mapping_uses_strings_and_scheme_order() {
        let tmp = TempDir::new("scheme_order");
        let cursor_dir = tmp.path().join("Cursors");
        fs::create_dir_all(&cursor_dir).unwrap();
        let names = [
            "arrow.cur",
            "help.cur",
            "work.ani",
            "wait.ani",
            "cross.cur",
            "beam.cur",
            "pen.cur",
            "no.cur",
            "ns.cur",
            "we.cur",
            "nwse.cur",
            "nesw.cur",
            "all.cur",
            "up.cur",
            "hand.cur",
            "pin.cur",
            "person.cur",
        ];
        for name in names {
            fs::write(cursor_dir.join(name), b"").unwrap();
        }
        let scheme_value = names
            .iter()
            .map(|name| format!("%10%\\Cursors\\{name}"))
            .collect::<Vec<_>>()
            .join(",");
        let inf = format!(
            "\n[Strings]\nSchemeName = \"My Scheme\"\n\n[DefaultInstall]\nAddReg = Scheme.Reg\n\n[Scheme.Reg]\nHKCU,\"Control Panel\\Cursors\\Schemes\",\"%SchemeName%\",,\"{scheme_value}\"\n"
        );
        fs::write(tmp.path().join("theme.inf"), inf).unwrap();

        let mapping = parse_inf_mapping(tmp.path(), false).unwrap();
        assert_eq!(file_name_str(&mapping["Arrow"]), "arrow.cur");
        assert_eq!(file_name_str(&mapping["NWPen"]), "pen.cur");
        assert_eq!(file_name_str(&mapping["Hand"]), "hand.cur");
        assert_eq!(file_name_str(&mapping["Pin"]), "pin.cur");
        assert_eq!(file_name_str(&mapping["Person"]), "person.cur");
        assert_eq!(mapping.len(), 17);
    }

    #[test]
    fn core_inf_decodes_ansi_and_localized_strings() {
        let tmp = TempDir::new("ansi");
        fs::write(tmp.path().join("normal.cur"), b"").unwrap();
        let text = "\n[Strings.0409]\nNormalCursor = \"normal.cur\"\n\n[Install]\nHKCU,\"Control Panel\\Cursors\",Arrow,0x00020000,\"%10%\\Cursors\\%NormalCursor%\"\n";
        let mut payload = encode_cp1252(text).unwrap();
        if payload.len() % 2 == 1 {
            payload.push(b' ');
        }
        fs::write(tmp.path().join("theme.inf"), payload).unwrap();

        let mapping = parse_inf_mapping(tmp.path(), false).unwrap();
        assert_eq!(file_name_str(&mapping["Arrow"]), "normal.cur");
    }

    #[test]
    fn core_inf_fallback_fills_missing_roles_and_images() {
        let tmp = TempDir::new("fallback");
        fs::write(tmp.path().join("arrow.cur"), b"").unwrap();
        fs::write(tmp.path().join("wait.png"), b"png").unwrap();
        fs::write(
            tmp.path().join("theme.inf"),
            "HKCU,\"Control Panel\\Cursors\",Arrow,0x00020000,\"arrow.cur\"",
        )
        .unwrap();

        let mapping = parse_inf_mapping(tmp.path(), true).unwrap();
        assert_eq!(file_name_str(&mapping["Arrow"]), "arrow.cur");
        assert_eq!(file_name_str(&mapping["Wait"]), "wait.png");
    }

    #[test]
    fn core_inf_resolves_copyfiles_renamed_sources() {
        let tmp = TempDir::new("copyfiles");
        fs::write(tmp.path().join("source.cur"), b"").unwrap();
        fs::write(
            tmp.path().join("theme.inf"),
            r#"
[DefaultInstall]
CopyFiles=Scheme.Cursors
AddReg=Scheme.Registry

[Scheme.Cursors]
installed.cur,source.cur

[Scheme.Registry]
HKCU,"Control Panel\Cursors",Arrow,0x00020000,"%10%\Cursors\installed.cur"
"#,
        )
        .unwrap();

        let mapping = parse_inf_mapping(tmp.path(), false).unwrap();
        assert_eq!(file_name_str(&mapping["Arrow"]), "source.cur");
    }

    #[test]
    fn inf_mapping_uses_installer_role_values_and_can_disable_fallback() {
        let tmp = TempDir::new("multi_inf");
        let cursor_dir = tmp.path().join("Cursors");
        fs::create_dir_all(&cursor_dir).unwrap();
        for name in ["normal.cur", "write.ani", "place.cur"] {
            fs::write(cursor_dir.join(name), b"").unwrap();
        }
        fs::write(
            tmp.path().join("theme.inf"),
            r#"
[Strings]
NormalCursor = "normal.cur"
PenCursor = "write.ani"

[Install]
HKCU,"Control Panel\Cursors",Arrow,0x00020000,"%10%\Cursors\%NormalCursor%"
HKCU,"Control Panel\Cursors",NWPen,0x00020000,"%10%\Cursors\%PenCursor%"
"#,
        )
        .unwrap();
        fs::write(
            tmp.path().join("extra.inf"),
            "[Install]\nlocation = \"Cursors\\place.cur\"\n",
        )
        .unwrap();

        let mapping = parse_inf_mapping(tmp.path(), true).unwrap();
        assert_eq!(file_name_str(&mapping["Arrow"]), "normal.cur");
        assert_eq!(file_name_str(&mapping["NWPen"]), "write.ani");
        assert_eq!(file_name_str(&mapping["Pin"]), "place.cur");

        let no_inf_tmp = TempDir::new("no_inf_disabled");
        fs::write(no_inf_tmp.path().join("arrow.cur"), b"").unwrap();
        assert!(
            parse_inf_mapping(no_inf_tmp.path(), false)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn core_matching_recognizes_images_chinese_and_numeric_names() {
        let cases = [
            ("hand.cur", "Hand"),
            ("link.cur", "Hand"),
            ("pointer_hand.cur", "Hand"),
            ("pen.cur", "NWPen"),
            ("手写.cur", "NWPen"),
            ("cross.cur", "Crosshair"),
            ("精确选择.cur", "Crosshair"),
            ("pin.cur", "Pin"),
            ("位置选择.cur", "Pin"),
            ("person.cur", "Person"),
            ("个人选择.cur", "Person"),
        ];
        for (name, expected) in cases {
            let mapping = map_files_to_roles(&[PathBuf::from(name)]);
            assert_eq!(
                mapping.get(expected).map(PathBuf::as_path),
                Some(Path::new(name)),
                "failed for {name}"
            );
        }

        let mixed = map_files_to_roles(&[
            PathBuf::from("normal.png"),
            PathBuf::from("02-resource.webp"),
        ]);
        assert_eq!(mixed["Arrow"], Path::new("normal.png"));
        assert_eq!(mixed["Help"], Path::new("02-resource.webp"));
        assert_eq!(parse_leading_two_digit_index("02-resource"), Some(2));
        assert_eq!(parse_leading_two_digit_index("123-other"), None);
    }

    #[test]
    fn scheme_list_drops_leading_display_name_only_when_non_cursor_and_multi_part() {
        let inf = br#"
[Scheme.Reg]
HKCU,"Control Panel\Cursors\Schemes","S",0x00020000,"Display Label","%10%\a.cur","%10%\h.cur"
"#;
        let assets = ["a.cur", "h.cur"];
        let mapping = parse_inf_mapping_in_memory(
            &[InfSource {
                name: "s.inf",
                bytes: inf,
            }],
            &assets,
            false,
        );
        assert_eq!(mapping.get("Arrow").map(String::as_str), Some("a.cur"));
        assert_eq!(mapping.get("Help").map(String::as_str), Some("h.cur"));
    }

    #[test]
    fn generated_utf16le_bom_inf_with_crlf_and_chinese_scheme_roundtrips() {
        let body = concat!(
            "; Generated by Mouse Cursor Theme Builder\r\n",
            "[Version]\r\n",
            "Signature=\"$Windows NT$\"\r\n",
            "[DefaultInstall]\r\n",
            "CopyFiles=Cursor.CopyFiles\r\n",
            "AddReg=Cursor.AddReg\r\n",
            "[Cursor.AddReg]\r\n",
            "HKCU,\"Control Panel\\Cursors\\Schemes\",\"%SCHEME_NAME%\",0x00020000,\"%10%\\%CURSOR_DIR%\\arrow.cur,,,%10%\\%CURSOR_DIR%\\wait.ani\"\r\n",
            "HKCU,\"Control Panel\\Cursors\",\"Arrow\",0x00020000,\"%10%\\%CURSOR_DIR%\\arrow.cur\"\r\n",
            "HKCU,\"Control Panel\\Cursors\",\"Wait\",0x00020000,\"%10%\\%CURSOR_DIR%\\wait.ani\"\r\n",
            "[Strings]\r\n",
            "SCHEME_NAME=\"测试方案\"\r\n",
            "CURSOR_DIR=\"Cursors\\测试方案\"\r\n",
        );
        let bytes = encode_utf16(body, true, true);
        let decoded = decode_inf_text(&bytes);
        assert_eq!(decoded.encoding, InfEncoding::Utf16LeBom);

        let mapping = parse_inf_mapping_in_memory(
            &[InfSource {
                name: "install.inf",
                bytes: &bytes,
            }],
            &["assets/arrow.cur", "assets/wait.ani"],
            false,
        );
        assert_eq!(mapping["Arrow"], "assets/arrow.cur");
        assert_eq!(mapping["Wait"], "assets/wait.ani");
    }

    // --- Property-based style regression verification ---

    #[test]
    fn prop_decoding_encodings_preserve_exact_text_and_sections() {
        let mut rng = Rng(0xA11C_E001);
        let tokens = [
            "Arrow",
            "Wait",
            "NormalCursor",
            "Cursors",
            "测试方案",
            "正常选择",
            "€",
            "—",
            "™",
        ];

        for case in 0..120 {
            let role = tokens[rng.usize(2)];
            let name = tokens[2 + rng.usize(tokens.len() - 2)];
            let ext = if rng.bool() { "cur" } else { "ani" };
            let sep = if rng.bool() { "\r\n" } else { "\n" };
            let text = format!(
                "[Strings]{sep}Var{case}=\"asset_{case}.{ext}\"{sep}[Install]{sep}HKCU,\"Control Panel\\Cursors\",{role},0x00020000,\"%10%\\{name}\\%Var{case}%\"{sep}"
            );

            let utf8 = text.as_bytes().to_vec();
            let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
            utf8_bom.extend_from_slice(&utf8);
            let utf16_le_bom = encode_utf16(&text, true, true);
            let utf16_be_bom = encode_utf16(&text, false, true);
            let utf16_le_raw = encode_utf16(&text, true, false);

            let baseline = decode_inf_text(&utf8);
            assert_eq!(baseline.encoding, InfEncoding::Utf8);
            assert_eq!(baseline.text, text);

            for (payload, expected_enc) in [
                (utf8_bom, InfEncoding::Utf8Bom),
                (utf16_le_bom, InfEncoding::Utf16LeBom),
                (utf16_be_bom, InfEncoding::Utf16BeBom),
                (utf16_le_raw, InfEncoding::Utf16LeHeuristic),
            ] {
                let decoded = decode_inf_text(&payload);
                assert_eq!(decoded.encoding, expected_enc);
                assert_eq!(decoded.text, text);
                assert_eq!(parse_inf_sections(&decoded.text), parse_inf_sections(&text));
            }

            // CP1252 is used only after both UTF-8 and GB18030 reject the bytes.
            if let Some(cp1252_bytes) = encode_cp1252(&text) {
                assert_eq!(
                    decode_cp1252_strict(&cp1252_bytes).as_deref(),
                    Some(text.as_str())
                );
                if encoding_rs::GB18030
                    .decode_without_bom_handling_and_without_replacement(&cp1252_bytes)
                    .is_none()
                {
                    assert_eq!(decode_inf_text(&cp1252_bytes).text, text);
                }
            }
        }

        // Strict CP1252 rejects 0x81 and falls back cleanly to Latin-1 without panicking.
        let latin_fallback = decode_inf_text(&[b'A', 0x81, b'!']);
        assert_eq!(latin_fallback.encoding, InfEncoding::Latin1);
        assert_eq!(latin_fallback.text, "A\u{81}!");
    }

    #[test]
    fn gb18030_can_read_legacy_chinese_filenames() {
        let decoded = decode_inf_text(b"\xca\xf3\xb1\xea.cur");
        assert_eq!(decoded.encoding, InfEncoding::Gb18030);
        assert_eq!(decoded.text, "鼠标.cur");
    }

    #[test]
    fn prop_line_continuations_comments_and_casing_invariant() {
        let mut rng = Rng(0xB00B_5EED);
        let assets: Vec<String> = CURSOR_SCHEME_ORDER
            .iter()
            .enumerate()
            .map(|(i, role)| {
                format!(
                    "Sub_{i}/{}.{}",
                    role.to_lowercase(),
                    if i % 2 == 0 { "cur" } else { "ani" }
                )
            })
            .collect();
        let asset_refs: Vec<&str> = assets.iter().map(String::as_str).collect();

        for _ in 0..150 {
            let mut canonical_lines = vec!["[Strings]".to_owned(), "[Install]".to_owned()];
            let mut mutated_lines = vec![
                if rng.bool() {
                    "[STRINGS] ; header comment".to_owned()
                } else {
                    "[Strings.0804]".to_owned()
                },
                "[iNsTaLl] ; install".to_owned(),
            ];

            for (i, role) in CURSOR_SCHEME_ORDER.iter().enumerate() {
                if rng.bool() {
                    continue;
                }
                let var = format!("V{i}");
                let rel = &assets[i];
                canonical_lines.insert(1, format!("{var} = \"{rel}\""));
                mutated_lines.insert(1, format!("  %{var}% = \"{rel}\" ; string val"));

                let slash_style = if rng.bool() { "\\" } else { "/" };
                let reg_key = if rng.bool() {
                    format!("CONTROL PANEL{slash_style}CURSORS")
                } else {
                    format!("control panel{slash_style}cursors")
                };
                let role_cased: String = role
                    .chars()
                    .enumerate()
                    .map(|(idx, c)| {
                        if (idx + i) % 2 == 0 {
                            c.to_ascii_uppercase()
                        } else {
                            c.to_ascii_lowercase()
                        }
                    })
                    .collect();

                canonical_lines.push(format!(
                    "HKCU,\"Control Panel\\Cursors\",\"{role}\",0x00020000,\"%10%\\{rel}\""
                ));
                if rng.bool() {
                    mutated_lines.push(format!(
                        "HKCU,\"{reg_key}\",\"{role_cased}\", \\\n  0x00020000, \"%10%{slash_style}%{var}%\" ; trailing"
                    ));
                } else {
                    mutated_lines.push(format!(
                        "HKCU,\"{reg_key}\",\"{role_cased}\",0x00020000,\"%10%{slash_style}%{var}%\" ; ;;"
                    ));
                }
            }

            let canonical = canonical_lines.join("\n");
            let mutated = mutated_lines.join("\n");
            let m1 = parse_inf_mapping_in_memory(
                &[InfSource {
                    name: "a.inf",
                    bytes: canonical.as_bytes(),
                }],
                &asset_refs,
                false,
            );
            let m2 = parse_inf_mapping_in_memory(
                &[InfSource {
                    name: "b.inf",
                    bytes: mutated.as_bytes(),
                }],
                &asset_refs,
                false,
            );
            assert_eq!(m1, m2);
        }
    }

    #[test]
    fn prop_scheme_list_maps_every_populated_slot_and_preserves_gaps() {
        let mut rng = Rng(0xC0DE_1717);
        let all_assets: Vec<String> = (0..17)
            .map(|i| {
                format!(
                    "pack/slot_{i:02}.{}",
                    if i % 3 == 0 { "ani" } else { "cur" }
                )
            })
            .collect();
        let asset_refs: Vec<&str> = all_assets.iter().map(String::as_str).collect();

        for _ in 0..200 {
            let mut present = [false; 17];
            let mut entries = Vec::with_capacity(17);
            for (i, asset) in all_assets.iter().enumerate() {
                if rng.bool() {
                    present[i] = true;
                    if rng.bool() {
                        entries.push(format!("%10%\\{}", asset.replace('/', "\\")));
                    } else {
                        entries.push(asset.clone());
                    }
                } else {
                    entries.push(String::new());
                }
            }
            // Trim random trailing empty slots to exercise shorter scheme lists too.
            let trim_len = rng.usize(18);
            let used_len = entries.len().min(trim_len.max(1));
            let inf = format!(
                "[Scheme]\nHKCU,\"Control Panel\\Cursors\\Schemes\",\"Theme\",,\"{}\"\n",
                entries[..used_len].join(",")
            );
            let mapping = parse_inf_mapping_in_memory(
                &[InfSource {
                    name: "scheme.inf",
                    bytes: inf.as_bytes(),
                }],
                &asset_refs,
                false,
            );

            for (i, role) in CURSOR_SCHEME_ORDER.iter().enumerate() {
                if i < used_len && present[i] {
                    assert_eq!(mapping.get(*role), Some(&all_assets[i]));
                } else {
                    assert_eq!(mapping.get(*role), None);
                }
            }
        }
    }

    #[test]
    fn prop_fallback_is_monotone_non_overwriting_and_order_independent() {
        let mut rng = Rng(0xD00D_F00D);
        let pool = [
            "a/arrow.cur",
            "b/help.png",
            "c/wait.ani",
            "d/hand.webp",
            "e/01-custom.cur",
            "f/04-busy.cur",
            "g/手写.cur",
            "h/精确选择.png",
            "i/readme.txt",
            "j/05-extra.ico",
        ];

        for _ in 0..160 {
            let subset: Vec<&str> = pool.iter().copied().filter(|_| rng.bool()).collect();
            let mut shuffled = subset.clone();
            rng.shuffle(&mut shuffled);

            let map_a = map_files_to_roles(&subset);
            let map_b = map_files_to_roles(&shuffled);
            assert_eq!(
                map_a, map_b,
                "map_files_to_roles must be permutation-invariant"
            );

            // Injectivity: distinct roles never share the same file path.
            let unique_values: HashSet<&PathBuf> = map_a.values().collect();
            assert_eq!(unique_values.len(), map_a.len());

            // Explicit INF mapping must never be overwritten when fallback is enabled.
            let inf = if let Some(first_asset) = subset.first() {
                format!("HKCU,\"Control Panel\\Cursors\",Arrow,0x00020000,\"{first_asset}\"\n")
            } else {
                String::new()
            };
            let infs = if inf.is_empty() {
                Vec::new()
            } else {
                vec![InfSource {
                    name: "t.inf",
                    bytes: inf.as_bytes(),
                }]
            };
            let strict_map = parse_inf_mapping_in_memory(&infs, &subset, false);
            let fallback_map = parse_inf_mapping_in_memory(&infs, &subset, true);

            for (role, path) in &strict_map {
                assert_eq!(fallback_map.get(role), Some(path));
            }
            assert!(fallback_map.len() >= strict_map.len());
        }
    }

    #[test]
    fn prop_expand_inf_vars_always_terminates_on_cycles_and_malformed_tokens() {
        let mut rng = Rng(0xE111_C7C1);
        let keys = ["a", "b", "c", "10", "empty"];
        let fragments = [
            "%a%",
            "%b%",
            "%c%",
            "%10%",
            "%%",
            "%",
            "%unknown%",
            "cur",
            "/",
        ];

        for _ in 0..200 {
            let mut strings = HashMap::new();
            for key in keys {
                let mut val = String::new();
                for _ in 0..=rng.usize(4) {
                    val.push_str(fragments[rng.usize(fragments.len())]);
                }
                strings.insert(key.to_owned(), val);
            }
            let mut input = String::new();
            for _ in 0..=rng.usize(6) {
                input.push_str(fragments[rng.usize(fragments.len())]);
            }
            let expanded = expand_inf_vars(&input, &strings);
            // Output remains bounded and well-formed UTF-8 (never overflows stack).
            assert!(expanded.len() <= 200_000);
        }

        // Concrete cycle and `%%` / numeric dirid edge cases.
        let mut cycle = HashMap::new();
        cycle.insert("x".to_owned(), "%y%".to_owned());
        cycle.insert("y".to_owned(), "%x%".to_owned());
        assert!(!expand_inf_vars("%x%", &cycle).is_empty());

        let mut dirid = HashMap::new();
        dirid.insert("file".to_owned(), "arrow.cur".to_owned());
        assert_eq!(
            expand_inf_vars("%10%\\Cursors\\%FILE%", &dirid),
            "\\Cursors\\arrow.cur"
        );
        assert_eq!(expand_inf_vars("%%%file%", &dirid), "%%arrow.cur");
    }
}
