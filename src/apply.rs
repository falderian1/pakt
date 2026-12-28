//! Plan / apply / status / rollback logic.

use crate::config::{self, Config};
use crate::pacman;
use crate::state::State;
use crate::util::{confirm, out, Res};
use crate::{aur, local, util, versions};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Plan {
    /// Missing packages available in the official repos.
    pub missing_repo: Vec<String>,
    /// Missing packages that need an AUR build: (name, forced).
    pub missing_aur: Vec<(String, bool)>,
    /// Local PKGBUILD packages to build/install: (name, dir, source version).
    pub missing_local: Vec<(String, PathBuf, String)>,
    /// Pinned packages whose installed version differs: (name, pinned version).
    pub pinned: Vec<(String, String)>,
    /// Explicitly installed packages that are not declared.
    pub extra: Vec<String>,
}

pub fn load_config(root: &Path) -> Res<Config> {
    let path = util::config_path(root);
    let text = fs::read_to_string(&path).map_err(|_| {
        format!("cannot read {} — create it with your groups and a 'use {{ ... }}' line", path.display())
    })?;
    match Config::parse(&text) {
        Ok(c) => {
            for w in &c.warnings {
                eprintln!("pakt: warning: {w}");
            }
            Ok(c)
        }
        Err(errs) => {
            for e in &errs {
                eprintln!("{}:{}", path.display(), e);
            }
            Err(format!("config has {} error(s)", errs.len()))
        }
    }
}

pub fn make_plan(cfg: &Config, rebuild_local: bool) -> Res<Plan> {
    make_plan_impl(cfg, rebuild_local)
}

pub fn make_plan_impl(cfg: &Config, rebuild_local: bool) -> Res<Plan> {
    let active = cfg.active()?;
    let installed = pacman::installed()?;
    let explicit = pacman::explicit()?;
    let repo = pacman::repo_names()?;

    let mut declared = BTreeSet::new();
    let mut missing_repo = Vec::new();
    let mut missing_aur = Vec::new();
    let mut missing_local = Vec::new();
    let mut pinned = Vec::new();
    for tok in &active {
        let name_owned;
        let sp;
        if let Some(lp) = config::local_path(tok) {
            let dir = local::expand_path(lp);
            let info = local::read_pkgbuild(&dir).map_err(|e| {
                format!("{e} (declared as '{tok}')")
            })?;
            name_owned = info.name.clone();
            let name = name_owned.as_str();
            if !declared.insert(name.to_string()) {
                continue;
            }
            if rebuild_local || installed.get(name).map(String::as_str) != Some(info.version.as_str()) {
                missing_local.push((name.to_string(), dir, info.version.clone()));
            }
            continue;
        }
        sp = config::spec(tok);
        let name = sp.name;
        if !declared.insert(name.to_string()) {
            continue;
        }
        if let Some(ver) = sp.version {
            if installed.get(name).map(String::as_str) != Some(ver) {
                pinned.push((name.to_string(), ver.to_string()));
            }
            continue;
        }
        if installed.contains_key(name) {
            continue;
        }
        if !sp.forced_aur && repo.contains(name) {
            missing_repo.push(name.to_string());
        } else {
            missing_aur.push((name.to_string(), sp.forced_aur));
        }
    }
    missing_local.sort();
    pinned.sort();
    let extra: Vec<String> = explicit.into_iter().filter(|p| !declared.contains(p)).collect();
    let _ = declared;
    Ok(Plan { missing_repo, missing_aur, missing_local, pinned, extra })
}

fn print_installs(plan: &Plan) {
    for p in &plan.missing_repo {
        println!("install   {p}");
    }
    for (p, _) in &plan.missing_aur {
        println!("build+in  {p}  (AUR)");
    }
    for (p, dir, ver) in &plan.missing_local {
        println!("build+in  {p} {ver}  (local: {})", dir.display());
    }
    for (p, v) in &plan.pinned {
        println!("pin       {p} {v}");
    }
}

fn print_removals(plan: &Plan) {
    for p in &plan.extra {
        println!("remove    {p}");
    }
}

