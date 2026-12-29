//! CLI-level tests that never touch pacman (only config editing / validation).

use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn tmp_root(tag: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("pakt-test-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn pakt(root: &PathBuf, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pakt"))
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn init_edit_flow() {
    let root = tmp_root("flow");
    let o = pakt(&root, &["init"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    let o = pakt(&root, &["install", "--no-apply", "helix", "btop"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    let o = pakt(&root, &["install", "--no-apply", "-g", "kde", "dolphin"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    let conf = fs::read_to_string(root.join("pakt.conf")).unwrap();
    assert!(conf.contains("  helix\n"));
    assert!(conf.contains("  btop\n"));
    assert!(conf.contains("group kde {"));
    assert!(conf.contains("dolphin"));

    let o = pakt(&root, &["use", "base", "kde"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let conf = fs::read_to_string(root.join("pakt.conf")).unwrap();
    assert!(conf.contains("use { base kde }"));

    let o = pakt(&root, &["uninstall", "--config-only", "btop"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let conf = fs::read_to_string(root.join("pakt.conf")).unwrap();
    assert!(!conf.contains("  btop\n"));
    assert!(conf.contains("  helix\n"));

    let o = pakt(&root, &["uninstall", "--config-only", "does-not-exist"]);
    assert!(!o.status.success());

    let o = pakt(&root, &["use", "nope"]);
    assert!(!o.status.success());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn doctor_reports_all_config_errors() {
    let root = tmp_root("errors");
    fs::write(
        root.join("pakt.conf"),
        "use { base gnmo }\ngroup base {\n  a b;c\n  -bad\n",
    )
    .unwrap();
    let o = pakt(&root, &["doctor"]);
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("unknown group 'gnmo'"), "{err}");
    assert!(err.contains("unbalanced"), "{err}");
    assert!(err.contains("invalid package 'b;c'"), "{err}");
    assert!(err.contains("invalid package '-bad'"), "{err}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn removed_commands_are_unknown() {
    let root = tmp_root("removed");
    for cmd in [
        "update", "check", "preflight", "prune", "add", "remove", "usage",
        "orphans", "versions", "downgrade", "files", "lsp",
    ] {
        let o = pakt(&root, &[cmd]);
        assert!(!o.status.success(), "{cmd} should be removed");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains("unknown command"), "{cmd}: {err}");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn list_help_and_sort_help() {
    let root = tmp_root("listhelp");
    let o = pakt(&root, &["list", "--help"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains("--sort"));
    assert!(out.contains("--versions"));
    let o = pakt(&root, &["list", "--all", "--sort", "help"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stdout).contains("name, src, size"));
    let o = pakt(&root, &["list", "--sort"]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("needs a value"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn config_extra_blocks_survive_edits() {
    let root = tmp_root("extras");
    fs::write(
        root.join("pakt.conf"),
        "use { base }\ngroup base {\n  a\n}\nservices {\n  enable foo.service\n}\naliases {\n  ll=ls -l\n}\nbashrc {\n  export EDITOR=helix\n}\n",
    )
    .unwrap();
    let o = pakt(&root, &["install", "--no-apply", "-g", "base", "b"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let o = pakt(&root, &["uninstall", "--config-only", "a"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let conf = fs::read_to_string(root.join("pakt.conf")).unwrap();
    assert!(conf.contains("enable foo.service"), "{conf}");
    assert!(conf.contains("ll=ls -l"), "{conf}");
    assert!(conf.contains("export EDITOR=helix"), "{conf}");
    assert!(conf.contains("  b\n"), "{conf}");
    assert!(root.join("pakt.conf.bak").exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn add_local_pkgbuild_directory() {
    let root = tmp_root("localadd");
    fs::write(root.join("pakt.conf"), "use { base }\ngroup base {\n  a\n}\n").unwrap();
    let pkg = root.join("my-pkg");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(
        pkg.join("PKGBUILD"),
        "pkgname=my-pkg\npkgver=1.0\npkgrel=1\narch=(any)\n",
    )
    .unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_pakt"))
        .arg("--root")
        .arg(&root)
        .args(["install", "--no-apply", "."])
        .current_dir(&pkg)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let conf = fs::read_to_string(root.join("pakt.conf")).unwrap();
    let canon = fs::canonicalize(&pkg).unwrap();
    assert!(conf.contains(&format!("local:{}", canon.display())), "{conf}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn install_no_apply_uninstall_config_only_and_pin() {
    let root = tmp_root("noapply");
    let o = pakt(&root, &["init"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let o = pakt(&root, &["install", "--no-apply", "helix", "jq"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let conf = fs::read_to_string(root.join("pakt.conf")).unwrap();
    assert!(conf.contains("  helix\n"), "{conf}");
    let o = pakt(&root, &["pin", "jq=1.8.1-2"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let conf = fs::read_to_string(root.join("pakt.conf")).unwrap();
    assert!(conf.contains("jq=1.8.1-2"), "{conf}");
    let o = pakt(&root, &["unpin", "jq"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let o = pakt(&root, &["uninstall", "--config-only", "helix"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let conf = fs::read_to_string(root.join("pakt.conf")).unwrap();
    assert!(!conf.contains("  helix\n"), "{conf}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn help_lists_consolidated_commands() {
    let o = Command::new(env!("CARGO_BIN_EXE_pakt")).arg("help").output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    for visible in ["  install ", "  uninstall ", "  doctor ", "  clean ", "  pin ", "  list --versions "] {
        assert!(out.contains(visible), "missing command in help: {visible}\n{out}");
    }
    for hidden in [
        "\n  add ", "\n  remove ", "\n  prune ", "\n  check ", "\n  preflight ", "\n  usage ",
        "\n  orphans ", "\n  versions ", "\n  downgrade ", "\n  files ", "\n  lsp ", "\n  update ",
    ] {
        assert!(!out.contains(hidden), "removed command leaked into help: {hidden}\n{out}");
    }
}

#[test]
fn subcommand_help() {
    let root = tmp_root("subhelp");
    for cmd in ["apply", "upgrade", "install", "uninstall", "rollback", "doctor", "list"] {
        for args in [[cmd, "--help"], [cmd, "-h"], ["help", cmd]] {
            let o = pakt(&root, &args);
            assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
            let out = String::from_utf8_lossy(&o.stdout);
            assert!(out.contains(&format!("pakt {cmd}")), "{args:?}: {out}");
        }
    }
    let o = pakt(&root, &["help", "nope"]);
    assert!(!o.status.success());
    let o = pakt(&root, &["nope", "--help"]);
    assert!(!o.status.success());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn install_path_flag_bare_dir() {
    let root = tmp_root("pathflag");
    fs::write(root.join("pakt.conf"), "use { base }\ngroup base {\n  a\n}\n").unwrap();
    let pkg = root.join("my-pkg");
    fs::create_dir_all(&pkg).unwrap();
    fs::write(pkg.join("PKGBUILD"), "pkgname=my-pkg\npkgver=1.0\npkgrel=1\narch=(any)\n").unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_pakt"))
        .arg("--root")
        .arg(&root)
        .args(["install", "--no-apply", "--path", "my-pkg"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let canon = fs::canonicalize(&pkg).unwrap();
    let conf = fs::read_to_string(root.join("pakt.conf")).unwrap();
    assert!(conf.contains(&format!("local:{}", canon.display())), "{conf}");
    assert!(!pakt(&root, &["install", "--path"]).status.success());
    assert!(!pakt(&root, &["install", "--no-apply", "--path", "no-such-dir"]).status.success());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn curl_install_rollback() {
    let root = tmp_root("curl");
    fs::write(root.join("pakt.conf"), "use { base }\ngroup base { }\n").unwrap();
    let cmd = "echo run >> \"$HOME/log\"";
    let o = pakt(
        &root,
        &[
            "install",
            "-y",
            "--curl",
            "demo",
            cmd,
            "--curl-check",
            "test -f \"$HOME/log\"",
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(fs::read_to_string(root.join("curl/demo/home/log")).unwrap(), "run\n");
    let state = fs::read_to_string(root.join("curl.state")).unwrap();
    assert!(state.contains("demo\techo run"), "{state}");

    // A second install of the same entry sees the check succeed and does not rerun.
    let o = pakt(
        &root,
        &[
            "install",
            "-y",
            "--curl",
            "demo",
            cmd,
            "--curl-check",
            "test -f \"$HOME/log\"",
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(fs::read_to_string(root.join("curl/demo/home/log")).unwrap(), "run\n");

    let o = pakt(&root, &["rollback", "-y"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(!root.join("curl/demo").exists());
    assert_eq!(fs::read_to_string(root.join("curl.state")).unwrap(), "");

    // --no-apply records an entry and expands the URL shortcut.
    let o = pakt(
        &root,
        &[
            "install",
            "--no-apply",
            "--curl",
            "tool=https://example.test/install.sh",
            "--curl-check",
            "test -f x",
        ],
    );
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let state = fs::read_to_string(root.join("curl.state")).unwrap();
    assert!(state.contains("curl -fsSL 'https://example.test/install.sh' | bash"), "{state}");
    assert!(state.contains("test -f x"), "{state}");
    assert!(!root.join("curl/tool").exists());
    assert!(!pakt(&root, &["install", "--curl-uninstall", "x"]).status.success());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn edit_command_validates_and_offers_apply() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Stdio;

    let root = tmp_root("edit");
    let script = root.join("fake-editor.sh");
    fs::write(
        &script,
        "#!/bin/sh\ncat > \"$1\" <<'EOF'\nuse { base }\ngroup base { helix }\nEOF\n",
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

    let o = Command::new(env!("CARGO_BIN_EXE_pakt"))
        .arg("--root")
        .arg(&root)
        .arg("edit")
        .env("VISUAL", &script)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let stdout = String::from_utf8_lossy(&o.stdout);
    assert!(stdout.contains("config ok"), "{stdout}");
    assert!(stdout.contains("not applied"), "{stdout}");
    assert_eq!(
        fs::read_to_string(root.join("pakt.conf")).unwrap(),
        "use { base }\ngroup base { helix }\n"
    );

    fs::write(&script, "#!/bin/sh\nprintf 'use { missing }\\ngroup base { helix }\\n' > \"$1\"\n")
        .unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_pakt"))
        .arg("--root")
        .arg(&root)
        .arg("edit")
        .env("VISUAL", &script)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("unknown group 'missing'"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn help_and_version() {
    let o = Command::new(env!("CARGO_BIN_EXE_pakt")).arg("--version").output().unwrap();
    assert!(o.status.success());
    assert!(String::from_utf8_lossy(&o.stdout).starts_with("pakt "));
    let o = Command::new(env!("CARGO_BIN_EXE_pakt")).arg("help").output().unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).contains("usage: pakt"));
}
