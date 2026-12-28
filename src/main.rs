//! pakt — tiny declarative package-set manager for Arch Linux.
//! std-only, no daemon, single config file, pacman stays authoritative.

mod apply;
mod aur;
mod complete;
mod config;
mod info;
mod json;
mod local;
mod lsp;
mod pacman;
mod preflight;
mod search;
mod shell;
mod state;
mod systemd;
mod util;
mod versions;

use config::Config;
use std::env;
use std::fs;
use std::path::PathBuf;
use util::Res;

const HELP: &str = "\
pakt — declarative package sets for Arch (pacman stays authoritative)

usage: pakt [--root DIR] <command> [options]

  apply [-n|--dry-run] [-y|--yes] [--prune] [--rebuild-local]  install missing + build missing AUR/local
  update [-n|--dry-run] [-y|--yes]     pacman -Syu (pins held) + upgrade AUR/local + reconcile
  upgrade                             alias for update
  install [-g GROUP] [-y|--yes] <pkg>...   add to config and install now (default group: base)
  uninstall [-n|--dry-run] [-y|--yes] <pkg>...  remove from config and uninstall (pacman -Rns)
  prune [-n|--dry-run] [-y|--yes]     remove explicitly installed packages not in config
  status                              show what apply/update would do
  preflight | doctor                  check tools, conflicts, AUR names, disk, user config
  list [opts]                        declared packages: version, size, update, date, group
    --all -a        include undeclared explicit packages
    --repo|-R --aur|-A --local|-L   filter by source
    --updates|-u --missing --pinned  only matching rows
    --sort|-s KEY   name|src|size|installed|latest|updated|group|update
    --reverse|-r    flip sort direction (size/updated default: newest/largest first)
    --limit|-n N    show first N rows (--top)
    --filter|-f Q   substring match name/src/installed/latest/group/note
    --tsv           tab-separated, no header/summary (for scripts)
    --no-header --no-summary|-q    trim table output
    --json                         JSON array output (for scripts)
  clean [-n|--dry-run] [-y|--yes] [--all]  remove build dirs, download cache, stale archives
  orphans [-n|--dry-run] [--remove] [-y|--yes]   list or remove orphaned dependencies
  why <pkg>...                       show declaration, install reason, reverse + forward deps
  check                               validate pakt.conf without touching anything
  add [-g GROUP] <pkg>...             add packages to a group (default: base)
  remove <pkg>...                     remove packages from all groups
  use <group>...                      set the active groups in the 'use' line
  search [--aur|--repo] [--json] [--install] <term>...  search official repos + AUR
  versions [--all] <pkg>...           list versions: installed, cached, Arch Linux Archive
  pin <pkg>=<ver>...                  pin exact versions in pakt.conf (e.g. jq=1.8.1-2)
  unpin <pkg>...                      drop version pins (back to latest)
  downgrade [-y] <pkg>=<ver>...       pin version(s) and apply (uses cache, then ALA download)
  rollback [-y|--yes]                 undo the last apply (previous package set)
  files [--all|--paths] <pkg>...      summarize package files by directory (+ refresh symlink view)
  usage [N]                           top N largest installed packages (default 10) + pakt footprint
  export [--force|--stdout]           write pakt.conf from current explicit packages (preserves groups/pins/aur:/local:)
  init                                write a starter pakt.conf
  completions <bash|zsh|fish>         print shell completion script
  lsp                                 editor language server for pakt.conf (completions over stdio)
  version | help

Root defaults to ~/.pakt (override with --root or PAKT_ROOT).
Config: <root>/pakt.conf — use { ... }, group NAME { ... }, # comments, no quotes.
User-only extras: services { enable unit ... }, aliases { ll=ls -l }, bashrc { ... }.";

extern "C" {
    fn signal(signum: i32, handler: usize) -> usize;
}

fn main() {
    // Restore default SIGPIPE so `pakt ... | head` ends quietly instead of panicking.
    unsafe {
        signal(13, 0);
    }
    if let Err(e) = real_main() {
        eprintln!("pakt: {e}");
        std::process::exit(1);
    }
}

