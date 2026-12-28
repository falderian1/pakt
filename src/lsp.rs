//! Tiny built-in Language Server (LSP over stdio) for `pakt.conf`:
//! completes group names inside `use { ... }` and package names inside
//! `group NAME { ... }` (official repos + full AUR list, cached).
//! No dependencies: hand-rolled minimal JSON + framing.

use crate::json::{esc, Json, Parser};
use crate::pacman;
use crate::util::Res;
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

// ---------------------------------------------------------------------------
// Word lists
// ---------------------------------------------------------------------------

fn cache_file(root: &Path) -> PathBuf {
    root.join("cache").join("aur-packages.txt")
}

fn aur_names(root: &Path) -> Vec<String> {
    let path = cache_file(root);
    let stale = fs::metadata(&path)
        .and_then(|m| m.modified())
        .map(|t| SystemTime::now().duration_since(t).map(|d| d > Duration::from_secs(7 * 86400)).unwrap_or(false))
        .unwrap_or(true);
    if stale {
        let _ = refresh_aur(root);
    }
    fs::read_to_string(&path).map(|s| s.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()).unwrap_or_default()
}

fn refresh_aur(root: &Path) -> Res<()> {
    let cache = root.join("cache");
    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let gz = cache.join("aur-packages.gz.tmp");
    let ok = Command::new("curl")
        .args(["-fsSL", "--max-time", "30", "-o"])
        .arg(&gz)
        .arg("https://aur.archlinux.org/packages.gz")
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        let _ = fs::remove_file(&gz);
        return Err("cannot download AUR package list".into());
    }
    let out = Command::new("gzip").arg("-dc").arg(&gz).output().map_err(|e| e.to_string())?;
    let _ = fs::remove_file(&gz);
    if !out.status.success() {
        return Err("cannot decompress AUR package list".into());
    }
    fs::write(cache_file(root), out.stdout).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------
// Completion logic
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Ctx {
    None,
    Use,
    Group,
}

/// Find where the cursor is (inside `use { }` or a `group { }` block) and the
/// word being typed.
fn cursor_context(text: &str, line: usize, character: usize) -> (Ctx, String) {
    let all: Vec<&str> = text.lines().collect();
    let cur_line = all.get(line).copied().unwrap_or("");
    let prefix: String = cur_line.chars().take(character).collect();
    if prefix.contains('#') {
        return (Ctx::None, String::new());
    }
    let mut depth = 0i32;
    let mut active = Ctx::None;
    let mut pending = Ctx::None;
    for (li, l) in all.iter().enumerate().take(line + 1) {
        let seg = if li == line { prefix.as_str() } else { l.split('#').next().unwrap_or("") };
        let trimmed = seg.trim_start();
        if depth == 0 {
            if trimmed.starts_with("use") && (trimmed.len() == 3 || trimmed.as_bytes().get(3).map(|b| b.is_ascii_whitespace()).unwrap_or(false)) {
                pending = Ctx::Use;
            } else if trimmed.starts_with("group") && (trimmed.len() == 5 || trimmed.as_bytes().get(5).map(|b| b.is_ascii_whitespace()).unwrap_or(false)) {
                pending = Ctx::Group;
            }
        }
        for c in seg.chars() {
            match c {
                '{' => {
                    depth += 1;
                    if depth == 1 {
                        active = pending;
                    }
                }
                '}' => {
                    depth -= 1;
                    if depth <= 0 {
                        depth = 0;
                        active = Ctx::None;
                        pending = Ctx::None;
                    }
                }
                _ => {}
            }
        }
    }
    let word_start = prefix
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace() || *c == '{' || *c == '}')
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    let word = prefix[word_start..].trim_start().to_string();
    (active, word)
}

