//! Bash completion script and dynamic completion data.

use crate::config::{self, Config};
use crate::pacman;
use crate::util::Res;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

pub fn script(shell: &str) -> Res<String> {
    match shell {
        "bash" => Ok(BASH.to_string()),
        other => Err(format!("unsupported shell '{other}' (supported: bash)")),
    }
}

const BASH: &str = r#"# bash completion for pakt — install: pakt completions bash > ~/.local/share/bash-completion/completions/pakt
_pakt_comp() {
  local cur prev cmd i
  cur="${COMP_WORDS[COMP_CWORD]}"
  prev="${COMP_WORDS[COMP_CWORD-1]}"
  cmd=""
  for ((i=1; i<COMP_CWORD; i++)); do
    case "${COMP_WORDS[i]}" in
      apply|upgrade|install|uninstall|status|doctor|list|why|clean|rollback|use|search|pin|unpin|export|init|edit|completions|version|help)
        cmd="${COMP_WORDS[i]}"; break;;
    esac
  done
  if [ -z "$cmd" ]; then
    COMPREPLY=( $(compgen -W "apply upgrade install uninstall status doctor list why clean rollback use search pin unpin export init edit completions version help" -- "$cur") )
    return
  fi
  case "$cmd" in
    use)
      COMPREPLY=( $(compgen -W "$(pakt __complete groups 2>/dev/null)" -- "$cur") ) ;;
    install)
      case "$prev" in
        -g|--group)
          COMPREPLY=( $(compgen -W "$(pakt __complete groups 2>/dev/null)" -- "$cur") ) ;;
        --path)
          COMPREPLY=( $(compgen -d -- "$cur") ) ;;
        -*)
          COMPREPLY=( $(compgen -W "-y --yes --no-apply --path -g --group --curl --curl-check" -- "$cur") ) ;;
        *)
          COMPREPLY=( $(compgen -W "$(pakt __complete repo 2>/dev/null)" -- "$cur") \
            $(compgen -d -- "$cur") ) ;;
      esac ;;
    uninstall)
      case "$prev" in
        *)
          if [[ "$cur" == -* ]]; then
            COMPREPLY=( $(compgen -W "-n --dry-run -y --yes --config-only" -- "$cur") )
          else
            COMPREPLY=( $(compgen -W "$(pakt __complete packages 2>/dev/null)" -- "$cur") \
              $(compgen -d -- "$cur") )
          fi ;;
      esac ;;
    why|pin|unpin)
      COMPREPLY=( $(compgen -W "$(pakt __complete packages 2>/dev/null)" -- "$cur") ) ;;
    edit|init)
      COMPREPLY=( $(compgen -W "-y --yes" -- "$cur") ) ;;
    apply)
      COMPREPLY=( $(compgen -W "-n --dry-run -y --yes --prune --rebuild-local --interactive -i" -- "$cur") ) ;;
    rollback)
      COMPREPLY=( $(compgen -W "-y --yes" -- "$cur") ) ;;
    upgrade)
      COMPREPLY=( $(compgen -W "-n --dry-run -y --yes --check" -- "$cur") ) ;;
    clean)
      COMPREPLY=( $(compgen -W "-n --dry-run -y --yes --all --orphans" -- "$cur") ) ;;
    search)
      COMPREPLY=( $(compgen -W "--aur --repo --json --install" -- "$cur") ) ;;
    list)
      COMPREPLY=( $(compgen -W "--all --repo --aur --local --updates --missing --pinned --sort --reverse --limit --top --filter --grep --tsv --json --no-header --no-summary --versions" -- "$cur") ) ;;
    help)
      COMPREPLY=( $(compgen -W "apply upgrade install uninstall status doctor list why clean rollback use search pin unpin export init edit completions version" -- "$cur") ) ;;
  esac
}
complete -F _pakt_comp pakt
"#;

fn config_tokens(root: &Path) -> (Vec<String>, Vec<String>) {
    let path = crate::util::config_path(root);
    let Ok(text) = fs::read_to_string(path) else { return (Vec::new(), Vec::new()) };
    let Ok(cfg) = Config::parse(&text) else { return (Vec::new(), Vec::new()) };
    let groups: Vec<String> = cfg.groups.iter().map(|(g, _)| g.clone()).collect();
    let mut pkgs = BTreeSet::new();
    for (_, list) in &cfg.groups {
        for t in list {
            pkgs.insert(config::pkg_name(t).to_string());
        }
    }
    (groups, pkgs.into_iter().collect())
}

/// Data for `pakt __complete <kind>` used by the shell script.
pub fn complete(root: &Path, kind: &str) -> Res<()> {
    match kind {
        "groups" => {
            let (groups, _) = config_tokens(root);
            for g in groups {
                println!("{g}");
            }
            Ok(())
        }
        "packages" => {
            let (_, mut pkgs) = config_tokens(root);
            if let Ok(explicit) = pacman::explicit() {
                let mut set: BTreeSet<String> = pkgs.into_iter().collect();
                set.extend(explicit);
                pkgs = set.into_iter().collect();
            }
            for p in pkgs {
                println!("{p}");
            }
            Ok(())
        }
        "repo" => {
            if let Ok(names) = pacman::repo_names() {
                for n in names {
                    println!("{n}");
                }
            }
            Ok(())
        }
        other => Err(format!("__complete: unknown kind '{other}'")),
    }
}