fn real_main() -> Res<()> {
    let mut args: Vec<String> = env::args().skip(1).collect();
    // optional leading --root DIR
    let mut root_override: Option<PathBuf> = None;
    while !args.is_empty() {
        match args[0].as_str() {
            "--root" if args.len() >= 2 => {
                root_override = Some(PathBuf::from(args.remove(1)));
                args.remove(0);
            }
            _ => break,
        }
    }
    let root = match root_override {
        Some(r) => r,
        None => util::root()?,
    };
    let cmd = args.first().cloned().unwrap_or_default();
    let rest = if args.is_empty() { &[][..] } else { &args[1..] };
    match cmd.as_str() {
        "" | "help" | "--help" | "-h" => {
            println!("{HELP}");
            Ok(())
        }
        "version" | "--version" | "-V" => {
            println!("pakt {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "init" => cmd_init(&root),
        "check" => cmd_check(&root),
        "status" => apply::status(&root),
        "apply" => cmd_apply(&root, rest),
        "update" | "upgrade" => cmd_update(&root, rest),
        "install" => cmd_install(&root, rest),
        "uninstall" => cmd_uninstall(&root, rest),
        "clean" => cmd_clean(&root, rest),
        "preflight" | "doctor" => preflight::cmd(&root),
        "prune" => cmd_prune(&root, rest),
        "list" => info::list(&root, rest),
        "why" => info::why(&root, rest),
        "orphans" => info::orphans(&root, rest),
        "export" => cmd_export(&root, rest),
        "add" => cmd_add(&root, rest),
        "remove" => cmd_remove(&root, rest),
        "use" => cmd_use(&root, rest),
        "search" => cmd_search(&root, rest),
        "versions" => cmd_versions(&root, rest),
        "pin" => cmd_pin(&root, rest),
        "unpin" => cmd_unpin(&root, rest),
        "downgrade" => cmd_downgrade(&root, rest),
        "rollback" => cmd_rollback(&root, rest),
        "files" => cmd_files(&root, rest),
        "usage" => cmd_usage(&root, rest),
        "completions" => cmd_completions(rest),
        "lsp" => lsp::serve(&root),
        "__complete" => complete::complete(&root, rest.first().map(String::as_str).unwrap_or("")),
        other => Err(format!("unknown command '{other}' (try: pakt help)")),
    }
}

fn cmd_init(root: &std::path::Path) -> Res<()> {
    let p = util::config_path(root);
    if p.exists() {
        return Err(format!("{} already exists", p.display()));
    }
    fs::create_dir_all(root).map_err(|e| format!("cannot create {}: {e}", root.display()))?;
    let sample = "\
# pakt.conf — active groups are chosen by the 'use' line.
# One or more package names per line, whitespace separated. No quotes.

use { base }

group base {
  base linux linux-firmware base-devel
  # add your packages here, e.g.:
  # helix git btop
}

# AUR packages are auto-detected; prefix with aur: to force an AUR build
# when the name also exists in the official repos.
# group extra {
#   aur:spotify-bin
# }

# Optional per-user extras:
# services { enable pipewire.socket }
# aliases { ll=ls -l }
# bashrc { export EDITOR=helix }
";
    util::write_atomic(&p, sample.as_bytes())?;
    println!("wrote {}", p.display());
    Ok(())
}

fn cmd_check(root: &std::path::Path) -> Res<()> {
    let cfg = apply::load_config(root)?;
    let active = cfg.active()?;
    println!(
        "ok: {} group(s), use {{ {} }}, {} active package(s)",
        cfg.groups.len(),
        cfg.use_names().join(" "),
        active.len()
    );
    Ok(())
}

fn cmd_apply(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let mut dry = false;
    let mut yes = false;
    let mut prune = false;
    let mut rebuild_local = false;
    for a in rest {
        match a.as_str() {
            "-n" | "--dry-run" => dry = true,
            "-y" | "--yes" => yes = true,
            "--prune" => prune = true,
            "--rebuild-local" => rebuild_local = true,
            other => return Err(format!("apply: unknown option '{other}'")),
        }
    }
    apply::apply_opts(root, dry, yes, prune, rebuild_local)
}

fn cmd_update(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let mut dry = false;
    let mut yes = false;
    for a in rest {
        match a.as_str() {
            "-n" | "--dry-run" => dry = true,
            "-y" | "--yes" => yes = true,
            other => return Err(format!("update: unknown option '{other}'")),
        }
    }
    apply::update(root, dry, yes)
}

fn cmd_install(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let mut group: Option<String> = None;
    let mut yes = false;
    let mut pkgs: Vec<String> = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "-g" | "--group" => {
                i += 1;
                group = Some(rest.get(i).cloned().ok_or("install: --group needs a value")?);
            }
            "-y" | "--yes" => yes = true,
            a if a.starts_with('-') => return Err(format!("install: unknown option '{a}'")),
            a => pkgs.push(a.to_string()),
        }
        i += 1;
    }
    if pkgs.is_empty() {
        return Err("usage: pakt install [-g GROUP] [-y|--yes] <pkg>...".into());
    }
    let (chosen_group, n) = add_packages(root, group, &pkgs)?;
    if n > 0 {
        println!("added {n} package(s) to group '{chosen_group}'.");
    }
    if activate_group(root, &chosen_group)? {
        println!("activated group '{chosen_group}'.");
    }
    apply::apply_opts(root, false, yes, false, false)
}

