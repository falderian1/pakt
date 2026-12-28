//! Shell completion scripts (bash/zsh/fish) and dynamic completion data.

use crate::config::{self, Config};
use crate::pacman;
use crate::util::Res;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;


pub fn script(shell: &str) -> Res<String> {
    match shell {
        "bash" => Ok(BASH.to_string()),
        "zsh" => Ok(ZSH.to_string()),
        "fish" => Ok(FISH.to_string()),
        other => Err(format!("unsupported shell '{other}' (supported: bash, zsh, fish)")),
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
      apply|update|upgrade|prune|status|check|preflight|doctor|clean|list|orphans|add|install|uninstall|remove|why|use|search|versions|pin|unpin|downgrade|rollback|files|usage|export|init|version|help|lsp|completions)
        cmd="${COMP_WORDS[i]}"; break;;
    esac
  done
  if [ -z "$cmd" ]; then
    COMPREPLY=( $(compgen -W "apply update upgrade prune status check preflight doctor clean list orphans add install uninstall remove why use search versions pin unpin downgrade rollback files usage export init version help lsp completions" -- "$cur") )
    return
  fi
  case "$cmd" in
    use)
      COMPREPLY=( $(compgen -W "$(pakt __complete groups 2>/dev/null)" -- "$cur") ) ;;
    add|install)
      if [ "$prev" = "-g" ] || [ "$prev" = "--group" ]; then
        COMPREPLY=( $(compgen -W "$(pakt __complete groups 2>/dev/null)" -- "$cur") )
      else
        COMPREPLY=( $(compgen -W "$(pakt __complete repo 2>/dev/null)" -- "$cur") )
      fi ;;
    remove|uninstall|why|pin|unpin|versions|downgrade|files)
      COMPREPLY=( $(compgen -W "$(pakt __complete packages 2>/dev/null)" -- "$cur") ) ;;
    apply|prune|rollback)
      COMPREPLY=( $(compgen -W "-n --dry-run -y --yes --prune --rebuild-local" -- "$cur") ) ;;
    update|upgrade)
      COMPREPLY=( $(compgen -W "-n --dry-run -y --yes" -- "$cur") ) ;;
    clean)
      COMPREPLY=( $(compgen -W "-n --dry-run -y --yes --all" -- "$cur") ) ;;
    list)
      COMPREPLY=( $(compgen -W "--all --repo --aur --local --updates --missing --pinned --sort --reverse --limit --top --filter --grep --tsv --json --no-header --no-summary" -- "$cur") ) ;;
    orphans)
      COMPREPLY=( $(compgen -W "-n --dry-run --remove -y --yes" -- "$cur") ) ;;
  esac
}
complete -F _pakt_comp pakt
"#;

const ZSH: &str = r#"#compdef pakt
# zsh completion for pakt — install: pakt completions zsh > "${fpath[1]}/_pakt"
_pakt() {
  local -a cmds
  cmds=(apply update upgrade prune status check preflight doctor clean list orphans add install uninstall remove why use search versions pin unpin downgrade rollback files usage export init version help lsp completions)
  if (( CURRENT <= 2 )); then
    _describe 'command' cmds
    return
  fi
  case "$words[2]" in
    use) compadd ${(f)"$(pakt __complete groups 2>/dev/null)"} ;;
    add|install)
      if [[ "$words[CURRENT-1]" == "-g" || "$words[CURRENT-1]" == "--group" ]]; then
        compadd ${(f)"$(pakt __complete groups 2>/dev/null)"}
      else
        compadd ${(f)"$(pakt __complete repo 2>/dev/null)"}
      fi ;;
    remove|uninstall|why|pin|unpin|versions|downgrade|files)
      compadd ${(f)"$(pakt __complete packages 2>/dev/null)"} ;;
    apply|prune|rollback)
      compadd -- -n --dry-run -y --yes --prune --rebuild-local ;;
    update|upgrade)
      compadd -- -n --dry-run -y --yes ;;
    clean)
      compadd -- -n --dry-run -y --yes --all ;;
    list)
      compadd -- --all --repo --aur --local --updates --missing --pinned --sort --reverse --limit --top --filter --grep --tsv --json --no-header --no-summary ;;
    orphans)
      compadd -- -n --dry-run --remove -y --yes ;;
  esac
}
_pakt "$@"
"#;

const FISH: &str = r#"# fish completion for pakt — install: pakt completions fish > ~/.config/fish/completions/pakt.fish
complete -c pakt -f -n '__fish_use_subcommand' -a 'apply update upgrade prune status check preflight doctor clean list orphans add install uninstall remove why use search versions pin unpin downgrade rollback files usage export init version help lsp completions'
complete -c pakt -f -n '__fish_seen_subcommand_from use' -a '(pakt __complete groups 2>/dev/null)'
complete -c pakt -f -n '__fish_seen_subcommand_from add install; and test (commandline -opc)[-1] = -g -o (commandline -opc)[-1] = --group' -a '(pakt __complete groups 2>/dev/null)'
complete -c pakt -f -n '__fish_seen_subcommand_from add install; and not contains -- -g --group (commandline -opc)' -a '(pakt __complete repo 2>/dev/null)'
complete -c pakt -f -n '__fish_seen_subcommand_from remove uninstall why pin unpin versions downgrade files' -a '(pakt __complete packages 2>/dev/null)'
complete -c pakt -f -n '__fish_seen_subcommand_from list' -a '--all --repo --aur --local --updates --missing --pinned --sort --reverse --limit --top --filter --grep --tsv --json --no-header --no-summary'
complete -c pakt -f -n '__fish_seen_subcommand_from update upgrade' -a '-n --dry-run -y --yes'
complete -c pakt -f -n '__fish_seen_subcommand_from clean' -a '-n --dry-run -y --yes --all'
complete -c pakt -f -n '__fish_seen_subcommand_from orphans' -a '-n --dry-run --remove -y --yes'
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

/// Data for `pakt __complete <kind>` used by the shell scripts.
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
