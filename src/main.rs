//! pakt — tiny declarative package-set manager for Arch Linux.
//! std-only, no daemon, single config file, pacman stays authoritative.

mod apply;
mod aur;
mod complete;
mod config;
mod curl;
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
use std::path::{Path, PathBuf};
use std::process::Command;
use util::Res;

const HELP: &str = "\
pakt — declarative package sets for Arch (pacman stays authoritative)

usage: pakt [--root DIR] <command> [options]

  apply [-n|--dry-run] [-y|--yes] [--prune] [--rebuild-local] [-i|--interactive]
                                      install missing + build missing AUR/local
  upgrade [-n|--dry-run] [-y|--yes] [--check]
                                      pacman -Syu (pins held) + AUR/local + reconcile
  install [-g GROUP] [-y|--yes] [--no-apply] [--path DIR] <pkg|dir>...
                                      add to config and install only named item(s)
  install --curl NAME=URL | --curl NAME COMMAND [--curl-check CMD]
                                      run external installer in isolated HOME
  (dir => local:<abs>; curl runs in isolated HOME ~/.pakt/curl/NAME/home)
  uninstall [-n|--dry-run] [-y|--yes] [--config-only] <pkg|dir>...
                                      remove from config and uninstall (pacman -Rns)
  status                              show what apply/upgrade would do (read-only)
  doctor                              validate config, tools, conflicts, AUR, disk
  clean [-n|--dry-run] [-y|--yes] [--all] [--orphans]
                                      remove build dirs, caches, old archives
  why <pkg>...                        declaration, install reason, reverse/forward deps
  list [opts]                        declared packages: version, size, update, date, group
    --all -a        include undeclared explicit packages
    --repo|-R --aur|-A --local|-L   filter by source
    --updates|-u --missing --pinned  only matching rows
    --sort|-s KEY   name|src|size|installed|latest|updated|group|update (or 'help')
    --reverse|-r    flip sort direction (size/updated default: newest/largest first)
    --limit|-n N    show first N rows (--top)
    --filter|-f Q   substring match name/src/installed/latest/group/note
    --tsv           tab-separated, no header/summary (for scripts)
    --no-header --no-summary|-q    trim table output
    --json                         JSON array output (for scripts)
  list --versions [--all] <pkg>...    versions: installed, cached, Arch Linux Archive
  use <group>...                      set the active groups in the 'use' line
  search [--aur|--repo] [--json] [--install] <term>...  search official repos + AUR
  pin [--apply] [-y|--yes] <pkg>=<pkgver>-<pkgrel>...   pin exact versions
  unpin <pkg>...                      drop version pins (back to latest)
  rollback [-y|--yes]                undo last apply/install (packages + curl entries)
  export [--force|--stdout]           write pakt.conf from current explicit packages
  init                                write a starter pakt.conf
  edit [-y|--yes]                     edit pakt.conf in $EDITOR, validate, offer apply
  completions bash                    print bash completion script
  fmt [FILE]                          canonicalize pakt.conf (stdin or FILE → stdout)
  lsp                                 language server on stdio (editor completion)
  help <command>                      show help for one command
  version | help

Root defaults to ~/.pakt (override with --root or PAKT_ROOT).
Config: <root>/pakt.conf — use { ... }, group NAME { ... }, # comments, no quotes.
User-only extras: services { enable unit ... }, aliases { ll=ls -l }, bashrc { ... }.";