fn print_extra_hint(plan: &Plan) {
    if !plan.extra.is_empty() {
        println!(
            "note: {} explicitly installed package(s) are not declared (see: pakt prune -n)",
            plan.extra.len()
        );
    }
}

pub fn status(root: &Path) -> Res<()> {
    let cfg = load_config(root)?;
    let plan = make_plan(&cfg, false)?;
    let clean = plan.missing_repo.is_empty()
        && plan.missing_aur.is_empty()
        && plan.missing_local.is_empty()
        && plan.pinned.is_empty()
        && plan.extra.is_empty();
    print_installs(&plan);
    print_extra_hint(&plan);
    if clean {
        println!("in sync.");
    }
    Ok(())
}

fn ensure_dirs(root: &Path) -> Res<()> {
    for d in ["packages", "recipes", "build", "logs", "cache"] {
        let p = root.join(d);
        fs::create_dir_all(&p).map_err(|e| format!("cannot create {}: {e}", p.display()))?;
    }
    Ok(())
}

/// Copy a package archive into `~/.pakt/packages/<name>/`.
fn store_artifact(root: &Path, name: &str, archive: &Path) -> Res<PathBuf> {
    let dir = root.join("packages").join(name);
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let dest = dir.join(archive.file_name().ok_or("bad archive name")?);
    if !dest.exists() {
        fs::copy(archive, &dest).map_err(|e| format!("cannot copy {} to {}: {e}", archive.display(), dest.display()))?;
    }
    Ok(dest)
}

fn find_cached_archive(dirs: &[PathBuf], name: &str, ver: &str) -> Option<PathBuf> {
    for d in dirs {
        let Ok(rd) = fs::read_dir(d) else { continue };
        let mut hits: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| pacman::archive_matches(p, name, ver)).collect();
        hits.sort();
        if let Some(p) = hits.pop() {
            return Some(p);
        }
    }
    None
}

/// Write `packages/<name>/files` and a zero-byte symlink view `root/` of installed files.
fn record_files(root: &Path, name: &str) -> Res<()> {
    let files = pacman::files_of(name)?;
    let dir = root.join("packages").join(name);
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let mut manifest = String::new();
    let view = dir.join("root");
    let _ = fs::remove_dir_all(&view);
    for f in &files {
        manifest.push_str(&format!("{}\n", f.display()));
        if f.is_dir() {
            continue;
        }
        let Some(rel) = f.strip_prefix("/").ok() else { continue };
        let dest = view.join(rel);
        if let Some(parent) = dest.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = symlink(f, &dest);
    }
    fs::write(dir.join("files"), manifest).map_err(|e| format!("cannot write files manifest: {e}"))
}

/// After a successful apply, cache artifacts + file manifests for changed packages.
fn record_after(root: &Path, before: &State, after: &State, aur_built: &[PathBuf]) {
    let cache = pacman::cache_dir();
    for p in after.packages.values() {
        let changed = before.packages.get(&p.name).map(|b| b.version != p.version).unwrap_or(true);
        if !changed {
            continue;
        }
        // AUR artifacts first
        let mut stored = false;
        for a in aur_built {
            if let Ok(n) = pacman::pkg_name_of_file(a) {
                if n == p.name {
                    if store_artifact(root, &p.name, a).is_ok() {
                        stored = true;
                    }
                }
            }
        }
        if !stored {
            if let Some(a) = find_cached_archive(&[cache.clone()], &p.name, &p.version) {
                let _ = store_artifact(root, &p.name, &a);
            }
        }
        let _ = record_files(root, &p.name);
    }
}

/// Install missing declared packages. Undeclared explicit packages are only
/// removed when `prune` is true — never by accident from a short config.
pub fn apply(root: &Path, dry_run: bool, yes: bool, prune: bool) -> Res<()> {
    apply_opts(root, dry_run, yes, prune, false)
}

