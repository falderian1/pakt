//! `pakt list` (installed/latest versions, update markers, install dates)
//! and `pakt orphans` (unneeded dependency packages).

use crate::apply;
use crate::aur;
use crate::config;
use crate::pacman;
use crate::state::State;
use crate::util::{confirm, out, Res};
use crate::versions;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

fn month_num(m: &str) -> Option<u32> {
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    months.iter().position(|x| *x == m).map(|i| i as u32 + 1)
}

/// Compact a `pacman -Qi` date to `YYYY-MM-DD`. Handles both locale forms:
/// `Sat Nov 28 15:01:54 2026` (C) and `Sat 28 Nov 2026 03:01:54 PM +03`.
pub(crate) fn compact_date(raw: &str) -> String {
    let t: Vec<&str> = raw.split_whitespace().collect();
    if let Some(mi) = t.iter().position(|x| month_num(x).is_some()) {
        let m = month_num(t[mi]).unwrap();
        let day = t
            .get(mi + 1)
            .and_then(|x| x.parse::<u32>().ok())
            .filter(|d| (1..=31).contains(d))
            .or_else(|| {
                mi.checked_sub(1)
                    .and_then(|i| t.get(i))
                    .and_then(|x| x.parse::<u32>().ok())
                    .filter(|d| (1..=31).contains(d))
            });
        let year = t
            .iter()
            .find_map(|x| x.parse::<u32>().ok().filter(|y| (1970..=9999).contains(y)));
        if let (Some(d), Some(y)) = (day, year) {
            return format!("{y:04}-{m:02}-{d:02}");
        }
    }
    raw.trim().to_string()
}

struct Qi {
    dates: BTreeMap<String, String>,
    sizes: BTreeMap<String, u64>,
}

fn query_info() -> Res<Qi> {
    let o = out(Command::new("pacman").env("LC_ALL", "C").arg("-Qi"))?;
    let mut dates = BTreeMap::new();
    let mut sizes = BTreeMap::new();
    let mut name = String::new();
    let mut date = String::new();
    let mut size: u64 = 0;
    let mut flush = |name: &mut String, date: &mut String, size: &mut u64| {
        if !name.is_empty() {
            if !date.is_empty() {
                dates.insert(name.clone(), compact_date(date));
            }
            sizes.insert(name.clone(), *size);
        }
        name.clear();
        date.clear();
        *size = 0;
    };
    for line in o.lines().chain(std::iter::once("")) {
        if line.trim().is_empty() {
            flush(&mut name, &mut date, &mut size);
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let k = k.trim();
            let v = v.trim();
            match k {
                "Name" => name = v.to_string(),
                "Install Date" => date = v.to_string(),
                "Installed Size" => size = apply::parse_size(v),
                _ => {}
            }
        }
    }
    Ok(Qi { dates, sizes })
}

fn parse_name_version_blocks(o: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut name = String::new();
    let mut ver = String::new();
    let mut flush = |name: &mut String, ver: &mut String| {
        if !name.is_empty() && !ver.is_empty() {
            map.insert(std::mem::take(name), std::mem::take(ver));
        }
        name.clear();
        ver.clear();
    };
    for line in o.lines().chain(std::iter::once("")) {
        if line.trim().is_empty() {
            flush(&mut name, &mut ver);
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            match k.trim() {
                "Name" => name = v.trim().to_string(),
                "Version" => ver = v.trim().to_string(),
                _ => {}
            }
        }
    }
    map
}

fn repo_versions(names: &[String]) -> BTreeMap<String, String> {
    if names.is_empty() {
        return BTreeMap::new();
    }
    let o = Command::new("pacman")
        .env("LC_ALL", "C")
        .arg("-Si")
        .arg("--")
        .args(names)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    match o {
        // pacman exits non-zero if any one name is missing, but still prints
        // the info blocks for the names it did find.
        Ok(o) => parse_name_version_blocks(&String::from_utf8_lossy(&o.stdout)),
        Err(_) => BTreeMap::new(),
    }
}

