//! Thin read/write layer over pacman (the authoritative Arch package manager).

use crate::util::{out, privileged, run, run_quiet, Res};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

fn pacman() -> Command {
    Command::new("pacman")
}

/// Installed packages: name -> version (`pacman -Q`). Empty if pacman has nothing installed.
pub fn installed() -> Res<BTreeMap<String, String>> {
    let o = out(pacman().arg("-Q"))?;
    Ok(o.lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(n, v)| (n.to_string(), v.trim().to_string()))
        .collect())
}

/// Explicitly installed packages (`pacman -Qqe`).
pub fn explicit() -> Res<BTreeSet<String>> {
    Ok(out(pacman().arg("-Qqe"))?.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
}

/// Names available in the enabled sync repos (`pacman -Slq`).
pub fn repo_names() -> Res<BTreeSet<String>> {
    Ok(out(pacman().arg("-Slq"))?.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
}

/// System upgrade (`pacman -Syu`), ignoring pinned packages, optionally adding packages.
pub fn upgrade(ignore: &[String], install: &[String]) -> Res<()> {
    let mut c = privileged("pacman", true);
    c.args(["-Syu", "--noconfirm"]);
    if !ignore.is_empty() {
        c.arg("--ignore");
        c.arg(ignore.join(","));
    }
    if !install.is_empty() {
        c.arg("--needed").arg("--");
        c.args(install);
    }
    run(&mut c)
}

/// Available updates (`pacman -Qu`), options already synced.
pub fn upgradable() -> Res<Vec<String>> {
    let o = Command::new("pacman")
        .env("LC_ALL", "C")
        .arg("-Qu")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("cannot run pacman: {e}"))?;
    Ok(String::from_utf8_lossy(&o.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect())
}

/// Interactive search (`pacman -Ss <terms...>`). Returns raw text, empty when no matches.
pub fn search(terms: &[String]) -> Res<String> {
    let o = Command::new("pacman")
        .env("LC_ALL", "C")
        .arg("-Ss")
        .arg("--")
        .args(terms)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("cannot run pacman: {e}"))?;
    let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
    if o.status.success() {
        let err = String::from_utf8_lossy(&o.stderr);
        if !err.trim().is_empty() {
            eprint!("{err}");
        }
        return Ok(stdout);
    }
    let err = String::from_utf8_lossy(&o.stderr);
    if stdout.is_empty()
        && (err.contains("no packages") || err.contains("no targets") || err.trim().is_empty())
    {
        return Ok(String::new());
    }
    Err(format!("pacman -Ss failed ({}): {}", o.status, err.trim()))
}

/// Install packages from repos (missing ones only).
pub fn install(pkgs: &[String]) -> Res<()> {
    if pkgs.is_empty() {
        return Ok(());
    }
    let c = privileged("pacman", true);
    let mut c = c;
    run_quiet(c.args(["-S", "--needed", "--noconfirm", "--"]).args(pkgs))
}

/// Remove packages with their unneeded dependencies and pacsave files.
pub fn remove(pkgs: &[String]) -> Res<()> {
    if pkgs.is_empty() {
        return Ok(());
    }
    let mut c = privileged("pacman", true);
    run_quiet(c.args(["-Rns", "--noconfirm", "--"]).args(pkgs))
}

/// Remove packages but keep everything else (`-R`, or `-Rdd` when downgrades follow).
pub fn remove_plain(pkgs: &[String], skip_depcheck: bool) -> Res<()> {
    if pkgs.is_empty() {
        return Ok(());
    }
    let mut c = privileged("pacman", true);
    let flag = if skip_depcheck { "-Rdd" } else { "-R" };
    run_quiet(c.arg(flag).arg("--noconfirm").arg("--").args(pkgs))
}

/// Install local package files (`pacman -U`).
pub fn install_files(paths: &[PathBuf]) -> Res<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut c = privileged("pacman", true);
    run_quiet(c.args(["-U", "--noconfirm", "--"]).args(paths))
}

