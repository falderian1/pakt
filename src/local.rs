//! Locally built packages: `local:<dir>` tokens referencing a PKGBUILD directory.
//! They are built in the same rootless bwrap sandbox as AUR packages and
//! installed with `pacman -U`; the source directory is used in place.

use crate::aur::{self, dep_base, parse_srcinfo};
use crate::pacman;
use crate::util::{run, Res};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Expand a leading `~/` using `$HOME`.
pub fn expand_path(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/") {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(p)
}

#[derive(Debug, Clone)]
pub struct LocalPkg {
    pub name: String,
    pub version: String,
    pub depends: Vec<String>,
    pub makedepends: Vec<String>,
}

/// Read a PKGBUILD directory's metadata via `makepkg --printsrcinfo`.
pub fn read_pkgbuild(dir: &Path) -> Res<LocalPkg> {
    if !dir.join("PKGBUILD").exists() {
        return Err(format!("no PKGBUILD in {}", dir.display()));
    }
    let o = Command::new("makepkg")
        .current_dir(dir)
        .arg("--printsrcinfo")
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("cannot run makepkg in {}: {e}", dir.display()))?;
    if !o.status.success() {
        let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
        return Err(format!(
            "cannot read PKGBUILD in {}: {}",
            dir.display(),
            if err.is_empty() { "makepkg --printsrcinfo failed".into() } else { err }
        ));
    }
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    let info = parse_srcinfo(&text);
    let name = info
        .pkgnames
        .first()
        .cloned()
        .filter(|n| !n.is_empty())
        .ok_or_else(|| format!("PKGBUILD in {} has no pkgname", dir.display()))?;
    let pkgbase = if info.pkgbase.is_empty() { name.clone() } else { info.pkgbase.clone() };
    let version = if info.pkgver.is_empty() {
        "?".to_string()
    } else if info.pkgrel.is_empty() {
        info.pkgver.clone()
    } else {
        format!("{}-{}", info.pkgver, info.pkgrel)
    };
    let _ = pkgbase;
    Ok(LocalPkg {
        name,
        version,
        depends: info.depends,
        makedepends: info.makedepends,
    })
}

/// Resolve the package name of any token. For `local:<dir>` reads the PKGBUILD,
/// falling back to the directory basename.
pub fn token_name(tok: &str) -> String {
    if let Some(lp) = tok.strip_prefix("local:") {
        let dir = expand_path(lp);
        if let Ok(p) = read_pkgbuild(&dir) {
            return p.name;
        }
        return dir
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| lp.to_string());
    }
    crate::config::pkg_name(tok).to_string()
}

/// Lightweight name lookup used while editing/validating config: reads PKGBUILD
/// if present, otherwise falls back to the directory basename.
pub fn quick_name(path: &str) -> Option<String> {
    let dir = expand_path(path);
    if let Ok(p) = read_pkgbuild(&dir) {
        return Some(p.name);
    }
    dir.file_name().map(|s| s.to_string_lossy().into_owned())
}

fn sandbox_build(dir: &Path, out_dir: &Path, label: &str) -> Res<()> {
    fs::create_dir_all(out_dir).map_err(|e| format!("cannot create {}: {e}", out_dir.display()))?;
    let dir = dir.canonicalize().map_err(|e| format!("cannot resolve {}: {e}", dir.display()))?;
    let out_dir = out_dir.canonicalize().map_err(|e| format!("cannot resolve {}: {e}", out_dir.display()))?;
    let mut b = Command::new("bwrap");
    b.args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp", "--dir", "/tmp/pakt-home", "--bind"])
        .arg(&dir)
        .arg(&dir)
        .arg("--bind")
        .arg(&out_dir)
        .arg(&out_dir)
        .arg("--chdir")
        .arg(&dir)
        .args(["--setenv", "HOME", "/tmp/pakt-home", "--setenv", "PAKT_SANDBOX", "1", "--setenv", "PKGDEST"])
        .arg(&out_dir)
        .arg("makepkg")
        .args(["--nodeps", "--noconfirm", "--force", "--cleanbuild"]);
    run(&mut b).map_err(|e| format!("local build of '{label}' failed in sandbox: {e}"))
}

/// Build and install a local package from `dir`. Returns built archives.
pub fn build_install(dir: &Path, root: &Path, visited: &mut BTreeSet<String>) -> Res<Vec<PathBuf>> {
    let info = read_pkgbuild(dir)?;
    if !visited.insert(info.name.clone()) {
        return Ok(Vec::new());
    }

    // Dependencies/build deps: official repos first, else AUR.
    let mut wanted: Vec<String> = info.depends.iter().chain(info.makedepends.iter()).cloned().collect();
    wanted.sort();
    wanted.dedup();
    if !wanted.is_empty() {
        let unsatisfied = pacman::unsatisfied(&wanted)?;
        if !unsatisfied.is_empty() {
            let repo = pacman::repo_names()?;
            let mut official = Vec::new();
            for d in &unsatisfied {
                let base = dep_base(d);
                if repo.contains(base) {
                    official.push(base.to_string());
                } else if !base.is_empty() && !base.contains(".so") {
                    eprintln!("pakt: resolving AUR dependency '{base}' of local package '{}'", info.name);
                    aur::build_install(base, root, visited)?;
                } else {
                    return Err(format!("cannot satisfy dependency '{d}' of local package '{}'", info.name));
                }
            }
            official.sort();
            official.dedup();
            if !official.is_empty() {
                pacman::install(&official)?;
            }
        }
    }

    let out_dir = root.join("build").join(format!("{}-local-out", info.name));
    if out_dir.exists() {
        let _ = fs::remove_dir_all(&out_dir);
    }
    sandbox_build(dir, &out_dir, &info.name)?;

    let mut built = Vec::new();
    for entry in fs::read_dir(&out_dir).map_err(|e| format!("cannot list {}: {e}", out_dir.display()))? {
        let p = entry.map_err(|e| e.to_string())?.path();
        if pacman::is_pkg_archive(&p) {
            built.push(p);
        }
    }
    if built.is_empty() {
        return Err(format!("local build of '{}' produced no package archive", info.name));
    }
    built.sort();
    pacman::install_files(&built)?;
    Ok(built)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_tilde() {
        std::env::set_var("HOME", "/home/test");
        assert_eq!(expand_path("~/Projects/x"), PathBuf::from("/home/test/Projects/x"));
        assert_eq!(expand_path("/abs/path"), PathBuf::from("/abs/path"));
    }
}