pub(crate) struct Row {
    pub name: String,
    pub src: &'static str,
    pub installed: String,
    pub size: String,
    pub size_bytes: u64,
    pub latest: String,
    pub date: String,
    pub group: String,
    pub note: String,
    pub update: bool,
    pub missing: bool,
    pub pinned: bool,
}

fn pad(s: &str, w: usize) -> String {
    let n = s.chars().count();
    if n >= w {
        s.to_string()
    } else {
        format!("{s}{}", " ".repeat(w - n))
    }
}

fn print_table_opt(rows: &[Row], header: bool) {
    let w_name = rows.iter().map(|r| r.name.chars().count()).max().unwrap_or(4).max(4);
    let w_src = rows.iter().map(|r| r.src.chars().count()).max().unwrap_or(4).max(4);
    let w_inst = rows.iter().map(|r| r.installed.chars().count()).max().unwrap_or(9).max(9);
    let w_size = rows.iter().map(|r| r.size.chars().count()).max().unwrap_or(4).max(4);
    let w_latest = rows.iter().map(|r| r.latest.chars().count()).max().unwrap_or(6).max(6);
    let w_date = rows.iter().map(|r| r.date.chars().count()).max().unwrap_or(7).max(7);
    let w_grp = rows.iter().map(|r| r.group.chars().count()).max().unwrap_or(5).max(5);
    let widths = [w_name, w_src, w_inst, w_size, w_latest, w_date, w_grp];
    if header {
        let hdr = Row {
            name: "NAME".into(),
            src: "SRC",
            installed: "INSTALLED".into(),
            size: "SIZE".into(),
            latest: "LATEST".into(),
            date: "UPDATED".into(),
            group: "GROUP".into(),
            note: "NOTE".into(),
            size_bytes: 0,
            update: false,
            missing: false,
            pinned: false,
        };
        print_row(&hdr, &widths, "  ");
    }
    for r in rows {
        print_row(r, &widths, "  ");
    }
}

pub(crate) struct ListData {
    pub rows: Vec<Row>,
    pub undeclared: usize,
    pub orphans: usize,
}

struct Decl {
    tok: String,
    name: String,
    forced_aur: bool,
    pin: Option<String>,
    local: Option<Result<crate::local::LocalPkg, String>>,
}

