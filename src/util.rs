//! Small process / path helpers (std only).

use std::path::PathBuf;
use std::process::{Command, Stdio};

pub type Res<T> = Result<T, String>;

/// Root directory of everything pakt owns: `~/.pakt` (override with PAKT_ROOT).
pub fn root() -> Res<PathBuf> {
    if let Ok(r) = std::env::var("PAKT_ROOT") {
        if !r.is_empty() {
            return Ok(PathBuf::from(r));
        }
    }
    let home = std::env::var("HOME").map_err(|_| "HOME is not set".to_string())?;
    Ok(PathBuf::from(home).join(".pakt"))
}

pub fn config_path(root: &std::path::Path) -> PathBuf {
    root.join("pakt.conf")
}

/// Run a command attached to the terminal; error on non-zero exit.
pub fn run(cmd: &mut Command) -> Res<()> {
    let prog = format!("{:?}", cmd.get_program());
    let status = cmd.status().map_err(|e| format!("cannot run {prog}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{prog} failed ({status})"))
    }
}

/// Run a command, capturing stdout. Stderr is inherited so pacman warnings stay visible.
pub fn out(cmd: &mut Command) -> Res<String> {
    let prog = format!("{:?}", cmd.get_program());
    let o = cmd
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("cannot run {prog}: {e}"))?;
    if !o.status.success() {
        return Err(format!("{prog} failed ({})", o.status));
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Are we root? (checked without libc)
pub fn is_root() -> bool {
    Command::new("id")
        .arg("-u")
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "0")
        .unwrap_or(false)
}

/// Build a command, prefixing `sudo` when we are not root and the action needs privileges.
pub fn privileged(program: &str, need_root: bool) -> Command {
    if need_root && !is_root() {
        let mut c = Command::new("sudo");
        c.arg(program);
        c
    } else {
        Command::new(program)
    }
}

pub fn lines(s: &str) -> Vec<String> {
    s.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

/// Simple yes/no prompt. `assume_yes` short-circuits.
pub fn confirm(question: &str, assume_yes: bool) -> bool {
    use std::io::{self, Write};
    if assume_yes {
        return true;
    }
    print!("{question} [y/N] ");
    let _ = io::stdout().flush();
    let mut a = String::new();
    io::stdin().read_line(&mut a).is_ok() && a.trim().eq_ignore_ascii_case("y")
}
