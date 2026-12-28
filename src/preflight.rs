//! Preflight checks: tools, config conflicts, AUR existence, disk space.

use crate::apply::{self, Plan};
use crate::config::{self, Config};
use crate::util::{self, Needs, Res};
use crate::{aur, local};
use std::collections::BTreeMap;
use std::path::Path;

/// Warn/abort threshold for free space on the filesystem holding pakt's root.
pub const MIN_FREE_BYTES: u64 = 128 * 1024 * 1024;

pub fn needs_for_plan(cfg: &Config, plan: &Plan, privilege: bool) -> Needs {
    let mut n = Needs { privilege, ..Default::default() };
    n.aur_build = !plan.missing_aur.is_empty();
    n.local_build = !plan.missing_local.is_empty();
    n.systemctl = !cfg.services.is_empty();
    n.curl = n.aur_build || !plan.pinned.is_empty();
    n
}

pub fn check_tools(needs: &Needs) -> Res<()> {
    let missing = util::missing_tools(needs);
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!(
        "preflight: missing required tool(s): {} (install them or set PAKT_SUDO)",
        missing.join(", ")
    ))
}

/// Duplicate/conflicting declarations across active groups (`foo`, `foo=1.2`, `aur:foo`).
pub fn check_conflicts(cfg: &Config) -> Res<()> {
    let mut seen: BTreeMap<String, (String, String)> = BTreeMap::new();
    let mut conflicts: Vec<String> = Vec::new();
    for u in cfg.use_names() {
        let Some((_, pkgs)) = cfg.groups.iter().find(|(g, _)| g == u) else { continue };
        for tok in pkgs {
            let key = if config::local_path(tok).is_some() {
                format!("local:{}", local::quick_name(config::local_path(tok).unwrap_or("")).unwrap_or_default())
            } else {
                config::pkg_name(tok).to_string()
            };
            if let Some((prev, g)) = seen.get(&key) {
                if prev != tok {
                    conflicts.push(format!("{key}: '{prev}' in '{g}' vs '{tok}' in '{u}'"));
                }
            } else {
                seen.insert(key, (tok.clone(), u.to_string()));
            }
        }
    }
    if conflicts.is_empty() {
        Ok(())
    } else {
        Err(format!("preflight: conflicting declarations: {}", conflicts.join("; ")))
    }
}

/// Verify that every AUR package name exists before mutating anything.
pub fn check_aur_exists(names: &[String]) -> Res<()> {
    if names.is_empty() {
        return Ok(());
    }
    let (found, err) = aur::rpc_versions(names);
    if let Some(e) = err {
        return Err(format!("preflight: AUR lookup failed: {e}"));
    }
    let missing: Vec<String> = names.iter().filter(|n| !found.contains_key(*n)).cloned().collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "preflight: package(s) not found in official repos or AUR: {}",
            missing.join(", ")
        ))
    }
}

pub fn check_plan(cfg: &Config, plan: &Plan, online: bool) -> Res<()> {
    check_conflicts(cfg)?;
    if online {
        let names: Vec<String> = plan.missing_aur.iter().map(|(n, _)| n.clone()).collect();
        check_aur_exists(&names)?;
    }
    Ok(())
}

/// Returns (free bytes, pakt footprint bytes).
pub fn disk_report(root: &Path) -> (Option<u64>, u64) {
    (util::disk_free_bytes(root), apply::dir_size(root))
}

pub fn check_disk(root: &Path) -> Res<()> {
    if let Some(free) = util::disk_free_bytes(root) {
        if free < MIN_FREE_BYTES {
            return Err(format!(
                "preflight: low disk space on {}: {} free (need at least {})",
                root.display(),
                apply::human(free),
                apply::human(MIN_FREE_BYTES)
            ));
        }
    }
    Ok(())
}

/// Run preflight before a mutating apply/update. `online` checks AUR existence.
pub fn run_for_plan(root: &Path, cfg: &Config, plan: &Plan, privilege: bool, online: bool) -> Res<()> {
    let needs = needs_for_plan(cfg, plan, privilege);
    check_tools(&needs)?;
    check_plan(cfg, plan, online)?;
    check_disk(root)?;
    Ok(())
}

/// `pakt preflight` / `pakt doctor`: report everything and exit non-zero on errors.
pub fn cmd(root: &Path) -> Res<()> {
    let cfg = apply::load_config(root)?;
    let plan = apply::make_plan(&cfg, false)?;
    let privilege = !plan.missing_repo.is_empty()
        || !plan.missing_aur.is_empty()
        || !plan.missing_local.is_empty()
        || !plan.pinned.is_empty();
    let needs = needs_for_plan(&cfg, &plan, privilege);
    let mut errors: Vec<String> = Vec::new();

    let missing = util::missing_tools(&needs);
    if missing.is_empty() {
        println!("ok: required tools present");
    } else {
        println!("fail: missing tools: {}", missing.join(", "));
        errors.push(format!("missing tools: {}", missing.join(", ")));
    }

    match check_conflicts(&cfg) {
        Ok(()) => println!("ok: no conflicting declarations"),
        Err(e) => {
            println!("fail: {e}");
            errors.push(e);
        }
    }

    let aur_names: Vec<String> = plan.missing_aur.iter().map(|(n, _)| n.clone()).collect();
    match check_aur_exists(&aur_names) {
        Ok(()) => println!("ok: declared AUR packages found ({} checked)", aur_names.len()),
        Err(e) => {
            println!("fail: {e}");
            errors.push(e);
        }
    }

    let (free, footprint) = disk_report(root);
    match free {
        Some(f) => println!("disk: {} free, pakt footprint {}", apply::human(f), apply::human(footprint)),
        None => println!("disk: free space unavailable, pakt footprint {}", apply::human(footprint)),
    }
    if let Err(e) = check_disk(root) {
        println!("fail: {e}");
        errors.push(e);
    }

    let shell_changes = crate::shell::plan(&cfg)?;
    if shell_changes.dirty {
        println!("shell: updates needed ({})", shell_changes.summary());
    } else {
        println!("shell: up to date");
    }
    let svc_changes = crate::systemd::plan(&cfg)?;
    if svc_changes.dirty {
        println!("services: updates needed ({})", svc_changes.summary());
    } else {
        println!("services: up to date");
    }

    println!(
        "plan: {} repo missing, {} AUR missing, {} local missing, {} pinned, {} undeclared",
        plan.missing_repo.len(),
        plan.missing_aur.len(),
        plan.missing_local.len(),
        plan.pinned.len(),
        plan.extra.len()
    );

    if errors.is_empty() {
        println!("preflight: ok");
        Ok(())
    } else {
        Err(format!("preflight failed ({} issue(s))", errors.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_conflicting_declarations() {
        let ok = Config::parse("use { base extra }\ngroup base { foo }\ngroup extra { foo }\n").unwrap();
        assert!(check_conflicts(&ok).is_ok());
        let bad = Config::parse("use { base extra }\ngroup base { foo=1.0-1 }\ngroup extra { foo }\n").unwrap();
        assert!(check_conflicts(&bad).is_err());
        let bad2 = Config::parse("use { base extra }\ngroup base { aur:foo }\ngroup extra { foo }\n").unwrap();
        assert!(check_conflicts(&bad2).is_err());
    }
}
