//! Version lookup: local caches + Arch Linux Archive, plus version comparison.

use crate::pacman;
use crate::util::{out, Res};
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Extract `<version>` from a package archive belonging to `name`.
pub fn version_of_archive(path: &Path, name: &str) -> Option<String> {
    let file = path.file_name()?.to_str()?;
    let stem = file.split_once(".pkg.tar")?.0;
    let (id, _arch) = stem.rsplit_once('-')?;
    let rest = id.strip_prefix(name)?.strip_prefix('-')?;
    if rest.is_empty() {
        None
    } else {
        Some(rest.to_string())
    }
}

/// Versions available in pakt's own cache and in pacman's cache for `name`.
pub fn cached_versions(root: &Path, name: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for dir in [root.join("packages").join(name), pacman::cache_dir()] {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if pacman::is_pkg_archive(&p) {
                if let Some(v) = version_of_archive(&p, name) {
                    set.insert(v);
                }
            }
        }
    }
    set
}

/// Find a package archive for `name` at exactly `ver` in pakt's store, then pacman's cache.
pub fn find_local_archive(root: &Path, name: &str, ver: &str) -> Option<PathBuf> {
    for dir in [root.join("packages").join(name), pacman::cache_dir()] {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        let mut hits: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| pacman::is_pkg_archive(p) && version_of_archive(p, name).as_deref() == Some(ver))
            .collect();
        hits.sort();
        if let Some(p) = hits.pop() {
            return Some(p);
        }
    }
    None
}

/// Compare two Arch versions using pacman's `vercmp` binary. Falls back to lexical.
pub fn version_cmp(a: &str, b: &str) -> Ordering {
    match out(Command::new("vercmp").arg(a).arg(b)) {
        Ok(s) => match s.trim() {
            "-1" => Ordering::Less,
            "0" => Ordering::Equal,
            "1" => Ordering::Greater,
            _ => a.cmp(b),
        },
        Err(_) => a.cmp(b),
    }
}

/// Versions present in the Arch Linux Archive for an official repo package.
pub fn ala_versions(name: &str) -> Res<Vec<String>> {
    let first = name.chars().next().map(|c| c.to_ascii_lowercase()).unwrap_or('_');
    let url = format!("https://archive.archlinux.org/packages/{first}/{name}/");
    let html = out(Command::new("curl").args(["-fsSL", "--max-time", "30", "--", &url]))?;
    let mut set = BTreeSet::new();
    for piece in html.split('"') {
        if !piece.ends_with(".pkg.tar.zst") {
            continue;
        }
        let fname = piece.rsplit('/').next().unwrap_or(piece);
        let p = Path::new(fname);
        if pacman::is_pkg_archive(p) {
            if let Some(v) = version_of_archive(p, name) {
                set.insert(v);
            }
        }
    }
    let mut v: Vec<String> = set.into_iter().collect();
    v.sort_by(|a, b| version_cmp(a, b));
    Ok(v)
}

/// Fetch a specific official-package version: local caches first, then ALA.
/// Downloaded files land in `<root>/cache/`.
pub fn fetch_archive(root: &Path, name: &str, ver: &str) -> Res<PathBuf> {
    if let Some(p) = find_local_archive(root, name, ver) {
        return Ok(p);
    }
    let dir = root.join("cache");
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let first = name.chars().next().map(|c| c.to_ascii_lowercase()).unwrap_or('_');
    for arch in ["x86_64", "any"] {
        let file = format!("{name}-{ver}-{arch}.pkg.tar.zst");
        let url = format!("https://archive.archlinux.org/packages/{first}/{name}/{file}");
        let dest = dir.join(&file);
        let ok = Command::new("curl")
            .args(["-fsSL", "--max-time", "300", "-o"])
            .arg(&dest)
            .arg("--")
            .arg(&url)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok && dest.metadata().map(|m| m.len() > 0).unwrap_or(false) {
            return Ok(dest);
        }
        let _ = fs::remove_file(&dest);
    }
    Err(format!(
        "no archive for {name}={ver}: not in pakt cache, pacman cache, or archive.archlinux.org (AUR pins must be cached/built locally)"
    ))
}

/// Print available versions of `name` (installed, cached, archive).
pub fn list(root: &Path, name: &str, all: bool) -> Res<()> {
    let installed = pacman::installed().ok().and_then(|m| m.get(name).cloned());
    let cached = cached_versions(root, name);
    let mut ala: Vec<String> = Vec::new();
    let mut ala_err = None;
    match ala_versions(name) {
        Ok(v) => ala = v,
        Err(e) => ala_err = Some(e),
    }
    let mut all_versions: BTreeSet<String> = BTreeSet::new();
    all_versions.extend(cached.iter().cloned());
    all_versions.extend(ala.iter().cloned());
    if let Some(v) = &installed {
        all_versions.insert(v.clone());
    }
    if all_versions.is_empty() {
        if let Some(e) = ala_err {
            return Err(format!("no versions found for '{name}' ({e})"));
        }
        return Err(format!("no versions found for '{name}' (not installed and not in archive)"));
    }
    let mut v: Vec<String> = all_versions.into_iter().collect();
    v.sort_by(|a, b| version_cmp(b, a)); // newest first
    let total = v.len();
    let limit = if all { total } else { 20 };
    println!("{name}:");
    for (i, ver) in v.iter().enumerate() {
        if i >= limit {
            println!("  ... {total} total (use --all to list everything)");
            break;
        }
        let mut tags = Vec::new();
        if installed.as_deref() == Some(ver.as_str()) {
            tags.push("installed");
        }
        if cached.contains(ver) {
            tags.push("cached");
        }
        if ala.iter().any(|a| a == ver) && tags.is_empty() {
            tags.push("archive");
        }
        let tag = if tags.is_empty() { String::new() } else { format!("  [{}]", tags.join(", ")) };
        println!("  {ver}{tag}");
    }
    if let Some(e) = ala_err {
        eprintln!("pakt: warning: archive.archlinux.org unavailable ({e})");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_versions() {
        let p = Path::new("jq-1.8.1-2-x86_64.pkg.tar.zst");
        assert_eq!(version_of_archive(p, "jq").as_deref(), Some("1.8.1-2"));
        assert_eq!(version_of_archive(p, "jqq"), None);
        let p = Path::new("linux-firmware-20261201.abc-1-any.pkg.tar.zst");
        assert_eq!(version_of_archive(p, "linux-firmware").as_deref(), Some("20261201.abc-1"));
    }

    #[test]
    fn vercmp_order() {
        assert_eq!(version_cmp("1.2", "1.10"), Ordering::Less);
        assert_eq!(version_cmp("1.10", "1.2"), Ordering::Greater);
        assert_eq!(version_cmp("1.0-1", "1.0-1"), Ordering::Equal);
    }
}