/// Mark packages as dependencies.
pub fn asdeps(pkgs: &[String]) -> Res<()> {
    if pkgs.is_empty() {
        return Ok(());
    }
    let mut c = privileged("pacman", true);
    run_quiet(c.args(["-D", "--asdeps", "--"]).args(pkgs))
}

/// Return the subset of `deps` that is not satisfied by the installed system
/// (`pacman -T`). Handles soname/virtual provides, unlike a plain name lookup.
pub fn unsatisfied(deps: &[String]) -> Res<Vec<String>> {
    if deps.is_empty() {
        return Ok(Vec::new());
    }
    let o = pacman()
        .arg("-T")
        .arg("--")
        .args(deps)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|e| format!("cannot run pacman: {e}"))?;
    // pacman -T exits with 127 when something is unsatisfied; that is not an error here.
    Ok(String::from_utf8_lossy(&o.stdout).lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
}

/// Package name contained in a package archive file (`pacman -Qp --print-format %n`).
pub fn pkg_name_of_file(path: &Path) -> Res<String> {
    Ok(out(pacman().args(["-Qp", "--print-format", "%n", "--"]).arg(path))?.trim().to_string())
}

/// Files owned by an installed package (`pacman -Ql`), without the package prefix.
pub fn files_of(name: &str) -> Res<Vec<PathBuf>> {
    let o = out(pacman().args(["-Ql", name]))?;
    Ok(o.lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(_, p)| PathBuf::from(p.trim()))
        .collect())
}

/// Default pacman package cache directory (respects `CacheDir`? keep simple: default).
pub fn cache_dir() -> PathBuf {
    if let Ok(c) = std::env::var("PAKT_PACMAN_CACHE") {
        if !c.is_empty() {
            return PathBuf::from(c);
        }
    }
    PathBuf::from("/var/cache/pacman/pkg")
}

/// Is `path` a real package archive (not a signature / partial download)?
pub fn is_pkg_archive(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else { return false };
    name.ends_with(".pkg.tar.zst")
        || name.ends_with(".pkg.tar.xz")
        || name.ends_with(".pkg.tar.gz")
        || name.ends_with(".pkg.tar.bz2")
        || name.ends_with(".pkg.tar.lz4")
        || name.ends_with(".pkg.tar.lzo")
        || name.ends_with(".pkg.tar.Z")
}

/// Does the cache file name belong to `name` at version `ver` (any arch)?
pub fn archive_matches(path: &Path, name: &str, ver: &str) -> bool {
    let Some(file) = path.file_name().and_then(|n| n.to_str()) else { return false };
    if !is_pkg_archive(path) {
        return false;
    }
    let Some(stem) = file.split_once(".pkg.tar").map(|(s, _)| s) else { return false };
    match stem.rsplit_once('-') {
        Some((id, arch)) => {
            // id = "<name>-<pkgver>-<pkgrel>", arch = "x86_64" | "any"
            let _ = arch;
            id == format!("{name}-{ver}")
        }
        None => false,
    }
}

/// Orphaned dependency packages (`pacman -Qdtq`). Empty when none (exit status 1).
pub fn orphans() -> Res<Vec<String>> {
    let o = Command::new("pacman")
        .arg("-Qdtq")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("cannot run pacman: {e}"))?;
    Ok(String::from_utf8_lossy(&o.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_matching() {
        let p = Path::new("/var/cache/pacman/pkg/base-3-4-any.pkg.tar.zst");
        assert!(archive_matches(p, "base", "3-4"));
        assert!(!archive_matches(p, "base", "3-5"));
        let sig = Path::new("/var/cache/pacman/pkg/base-3-4-any.pkg.tar.zst.sig");
        assert!(!archive_matches(sig, "base", "3-4"));
        let x = Path::new("/var/cache/pacman/pkg/linux-firmware-20261201.abc-1-any.pkg.tar.zst");
        assert!(archive_matches(x, "linux-firmware", "20261201.abc-1"));
    }
}