/// Add packages to config (activating the target group) and apply immediately.
/// Used by `pakt install` and `pakt search --install`.
pub(crate) fn install_packages_now(
    root: &std::path::Path,
    group: Option<String>,
    yes: bool,
    pkgs: &[String],
) -> Res<()> {
    let (chosen_group, n) = add_packages(root, group, pkgs)?;
    if n > 0 {
        println!("added {n} package(s) to group '{chosen_group}'.");
    }
    if activate_group(root, &chosen_group)? {
        println!("activated group '{chosen_group}'.");
    }
    apply::apply_opts(root, false, yes, false, false)
}

fn cmd_uninstall(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let mut dry = false;
    let mut yes = false;
    let mut pkgs: Vec<String> = Vec::new();
    for a in rest {
        match a.as_str() {
            "-n" | "--dry-run" => dry = true,
            "-y" | "--yes" => yes = true,
            x if x.starts_with('-') => return Err(format!("uninstall: unknown option '{x}'")),
            x => pkgs.push(x.to_string()),
        }
    }
    if pkgs.is_empty() {
        return Err("usage: pakt uninstall [-n|--dry-run] [-y|--yes] <pkg>...".into());
    }
    let (text, _cfg) = read_config_text(root)?;
    let installed = pacman::installed()?;
    let mut real_names: Vec<String> = Vec::new();
    for tok in &pkgs {
        let n = if config::local_path(tok).is_some() {
            config::resolved_name(tok)
        } else {
            config::spec(tok).name.to_string()
        };
        real_names.push(n);
    }
    real_names.sort();
    real_names.dedup();
    let to_remove: Vec<String> = real_names
        .iter()
        .filter(|n| installed.contains_key(*n))
        .cloned()
        .collect();
    let (new_text, removed_n) = match config::edit_remove(&text, &pkgs) {
        Ok((t, n)) => (Some(t), n),
        Err(e) => {
            if to_remove.is_empty() {
                return Err(e);
            }
            (None, 0)
        }
    };
    if to_remove.is_empty() {
        if let Some(t) = new_text {
            write_config_text(root, &t)?;
        }
        println!("removed {} package(s) from config (none installed).", removed_n);
        return Ok(());
    }
    for n in &to_remove {
        println!("remove    {n}");
    }
    if let Some(ref t) = new_text {
        let _ = t;
        println!("config    remove {} package(s)", removed_n);
    }
    if dry {
        return Ok(());
    }
    preflight::check_tools(&util::Needs { privilege: true, ..Default::default() })?;
    if !util::confirm(&format!("Uninstall {} package(s)?", to_remove.len()), yes) {
        println!("aborted.");
        return Ok(());
    }
    fs::create_dir_all(root).map_err(|e| format!("cannot create {}: {e}", root.display()))?;
    crate::state::State::capture()?.save(&root.join("state.prev"))?;
    pacman::remove(&to_remove)?;
    if let Some(t) = new_text {
        write_config_text(root, &t)?;
    }
    crate::state::State::capture()?.save(&root.join("state"))?;
    println!("uninstalled {} package(s).", to_remove.len());
    Ok(())
}

fn cmd_clean(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let mut dry = false;
    let mut yes = false;
    let mut all = false;
    for a in rest {
        match a.as_str() {
            "-n" | "--dry-run" => dry = true,
            "-y" | "--yes" => yes = true,
            "--all" => all = true,
            other => return Err(format!("clean: unknown option '{other}'")),
        }
    }
    apply::clean(root, dry, yes, all)
}

