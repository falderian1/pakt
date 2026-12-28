//! AUR support: fetch PKGBUILD, resolve runtime/build dependencies (official via
//! pacman, missing ones recursively from AUR), build inside a rootless bwrap
//! sandbox using the system's own `base-devel` + `makepkg`, install the result
//! with `pacman -U`.

use crate::json::{Json, Parser};
use crate::pacman;
use crate::util::{out, run, Res};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn url_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

/// Latest AUR versions for a list of package names (chunked RPC requests).
pub fn rpc_versions(names: &[String]) -> (BTreeMap<String, String>, Option<String>) {
    let mut map = BTreeMap::new();
    let mut err = None;
    for chunk in names.chunks(50) {
        let mut url = String::from("https://aur.archlinux.org/rpc/v5/info?");
        for (i, n) in chunk.iter().enumerate() {
            if i > 0 {
                url.push('&');
            }
            url.push_str("arg[]=");
            url.push_str(&url_encode(n));
        }
        match out(Command::new("curl").args(["-fsSL", "--max-time", "20", "--", &url])) {
            Ok(body) => {
                if let Some(root) = Parser::new(&body).value() {
                    if let Some(Json::Arr(results)) = root.get("results") {
                        for r in results {
                            if let (Some(n), Some(v)) = (
                                r.get("Name").and_then(Json::as_str),
                                r.get("Version").and_then(Json::as_str),
                            ) {
                                map.insert(n.to_string(), v.to_string());
                            }
                        }
                    }
                }
            }
            Err(e) => {
                if err.is_none() {
                    err = Some(e);
                }
            }
        }
    }
    (map, err)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SrcInfo {
    pub pkgbase: String,
    pub pkgnames: Vec<String>,
    pub pkgver: String,
    pub pkgrel: String,
    pub depends: Vec<String>,
    pub makedepends: Vec<String>,
}

/// Parse the fields we need from a `.SRCINFO`.
pub fn parse_srcinfo(text: &str) -> SrcInfo {
    let mut info = SrcInfo::default();
    for line in text.lines() {
        let line = line.trim();
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "pkgbase" => info.pkgbase = value.to_string(),
            "pkgname" => info.pkgnames.push(value.to_string()),
            "pkgver" => info.pkgver = value.to_string(),
            "pkgrel" => info.pkgrel = value.to_string(),
            "depends" => info.depends.push(value.to_string()),
            "makedepends" => info.makedepends.push(value.to_string()),
            _ => {}
        }
    }
    if info.pkgbase.is_empty() {
        if let Some(first) = info.pkgnames.first() {
            info.pkgbase = first.clone();
        }
    }
    info
}

/// `foo>=1.2` -> `foo` (also strips `=`, `<` constraints).
pub fn dep_base(dep: &str) -> &str {
    let end = dep.find(|c| matches!(c, '>' | '<' | '=')).unwrap_or(dep.len());
    dep[..end].trim()
}

fn is_aur_candidate(dep: &str) -> bool {
    let base = dep_base(dep);
    !base.is_empty() && !base.contains(".so") && !base.contains(' ')
}

fn fetch_srcinfo(name: &str, root: &Path) -> Res<SrcInfo> {
    let build_root = root.join("build");
    fs::create_dir_all(&build_root).map_err(|e| format!("cannot create {}: {e}", build_root.display()))?;
    let dir = build_root.join(name);
    if dir.exists() {
        fs::remove_dir_all(&dir).map_err(|e| format!("cannot clean {}: {e}", dir.display()))?;
    }
    let url = format!("https://aur.archlinux.org/{name}.git");
    run(Command::new("git").args(["clone", "--depth", "1", "--quiet", &url]).arg(&dir))?;
    let text = fs::read_to_string(dir.join(".SRCINFO"))
        .map_err(|e| format!("cannot read .SRCINFO for '{name}': {e}"))?;
    let info = parse_srcinfo(&text);
    if info.pkgnames.is_empty() && info.pkgbase.is_empty() {
        return Err(format!("'{name}' is not a package in the official repos or the AUR"));
    }
    Ok(info)
}

/// Build and install one AUR package (and any missing AUR dependencies).
/// Returns the built package archives (so the caller can cache them).
pub fn build_install(name: &str, root: &Path, visited: &mut BTreeSet<String>) -> Res<Vec<PathBuf>> {
    if !visited.insert(name.to_string()) {
        return Ok(Vec::new());
    }
    let info = fetch_srcinfo(name, root)?;

    // Resolve dependencies/build dependencies that are not already satisfied.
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
                } else if is_aur_candidate(d) {
                    eprintln!("pakt: resolving AUR dependency '{base}' of '{name}'");
                    build_install(base, root, visited)?;
                } else {
                    return Err(format!("cannot satisfy dependency '{d}' of AUR package '{name}'"));
                }
            }
            official.sort();
            official.dedup();
            if !official.is_empty() {
                pacman::install(&official)?;
            }
        }
    }

    // Build inside rootless bwrap: read-only system, writable build dir + tmp.
    let dir = root.join("build").join(info.pkgbase);
    let dir = dir.canonicalize().map_err(|e| format!("cannot resolve build dir: {e}"))?;
    let mut b = Command::new("bwrap");
    b.args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp", "--dir", "/tmp/pakt-home", "--bind"])
        .arg(&dir)
        .arg(&dir)
        .arg("--chdir")
        .arg(&dir)
        .args(["--setenv", "HOME", "/tmp/pakt-home", "--setenv", "PAKT_SANDBOX", "1"])
        .arg("makepkg")
        .args(["--nodeps", "--noconfirm", "--force", "--cleanbuild"]);
    run(&mut b).map_err(|e| format!("AUR build of '{name}' failed in sandbox: {e}"))?;

    let mut built = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|e| format!("cannot list build dir: {e}"))? {
        let p = entry.map_err(|e| e.to_string())?.path();
        if pacman::is_pkg_archive(&p) {
            built.push(p);
        }
    }
    if built.is_empty() {
        return Err(format!("AUR build of '{name}' produced no package archive"));
    }
    built.sort();
    pacman::install_files(&built)?;
    Ok(built)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srcinfo() {
        let t = "pkgbase = foo-git\n\tpkgdesc = x\n\tpkgver = 1.0\n\tdepends = glibc\n\tdepends = bar>=2\n\tmakedepends = git\n\tmakedepends = cargo\n\npkgname = foo-git\n";
        let i = parse_srcinfo(t);
        assert_eq!(i.pkgbase, "foo-git");
        assert_eq!(i.pkgnames, vec!["foo-git"]);
        assert_eq!(i.depends, vec!["glibc", "bar>=2"]);
        assert_eq!(i.makedepends, vec!["git", "cargo"]);
        assert_eq!(dep_base("bar>=2"), "bar");
        assert_eq!(dep_base("baz=1-2"), "baz");
        assert_eq!(dep_base("qux<3"), "qux");
    }

    #[test]
    fn candidate_filter() {
        assert!(is_aur_candidate("some-pkg>=1"));
        assert!(!is_aur_candidate("libfoo.so=1-64"));
        assert!(!is_aur_candidate(""));
    }
}
