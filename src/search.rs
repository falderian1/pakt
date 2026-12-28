//! `pakt search`: search official repos (pacman -Ss) and the AUR (RPC v5).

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

/// `pakt search [--aur|--repo] <term>...`
pub fn cmd(root: &Path, rest: &[String]) -> Res<()> {
    let mut want_aur = true;
    let mut want_repo = true;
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
            x if x.starts_with('-') => return Err(format!("search: unknown option '{x}'")),
            x => terms.push(x.to_string()),
        }
    }
    if terms.is_empty() {
        return Err("usage: pakt search [--aur|--repo] <term>...".into());
    }
    let _ = root;

    let mut status_err = None;
    if want_repo {
        if let Err(e) = pacman::search(&terms) {
            status_err = Some(e);
        }
    }

    if want_aur {
        match aur_search(&terms) {
            Ok(hits) => {
                let installed: BTreeSet<String> = if hits.is_empty() {
                    BTreeSet::new()
                } else {
                    pacman::installed().map(|m| m.keys().cloned().collect()).unwrap_or_default()
                };
                for h in hits {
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
            }
            Err(e) => {
                if status_err.is_some() {
                    return Err(format!("{e}; official search also failed"));
                }
                eprintln!("pakt: warning: {e}");
            }
        }
    }

    if let Some(e) = status_err {
        if want_aur {
            // AUR results were still printed; report the repo search failure.
            eprintln!("pakt: warning: repo search failed: {e}");
            return Ok(());
        }
        return Err(e);
    }
    Ok(())
}