fn cmd_prune(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let mut dry = false;
    let mut yes = false;
    for a in rest {
        match a.as_str() {
            "-n" | "--dry-run" => dry = true,
            "-y" | "--yes" => yes = true,
            other => return Err(format!("prune: unknown option '{other}'")),
        }
    }
    apply::prune(root, dry, yes)
}

fn export_fresh(names: &[String], repo: &std::collections::BTreeSet<String>) -> String {
    let mut out = String::from("# pakt.conf — generated by `pakt export` from the current explicit packages.\n");
    out.push_str("# Edit groups / the 'use' line freely. 'pakt apply' installs what is missing;\n");
    out.push_str("# 'pakt prune' removes explicitly installed packages not listed in active groups.\n\n");
    out.push_str("use { base }\n\ngroup base {\n");
    let mut line = String::from("  ");
    for n in names {
        let tok = if repo.contains(n) { n.clone() } else { format!("aur:{n}") };
        if line.len() + tok.len() + 1 > 88 {
            out.push_str(line.trim_end());
            out.push('\n');
            line = String::from("  ");
        }
        line.push_str(&tok);
        line.push(' ');
    }
    if !line.trim().is_empty() {
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out.push_str("}\n");
    out
}

fn export_preserving(
    text: &str,
    cfg: &Config,
    explicit: &std::collections::BTreeSet<String>,
) -> Res<String> {
    let mut remove_targets: Vec<String> = Vec::new();
    let mut declared: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for (_, pkgs) in &cfg.groups {
        for tok in pkgs {
            let name = config::resolved_name(tok);
            if explicit.contains(&name) {
                declared.insert(name);
            } else if config::local_path(tok).is_some() {
                remove_targets.push(tok.clone());
            } else {
                remove_targets.push(config::pkg_name(tok).to_string());
            }
        }
    }
    let mut out = text.to_string();
    if !remove_targets.is_empty() {
        if let Ok((t, _)) = config::edit_remove(&out, &remove_targets) {
            out = t;
        }
    }
    let undeclared: Vec<String> = explicit.iter().filter(|n| !declared.contains(*n)).cloned().collect();
    if !undeclared.is_empty() {
        let parsed = Config::parse(&out).map_err(|e| {
            format!(
                "export: config became invalid: {}",
                e.iter().map(|x| x.to_string()).collect::<Vec<_>>().join("; ")
            )
        })?;
        let target = parsed
            .use_names()
            .iter()
            .find(|g| parsed.group(g).is_some())
            .map(|s| s.to_string())
            .or_else(|| parsed.groups.iter().any(|(g, _)| g == "base").then(|| "base".to_string()))
            .unwrap_or_else(|| "base".to_string());
        let existed = parsed.groups.iter().any(|(g, _)| g == &target);
        let (t, _) = config::edit_add(&out, &target, &undeclared)?;
        out = t;
        let parsed2 = Config::parse(&out).map_err(|e| {
            format!(
                "export: config became invalid: {}",
                e.iter().map(|x| x.to_string()).collect::<Vec<_>>().join("; ")
            )
        })?;
        let mut uses: Vec<String> = parsed2.use_names().iter().map(|s| s.to_string()).collect();
        if (!existed || uses.is_empty()) && !uses.iter().any(|g| g == &target) {
            uses.push(target);
            out = config::edit_use(&out, &uses);
        } else if uses.is_empty() {
            out = config::edit_use(&out, &[target]);
        }
    }
    Ok(out)
}

fn cmd_export(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let mut force = false;
    let mut to_stdout = false;
    for a in rest {
        match a.as_str() {
            "--force" => force = true,
            "--stdout" => to_stdout = true,
            other => return Err(format!("export: unknown option '{other}'")),
        }
    }
    let explicit = pacman::explicit()?;
    let names: Vec<String> = explicit.iter().cloned().collect();
    let p = util::config_path(root);
    if !to_stdout && p.exists() && !force {
        return Err(format!("{} already exists (use --force to overwrite, or --stdout)", p.display()));
    }
    let existing = fs::read_to_string(&p).ok();
    let out = match existing.as_deref().and_then(|t| Config::parse(t).ok().map(|c| (t, c))) {
        Some((text, cfg)) => export_preserving(text, &cfg, &explicit)?,
        None => {
            if existing.is_some() {
                eprintln!("pakt: warning: existing config is invalid; generating a fresh one");
            }
            let repo = pacman::repo_names().unwrap_or_default();
            export_fresh(&names, &repo)
        }
    };
    if to_stdout {
        print!("{out}");
        return Ok(());
    }
    fs::create_dir_all(root).map_err(|e| format!("cannot create {}: {e}", root.display()))?;
    util::write_config_atomic(&p, &out)?;
    println!("wrote {} ({} explicit packages)", p.display(), names.len());
    Ok(())
}

fn read_config_text(root: &std::path::Path) -> Res<(String, Config)> {
    let p = util::config_path(root);
    let text = fs::read_to_string(&p).map_err(|_| format!("cannot read {}", p.display()))?;
    match Config::parse(&text) {
        Ok(c) => Ok((text, c)),
        Err(errs) => {
            for e in &errs {
                eprintln!("{}:{}", p.display(), e);
            }
            Err(format!("config has {} error(s)", errs.len()))
        }
    }
}

fn write_config_text(root: &std::path::Path, text: &str) -> Res<()> {
    let p = util::config_path(root);
    util::write_config_atomic(&p, text)
}

fn cmd_add(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let mut group: Option<String> = None;
    let mut pkgs: Vec<String> = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "-g" | "--group" => {
                i += 1;
                group = Some(rest.get(i).cloned().ok_or("add: --group needs a value")?);
            }
            a if a.starts_with('-') => return Err(format!("add: unknown option '{a}'")),
            a => pkgs.push(a.to_string()),
        }
        i += 1;
    }
    if pkgs.is_empty() {
        return Err("usage: pakt add [-g GROUP] <pkg>...".into());
    }
    let (group, n) = add_packages(root, group, &pkgs)?;
    if n > 0 {
        println!("added {n} package(s) to group '{group}'. run 'pakt status' or 'pakt apply'.");
    } else {
        println!("already in group '{group}' — nothing to do.");
    }
    Ok(())
}

