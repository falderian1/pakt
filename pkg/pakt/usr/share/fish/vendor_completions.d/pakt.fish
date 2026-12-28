# fish completion for pakt — install: pakt completions fish > ~/.config/fish/completions/pakt.fish
complete -c pakt -f -n '__fish_use_subcommand' -a 'apply prune status check list orphans add remove use search versions pin unpin downgrade rollback files usage export init version help lsp completions'
complete -c pakt -f -n '__fish_seen_subcommand_from use' -a '(pakt __complete groups 2>/dev/null)'
complete -c pakt -f -n '__fish_seen_subcommand_from add; and test (commandline -opc)[-1] = -g -o (commandline -opc)[-1] = --group' -a '(pakt __complete groups 2>/dev/null)'
complete -c pakt -f -n '__fish_seen_subcommand_from add; and not contains -- -g --group (commandline -opc)' -a '(pakt __complete repo 2>/dev/null)'
complete -c pakt -f -n '__fish_seen_subcommand_from remove pin unpin versions downgrade files' -a '(pakt __complete packages 2>/dev/null)'
complete -c pakt -f -n '__fish_seen_subcommand_from list' -a '--all --repo --aur --local --updates --missing --pinned --sort --reverse --limit --top --filter --grep --tsv --no-header --no-summary'
complete -c pakt -f -n '__fish_seen_subcommand_from orphans' -a '-n --dry-run --remove -y --yes'