pub fn apply_opts(root: &Path, dry_run: bool, yes: bool, prune: bool, rebuild_local: bool) -> Res<()> {
    let cfg = load_config(root)?;
    let plan = make_plan(&cfg, rebuild_local)?;
    let installs = !plan.missing_repo.is_empty()
        || !plan.missing_aur.is_empty()
        || !plan.missing_local.is_empty()
        || !plan.pinned.is_empty();
    let removes = prune && !plan.extra.is_empty();
    if !installs && !removes {
        if !prune {
            print_extra_hint(&plan);
        }
        println!("in sync — nothing to do.");
        return Ok(());
    }
    print_installs(&plan);
    if prune {
        print_removals(&plan);
    } else {
        print_extra_hint(&plan);
    }
    if dry_run {
        return Ok(());
    }
    if !confirm("Apply?", yes) {
        println!("aborted.");
        return Ok(());
    }
    ensure_dirs(root)?;

    let before = State::capture()?;
    before.save(&root.join("state.prev"))?;

    if !plan.missing_repo.is_empty() {
        pacman::install(&plan.missing_repo)?;
    }
    let mut built_archives: Vec<PathBuf> = Vec::new();
    let mut visited = BTreeSet::new();
    if !plan.missing_aur.is_empty() {
        for (name, _) in &plan.missing_aur {
            let built = aur::build_install(name, root, &mut visited)?;
            built_archives.extend(built);
        }
    }
    if !plan.missing_local.is_empty() {
        for (_name, dir, _ver) in &plan.missing_local {
            let built = local::build_install(dir, root, &mut visited)?;
            built_archives.extend(built);
        }
    }
    if !plan.pinned.is_empty() {
        // Fetch pinned archives (cache first, then Arch Linux Archive) and install them.
        let mut files: Vec<PathBuf> = Vec::new();
        for (name, ver) in &plan.pinned {
            let a = versions::fetch_archive(root, name, ver)?;
            let stored = store_artifact(root, name, &a).unwrap_or(a);
            files.push(stored);
        }
        pacman::install_files(&files).map_err(|e| {
            format!("{e}\nhint: a pinned version may need its older dependencies pinned too (name=version in pakt.conf)")
        })?;
    }
    if removes {
        pacman::remove(&plan.extra)?;
    }

    let after = State::capture()?;
    after.save(&root.join("state"))?;
    record_after(root, &before, &after, &built_archives);
    println!("applied.");
    Ok(())
}

/// Remove explicitly installed packages that are not declared in the config.
pub fn prune(root: &Path, dry_run: bool, yes: bool) -> Res<()> {
    let cfg = load_config(root)?;
    let plan = make_plan(&cfg, false)?;
    if plan.extra.is_empty() {
        println!("nothing to prune.");
        return Ok(());
    }
    print_removals(&plan);
    println!("{} package(s) would be removed.", plan.extra.len());
    if dry_run {
        return Ok(());
    }
    if !confirm("Remove these packages?", yes) {
        println!("aborted.");
        return Ok(());
    }
    ensure_dirs(root)?;
    State::capture()?.save(&root.join("state.prev"))?;
    pacman::remove(&plan.extra)?;
    State::capture()?.save(&root.join("state"))?;
    println!("pruned.");
    Ok(())
}