fn add_packages(
    root: &std::path::Path,
    group: Option<String>,
    pkgs: &[String],
) -> Res<(String, usize)> {
    for p in pkgs {
        config::validate_pkg(p)?;
    }
    let (text, cfg) = read_config_text(root)?;
    let group = match group {
        Some(g) => g,
        None if cfg.group("base").is_some() => "base".to_string(),
        None if cfg.groups.len() == 1 => cfg.groups[0].0.clone(),
        None => {
            let names: Vec<&str> = cfg.groups.iter().map(|(g, _)| g.as_str()).collect();
            return Err(format!("add: no 'base' group; pick one with --group ({})", names.join(", ")));
        }
    };
    let (new_text, n) = config::edit_add(&text, &group, pkgs)?;
    if n > 0 {
        write_config_text(root, &new_text)?;
    }
    Ok((group, n))
}

fn activate_group(root: &std::path::Path, group: &str) -> Res<bool> {
    let (text, cfg) = read_config_text(root)?;
    let mut uses: Vec<String> = cfg.use_names().iter().map(|s| s.to_string()).collect();
    if uses.iter().any(|g| g == group) {
        return Ok(false);
    }
    uses.push(group.to_string());
    let new_text = config::edit_use(&text, &uses);
    write_config_text(root, &new_text)?;
    Ok(true)
}

fn cmd_remove(root: &std::path::Path, rest: &[String]) -> Res<()> {
    if rest.is_empty() {
        return Err("usage: pakt remove <pkg>...".into());
    }
    let (text, _cfg) = read_config_text(root)?;
    let (new_text, n) = config::edit_remove(&text, rest)?;
    write_config_text(root, &new_text)?;
    println!("removed {n} package(s) from config. run 'pakt apply --prune' to uninstall.");
    Ok(())
}

fn cmd_use(root: &std::path::Path, rest: &[String]) -> Res<()> {
    if rest.is_empty() {
        return Err("usage: pakt use <group>...".into());
    }
    let (text, cfg) = read_config_text(root)?;
    for g in rest {
        if cfg.group(g).is_none() {
            let names: Vec<&str> = cfg.groups.iter().map(|(n, _)| n.as_str()).collect();
            return Err(format!("unknown group '{g}' (defined: {})", names.join(", ")));
        }
    }
    let new_text = config::edit_use(&text, rest);
    write_config_text(root, &new_text)?;
    println!("use {{ {} }}", rest.join(" "));
    Ok(())
}