/// Collect list rows for active declared packages (plus undeclared explicit when `all`).
pub(crate) fn gather(root: &Path, all: bool) -> Res<ListData> {
    let cfg = apply::load_config(root)?;
    let active = cfg.active()?;
    let installed = pacman::installed()?;
    let explicit = pacman::explicit()?;
    let repo_set = pacman::repo_names().unwrap_or_default();
    let qi = query_info()?;

    let mut decls: Vec<Decl> = Vec::new();
    let mut seen = BTreeSet::new();
    for tok in &active {
        if let Some(lp) = config::local_path(tok) {
            let dir = crate::local::expand_path(lp);
            let res = crate::local::read_pkgbuild(&dir);
            let name = match &res {
                Ok(p) => p.name.clone(),
                Err(_) => dir
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| lp.to_string()),
            };
            if seen.insert(name.clone()) {
                decls.push(Decl {
                    tok: tok.clone(),
                    name,
                    forced_aur: false,
                    pin: None,
                    local: Some(res),
                });
            }
        } else {
            let sp = config::spec(tok);
            if seen.insert(sp.name.to_string()) {
                decls.push(Decl {
                    tok: tok.clone(),
                    name: sp.name.to_string(),
                    forced_aur: sp.forced_aur,
                    pin: sp.version.map(String::from),
                    local: None,
                });
            }
        }
    }
    let name_by_tok: BTreeMap<&str, &str> = decls
        .iter()
        .map(|d| (d.tok.as_str(), d.name.as_str()))
        .collect();

    // Active group names per resolved package name.
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (u, _) in &cfg.uses {
        let Some((_, pkgs)) = cfg.groups.iter().find(|(g, _)| g == u) else { continue };
        for tok in pkgs {
            let name = name_by_tok
                .get(tok.as_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| config::resolved_name(tok));
            let e = groups.entry(name).or_default();
            if !e.iter().any(|g| g == u) {
                e.push(u.clone());
            }
        }
    }

    let mut declared: BTreeSet<String> = decls.iter().map(|d| d.name.clone()).collect();
    let mut repo_need: Vec<String> = Vec::new();
    let mut aur_need: Vec<String> = Vec::new();
    for d in &decls {
        if d.local.is_some() {
            continue;
        }
        if d.forced_aur || !repo_set.contains(&d.name) {
            aur_need.push(d.name.clone());
        } else {
            repo_need.push(d.name.clone());
        }
    }

    let mut undeclared: Vec<String> = Vec::new();
    if all {
        undeclared = explicit.iter().filter(|p| !declared.contains(*p)).cloned().collect();
        for n in &undeclared {
            if repo_set.contains(n) {
                repo_need.push(n.clone());
            } else {
                aur_need.push(n.clone());
            }
        }
    }
    let undeclared_count = explicit.iter().filter(|p| !declared.contains(*p)).count();
    let _ = &mut declared;

    let repo_latest = repo_versions(&repo_need);
    let (aur_latest, aur_err) = aur::rpc_versions(&aur_need);
    let aur_ok = aur_err.is_none();
    if let Some(e) = aur_err {
        eprintln!("pakt: warning: AUR version check failed ({e})");
    }

    let make_row = |name: &str,
                    forced_aur: bool,
                    pin: Option<&str>,
                    note_pre: &str,
                    local_latest: Option<String>,
                    local_err: bool|
     -> Row {
        let in_repo = repo_set.contains(name) && !forced_aur && local_latest.is_none() && !local_err;
        let src: &'static str = if local_latest.is_some() || local_err || member_local(&decls, name) {
            "local"
        } else if in_repo {
            "repo"
        } else if forced_aur {
            "aur"
        } else if !aur_ok {
            "?"
        } else if aur_latest.contains_key(name) {
            "aur"
        } else {
            "?"
        };
        let latest_raw = if src == "local" {
            local_latest.clone()
        } else if src == "repo" {
            repo_latest.get(name).cloned()
        } else if src == "aur" || src == "?" {
            aur_latest.get(name).cloned()
        } else {
            None
        };
        let inst = installed.get(name).cloned();
        let mut latest = latest_raw.clone().unwrap_or_else(|| "-".into());
        let mut update = false;
        if let (Some(i), Some(l)) = (&inst, &latest_raw) {
            if versions::version_cmp(l, i) == Ordering::Greater {
                update = true;
                latest.push_str(" ↑");
            }
        }
        let mut notes: Vec<String> = Vec::new();
        if !note_pre.is_empty() {
            notes.push(note_pre.to_string());
        }
        if let Some(v) = pin {
            notes.push(format!("pin={v}"));
        }
        if local_err {
            notes.push("recipe missing".into());
        }
        if src == "?" && !forced_aur && !local_err && local_latest.is_none() && !member_local(&decls, name) {
            notes.push("not in repo/AUR".into());
        }
        if inst.is_none() {
            notes.push("not installed".into());
        }
        let is_installed = inst.is_some();
        let size_bytes = if is_installed { qi.sizes.get(name).copied().unwrap_or(0) } else { 0 };
        Row {
            name: name.to_string(),
            src,
            installed: inst.unwrap_or_else(|| "-".into()),
            size: if is_installed { apply::human(size_bytes) } else { "-".into() },
            size_bytes,
            latest,
            date: qi.dates.get(name).cloned().unwrap_or_else(|| "-".into()),
            group: groups.get(name).map(|g| g.join(",")).unwrap_or_else(|| "-".into()),
            note: notes.join(", "),
            update,
            missing: !installed.contains_key(name),
            pinned: pin.is_some(),
        }
    };

    let mut rows: Vec<Row> = Vec::new();
    for d in &decls {
        let (local_latest, local_err) = match &d.local {
            Some(Ok(p)) => (Some(p.version.clone()), false),
            Some(Err(_)) => (None, true),
            None => (None, false),
        };
        rows.push(make_row(
            &d.name,
            d.forced_aur,
            d.pin.as_deref(),
            "",
            local_latest,
            local_err,
        ));
    }
    for name in &undeclared {
        rows.push(make_row(name, false, None, "undeclared", None, false));
    }
    Ok(ListData {
        rows,
        undeclared: undeclared_count,
        orphans: pacman::orphans().map(|v| v.len()).unwrap_or(0),
    })
}