/// Undo the last apply using `state.prev`.
pub fn rollback(root: &Path, yes: bool) -> Res<()> {
    let prev_path = root.join("state.prev");
    if !prev_path.exists() {
        return Err("nothing to roll back (no state.prev)".into());
    }
    let prev = State::load(&prev_path)?;
    let now = State::capture()?;

    // Packages that appeared since the snapshot.
    let mut added: Vec<String> = now.packages.keys().filter(|n| !prev.packages.contains_key(*n)).cloned().collect();
    added.sort();

    // Packages whose version differs, or that disappeared.
    let mut changed: Vec<(String, String)> = Vec::new();
    for (name, p) in &prev.packages {
        match now.packages.get(name) {
            Some(cur) if cur.version == p.version => {}
            _ => changed.push((name.clone(), p.version.clone())),
        }
    }
    changed.sort();

    // Locate old archives: own store first, then pacman's cache.
    let mut restore: Vec<(String, String, PathBuf)> = Vec::new();
    let mut lost: Vec<String> = Vec::new();
    for (name, ver) in &changed {
        match versions::find_local_archive(root, name, ver) {
            Some(p) => restore.push((name.clone(), ver.clone(), p)),
            None => lost.push(format!("{name}-{ver}")),
        }
    }

    println!("rollback plan:");
    for n in &added {
        println!("  remove   {n}");
    }
    if lost.is_empty() {
        for (name, ver, _) in &restore {
            println!("  restore  {name} {ver}");
        }
    } else {
        println!("  warning: missing archives (no versions will be changed): {}", lost.join(", "));
        restore.clear();
    }
    if added.is_empty() && restore.is_empty() {
        return Err("nothing that can be rolled back".into());
    }
    if !confirm("Roll back?", yes) {
        println!("aborted.");
        return Ok(());
    }

    if !added.is_empty() {
        pacman::remove_plain(&added, !restore.is_empty())?;
    }
    if !restore.is_empty() {
        let paths: Vec<PathBuf> = restore.iter().map(|(_, _, p)| p.clone()).collect();
        pacman::install_files(&paths).map_err(|e| format!("{e}; repair with: sudo pacman -Syu"))?;
        let asdeps: Vec<String> = restore
            .iter()
            .filter(|(n, _, _)| prev.packages.get(n).map(|p| !p.explicit).unwrap_or(false))
            .map(|(n, _, _)| n.clone())
            .collect();
        pacman::asdeps(&asdeps)?;
    }

    fs::remove_file(&prev_path).map_err(|e| format!("cannot remove state.prev: {e}"))?;
    State::capture()?.save(&root.join("state"))?;
    println!("rolled back.");
    Ok(())
}

/// `pakt files <pkg>`: regenerate and print the file list of an installed package.
/// Resolve a package name against the installed set: exact match first, then
/// unique prefix / substring match (`mitos` -> `mitos-editor-bin`).
pub fn resolve_installed(name: &str) -> Res<String> {
    let installed = pacman::installed()?;
    if installed.contains_key(name) {
        return Ok(name.to_string());
    }
    let prefixes: Vec<&String> = installed.keys().filter(|k| k.starts_with(name)).collect();
    if prefixes.len() == 1 {
        return Ok(prefixes[0].clone());
    }
    let contains: Vec<&String> = installed.keys().filter(|k| k.contains(name)).collect();
    if contains.len() == 1 {
        return Ok(contains[0].clone());
    }
    let mut cands: Vec<&String> = if prefixes.len() > 1 { prefixes } else { contains };
    cands.sort();
    cands.truncate(8);
    if cands.is_empty() {
        Err(format!("package '{name}' is not installed"))
    } else {
        Err(format!(
            "package '{name}' is ambiguous; matches: {}",
            cands.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        ))
    }
}

/// Group a package path into a directory bucket, capped at 3 path components
/// (`/usr/lib/mitos/runtime/x` -> `/usr/lib/mitos`).
fn bucket_of(p: &Path) -> String {
    let Some(parent) = p.parent() else { return "/".into() };
    let parts: Vec<_> = parent
        .components()
        .filter(|c| matches!(c, std::path::Component::Normal(_)))
        .collect();
    if parts.is_empty() {
        return "/".into();
    }
    let take = parts.len().min(3);
    let mut s = String::new();
    for c in &parts[..take] {
        s.push('/');
        s.push_str(&c.as_os_str().to_string_lossy());
    }
    s
}

