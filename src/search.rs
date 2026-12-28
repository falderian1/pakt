//! `pakt search`: official repos (`pacman -Ss`) + AUR RPC v5, merged output.

use crate::json::{Json, Parser};
use crate::pacman;
use crate::util::{out, Res};
use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

fn url_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

struct AurHit {
    name: String,
    version: String,
    votes: u64,
    popularity: f64,
    description: String,
    out_of_date: bool,
}

struct RepoHit {
    repo: String,
    name: String,
    version: String,
    description: String,
}

fn repo_search(terms: &[String]) -> Res<Vec<RepoHit>> {
    let raw = pacman::search(terms)?;
    Ok(parse_repo(&raw))
}

fn parse_repo(raw: &str) -> Vec<RepoHit> {
    let mut hits: Vec<RepoHit> = Vec::new();
    for line in raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(h) = hits.last_mut() {
                let d = line.trim();
                if !h.description.is_empty() && !d.is_empty() {
                    h.description.push(' ');
                }
                h.description.push_str(d);
            }
            continue;
        }
        let mut it = line.split_whitespace();
        let Some(full) = it.next() else { continue };
        let Some((repo, name)) = full.split_once('/') else { continue };
        let version = it.next().unwrap_or("?").to_string();
        hits.push(RepoHit {
            repo: repo.to_string(),
            name: name.to_string(),
            version,
            description: String::new(),
        });
    }
    hits
}

fn aur_search(terms: &[String]) -> Res<Vec<AurHit>> {
    let q = url_encode(&terms.join(" "));
    let url = format!("https://aur.archlinux.org/rpc/v5/search/{q}?by=name-desc");
    let body = out(Command::new("curl").args(["-fsSL", "--max-time", "20", "--", &url]))
        .map_err(|e| format!("AUR search failed: {e}"))?;
    let Some(root) = Parser::new(&body).value() else {
        return Err("AUR search: cannot parse response".into());
    };
    let mut hits = Vec::new();
    let Some(Json::Arr(results)) = root.get("results") else { return Ok(hits) };
    for r in results {
        let Some(name) = r.get("Name").and_then(Json::as_str) else { continue };
        let version = r.get("Version").and_then(Json::as_str).unwrap_or("?").to_string();
        let votes = r.get("NumVotes").and_then(Json::as_f64).unwrap_or(0.0) as u64;
        let popularity = r.get("Popularity").and_then(Json::as_f64).unwrap_or(0.0);
        let description = r.get("Description").and_then(Json::as_str).unwrap_or("").to_string();
        let out_of_date = matches!(r.get("OutOfDate"), Some(Json::Num(_)));
        hits.push(AurHit {
            name: name.to_string(),
            version,
            votes,
            popularity,
            description,
            out_of_date,
        });
    }
    Ok(hits)
}