fn member_local(decls: &[Decl], name: &str) -> bool {
    decls.iter().any(|d| d.local.is_some() && d.name == name)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum SortKey {
    Name,
    Src,
    Size,
    Installed,
    Latest,
    Updated,
    Group,
    Update,
}

impl SortKey {
    fn parse(s: &str) -> Option<SortKey> {
        Some(match s {
            "name" | "pkg" => SortKey::Name,
            "src" | "source" => SortKey::Src,
            "size" => SortKey::Size,
            "installed" | "version" => SortKey::Installed,
            "latest" => SortKey::Latest,
            "updated" | "date" => SortKey::Updated,
            "group" => SortKey::Group,
            "update" => SortKey::Update,
            _ => return None,
        })
    }

    /// Default sort direction: largest/newest first for size/date/update.
    fn default_desc(self) -> bool {
        matches!(self, SortKey::Size | SortKey::Updated | SortKey::Update)
    }
}

fn row_matches(r: &Row, q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    let q = q.to_lowercase();
    [&r.name, &r.installed, &r.latest, &r.group, &r.note, &r.date]
        .iter()
        .any(|v| v.to_lowercase().contains(&q))
        || r.src.to_lowercase().contains(&q)
}

fn sort_rows(rows: &mut [Row], key: SortKey, rev: bool) {
    let desc = key.default_desc() ^ rev;
    rows.sort_by(|a, b| {
        let o = match key {
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            SortKey::Src => a.src.cmp(b.src),
            SortKey::Size => a.size_bytes.cmp(&b.size_bytes),
            SortKey::Installed => a.installed.cmp(&b.installed),
            SortKey::Latest => a.latest.cmp(&b.latest),
            SortKey::Updated => a.date.cmp(&b.date),
            SortKey::Group => a.group.cmp(&b.group),
            SortKey::Update => a.update.cmp(&b.update),
        }
        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        if desc {
            o.reverse()
        } else {
            o
        }
    });
}

fn print_row(row: &Row, widths: &[usize], sep: &str) {
    let cells = [
        row.name.as_str(),
        row.src,
        row.installed.as_str(),
        row.size.as_str(),
        row.latest.as_str(),
        row.date.as_str(),
        row.group.as_str(),
    ];
    let mut line = String::new();
    for (i, c) in cells.iter().enumerate() {
        if i > 0 {
            line.push_str(sep);
        }
        line.push_str(&pad(c, widths[i]));
    }
    line.push_str(sep);
    line.push_str(&row.note);
    println!("{}", line.trim_end());
}

struct ListOpts {
    all: bool,
    src_filter: Option<&'static str>,
    updates: bool,
    missing: bool,
    pinned: bool,
    filter: Option<String>,
    sort: SortKey,
    rev: bool,
    limit: Option<usize>,
    no_header: bool,
    no_summary: bool,
    tsv: bool,
    json: bool,
}

fn take_val(rest: &[String], i: &mut usize, arg: &str) -> Res<String> {
    if let Some((_, v)) = arg.split_once('=') {
        return Ok(v.to_string());
    }
    *i += 1;
    rest.get(*i)
        .cloned()
        .ok_or_else(|| format!("list: {arg} needs a value"))
}

fn parse_list_opts(rest: &[String]) -> Res<ListOpts> {
    let mut o = ListOpts {
        all: false,
        src_filter: None,
        updates: false,
        missing: false,
        pinned: false,
        filter: None,
        sort: SortKey::Name,
        rev: false,
        limit: None,
        no_header: false,
        no_summary: false,
        tsv: false,
        json: false,
    };
    let mut i = 0;
    while i < rest.len() {
        let a = rest[i].as_str();
        match a.split_once('=').map(|x| x.0).unwrap_or(a) {
            "--all" | "-a" => o.all = true,
            "--repo" | "-R" => o.src_filter = Some("repo"),
            "--aur" | "-A" => o.src_filter = Some("aur"),
            "--local" | "-L" => o.src_filter = Some("local"),
            "--updates" | "-u" => o.updates = true,
            "--missing" => o.missing = true,
            "--pinned" => o.pinned = true,
            "-r" | "--reverse" => o.rev = true,
            "--no-header" | "--bare" => o.no_header = true,
            "--no-summary" | "-q" | "--quiet" => o.no_summary = true,
            "--tsv" => {
                o.tsv = true;
                o.no_header = true;
                o.no_summary = true;
            }
            "--json" => {
                o.json = true;
                o.no_header = true;
                o.no_summary = true;
            }
            "--filter" | "--grep" | "-f" => {
                let v = take_val(rest, &mut i, a)?;
                o.filter = Some(v);
            }
            "--sort" | "-s" => {
                let v = take_val(rest, &mut i, a)?;
                o.sort = SortKey::parse(&v).ok_or_else(|| {
                    format!("list: unknown sort key '{v}' (name, src, size, installed, latest, updated, group, update)")
                })?;
            }
            "--limit" | "--top" | "-n" => {
                let v = take_val(rest, &mut i, a)?;
                o.limit = Some(
                    v.parse::<usize>()
                        .map_err(|_| format!("list: invalid limit '{v}'"))?,
                );
            }
            x => return Err(format!("list: unknown option '{x}'")),
        }
        i += 1;
    }
    Ok(o)
}

/// `pakt list [--all] [--repo|--aur|--local] [--updates] [--missing] [--pinned]`
/// `          [--sort KEY] [--reverse] [--limit N] [--filter TEXT] [--tsv]`
pub fn list(root: &Path, rest: &[String]) -> Res<()> {
    // `--sort help` prints the valid keys and exits cleanly.
    for w in rest.windows(2) {
        if w[0] == "--sort" && w[1] == "help" {
            println!("sort keys: name, src, size, installed, latest, updated, group, update");
            return Ok(());
        }
    }
    if rest.iter().any(|a| a == "--sort=help") {
        println!("sort keys: name, src, size, installed, latest, updated, group, update");
        return Ok(());
    }
    let o = parse_list_opts(rest)?;
    let mut data = gather(root, o.all)?;
    let rows_all = std::mem::take(&mut data.rows);
    let mut rows = rows_all;
    if let Some(f) = o.src_filter {
        rows.retain(|r| r.src == f);
    }
    if o.updates {
        rows.retain(|r| r.update);
    }
    if o.missing {
        rows.retain(|r| r.missing);
    }
    if o.pinned {
        rows.retain(|r| r.pinned);
    }
    if let Some(ref q) = o.filter {
        rows.retain(|r| row_matches(r, q));
    }
    sort_rows(&mut rows, o.sort, o.rev);
    if let Some(n) = o.limit {
        rows.truncate(n);
    }

    if o.json {
        print_rows_json(&rows);
        return Ok(());
    }

    if o.tsv {
        for r in &rows {
            println!(
                "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                r.name, r.src, r.installed, r.size, r.latest, r.date, r.group, r.note
            );
        }
        return Ok(());
    }

    print_table_opt(&rows, !o.no_header);
    if o.no_summary {
        return Ok(());
    }

    let updates = rows.iter().filter(|r| r.update).count();
    let missing = rows.iter().filter(|r| r.missing).count();
    let pinned = rows.iter().filter(|r| r.pinned).count();
    let total_size: u64 = rows.iter().map(|r| r.size_bytes).sum();
    let mut summary = format!("{} package(s), {}", rows.len(), apply::human(total_size));
    if updates > 0 {
        summary.push_str(&format!(", {updates} update(s) available"));
    }
    if missing > 0 {
        summary.push_str(&format!(", {missing} not installed"));
    }
    if pinned > 0 {
        summary.push_str(&format!(", {pinned} pinned"));
    }
    println!("\n{summary}");

    if data.undeclared > 0 || data.orphans > 0 {
        let mut parts = Vec::new();
        if data.undeclared > 0 {
            parts.push(format!(
                "{} undeclared explicit package(s) (pakt prune -n)",
                data.undeclared
            ));
        }
        if data.orphans > 0 {
            parts.push(format!("{} orphaned dependency(ies) (pakt orphans)", data.orphans));
        }
        println!("note: {}", parts.join(", "));
    }
    Ok(())
}

/// JSON string escaping for `list --json`.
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

fn print_rows_json(rows: &[Row]) {
    println!("[");
    for (i, r) in rows.iter().enumerate() {
        let comma = if i + 1 == rows.len() { "" } else { "," };
        println!(
            "  {{\"name\":{},\"src\":{},\"installed\":{},\"size\":{},\"size_bytes\":{},\"latest\":{},\"date\":{},\"group\":{},\"note\":{},\"update\":{},\"missing\":{},\"pinned\":{}}}{}",
            json_escape(&r.name),
            json_escape(r.src),
            json_escape(&r.installed),
            json_escape(&r.size),
            r.size_bytes,
            json_escape(&r.latest),
            json_escape(&r.date),
            json_escape(&r.group),
            json_escape(&r.note),
            r.update,
            r.missing,
            r.pinned,
            comma
        );
    }
    println!("]");
}

/// `pakt orphans [-n|--dry-run] [--remove|-r] [-y|--yes]`
pub fn orphans(root: &Path, rest: &[String]) -> Res<()> {
    let mut remove = false;
    let mut yes = false;
    let mut dry = false;
    for a in rest {
        match a.as_str() {
            "--remove" | "-r" => remove = true,
            "-y" | "--yes" => yes = true,
            "-n" | "--dry-run" => dry = true,
            x => return Err(format!("orphans: unknown option '{x}'")),
        }
    }
    let installed = pacman::installed()?;
    let names = pacman::orphans()?;
    if names.is_empty() {
        println!("no orphaned packages.");
        return Ok(());
    }
    let qi = query_info()?;
    let total: u64 = names.iter().map(|n| qi.sizes.get(n).copied().unwrap_or(0)).sum();
    println!(
        "{} orphaned package(s), {}:",
        names.len(),
        apply::human(total)
    );
    let width = names.iter().map(|n| n.chars().count()).max().unwrap_or(0);
    for n in &names {
        let ver = installed.get(n).map(String::as_str).unwrap_or("?");
        let sz = qi.sizes.get(n).copied().unwrap_or(0);
        println!(
            "  {}  {}  {:>10}",
            pad(n, width),
            pad(ver, 22),
            apply::human(sz)
        );
    }
    if !remove {
        println!("\nremove with: pakt orphans --remove");
        return Ok(());
    }
    if dry {
        return Ok(());
    }
    if !confirm(&format!("Remove {} orphaned package(s)?", names.len()), yes) {
        println!("aborted.");
        return Ok(());
    }
    fs::create_dir_all(root).map_err(|e| format!("cannot create {}: {e}", root.display()))?;
    State::capture()?.save(&root.join("state.prev"))?;
    pacman::remove(&names)?;
    State::capture()?.save(&root.join("state"))?;
    println!("removed {} orphaned package(s).", names.len());
    Ok(())
}

fn package_fields(name: &str) -> Res<BTreeMap<String, String>> {
    let o = Command::new("pacman")
        .env("LC_ALL", "C")
        .arg("-Qi")
        .arg("--")
        .arg(name)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run pacman: {e}"))?;
    if !o.status.success() {
        return Err(format!("package '{name}' is not installed"));
    }
    let text = String::from_utf8_lossy(&o.stdout);
    let mut map = BTreeMap::new();
    let mut last = String::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            if !last.is_empty() {
                let e = map.entry(last.clone()).or_insert_with(String::new);
                if !e.is_empty() {
                    e.push(' ');
                }
                e.push_str(line.trim());
            }
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let k = k.trim().to_string();
            map.insert(k.clone(), v.trim().to_string());
            last = k;
        }
    }
    Ok(map)
}