pub fn files(root: &Path, name: &str, all: bool, paths: bool) -> Res<()> {
    let real = resolve_installed(name)?;
    if real != name && !paths {
        eprintln!("pakt: '{name}' -> {real}");
    }
    ensure_dirs(root)?;
    record_files(root, &real)?;
    let dir = root.join("packages").join(&real);
    let manifest = fs::read_to_string(dir.join("files")).map_err(|e| e.to_string())?;

    if all || paths {
        if paths {
            for line in manifest.lines() {
                let p = line.trim_end();
                if !p.is_empty() && !p.ends_with('/') {
                    println!("{p}");
                }
            }
        } else {
            print!("{manifest}");
        }
        return Ok(());
    }

    // Default: summary of file counts + sizes per directory bucket.
    let mut buckets: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut total_files = 0u64;
    let mut total_size = 0u64;
    for line in manifest.lines() {
        let raw = line.trim_end();
        if raw.is_empty() || raw.ends_with('/') {
            continue;
        }
        let p = Path::new(raw);
        let size = fs::metadata(p)
            .or_else(|_| fs::symlink_metadata(p))
            .map(|m| m.len())
            .unwrap_or(0);
        total_files += 1;
        total_size += size;
        let e = buckets.entry(bucket_of(p)).or_insert((0, 0));
        e.0 += 1;
        e.1 += size;
    }

    let version = pacman::installed()
        .ok()
        .and_then(|m| m.get(&real).cloned())
        .unwrap_or_else(|| "?".into());
    let fword = if total_files == 1 { "file" } else { "files" };
    println!(
        "{real} {version} — {total_files} {fword}, {}",
        human(total_size)
    );

    let mut rows: Vec<(String, u64, u64)> = buckets
        .into_iter()
        .map(|(k, (n, sz))| (k, n, sz))
        .collect();
    rows.sort_by(|a, b| b.2.cmp(&a.2).then(b.1.cmp(&a.1)).then(a.0.cmp(&b.0)));
    let shown = rows.len().min(8);
    let width = rows[..shown].iter().map(|r| r.0.len()).max().unwrap_or(0);
    for (bucket, n, sz) in &rows[..shown] {
        let word = if *n == 1 { "file " } else { "files" };
        println!(
            "  {:<width$}  {:>5} {word}  {:>10}",
            bucket,
            n,
            human(*sz),
            width = width
        );
    }
    if rows.len() > shown {
        let rest = &rows[shown..];
        let rn: u64 = rest.iter().map(|r| r.1).sum();
        let rs: u64 = rest.iter().map(|r| r.2).sum();
        println!(
            "  ... {} more dir{}, {} files, {}",
            rest.len(),
            if rest.len() == 1 { "" } else { "s" },
            rn,
            human(rs)
        );
    }
    Ok(())
}

/// `pakt usage`: real installed sizes per package plus pakt's own footprint.
pub fn usage(root: &Path, top: usize) -> Res<()> {
    let o = out(Command::new("pacman").args(["-Qi"]))?;
    let mut sizes: Vec<(u64, String)> = Vec::new();
    let mut name = String::new();
    let mut size: u64 = 0;
    for line in o.lines().chain(std::iter::once("")) {
        if let Some(v) = line.strip_prefix("Name            : ") {
            name = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("Installed Size  : ") {
            size = parse_size(v.trim());
        } else if line.is_empty() && !name.is_empty() {
            sizes.push((size, std::mem::take(&mut name)));
            size = 0;
        }
    }
    sizes.sort_by(|a, b| b.0.cmp(&a.0));
    println!("largest installed packages:");
    for (s, n) in sizes.iter().take(top) {
        println!("  {:>10}  {n}", human(*s));
    }
    let own = dir_size(root);
    println!("pakt footprint ({}): {}", root.display(), human(own));
    Ok(())
}

pub(crate) fn parse_size(s: &str) -> u64 {
    let s = s.trim();
    let (num, unit) = match s.find(|c: char| c.is_alphabetic()) {
        Some(i) => (&s[..i], &s[i..]),
        None => (s, ""),
    };
    let n: f64 = num.trim().parse().unwrap_or(0.0);
    let mult = match unit.trim() {
        "B" => 1.0,
        "KiB" => 1024.0,
        "MiB" => 1024.0 * 1024.0,
        "GiB" => 1024.0 * 1024.0 * 1024.0,
        _ => 1.0,
    };
    (n * mult) as u64
}

pub(crate) fn human(mut n: u64) -> String {
    let units = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut i = 0;
    let mut f = n as f64;
    while f >= 1024.0 && i + 1 < units.len() {
        f /= 1024.0;
        i += 1;
        n = n / 1024;
    }
    let _ = n;
    if i == 0 {
        format!("{f:.0} {}", units[i])
    } else {
        format!("{f:.1} {}", units[i])
    }
}

fn dir_size(p: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(rd) = fs::read_dir(p) else { return 0 };
    for e in rd.flatten() {
        let path = e.path();
        if let Ok(md) = fs::symlink_metadata(&path) {
            if md.file_type().is_symlink() {
                continue;
            }
            if md.is_dir() {
                total += dir_size(&path);
            } else {
                total += md.len();
            }
        }
    }
    total
}