fn sub_help(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        "apply" => "\
pakt apply — install missing packages and apply services/shell
usage: pakt apply [-n|--dry-run] [-y|--yes] [--prune] [--rebuild-local] [-i|--interactive]
  -n, --dry-run      print the plan without changing anything
  -y, --yes          skip confirmation
  --prune            remove explicit packages not declared in the config
  --rebuild-local    rebuild local:<dir> packages even if versions match
  -i, --interactive  pick each planned step",
        "upgrade" => "\
pakt upgrade — pacman -Syu (pins held), upgrade AUR/local, then reconcile
usage: pakt upgrade [-n|--dry-run] [-y|--yes] [--check]
  --check            list available updates without root",
        "install" => "\
pakt install — add to config and install only the named item(s)
usage: pakt install [-g GROUP] [-y|--yes] [--no-apply] [--path DIR] <pkg|dir>...
       pakt install [-y|--yes] [--no-apply] --curl NAME=URL [--curl-check CMD]
       pakt install [-y|--yes] [--no-apply] --curl NAME COMMAND [--curl-check CMD]
  -g, --group GROUP  target group (default: base)
  -y, --yes          skip confirmation
  --no-apply         only edit pakt.conf / record curl entry
  --path DIR         local PKGBUILD dir (repeatable)
  --curl NAME=URL    run 'curl -fsSL URL | bash' in isolated HOME
  --curl NAME CMD    run a shell command in isolated HOME (<root>/curl/NAME/home)
  --curl-check CMD   skip when CMD succeeds (same isolated env, repeat --curl)
  rollback automatically removes <root>/curl/NAME (no uninstall command needed)
  a directory with PKGBUILD becomes local:<abs-path>
  only named packages are built/installed; use 'pakt apply' to converge all",
        "uninstall" => "\
pakt uninstall — remove from config and system (pacman -Rns)
usage: pakt uninstall [-n|--dry-run] [-y|--yes] [--config-only] <pkg|dir>...
  --config-only      only edit pakt.conf, keep packages",
        "status" => "\
pakt status — show what apply would do (read-only)
usage: pakt status",
        "doctor" => "\
pakt doctor — validate config, tools, conflicts, AUR, disk
usage: pakt doctor
  prints fix hints; exits non-zero on errors",
        "clean" => "\
pakt clean — remove build dirs, caches, old archives
usage: pakt clean [-n|--dry-run] [-y|--yes] [--all] [--orphans]
  --all              drop all pakt caches
  --orphans          remove orphan deps (pacman -Qdtq)",
        "why" => "\
pakt why — declaration, install reason, reverse/forward deps
usage: pakt why <pkg>...",
        "list" => "\
pakt list — declared packages: version, size, update, date, group
usage: pakt list [opts] | pakt list --versions [--all] <pkg>...
  --sort|-s KEY      name|src|size|installed|latest|updated|group|update
  --versions         list installed/cached/ALA versions for packages
  --all -a           include undeclared explicit packages
  --tsv --json --no-header --no-summary",
        "use" => "\
pakt use — rewrite the 'use { ... }' line
usage: pakt use <group>...
  group must be defined in pakt.conf",
        "search" => "\
pakt search — search official repos and AUR
usage: pakt search [--aur|--repo] [--json] [--install] <term>...
  --install          install selected result into config",
        "pin" => "\
pakt pin — pin exact versions in pakt.conf
usage: pakt pin [--apply] [-y|--yes] <pkg>=<pkgver>-<pkgrel>...",
        "unpin" => "\
pakt unpin — drop version pins (back to latest)
usage: pakt unpin <pkg>...",
        "rollback" => "\
pakt rollback — restore state.prev and undo newly installed curl entries
usage: pakt rollback [-y|--yes]",
        "export" => "\
pakt export — write pakt.conf from explicit packages
usage: pakt export [--force] [--stdout]
  --force            overwrite existing pakt.conf",
        "init" => "\
pakt init — write a starter pakt.conf
usage: pakt init",
        "edit" => "\
pakt edit — open pakt.conf in $EDITOR, validate, offer apply
usage: pakt edit [-y|--yes]
  -y, --yes          apply automatically if config is valid
  editor: $VISUAL, $EDITOR, then nano/vim/vi
  creates a starter pakt.conf if missing",
        "completions" => "\
pakt completions — print bash completion script
usage: pakt completions bash",
        "fmt" => "\
pakt fmt — canonicalize pakt.conf (comments and order preserved)
usage: pakt fmt [FILE]        (reads stdin when FILE is omitted or '-')
  writes to stdout; exits non-zero on invalid config",
        "lsp" => "\
pakt lsp — language server on stdio for pakt.conf (use and group completions)",
        "version" => "\
pakt version — print the pakt version
usage: pakt version",
        _ => return None,
    })
}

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
    // Per-subcommand help: `pakt <cmd> --help` / `-h`.
    if rest.iter().any(|a| a == "--help" || a == "-h") {
        if matches!(cmd.as_str(), "help" | "--help" | "-h") {
            return Err("unknown help topic (usage: pakt help [command])".into());
        }
        return match sub_help(&cmd) {
            Some(text) => {
                println!("{text}");
                Ok(())
            }
            None => Err(format!("unknown command '{cmd}' (try: pakt help)")),
        };
    }
    match cmd.as_str() {
        "" | "help" | "--help" | "-h" => {
            if let Some(topic) = rest.first() {
                return match sub_help(topic) {
                    Some(text) => {
                        println!("{text}");
                        Ok(())
                    }
                    None => Err(format!("unknown help topic '{topic}' (try: pakt help)")),
                };
            }
            println!("{HELP}");
            Ok(())
        }
        "version" | "--version" | "-V" => {
            println!("pakt {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "init" => cmd_init(&root),
        "edit" => cmd_edit(&root, rest),
        "status" => apply::status(&root),
        "apply" => cmd_apply(&root, rest),
        "upgrade" => cmd_upgrade(&root, rest),
        "install" => cmd_install(&root, rest),
        "uninstall" => cmd_uninstall(&root, rest),
        "clean" => cmd_clean(&root, rest),
        "doctor" => preflight::cmd(&root),
        "list" => {
            if rest.first().map(String::as_str) == Some("--versions") {
                cmd_versions(&root, &rest[1..])
            } else {
                info::list(&root, rest)
            }
        }
        "why" => info::why(&root, rest),
        "export" => cmd_export(&root, rest),
        "use" => cmd_use(&root, rest),
        "search" => cmd_search(&root, rest),
        "pin" => cmd_pin(&root, rest),
        "unpin" => cmd_unpin(&root, rest),
        "rollback" => cmd_rollback(&root, rest),
        "completions" => cmd_completions(rest),
        "fmt" => cmd_fmt(rest),
        "lsp" => lsp::serve(&root),
        "__complete" => complete::complete(&root, rest.first().map(String::as_str).unwrap_or("")),
        other => Err(format!("unknown command '{other}' (try: pakt help)")),
    }
}

fn cmd_fmt(rest: &[String]) -> Res<()> {
    let input = match rest.first().map(String::as_str) {
        Some("-") | None => {
            let mut s = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut s).map_err(|e| e.to_string())?;
            s
        }
        Some(path) => fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?,
    };
    match config::format(&input) {
        Ok(out) => {
            print!("{out}");
            Ok(())
        }
        Err(errs) => Err(errs.iter().map(|e| e.to_string()).collect::<Vec<_>>().join("\n")),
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

fn editor_command() -> Res<String> {
    for key in ["VISUAL", "EDITOR"] {
        if let Ok(v) = env::var(key) {
            if !v.trim().is_empty() {
                return Ok(v);
            }
        }
    }
    for prog in ["nano", "vim", "vi"] {
        if util::find_in_path(prog).is_some() {
            return Ok(prog.to_string());
        }
    }
    Err("no editor found (set $VISUAL or $EDITOR)".into())
}

fn cmd_edit(root: &Path, rest: &[String]) -> Res<()> {
    let mut yes = false;
    for a in rest {
        match a.as_str() {
            "-y" | "--yes" => yes = true,
            _ => return Err("usage: pakt edit [-y|--yes]".into()),
        }
    }
    let p = util::config_path(root);
    if !p.exists() {
        cmd_init(root)?;
    }
    let before = fs::read_to_string(&p)
        .map_err(|e| format!("cannot read {}: {e}", p.display()))?;
    let editor = editor_command()?;
    let status = Command::new("sh")
        .arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg("pakt-edit")
        .arg(&p)
        .status()
        .map_err(|e| format!("cannot run editor '{editor}': {e}"))?;
    if !status.success() {
        return Err(format!("editor exited with {status}"));
    }
    let after = fs::read_to_string(&p)
        .map_err(|e| format!("cannot read {}: {e}", p.display()))?;
    if after == before {
        println!("config unchanged.");
        return Ok(());
    }
    let cfg = Config::parse(&after).map_err(|errs| {
        let msg = errs.iter().map(|e| e.to_string()).collect::<Vec<_>>().join("\n");
        format!("{}: {msg}", p.display())
    })?;
    cfg.active()?;
    println!("config ok: {}", p.display());
    if util::confirm("Apply?", yes) {
        apply::apply_opts(root, false, true, false, false)?;
    } else {
        println!("not applied (run: pakt apply)");
    }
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

fn cmd_upgrade(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let mut dry = false;
    let mut yes = false;
    for a in rest {
        match a.as_str() {
            "-n" | "--dry-run" => dry = true,
            "-y" | "--yes" => yes = true,
            "--check" => return apply::status(root),
            other => return Err(format!("upgrade: unknown option '{other}'")),
        }
    }
    apply::update(root, dry, yes)
}

fn looks_like_local_path(s: &str) -> bool {
    s == "."
        || s == ".."
        || s.starts_with("./")
        || s.starts_with("../")
        || s.starts_with('/')
        || s.starts_with("~/")
}

/// Turn a local directory argument into `local:<absolute-path>`.
/// Leaves package names and explicit `aur:`/`local:` tokens untouched.
fn normalize_pkg_arg(raw: &str) -> Res<String> {
    if raw.starts_with("local:") || raw.starts_with("aur:") {
        return Ok(raw.to_string());
    }
    let is_dir = Path::new(raw).join("PKGBUILD").is_file();
    if !looks_like_local_path(raw) && !raw.contains('/') && !is_dir {
        return Ok(raw.to_string());
    }
    let path = local::expand_path(raw);
    let abs = fs::canonicalize(&path)
        .map_err(|e| format!("install: cannot resolve local package '{}': {e}", path.display()))?;
    if !abs.join("PKGBUILD").is_file() {
        return Err(format!("install: no PKGBUILD in {}", abs.display()));
    }
    Ok(format!("local:{}", abs.display()))
}

fn cmd_install(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let mut group: Option<String> = None;
    let mut yes = false;
    let mut no_apply = false;
    let mut pkgs: Vec<String> = Vec::new();
    let mut curls: Vec<curl::Entry> = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        match rest[i].as_str() {
            "-g" | "--group" => {
                i += 1;
                group = Some(rest.get(i).cloned().ok_or("install: --group needs a value")?);
            }
            "-y" | "--yes" => yes = true,
            "--no-apply" => no_apply = true,
            "--curl" => {
                i += 1;
                let spec = rest
                    .get(i)
                    .cloned()
                    .ok_or("install: --curl needs NAME=URL or NAME COMMAND")?;
                let (name, command) = if let Some((n, val)) = spec.split_once('=') {
                    (n.trim().to_string(), curl::command_from_value(val)?)
                } else {
                    i += 1;
                    let val = rest
                        .get(i)
                        .cloned()
                        .ok_or("install: --curl NAME needs COMMAND or NAME=URL")?;
                    (spec, curl::command_from_value(&val)?)
                };
                let e = curl::Entry {
                    name,
                    command,
                    check: String::new(),
                    installed: false,
                };
                curl::validate(&e)?;
                curls.push(e);
            }
            "--curl-check" => {
                i += 1;
                let val = rest
                    .get(i)
                    .cloned()
                    .ok_or("install: --curl-check needs a value")?;
                let last = curls
                    .last_mut()
                    .ok_or("install: --curl-check must follow --curl")?;
                last.check = val;
                curl::validate(last)?;
            }
            "--path" => {
                i += 1;
                let p = rest
                    .get(i)
                    .cloned()
                    .ok_or("install: --path needs a value")?;
                // Bare names must read as paths so normalization treats
                // them as local dirs instead of repo package names.
                let p = if looks_like_local_path(&p) || p.contains('/') {
                    p
                } else {
                    format!("./{p}")
                };
                pkgs.push(p);
            }
            a if a.starts_with('-') => return Err(format!("install: unknown option '{a}'")),
            a => pkgs.push(a.to_string()),
        }
        i += 1;
    }
    if pkgs.is_empty() && curls.is_empty() {
        return Err(
            "usage: pakt install [-g GROUP] [-y|--yes] [--no-apply] [--path DIR] <pkg|dir>... | --curl NAME=URL | --curl NAME COMMAND"
                .into(),
        );
    }
    let mut normalized = Vec::with_capacity(pkgs.len());
    for p in &pkgs {
        normalized.push(normalize_pkg_arg(p)?);
    }
    if !pkgs.is_empty() {
        let (chosen_group, n) = add_packages(root, group, &normalized)?;
        if n > 0 {
            println!("added {n} package(s) to group '{chosen_group}'.");
        }
        if activate_group(root, &chosen_group)? {
            println!("activated group '{chosen_group}'.");
        }
    }
    if no_apply {
        if !curls.is_empty() {
            curl::upsert(root, &curls)?;
            println!("added {} curl installer(s) (not installed; run pakt apply).", curls.len());
        }
        return Ok(());
    }
    apply::install_now(root, &normalized, &curls, yes)
}

/// Add packages to config (activating the target group) and install only them.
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
    apply::install_now(root, pkgs, &[], yes)
}

fn cmd_uninstall(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let mut dry = false;
    let mut yes = false;
    let mut config_only = false;
    let mut pkgs: Vec<String> = Vec::new();
    for a in rest {
        match a.as_str() {
            "-n" | "--dry-run" => dry = true,
            "-y" | "--yes" => yes = true,
            "--config-only" => config_only = true,
            x if x.starts_with('-') => return Err(format!("uninstall: unknown option '{x}'")),
            x => pkgs.push(x.to_string()),
        }
    }
    if pkgs.is_empty() {
        return Err(
            "usage: pakt uninstall [-n|--dry-run] [-y|--yes] [--config-only] <pkg|dir>...".into(),
        );
    }
    if config_only {
        let (text, _cfg) = read_config_text(root)?;
        let (new_text, n) = config::edit_remove(&text, &pkgs)?;
        if n == 0 {
            return Err("uninstall: no matching package(s) in config".into());
        }
        write_config_text(root, &new_text)?;
        println!("removed {n} package(s) from config.");
        return Ok(());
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
    let mut orphans = false;
    for a in rest {
        match a.as_str() {
            "-n" | "--dry-run" => dry = true,
            "-y" | "--yes" => yes = true,
            "--all" => all = true,
            "--orphans" => orphans = true,
            other => return Err(format!("clean: unknown option '{other}'")),
        }
    }
    apply::clean(root, dry, yes, all)?;
    if orphans {
        let mut args: Vec<String> = vec!["--remove".into()];
        if yes {
            args.push("-y".into());
        }
        info::orphans(root, &args)?;
    }
    Ok(())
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
    let shell = rest.first().ok_or("usage: pakt completions bash")?;
    print!("{}", complete::script(shell)?);
    Ok(())
}

fn cmd_usage(root: &std::path::Path, rest: &[String]) -> Res<()> {
    let n = rest.first().and_then(|s| s.parse().ok()).unwrap_or(15);
    apply::usage(root, n)
}
