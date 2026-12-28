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
fn init_check_edit_flow() {
    let root = tmp_root("flow");
    let o = pakt(&root, &["init"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    let o = pakt(&root, &["check"]);
    assert!(o.status.success());
    assert!(String::from_utf8_lossy(&o.stdout).contains("group(s)"));

    let o = pakt(&root, &["add", "helix", "btop"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    let o = pakt(&root, &["add", "-g", "kde", "dolphin"]);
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

    let o = pakt(&root, &["check"]);
    assert!(o.status.success());
    assert!(String::from_utf8_lossy(&o.stdout).contains("use { base kde }"));

    let o = pakt(&root, &["remove", "btop"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let conf = fs::read_to_string(root.join("pakt.conf")).unwrap();
    assert!(!conf.contains("  btop\n"));
    assert!(conf.contains("  helix\n"));

    let o = pakt(&root, &["remove", "does-not-exist"]);
    assert!(!o.status.success());

    let o = pakt(&root, &["use", "nope"]);
    assert!(!o.status.success());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn check_reports_all_errors() {
    let root = tmp_root("errors");
    fs::write(
        root.join("pakt.conf"),
        "use { base gnmo }\ngroup base {\n  a b;c\n  -bad\n",
    )
    .unwrap();
    let o = pakt(&root, &["check"]);
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("unknown group 'gnmo'"), "{err}");
    assert!(err.contains("unbalanced"), "{err}");
    assert!(err.contains("invalid package 'b;c'"), "{err}");
    assert!(err.contains("invalid package '-bad'"), "{err}");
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
    let o = pakt(&root, &["check"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let o = pakt(&root, &["add", "-g", "base", "b"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let o = pakt(&root, &["remove", "a"]);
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
fn help_and_version() {
    let o = Command::new(env!("CARGO_BIN_EXE_pakt")).arg("--version").output().unwrap();
    assert!(o.status.success());
    assert!(String::from_utf8_lossy(&o.stdout).starts_with("pakt "));
    let o = Command::new(env!("CARGO_BIN_EXE_pakt")).arg("help").output().unwrap();
    assert!(String::from_utf8_lossy(&o.stdout).contains("usage: pakt"));
}