fn json_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// `pakt search [--aur|--repo] [--json] <term>...`
pub fn cmd(root: &Path, rest: &[String]) -> Res<()> {
    let mut want_aur = true;
    let mut want_repo = true;
    let mut json = false;
    let mut install = false;
    let mut terms = Vec::new();
    for a in rest {
        match a.as_str() {
            "--aur" | "-A" => {
                want_repo = false;
                want_aur = true;
            }
            "--repo" | "-R" => {
                want_aur = false;
                want_repo = true;
            }
            "--json" => json = true,
            "--install" | "-i" => install = true,
            x if x.starts_with('-') => return Err(format!("search: unknown option '{x}'")),
            x => terms.push(x.to_string()),
        }
    }
    if terms.is_empty() {
        return Err("usage: pakt search [--aur|--repo] [--json] [--install] <term>...".into());
    }
    let _ = root;

    let mut repo_hits: Vec<RepoHit> = Vec::new();
    let mut aur_hits: Vec<AurHit> = Vec::new();
    let mut repo_err: Option<String> = None;
    let mut aur_err: Option<String> = None;

    if want_repo {
        match repo_search(&terms) {
            Ok(h) => repo_hits = h,
            Err(e) => repo_err = Some(e),
        }
    }
    if want_aur {
        match aur_search(&terms) {
            Ok(h) => aur_hits = h,
            Err(e) => aur_err = Some(e),
        }
    }

    if repo_err.is_some() && aur_err.is_some() {
        return Err(format!(
            "{}; {}",
            repo_err.unwrap(),
            aur_err.unwrap()
        ));
    }
    if let Some(e) = &repo_err {
        eprintln!("pakt: warning: repo search failed: {e}");
    }
    if let Some(e) = &aur_err {
        eprintln!("pakt: warning: {e}");
    }

    let need_installed = !repo_hits.is_empty() || !aur_hits.is_empty();
    let installed: BTreeSet<String> = if need_installed {
        pacman::installed().map(|m| m.keys().cloned().collect()).unwrap_or_default()
    } else {
        BTreeSet::new()
    };

    if install {
        let mut names: Vec<String> = Vec::new();
        for h in &repo_hits {
            if !names.contains(&h.name) {
                names.push(h.name.clone());
            }
        }
        for h in &aur_hits {
            if !names.contains(&h.name) {
                names.push(h.name.clone());
            }
        }
        if names.is_empty() {
            return Err("search --install: no matches".into());
        }
        if names.len() > 1 {
            return Err(format!(
                "search --install: {} matches ({}); run `pakt install <name>`",
                names.len(),
                names.join(", ")
            ));
        }
        let name = names.remove(0);
        eprintln!("pakt: installing {name}");
        return crate::install_packages_now(root, None, false, &[name]);
    }

    if json {
        let mut items: Vec<String> = Vec::new();
        for h in &repo_hits {
            items.push(format!(
                "  {{\"source\":\"repo\",\"repo\":{},\"name\":{},\"version\":{},\"installed\":{},\"description\":{}}}",
                json_escape(&h.repo),
                json_escape(&h.name),
                json_escape(&h.version),
                installed.contains(&h.name),
                json_escape(&h.description)
            ));
        }
        for h in &aur_hits {
            items.push(format!(
                "  {{\"source\":\"aur\",\"repo\":\"aur\",\"name\":{},\"version\":{},\"installed\":{},\"votes\":{},\"popularity\":{:.4},\"out_of_date\":{},\"description\":{}}}",
                json_escape(&h.name),
                json_escape(&h.version),
                installed.contains(&h.name),
                h.votes,
                h.popularity,
                h.out_of_date,
                json_escape(&h.description)
            ));
        }
        println!("[");
        println!("{}", items.join(",\n"));
        println!("]");
        return Ok(());
    }

    for h in &repo_hits {
        let tag = if installed.contains(&h.name) { " [installed]" } else { "" };
        println!("{}/{} {}{}", h.repo, h.name, h.version, tag);
        if !h.description.is_empty() {
            println!("    {}", h.description);
        }
    }
    for h in &aur_hits {
        let mut tags = String::new();
        if h.out_of_date {
            tags.push_str(" (Out-of-date)");
        }
        if installed.contains(&h.name) {
            tags.push_str(" (Installed)");
        }
        println!(
            "aur/{} {} (+{} {:.2}){}",
            h.name, h.version, h.votes, h.popularity, tags
        );
        if !h.description.is_empty() {
            println!("    {}", h.description);
        }
    }
    if repo_hits.is_empty() && aur_hits.is_empty() && repo_err.is_none() && aur_err.is_none() {
        println!("no matches.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_repo_output() {
        let raw = "core/bash 5.2-1 [installed]\n    The GNU Bourne Again shell\n\nextra/foo 1.0-2\n    Foo tool\n    continued\n";
        let hits = parse_repo(raw);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].repo, "core");
        assert_eq!(hits[0].name, "bash");
        assert_eq!(hits[0].description, "The GNU Bourne Again shell");
        assert_eq!(hits[1].description, "Foo tool continued");
    }
}