fn cmd_search(root: &std::path::Path, rest: &[String]) -> Res<()> {
    search::cmd(root, rest)
}

fn cmd_versions(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let mut all = false;
    let mut names = Vec::new();
    for a in rest {
        match a.as_str() {
            "--all" | "-a" => all = true,
            x if x.starts_with('-') => return Err(format!("versions: unknown option '{x}'")),
            x => names.push(x.to_string()),
        }
    }
    if names.is_empty() {
        return Err("usage: pakt versions [--all] <pkg>...".into());
    }
    for n in &names {
        versions::list(root, n, all)?;
    }
    Ok(())
}

fn cmd_pin(root: &std::path::Path, rest: &[String]) -> Res<()> {
    if rest.is_empty() {
        return Err("usage: pakt pin <pkg>=<version>...".into());
    }
    let (mut text, _cfg) = read_config_text(root)?;
    let mut n = 0usize;
    for tok in rest {
        if !tok.contains('=') {
            return Err(format!("pin: expected name=version, got '{tok}'"));
        }
        config::validate_pkg(tok)?;
        let sp = config::spec(tok);
        let ver = sp.version.ok_or_else(|| format!("pin: missing version in '{tok}'"))?;
        let (t, c) = config::edit_pin(&text, sp.name, Some(ver))?;
        text = t;
        n += c;
    }
    write_config_text(root, &text)?;
    println!("pinned {n} package(s). run 'pakt status' / 'pakt apply'.");
    Ok(())
}

fn cmd_unpin(root: &std::path::Path, rest: &[String]) -> Res<()> {
    if rest.is_empty() {
        return Err("usage: pakt unpin <pkg>...".into());
    }
    let (mut text, _cfg) = read_config_text(root)?;
    let mut n = 0usize;
    for tok in rest {
        let name = config::spec(tok).name.to_string();
        let (t, c) = config::edit_pin(&text, &name, None)?;
        text = t;
        n += c;
    }
    write_config_text(root, &text)?;
    println!("unpinned {n} package(s). run 'pakt status' / 'pakt apply'.");
    Ok(())
}

fn cmd_downgrade(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let mut yes = false;
    let mut specs: Vec<String> = Vec::new();
    for a in rest {
        match a.as_str() {
            "-y" | "--yes" => yes = true,
            x if x.starts_with('-') => return Err(format!("downgrade: unknown option '{x}'")),
            x => {
                if !x.contains('=') {
                    return Err(format!("downgrade: expected name=version, got '{x}'"));
                }
                config::validate_pkg(x)?;
                specs.push(x.to_string());
            }
        }
    }
    if specs.is_empty() {
        return Err("usage: pakt downgrade [-y] <pkg>=<version>...".into());
    }
    let (mut text, _cfg) = read_config_text(root)?;
    for tok in &specs {
        let sp = config::spec(tok);
        let ver = sp.version.unwrap();
        let (t, _) = config::edit_pin(&text, sp.name, Some(ver))?;
        text = t;
    }
    write_config_text(root, &text)?;
    apply::apply(root, false, yes, false)
}

fn cmd_rollback(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let mut yes = false;
    for a in rest {
        match a.as_str() {
            "-y" | "--yes" => yes = true,
            other => return Err(format!("rollback: unknown option '{other}'")),
        }
    }
    apply::rollback(root, yes)
}

fn cmd_files(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let mut all = false;
    let mut paths = false;
    let mut names = Vec::new();
    for a in rest {
        match a.as_str() {
            "--all" | "-a" => all = true,
            "--paths" | "--quiet" | "-q" => paths = true,
            x if x.starts_with('-') && x.len() > 1 => {
                return Err(format!("files: unknown option '{x}'"));
            }
            x => names.push(x.to_string()),
        }
    }
    if names.is_empty() {
        return Err("usage: pakt files [--all|--paths] <pkg>...".into());
    }
    for p in &names {
        if names.len() > 1 && all {
            println!("{p}:");
        }
        apply::files(root, p, all, paths)?;
    }
    Ok(())
}

fn cmd_completions(rest: &[String]) -> Res<()> {
    let shell = rest.first().ok_or("usage: pakt completions <bash|zsh|fish>")?;
    print!("{}", complete::script(shell)?);
    Ok(())
}

fn cmd_usage(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let n = rest.first().and_then(|s| s.parse().ok()).unwrap_or(15);
    apply::usage(root, n)
}
