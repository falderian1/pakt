//! Small process / path helpers (std only).

use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

pub type Res<T> = Result<T, String>;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Root directory of everything pakt owns: `~/.pakt` (override with PAKT_ROOT).
pub fn root() -> Res<PathBuf> {
    if let Ok(r) = env::var("PAKT_ROOT") {
        if !r.is_empty() {
            return Ok(PathBuf::from(r));
        }
    }
    let home = env::var("HOME").map_err(|_| "HOME is not set".to_string())?;
    Ok(PathBuf::from(home).join(".pakt"))
}

pub fn config_path(root: &Path) -> PathBuf {
    root.join("pakt.conf")
}

pub fn backup_path(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".bak");
    PathBuf::from(os)
}

/// Write bytes atomically via a temp file in the same directory + rename.
/// Keeps the destination's permissions when it already exists.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Res<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{name}.tmp.{}.{seq}", std::process::id()));
    let perms = fs::metadata(path).ok().map(|m| m.permissions());
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|e| format!("cannot create {}: {e}", tmp.display()))?;
    let res = f.write_all(bytes).and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = res {
        let _ = fs::remove_file(&tmp);
        return Err(format!("cannot write {}: {e}", path.display()));
    }
    if let Some(p) = perms {
        let _ = fs::set_permissions(&tmp, p);
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("cannot replace {}: {e}", path.display()));
    }
    if let Ok(dir) = fs::File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// Atomically replace a config file, keeping the previous version as `<path>.bak`.
pub fn write_config_atomic(path: &Path, text: &str) -> Res<()> {
    if path.exists() {
        let old = fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let bak = backup_path(path);
        write_atomic(&bak, &old)?;
    }
    write_atomic(path, text.as_bytes())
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

/// Run a mutating pacman step, hiding its stdout on success unless
/// PAKT_VERBOSE is truthy. On failure replay captured stdout so the
/// reason is still visible.
pub fn run_quiet(cmd: &mut Command) -> Res<()> {
    let prog = format!("{:?}", cmd.get_program());
    let verbose = env::var("PAKT_VERBOSE")
        .map(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "0" | "false" | "no" | "off"))
        .unwrap_or(false);
    if verbose {
        return run(cmd);
    }
    let output = cmd
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("cannot run {prog}: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        let stdout = String::from_utf8_lossy(&output.stdout);
        if !stdout.trim().is_empty() {
            eprint!("{stdout}");
            if !stdout.ends_with('\n') {
                eprintln!();
            }
        }
        Err(format!("{prog} failed ({})", output.status))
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

/// Expected tools and services needed for an operation.
#[derive(Debug, Default, Clone, Copy)]
pub struct Needs {
    pub privilege: bool,
    pub aur_build: bool,
    pub local_build: bool,
    pub curl: bool,
    pub systemctl: bool,
}

/// Return the list of required tools that are missing from PATH.
pub fn missing_tools(needs: &Needs) -> Vec<String> {
    let mut missing = Vec::new();
    if find_in_path("pacman").is_none() {
        missing.push("pacman".into());
    }
    if needs.systemctl && find_in_path("systemctl").is_none() {
        missing.push("systemctl".into());
    }
    if needs.privilege && !is_root() && find_in_path(&privilege_program()).is_none() {
        missing.push(privilege_program());
    }
    if (needs.aur_build || needs.local_build) && find_in_path("bwrap").is_none() {
        missing.push("bwrap".into());
    }
    if (needs.aur_build || needs.local_build) && find_in_path("makepkg").is_none() {
        missing.push("makepkg".into());
    }
    if needs.aur_build && find_in_path("git").is_none() {
        missing.push("git".into());
    }
    if needs.curl && find_in_path("curl").is_none() {
        missing.push("curl".into());
    }
    missing
}

/// Find an executable in PATH without spawning a shell.
pub fn find_in_path(prog: &str) -> Option<PathBuf> {
    if prog.contains('/') {
        let p = PathBuf::from(prog);
        return is_executable(&p).then_some(p);
    }
    let path = env::var_os("PATH")?;
    for dir in env::split_paths(&path) {
        let p = dir.join(prog);
        if is_executable(&p) {
            return Some(p);
        }
    }
    None
}

fn is_executable(p: &Path) -> bool {
    fs::metadata(p)
        .map(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}

/// Command used to gain root: `$PAKT_SUDO`, else `sudo`, else `doas`, else `sudo`.
pub fn privilege_program() -> String {
    if let Ok(v) = env::var("PAKT_SUDO") {
        let v = v.trim();
        if !v.is_empty() {
            return v.to_string();
        }
    }
    if find_in_path("sudo").is_some() {
        return "sudo".into();
    }
    if find_in_path("doas").is_some() {
        return "doas".into();
    }
    "sudo".into()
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

/// Build a command, prefixing sudo/doas when we are not root and privileges are needed.
pub fn privileged(program: &str, need_root: bool) -> Command {
    if need_root && !is_root() {
        let mut c = Command::new(privilege_program());
        c.arg(program);
        c
    } else {
        Command::new(program)
    }
}

/// Free space in bytes on the filesystem containing `path` (via `df -Pk`).
pub fn disk_free_bytes(path: &Path) -> Option<u64> {
    let mut probe = path.to_path_buf();
    while !probe.exists() {
        if !probe.pop() {
            break;
        }
    }
    if probe.as_os_str().is_empty() {
        probe = PathBuf::from("/");
    }
    let o = Command::new("df").args(["-Pk", "--"]).arg(&probe).output().ok()?;
    if !o.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&o.stdout);
    let last = s.lines().last()?;
    let parts: Vec<&str> = last.split_whitespace().collect();
    let avail_k: u64 = parts.get(3)?.parse().ok()?;
    Some(avail_k.saturating_mul(1024))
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
