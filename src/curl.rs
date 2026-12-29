//! External curl/shell installers. No file tracking: each installer runs
//! against an isolated `HOME` under `<root>/curl/<name>`, and rollback runs
//! its optional uninstall command then removes that directory.

use crate::util::{self, Res};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const STATE_FILE: &str = "curl.state";
pub const PREV_FILE: &str = "curl.state.prev";

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub command: String,
    pub check: String,
    pub installed: bool,
}

#[derive(Debug, Clone)]
pub struct RollbackPlan {
    /// Current entries that were added/changed since the snapshot, in order.
    pub undo: Vec<Entry>,
    /// State to restore after undoing.
    pub restore: Vec<Entry>,
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

pub fn validate(e: &Entry) -> Res<()> {
    if !valid_name(&e.name) {
        return Err(format!("invalid curl installer name '{}'", e.name));
    }
    if e.command.trim().is_empty() {
        return Err(format!("curl installer '{}' has an empty command", e.name));
    }
    for (label, value) in [("command", &e.command), ("check", &e.check)] {
        if value.chars().any(|c| matches!(c, '\n' | '\r' | '\t')) {
            return Err(format!("curl installer '{}': {label} must be one line without tabs", e.name));
        }
    }
    Ok(())
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Turn a `NAME=URL` value (or bare URL / shell command) into the command to run.
pub fn command_from_value(value: &str) -> Res<String> {
    let v = value.trim();
    if v.is_empty() {
        return Err("install: --curl command is empty".into());
    }
    let is_url = (v.starts_with("http://") || v.starts_with("https://"))
        && !v.chars().any(char::is_whitespace);
    if is_url {
        Ok(format!("curl -fsSL {} | bash", shell_quote(v)))
    } else {
        Ok(v.to_string())
    }
}

pub fn prefix_dir(root: &Path, name: &str) -> PathBuf {
    root.join("curl").join(name)
}

pub fn home_dir(root: &Path, name: &str) -> PathBuf {
    prefix_dir(root, name).join("home")
}

fn state_path(root: &Path) -> PathBuf {
    root.join(STATE_FILE)
}

fn prev_path(root: &Path) -> PathBuf {
    root.join(PREV_FILE)
}

fn parse_state(text: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.splitn(4, '\t').collect();
        if fields.len() < 4 || !valid_name(fields[0]) || fields[1].trim().is_empty() {
            continue;
        }
        out.push(Entry {
            name: fields[0].to_string(),
            command: fields[1].to_string(),
            check: fields[2].to_string(),
            installed: fields[3] == "1",
        });
    }
    out
}

fn render_state(entries: &[Entry]) -> String {
    let mut s = String::new();
    for e in entries {
        s.push_str(&format!(
            "{}\t{}\t{}\t{}\n",
            e.name,
            e.command,
            e.check,
            if e.installed { '1' } else { '0' }
        ));
    }
    s
}

pub fn load(root: &Path) -> Res<Vec<Entry>> {
    let path = state_path(root);
    match fs::read_to_string(&path) {
        Ok(text) => Ok(parse_state(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

pub fn save(root: &Path, entries: &[Entry]) -> Res<()> {
    util::write_atomic(&state_path(root), render_state(entries).as_bytes())
}

pub fn prev_exists(root: &Path) -> bool {
    prev_path(root).exists()
}

/// Copy the current curl state aside as the rollback point.
pub fn snapshot(root: &Path) -> Res<()> {
    let entries = load(root)?;
    util::write_atomic(&prev_path(root), render_state(&entries).as_bytes())
}

/// Insert or replace entries by name (new entries start uninstalled).
pub fn upsert(root: &Path, entries: &[Entry]) -> Res<()> {
    let mut cur = load(root)?;
    for new in entries {
        validate(new)?;
        cur.retain(|e| e.name != new.name);
        cur.push(new.clone());
    }
    save(root, &cur)
}

fn shell_command(root: &Path, e: &Entry, cmd: &str) -> Command {
    let prefix = prefix_dir(root, &e.name);
    let home = home_dir(root, &e.name);
    let mut c = Command::new("sh");
    c.arg("-c")
        .arg(cmd)
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_STATE_HOME", home.join(".local/state"))
        .env("PAKT_PREFIX", &prefix)
        .env("PAKT_HOME", &home)
        .env("PAKT_CURL_NAME", &e.name);
    c
}

fn check_ok(root: &Path, e: &Entry) -> bool {
    if e.check.is_empty() {
        return e.installed;
    }
    shell_command(root, e, &e.check)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn needs_run(root: &Path, e: &Entry) -> bool {
    !check_ok(root, e)
}

pub fn needs_install(root: &Path, e: &Entry) -> bool {
    needs_run(root, e)
}

fn run_entry(root: &Path, e: &Entry) -> Res<()> {
    let home = home_dir(root, &e.name);
    fs::create_dir_all(&home)
        .map_err(|err| format!("cannot create {}: {err}", home.display()))?;
    let status = shell_command(root, e, &e.command)
        .status()
        .map_err(|err| format!("cannot run curl installer '{}': {err}", e.name))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("curl installer '{}' failed ({status})", e.name))
    }
}

/// Entries that are declared but not currently installed.
pub fn pending(root: &Path) -> Res<Vec<Entry>> {
    let entries = load(root)?;
    Ok(entries.into_iter().filter(|e| needs_run(root, e)).collect())
}

/// Run the named entries if their check still says they are missing.
pub fn run_named(root: &Path, names: &[String]) -> Res<usize> {
    let mut entries = load(root)?;
    let mut ran = 0usize;
    for name in names {
        let Some(idx) = entries.iter().position(|e| &e.name == name) else {
            continue;
        };
        if !needs_run(root, &entries[idx]) {
            continue;
        }
        run_entry(root, &entries[idx])?;
        entries[idx].installed = true;
        save(root, &entries)?;
        ran += 1;
    }
    Ok(ran)
}

/// Compare current state with the rollback snapshot.
pub fn rollback_plan(root: &Path) -> Res<Option<RollbackPlan>> {
    let prev_file = prev_path(root);
    if !prev_file.exists() {
        return Ok(None);
    }
    let text = fs::read_to_string(&prev_file)
        .map_err(|e| format!("cannot read {}: {e}", prev_file.display()))?;
    let prev = parse_state(&text);
    let cur = load(root)?;
    let prev_map: BTreeMap<&str, &Entry> = prev.iter().map(|e| (e.name.as_str(), e)).collect();
    let mut undo = Vec::new();
    for e in &cur {
        let changed = match prev_map.get(e.name.as_str()) {
            None => true,
            Some(p) => {
                p.command != e.command
                    || p.check != e.check
                    || (!p.installed && e.installed)
            }
        };
        if changed {
            undo.push(e.clone());
        }
    }
    Ok(Some(RollbackPlan { undo, restore: prev }))
}

/// Undo planned curl entries in reverse order by removing their isolated
/// prefixes, then restore the previous curl state.
pub fn rollback_apply(root: &Path, plan: &RollbackPlan) -> Res<()> {
    let mut errors: Vec<String> = Vec::new();
    for e in plan.undo.iter().rev() {
        let prefix = prefix_dir(root, &e.name);
        if prefix.exists() {
            if let Err(err) = fs::remove_dir_all(&prefix) {
                errors.push(format!("cannot remove {}: {err}", prefix.display()));
            }
        }
    }
    save(root, &plan.restore)?;
    let _ = fs::remove_file(prev_path(root));
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!("rollback: {}", errors.join("; ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_roundtrip_and_validation() {
        let entries = vec![
            Entry {
                name: "bun".into(),
                command: "curl -fsSL 'https://bun.com/install' | bash".into(),
                check: "test -x $HOME/.bun/bin/bun".into(),
                installed: true,
            },
            Entry {
                name: "tool".into(),
                command: "echo hi".into(),
                check: String::new(),
                installed: false,
            },
        ];
        let text = render_state(&entries);
        assert_eq!(parse_state(&text), entries);
        assert!(validate(&entries[0]).is_ok());
        assert!(valid_name("bun"));
        assert!(!valid_name("-bad"));
        assert!(!valid_name("a/b"));
        let mut bad = entries[0].clone();
        bad.command = "line1\nline2".into();
        assert!(validate(&bad).is_err());
    }

    #[test]
    fn url_shortcut() {
        assert_eq!(
            command_from_value("https://bun.com/install").unwrap(),
            "curl -fsSL 'https://bun.com/install' | bash"
        );
        assert_eq!(command_from_value("echo hi").unwrap(), "echo hi");
    }
}