fn group_names(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for l in text.lines() {
        let t = l.split('#').next().unwrap_or("").trim();
        if let Some(rest) = t.strip_prefix("group") {
            if rest.starts_with(char::is_whitespace) {
                if let Some(name) = rest.split_whitespace().next() {
                    out.push(name.trim_end_matches('{').to_string());
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn complete(text: &str, line: usize, character: usize, repo: &[String], aur: &[String]) -> Vec<String> {
    let (ctx, word) = cursor_context(text, line, character);
    let mut out: Vec<String> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut push = |s: String, out: &mut Vec<String>| {
        if out.len() < 500 && seen.insert(s.clone()) {
            out.push(s);
        }
    };
    match ctx {
        Ctx::Use => {
            for g in group_names(text) {
                if g.starts_with(&word) {
                    push(g, &mut out);
                }
            }
        }
        Ctx::Group => {
            if let Some(rest) = word.strip_prefix("aur:") {
                for n in aur {
                    if n.starts_with(rest) {
                        push(format!("aur:{n}"), &mut out);
                    }
                }
            } else {
                for n in repo {
                    if n.starts_with(&word) {
                        push(n.clone(), &mut out);
                    }
                }
                for n in aur {
                    if n.starts_with(&word) {
                        push(n.clone(), &mut out);
                    }
                }
            }
        }
        Ctx::None => {}
    }
    out
}

// ---------------------------------------------------------------------------
// LSP loop
// ---------------------------------------------------------------------------

fn send(out: &mut impl Write, body: &str) -> io::Result<()> {
    write!(out, "Content-Length: {}\r\n\r\n{}", body.len(), body)?;
    out.flush()
}

fn response(id: &Json, result: &str) -> String {
    let id_s = match id {
        Json::Num(n) => format!("{}", *n as i64),
        Json::Str(s) => esc(s),
        _ => "null".to_string(),
    };
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{id_s},\"result\":{result}}}")
}

pub fn serve(root: &Path) -> Res<()> {
    let stdin = io::stdin();
    let mut inp = BufReader::new(stdin.lock());
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let mut docs: BTreeMap<String, String> = BTreeMap::new();
    let mut repo_cache: Option<Vec<String>> = None;

    loop {
        let mut len: Option<usize> = None;
        loop {
            let mut h = String::new();
            let n = inp.read_line(&mut h).map_err(|e| e.to_string())?;
            if n == 0 {
                return Ok(()); // client closed
            }
            let t = h.trim_end_matches(['\r', '\n']);
            if t.is_empty() {
                break;
            }
            if let Some(v) = t.strip_prefix("Content-Length:") {
                len = v.trim().parse().ok();
            }
        }
        let Some(len) = len else { continue };
        let mut buf = vec![0u8; len];
        inp.read_exact(&mut buf).map_err(|e| e.to_string())?;
        let Ok(body) = std::str::from_utf8(&buf) else { continue };
        let Some(msg) = Parser::new(body).value() else { continue };
        let method = msg.get("method").and_then(Json::as_str).unwrap_or("");
        let id = msg.get("id");
        let params = msg.get("params");

        match method {
            "initialize" => {
                if let Some(id) = id {
                    let res = format!(
                        "{{\"capabilities\":{{\"textDocumentSync\":1,\"completionProvider\":{{\"triggerCharacters\":[\" \",\"{{\",\"\\t\",\":\"]}}}},\"serverInfo\":{{\"name\":\"pakt\",\"version\":\"{}\"}}}}",
                        env!("CARGO_PKG_VERSION")
                    );
                    let _ = send(&mut out, &response(id, &res));
                }
            }
            "shutdown" => {
                if let Some(id) = id {
                    let _ = send(&mut out, &response(id, "null"));
                }
            }
            "exit" => return Ok(()),
            "textDocument/didOpen" => {
                if let Some(td) = params.and_then(|p| p.get("textDocument")) {
                    if let (Some(uri), Some(text)) = (td.get("uri").and_then(Json::as_str), td.get("text").and_then(Json::as_str)) {
                        docs.insert(uri.to_string(), text.to_string());
                    }
                }
            }
            "textDocument/didChange" => {
                if let Some(p) = params {
                    if let Some(uri) = p.get("textDocument").and_then(|t| t.get("uri")).and_then(Json::as_str) {
                        let mut text = None;
                        if let Some(changes) = p.get("contentChanges").and_then(|c| match c {
                            Json::Arr(a) => Some(a),
                            _ => None,
                        }) {
                            for ch in changes {
                                if let Some(t) = ch.get("text").and_then(Json::as_str) {
                                    text = Some(t.to_string());
                                }
                            }
                        }
                        if let Some(t) = text {
                            docs.insert(uri.to_string(), t);
                        }
                    }
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = params.and_then(|p| p.get("textDocument")).and_then(|t| t.get("uri")).and_then(Json::as_str) {
                    docs.remove(uri);
                }
            }
            "textDocument/completion" => {
                let Some(id) = id else { continue };
                let uri = params
                    .and_then(|p| p.get("textDocument"))
                    .and_then(|t| t.get("uri"))
                    .and_then(Json::as_str)
                    .unwrap_or("");
                let line = params.and_then(|p| p.path(&["position", "line"])).and_then(Json::as_f64).unwrap_or(0.0) as usize;
                let ch = params.and_then(|p| p.path(&["position", "character"])).and_then(Json::as_f64).unwrap_or(0.0) as usize;
                let text = docs.get(uri).cloned().unwrap_or_default();
                let (ctx, _) = cursor_context(&text, line, ch);
                let (repo, aur): (Vec<String>, Vec<String>) = if ctx == Ctx::Group {
                    let repo = repo_cache
                        .get_or_insert_with(|| pacman::repo_names().map(|s| s.into_iter().collect()).unwrap_or_default())
                        .clone();
                    (repo, aur_names(root))
                } else {
                    (Vec::new(), Vec::new())
                };
                let items = complete(&text, line, ch, &repo, &aur);
                let mut arr = String::from("[");
                for (i, it) in items.iter().enumerate() {
                    if i > 0 {
                        arr.push(',');
                    }
                    arr.push_str(&format!("{{\"label\":{},\"kind\":9,\"sortText\":{}}}", esc(it), esc(it)));
                }
                arr.push(']');
                let res = format!("{{\"isIncomplete\":false,\"items\":{arr}}}");
                let _ = send(&mut out, &response(id, &res));
            }
            _ => {
                if let Some(id) = id {
                    let _ = send(&mut out, &response(id, "null"));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_json() {
        let j = Parser::new(r#"{"a":[1,"x\n",true,null],"b":{"c":2.5}}"#).value().unwrap();
        assert_eq!(j.path(&["b", "c"]).and_then(Json::as_f64), Some(2.5));
        assert_eq!(j.path(&["a"]), Some(&Json::Arr(vec![Json::Num(1.0), Json::Str("x\n".into()), Json::Bool(true), Json::Null])));
    }

    #[test]
    fn ctx_detection() {
        let text = "use { base kde }\n\ngroup base {\n  jq\n}\n";
        assert_eq!(cursor_context(text, 2, 12), (Ctx::Group, String::new()));
        assert_eq!(cursor_context(text, 3, 5), (Ctx::Group, "jq".into()));
        assert_eq!(cursor_context(text, 0, 8), (Ctx::Use, "ba".into()));
        assert_eq!(cursor_context(text, 0, 4), (Ctx::None, String::new()));
        assert_eq!(cursor_context("group a {\n  # jq\n}\n", 1, 6).0, Ctx::None);
    }

    #[test]
    fn multiline_use_completion() {
        let text = "use {\n  ba\n}\ngroup base { x }\ngroup bar { y }\n";
        assert_eq!(cursor_context(text, 1, 4), (Ctx::Use, "ba".into()));
        let names = group_names(text);
        assert!(names.contains(&"base".to_string()) && names.contains(&"bar".to_string()));
    }

    #[test]
    fn completion_filters() {
        let text = "group base {\n  rip\n}\n";
        let repo = vec!["ripgrep".to_string(), "jq".to_string()];
        let items = complete(text, 1, 5, &repo, &[]);
        assert!(items.contains(&"ripgrep".to_string()));
        assert!(!items.contains(&"jq".to_string()));
    }
}