fn parse_optional_deps(out: &str) -> Vec<(String, String)> {
    let mut result = Vec::new();
    let mut current = String::new();
    let mut in_opt = false;
    for line in out.lines() {
        if line.trim().is_empty() {
            in_opt = false;
            current.clear();
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') {
            if in_opt && !current.is_empty() {
                let t = line.trim();
                if !t.is_empty() && !t.contains("[installed]") {
                    result.push((current.clone(), t.to_string()));
                }
            }
            continue;
        }
        in_opt = false;
        if let Some((k, v)) = line.split_once(':') {
            match k.trim() {
                "Name" => current = v.trim().to_string(),
                "Optional Deps" => {
                    in_opt = true;
                    let t = v.trim();
                    if !t.is_empty() && !t.contains("[installed]") && !current.is_empty() {
                        result.push((current.clone(), t.to_string()));
                    }
                }
                _ => {}
            }
        }
    }
    result
}

/// Print missing optional dependencies for newly installed packages.
pub fn suggest_optional_deps(names: &[String]) -> Res<()> {
    if names.is_empty() {
        return Ok(());
    }
    let o = Command::new("pacman")
        .env("LC_ALL", "C")
        .arg("-Qi")
        .arg("--")
        .args(names)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run pacman: {e}"))?;
    if !o.status.success() {
        return Ok(());
    }
    let deps = parse_optional_deps(&String::from_utf8_lossy(&o.stdout));
    if deps.is_empty() {
        return Ok(());
    }
    println!("\noptional dependencies not installed:");
    for (pkg, opt) in deps.iter().take(25) {
        println!("  {pkg}: {opt}");
    }
    if deps.len() > 25 {
        println!("  ... {} more", deps.len() - 25);
    }
    Ok(())
}

/// `pakt why <pkg>...`: declaration/group, install reason, reverse and forward deps.
pub fn why(root: &Path, rest: &[String]) -> Res<()> {
    if rest.is_empty() {
        return Err("usage: pakt why <pkg>...".into());
    }
    let installed = pacman::installed()?;
    let cfg = apply::load_config(root).ok();
    let mut decls: BTreeMap<String, Vec<(String, String, bool)>> = BTreeMap::new();
    if let Some(c) = &cfg {
        let active_groups: BTreeSet<String> = c.use_names().iter().map(|s| s.to_string()).collect();
        for (g, pkgs) in &c.groups {
            for tok in pkgs {
                let name = config::resolved_name(tok);
                decls
                    .entry(name)
                    .or_default()
                    .push((g.clone(), tok.clone(), active_groups.contains(g)));
            }
        }
    }
    for raw in rest {
        let target = if installed.contains_key(raw) || decls.contains_key(raw) {
            raw.clone()
        } else {
            match apply::resolve_installed(raw) {
                Ok(n) => n,
                Err(_) => {
                    let matches: Vec<&String> = decls
                        .keys()
                        .filter(|k| k.starts_with(raw) || k.contains(raw))
                        .collect();
                    if matches.len() == 1 {
                        matches[0].clone()
                    } else {
                        return Err(format!("package '{raw}' is not installed or declared"));
                    }
                }
            }
        };
        println!("{target}");
        if let Some(entries) = decls.get(&target) {
            for (g, tok, active) in entries {
                println!(
                    "  declared: group {}{} (token {})",
                    g,
                    if *active { "" } else { " [inactive]" },
                    tok
                );
            }
        } else {
            println!("  declared: no");
        }
        match package_fields(&target) {
            Ok(fields) => {
                let ver = fields.get("Version").map(String::as_str).unwrap_or("?");
                let reason = fields.get("Install Reason").map(String::as_str).unwrap_or("?");
                println!("  installed: {ver} — {reason}");
                let req = fields.get("Required By").map(String::as_str).unwrap_or("None");
                println!("  required by: {req}");
                let dep = fields.get("Depends On").map(String::as_str).unwrap_or("None");
                println!("  depends on: {dep}");
                if let Some(opt) = fields.get("Optional Deps") {
                    if !opt.is_empty() {
                        println!("  optional deps: {opt}");
                    }
                }
            }
            Err(_) => println!("  installed: no"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_compact() {
        assert_eq!(compact_date("Sat 27 Dec 2026 01:00:00 PM +03"), "2026-12-27");
        assert_eq!(compact_date("Mon 28 Dec 2026 02:47:23 PM +03"), "2026-12-28");
        assert_eq!(compact_date("Sat Nov 28 15:01:54 2026"), "2026-11-28");
        assert_eq!(compact_date("Tue Dec  8 14:04:50 2026"), "2026-12-08");
        assert_eq!(compact_date("weird"), "weird");
    }

    #[test]
    fn parses_blocks() {
        let m = parse_name_version_blocks(
            "Repository      : extra\nName            : jq\nVersion         : 1.8.2-1\n\nName            : helix\nVersion         : 25.07-1\n",
        );
        assert_eq!(m.get("jq").map(String::as_str), Some("1.8.2-1"));
        assert_eq!(m.get("helix").map(String::as_str), Some("25.07-1"));
    }

    fn row(name: &str, src: &'static str, size: u64, date: &str) -> Row {
        Row {
            name: name.into(),
            src,
            installed: "1-1".into(),
            size: String::new(),
            size_bytes: size,
            latest: "1-1".into(),
            date: date.into(),
            group: "base".into(),
            note: String::new(),
            update: false,
            missing: false,
            pinned: false,
        }
    }

    #[test]
    fn parses_sort_keys_and_directions() {
        assert_eq!(SortKey::parse("size"), Some(SortKey::Size));
        assert_eq!(SortKey::parse("date"), Some(SortKey::Updated));
        assert_eq!(SortKey::parse("bogus"), None);
        assert!(SortKey::Size.default_desc());
        assert!(!SortKey::Name.default_desc());
    }

    #[test]
    fn sorts_and_filters_rows() {
        let mut rows = vec![
            row("jq", "repo", 100, "2026-01-02"),
            row("pakt", "local", 500, "2026-01-03"),
            row("floorp", "aur", 900, "2026-01-01"),
        ];
        sort_rows(&mut rows, SortKey::Size, false);
        assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["floorp", "pakt", "jq"]);
        sort_rows(&mut rows, SortKey::Size, true);
        assert_eq!(rows[0].name, "jq");
        sort_rows(&mut rows, SortKey::Updated, false);
        assert_eq!(rows[0].name, "pakt");
        assert!(row_matches(&rows[0], "LOCAL"));
        assert!(!row_matches(&rows[0], "repo"));
    }
}
