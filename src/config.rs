//! Parser, validator and text editor for `pakt.conf`.
//!
//! Grammar (line oriented, no quotes):
//!   use { base kde }
//!   group base {
//!     base linux linux-firmware
//!   }
//! `#` starts a comment. Tokens are separated by whitespace.

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub struct ConfigError {
    pub line: usize,
    pub message: String,
}

impl ConfigError {
    pub fn new(line: usize, message: impl Into<String>) -> Self {
        Self { line, message: message.into() }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            write!(f, "{}", self.message)
        } else {
            write!(f, "line {}: {}", self.line, self.message)
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub uses: Vec<(String, usize)>,
    pub groups: Vec<(String, Vec<String>)>,
    pub services: Vec<ServiceSpec>,
    pub aliases: Vec<(String, String)>,
    pub bashrc: Vec<String>,
    pub warnings: Vec<ConfigError>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ServiceAction {
    Enable,
    Disable,
    Mask,
    Unmask,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ServiceSpec {
    pub action: ServiceAction,
    pub unit: String,
}

impl Config {
    pub fn parse(src: &str) -> Result<Config, Vec<ConfigError>> {
        let mut errors = Vec::new();
        let mut warnings = Vec::new();
        let mut uses: Vec<(String, usize)> = Vec::new();
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        let mut services: Vec<ServiceSpec> = Vec::new();
        let mut aliases: Vec<(String, String)> = Vec::new();
        let mut bashrc: Vec<String> = Vec::new();
        let mut bashrc_depth: i32 = 0;

        #[derive(Clone)]
        enum St {
            Top,
            Use(usize),
            Group(usize, usize), // group index, open line
            Services(usize),
            Aliases(usize),
            Bashrc(usize),
        }
        let mut st = St::Top;

        let add_use = |name: &str, line: usize, uses: &mut Vec<(String, usize)>, errors: &mut Vec<ConfigError>| {
            if !valid_name(name, true) {
                errors.push(ConfigError::new(line, format!("invalid group name '{name}'")));
            } else if uses.iter().any(|(g, _)| g == name) {
                errors.push(ConfigError::new(line, format!("group '{name}' listed twice in use")));
            } else {
                uses.push((name.to_string(), line));
            }
        };
        let add_pkg = |tok: &str, line: usize, gi: usize, groups: &mut Vec<(String, Vec<String>)>, errors: &mut Vec<ConfigError>, warnings: &mut Vec<ConfigError>| {
            if let Err(msg) = validate_pkg(tok) {
                errors.push(ConfigError::new(line, msg));
            } else if groups[gi].1.iter().any(|p| p == tok) {
                warnings.push(ConfigError::new(line, format!("duplicate package '{tok}' in group '{}'", groups[gi].0)));
            } else {
                groups[gi].1.push(tok.to_string());
            }
        };

        for (i, raw) in src.lines().enumerate() {
            let line = i + 1;
            // Raw line-oriented blocks: aliases / bashrc.
            match &st {
                St::Aliases(open) => {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() || trimmed.starts_with('#') {
                        continue;
                    }
                    if trimmed == "}" {
                        st = St::Top;
                        continue;
                    }
                    match parse_alias_line(trimmed) {
                        Ok((name, value)) => {
                            if let Some((_, old)) = aliases.iter().find(|(n, _)| n == &name) {
                                warnings.push(ConfigError::new(
                                    line,
                                    format!("alias '{name}' redefined (was '{old}')"),
                                ));
                                aliases.retain(|(n, _)| n != &name);
                            }
                            aliases.push((name, value));
                        }
                        Err(msg) => errors.push(ConfigError::new(line, msg)),
                    }
                    let _ = open;
                    continue;
                }
                St::Bashrc(open) => {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if trimmed == "}" && bashrc_depth == 0 {
                        st = St::Top;
                        continue;
                    }
                    bashrc_depth = (bashrc_depth + brace_delta(trimmed)).max(0);
                    bashrc.push(raw.trim_end().to_string());
                    let _ = open;
                    continue;
                }
                St::Services(open) => {
                    let code = strip_comment(raw);
                    let toks = tokenize(code);
                    if toks.is_empty() {
                        continue;
                    }
                    if toks[0] == "}" {
                        st = St::Top;
                        if toks.len() > 1 {
                            errors.push(ConfigError::new(line, "trailing tokens after '}'"));
                        }
                        continue;
                    }
                    let action = match parse_service_action(&toks[0]) {
                        Some(a) => a,
                        None => {
                            errors.push(ConfigError::new(
                                line,
                                format!(
                                    "unknown service action '{}' (expected enable, disable, mask, unmask)",
                                    toks[0]
                                ),
                            ));
                            continue;
                        }
                    };
                    if toks.len() < 2 {
                        errors.push(ConfigError::new(line, format!("service '{}' needs a unit name", toks[0])));
                    }
                    for u in toks.iter().skip(1) {
                        if !valid_unit(u) {
                            errors.push(ConfigError::new(line, format!("invalid unit name '{u}'")));
                        } else {
                            services.push(ServiceSpec { action, unit: u.clone() });
                        }
                    }
                    let _ = open;
                    continue;
                }
                _ => {}
            }

            let code = strip_comment(raw);
            let toks = tokenize(code);
            if toks.is_empty() {
                continue;
            }
            let mut k = 0usize;
            while k < toks.len() {
                match st.clone() {
                    St::Top => {
                        match toks[k].as_str() {
                            "use" => {
                                k += 1;
                                if toks.get(k).map(String::as_str) != Some("{") {
                                    errors.push(ConfigError::new(line, "expected '{' after 'use'"));
                                    break;
                                }
                                k += 1;
                                st = St::Use(line);
                            }
                            "group" => {
                                k += 1;
                                let name = match toks.get(k) {
                                    Some(n) => n.clone(),
                                    None => {
                                        errors.push(ConfigError::new(line, "expected group name after 'group'"));
                                        break;
                                    }
                                };
                                if !valid_name(&name, true) {
                                    errors.push(ConfigError::new(line, format!("invalid group name '{name}'")));
                                }
                                k += 1;
                                if toks.get(k).map(String::as_str) != Some("{") {
                                    errors.push(ConfigError::new(line, format!("expected '{{' after group '{name}'")));
                                    break;
                                }
                                k += 1;
                                if groups.iter().any(|(g, _)| g == &name) {
                                    errors.push(ConfigError::new(line, format!("group '{name}' defined twice")));
                                    // still consume its body into a throwaway group so the rest parses
                                    groups.push((format!("\u{0}{name}"), Vec::new()));
                                } else {
                                    groups.push((name, Vec::new()));
                                }
                                st = St::Group(groups.len() - 1, line);
                            }
                            "services" | "aliases" | "bashrc" => {
                                let block = toks[k].as_str();
                                k += 1;
                                if toks.get(k).map(String::as_str) != Some("{") {
                                    errors.push(ConfigError::new(line, format!("expected '{{' after '{block}'")));
                                    break;
                                }
                                k += 1;
                                st = match block {
                                    "services" => St::Services(line),
                                    "aliases" => St::Aliases(line),
                                    _ => St::Bashrc(line),
                                };
                                if k < toks.len() {
                                    // Allow single-line empty blocks: `aliases { }`
                                    if toks.get(k).map(String::as_str) == Some("}") {
                                        st = St::Top;
                                        k += 1;
                                        if k < toks.len() {
                                            errors.push(ConfigError::new(line, "trailing tokens after '}'"));
                                            break;
                                        }
                                    } else {
                                        errors.push(ConfigError::new(line, format!("'{block}' block must start on its own line")));
                                        break;
                                    }
                                }
                            }
                            other => {
                                errors.push(ConfigError::new(line, format!("unknown keyword '{other}' (expected 'use', 'group', 'services', 'aliases' or 'bashrc')")));
                                break;
                            }
                        }
                    }
                    St::Use(open) => {
                        while k < toks.len() {
                            let t = &toks[k];
                            if t == "}" {
                                k += 1;
                                st = St::Top;
                                if k < toks.len() {
                                    errors.push(ConfigError::new(line, "trailing tokens after '}'"));
                                    break;
                                }
                                break;
                            }
                            add_use(t, line, &mut uses, &mut errors);
                            k += 1;
                        }
                        let _ = open;
                    }
                    St::Group(gi, open) => {
                        while k < toks.len() {
                            let t = &toks[k];
                            if t == "}" {
                                k += 1;
                                st = St::Top;
                                if k < toks.len() {
                                    errors.push(ConfigError::new(line, "trailing tokens after '}'"));
                                    break;
                                }
                                break;
                            }
                            add_pkg(t, line, gi, &mut groups, &mut errors, &mut warnings);
                            k += 1;
                        }
                        let _ = open;
                    }
                    St::Services(_) | St::Aliases(_) | St::Bashrc(_) => {
                        // handled by the raw-block branch above; unreachable here
                        break;
                    }
                }
            }
        }
        match st {
            St::Use(open) => errors.push(ConfigError::new(open, "unbalanced '{': 'use' block is never closed")),
            St::Group(_, open) => errors.push(ConfigError::new(open, "unbalanced '{': group block is never closed")),
            St::Services(open) => errors.push(ConfigError::new(open, "unbalanced '{': 'services' block is never closed")),
            St::Aliases(open) => errors.push(ConfigError::new(open, "unbalanced '{': 'aliases' block is never closed")),
            St::Bashrc(open) => errors.push(ConfigError::new(open, "unbalanced '{': 'bashrc' block is never closed")),
            St::Top => {}
        }

        // semantic checks
        for (u, line) in &uses {
            if !groups.iter().any(|(g, _)| g == u) {
                let defined: Vec<&str> = groups.iter().filter(|(g, _)| !g.starts_with('\u{0}')).map(|(g, _)| g.as_str()).collect();
                errors.push(ConfigError::new(*line, format!("unknown group '{u}' in use (defined: {})", defined.join(", "))));
            }
        }
        // drop throwaway duplicate groups
        groups.retain(|(g, _)| !g.starts_with('\u{0}'));
        for (g, pkgs) in &groups {
            if pkgs.is_empty() {
                warnings.push(ConfigError::new(0, format!("group '{g}' is empty")));
            }
        }
        // dedupe warnings should not repeat the same message
        warnings.dedup_by(|a, b| a.line == b.line && a.message == b.message);

        if errors.is_empty() {
            Ok(Config { uses, groups, services, aliases, bashrc, warnings })
        } else {
            Err(errors)
        }
    }

    pub fn use_names(&self) -> Vec<&str> {
        self.uses.iter().map(|(g, _)| g.as_str()).collect()
    }

    pub fn group(&self, name: &str) -> Option<&[String]> {
        self.groups.iter().find(|(g, _)| g == name).map(|(_, p)| p.as_slice())
    }

    /// Packages in the active groups (order preserved, deduped by real package name).
    pub fn active(&self) -> Result<Vec<String>, String> {
        if self.uses.is_empty() {
            return Err("no 'use' statement: nothing is managed".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        for (u, _) in &self.uses {
            let Some((_, pkgs)) = self.groups.iter().find(|(g, _)| g == u) else { continue };
            for p in pkgs {
                let key = token_key(p);
                if seen.insert(key) {
                    out.push(p.clone());
                }
            }
        }
        if out.is_empty() {
            return Err("active groups contain no packages".into());
        }
        Ok(out)
    }
}

/// Strip an `aur:` force prefix.
pub fn split_aur(tok: &str) -> (bool, &str) {
    match tok.strip_prefix("aur:") {
        Some(rest) => (true, rest),
        None => (false, tok),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spec<'a> {
    pub forced_aur: bool,
    pub name: &'a str,
    pub version: Option<&'a str>,
}

/// Parse a package token: `[aur:]name[=version]`.
pub fn spec(tok: &str) -> Spec<'_> {
    let (forced_aur, rest) = split_aur(tok);
    match rest.split_once('=') {
        Some((name, version)) => Spec { forced_aur, name, version: Some(version) },
        None => Spec { forced_aur, name: rest, version: None },
    }
}

/// Real package name without `aur:` prefix and `=version` pin.
pub fn pkg_name(tok: &str) -> &str {
    spec(tok).name
}

/// Path of a `local:<dir>` token.
pub fn local_path(tok: &str) -> Option<&str> {
    tok.strip_prefix("local:")
}

/// Dedupe key for active/group editing: raw token for `local:...`, real name otherwise.
pub fn token_key(tok: &str) -> String {
    if local_path(tok).is_some() {
        tok.to_string()
    } else {
        pkg_name(tok).to_string()
    }
}

/// Resolved package name (reads PKGBUILD for `local:` tokens).
pub fn resolved_name(tok: &str) -> String {
    crate::local::token_name(tok)
}

pub fn valid_name(s: &str, allow_dash: bool) -> bool {
    !s.is_empty()
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || (allow_dash && c == '-'))
        && !s.starts_with('-')
}

fn parse_service_action(s: &str) -> Option<ServiceAction> {
    Some(match s {
        "enable" => ServiceAction::Enable,
        "disable" => ServiceAction::Disable,
        "mask" => ServiceAction::Mask,
        "unmask" => ServiceAction::Unmask,
        _ => return None,
    })
}

fn valid_unit(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '_' | '.' | ':' | '-'))
}

/// Net `{`/`}` balance of a bashrc line, ignoring braces inside
/// quotes and `#` comments (a `#` at a word boundary).
fn brace_delta(line: &str) -> i32 {
    let mut d = 0;
    let mut sq = false;
    let mut dq = false;
    let mut escaped = false;
    let mut word_start = true;
    for c in line.chars() {
        if escaped {
            escaped = false;
            word_start = false;
            continue;
        }
        if sq {
            if c == '\'' {
                sq = false;
            }
            word_start = false;
            continue;
        }
        if dq {
            match c {
                '\\' => escaped = true,
                '"' => dq = false,
                _ => {}
            }
            word_start = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
            word_start = false;
            continue;
        }
        if c == '#' && word_start {
            break;
        }
        match c {
            '\'' => sq = true,
            '"' => dq = true,
            '{' => d += 1,
            '}' => d -= 1,
            _ => {}
        }
        word_start =
            c.is_whitespace() || matches!(c, ';' | '|' | '&' | '(' | ')' | '{' | '}');
    }
    d
}

fn parse_alias_line(line: &str) -> Result<(String, String), String> {
    let Some((name, value)) = line.split_once('=') else {
        return Err("expected alias NAME=VALUE".into());
    };
    let name = name.trim();
    let value = value.trim();
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        || name.starts_with('-')
    {
        return Err(format!("invalid alias name '{name}'"));
    }
    if value.is_empty() {
        return Err(format!("alias '{name}' has an empty value"));
    }
    Ok((name.to_string(), value.to_string()))
}

pub fn service_action_str(a: ServiceAction) -> &'static str {
    match a {
        ServiceAction::Enable => "enable",
        ServiceAction::Disable => "disable",
        ServiceAction::Mask => "mask",
        ServiceAction::Unmask => "unmask",
    }
}

pub fn validate_pkg(tok: &str) -> Result<(), String> {
    if tok.is_empty() {
        return Err("empty package name".into());
    }
    if let Some(path) = local_path(tok) {
        if path.is_empty() {
            return Err("missing path after 'local:'".into());
        }
        if path.starts_with('-') {
            return Err(format!("invalid local package '{tok}'"));
        }
        if !path.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '~' | '.' | '_' | '+' | '-')) {
            return Err(format!("invalid local package path '{path}': bad character"));
        }
        return Ok(());
    }
    let (forced_aur, rest) = split_aur(tok);
    let _ = forced_aur;
    if rest.is_empty() {
        return Err("missing package name after 'aur:'".into());
    }
    if rest.matches('=').count() > 1 {
        return Err(format!("invalid package '{tok}': more than one '='"));
    }
    let sp = spec(tok);
    let name = sp.name;
    if name.is_empty() {
        return Err(format!("invalid package '{tok}': missing package name"));
    }
    if name.contains(':') {
        return Err(format!("invalid package '{tok}': ':' only allowed as a leading 'aur:' prefix"));
    }
    if name.starts_with('-') || name.starts_with('.') {
        return Err(format!("invalid package '{tok}'"));
    }
    if !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '_' | '+' | '-')) {
        return Err(format!("invalid package '{tok}': bad character in name"));
    }
    if let Some(ver) = sp.version {
        if ver.is_empty() {
            return Err(format!("invalid package '{tok}': empty version after '='"));
        }
        if !ver.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '.' | '_' | '+' | '-' | ':' | '~')) {
            return Err(format!("invalid package '{tok}': bad character in version"));
        }
    }
    Ok(())
}

fn strip_comment(line: &str) -> &str {
    match line.find('#') {
        Some(i) => &line[..i],
        None => line,
    }
}

fn tokenize(code: &str) -> Vec<String> {
    let mut toks = Vec::new();
    let mut cur = String::new();
    for c in code.chars() {
        match c {
            '{' | '}' => {
                if !cur.is_empty() {
                    toks.push(std::mem::take(&mut cur));
                }
                toks.push(c.to_string());
            }
            c if c.is_whitespace() => {
                if !cur.is_empty() {
                    toks.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        toks.push(cur);
    }
    toks
}

// ---------------------------------------------------------------------------
// In-place editing helpers (line based, keeps comments and layout)
// ---------------------------------------------------------------------------

fn leading_ws(s: &str) -> &str {
    let n = s.len() - s.trim_start().len();
    &s[..n]
}

/// Replace the `use { ... }` statement with the given active groups.
/// Keeps comments found in the replaced statement.
pub fn edit_use(src: &str, groups: &[String]) -> String {
    let mut lines: Vec<String> = src.lines().map(String::from).collect();
    let new_stmt = format!("use {{ {} }}", groups.join(" "));
    let mut start = None;
    let mut end = None;
    for (i, l) in lines.iter().enumerate() {
        let t = tokenize(strip_comment(l));
        if t.first().map(String::as_str) == Some("use") {
            start = Some(i);
            // find the closing brace, same line or later
            let mut found = t.iter().any(|x| x == "}");
            let mut j = i;
            while !found && j + 1 < lines.len() {
                j += 1;
                found = tokenize(strip_comment(&lines[j])).iter().any(|x| x == "}");
            }
            end = Some(j);
            break;
        }
    }
    match (start, end) {
        (Some(s), Some(e)) => {
            let indent = leading_ws(&lines[s]).to_string();
            let mut repl: Vec<String> = Vec::new();
            let inline = lines[s].find('#').map(|i| lines[s][i..].trim_end().to_string());
            let mut stmt = format!("{indent}{new_stmt}");
            if let Some(c) = inline {
                stmt.push_str("  ");
                stmt.push_str(&c);
            }
            repl.push(stmt);
            for l in lines.iter().take(e + 1).skip(s + 1) {
                if let Some(i) = l.find('#') {
                    let c = l[i..].trim_end();
                    if !c.is_empty() {
                        repl.push(format!("{indent}{c}"));
                    }
                }
            }
            lines.splice(s..=e, repl);
        }
        _ => {
            lines.insert(0, new_stmt);
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Append packages to an existing group. Returns Err if the group does not exist.
pub fn edit_add(src: &str, group: &str, new_pkgs: &[String]) -> Result<(String, usize), String> {
    let mut lines: Vec<String> = src.lines().map(String::from).collect();
    if !valid_name(group, true) {
        return Err(format!("invalid group name '{group}'"));
    }
    let cfg = Config::parse(src).map_err(|e| e.iter().map(|x| x.to_string()).collect::<Vec<_>>().join("; "))?;
    let existing: std::collections::BTreeSet<String> = cfg
        .group(group)
        .unwrap_or(&[])
        .iter()
        .map(|p| token_key(p))
        .collect();
    let add: Vec<String> = new_pkgs
        .iter()
        .filter(|p| validate_pkg(p).is_ok() && !existing.contains(&token_key(p)))
        .cloned()
        .collect();
    let added = add.len();
    if add.is_empty() {
        return Ok((src.to_string(), 0));
    }
    let header = match lines.iter().position(|l| {
        let t = tokenize(strip_comment(l));
        t.len() >= 3 && t[0] == "group" && t[1] == group && t[2] == "{"
    }) {
        Some(h) => h,
        None => {
            // group does not exist yet: append a new block
            let mut out = src.trim_end().to_string();
            out.push_str(&format!("\n\ngroup {group} {{\n  {}\n}}\n", add.join(" ")));
            return Ok((out, added));
        }
    };

    let htoks = tokenize(strip_comment(&lines[header]));
    if let Some(close) = htoks.iter().position(|t| t == "}") {
        // single-line group: expand to a proper block, one package per line
        let indent = leading_ws(&lines[header]).to_string();
        let pkg_indent = format!("{indent}  ");
        let mut block: Vec<String> = Vec::new();
        block.push(format!("{indent}group {group} {{"));
        for t in htoks[3..close].iter().filter(|t| *t != "{").chain(add.iter()) {
            block.push(format!("{pkg_indent}{t}"));
        }
        block.push(format!("{indent}}}"));
        lines.splice(header..=header, block);
    } else {
        // multi-line block: find closing brace line, append one package per line
        let mut close_line = None;
        for (i, l) in lines.iter().enumerate().skip(header + 1) {
            if tokenize(strip_comment(l)).first().map(String::as_str) == Some("}") {
                close_line = Some(i);
                break;
            }
        }
        let close_line = close_line.ok_or_else(|| format!("group '{group}' has no closing '}}'"))?;
        let foot_indent = leading_ws(&lines[close_line]).to_string();
        let pkg_indent = format!("{foot_indent}  ");
        let new_lines: Vec<String> = add.iter().map(|p| format!("{pkg_indent}{p}")).collect();
        lines.splice(close_line..close_line, new_lines);
    }
    let mut out = lines.join("\n");
    out.push('\n');
    Ok((out, added))
}

/// Remove packages (matched by real name, so `aur:foo` is removed by `foo` too).
/// Returns the new text and number of tokens removed.
fn token_is_target(tok: &str, targets: &std::collections::BTreeSet<String>) -> bool {
    if let Some(lp) = local_path(tok) {
        if let Some(n) = crate::local::quick_name(lp) {
            if targets.contains(&n) {
                return true;
            }
        }
        if targets.contains(tok) {
            return true;
        }
        // Target given as `local:<another-path>` resolving to same package name.
        for t in targets {
            if let Some(other) = local_path(t) {
                if let Some(n) = crate::local::quick_name(other) {
                    if Some(n) == crate::local::quick_name(lp) {
                        return true;
                    }
                }
            }
        }
        return false;
    }
    targets.contains(pkg_name(tok))
}

pub fn edit_remove(src: &str, targets: &[String]) -> Result<(String, usize), String> {
    let targets: std::collections::BTreeSet<String> = targets.iter().map(|t| pkg_name(t).to_string()).collect();
    let mut removed = 0usize;
    let mut out_lines = Vec::new();
    let mut in_group = false;
    let mut in_block = false;
    for line in src.lines() {
        if in_block {
            out_lines.push(line.to_string());
            if line.trim() == "}" {
                in_block = false;
            }
            continue;
        }
        let (code, comment) = match line.find('#') {
            Some(i) => (&line[..i], Some(&line[i..])),
            None => (line, None),
        };
        let toks = tokenize(code);
        if toks.is_empty() {
            out_lines.push(line.to_string());
            continue;
        }
        let first = toks.first().map(String::as_str).unwrap_or("");
        if !in_group && matches!(first, "services" | "aliases" | "bashrc") {
            out_lines.push(line.to_string());
            if !toks.iter().any(|t| t == "}") {
                in_block = true;
            }
            continue;
        }
        let is_use = !in_group && first == "use";
        let is_group_header = !in_group && first == "group";
        let is_close = in_group && first == "}";
        let mut single_line_group = false;
        if is_group_header && toks.iter().any(|t| t == "}") {
            single_line_group = true;
        }

        if is_use || is_close {
            out_lines.push(line.to_string());
            if is_close {
                in_group = false;
            }
            continue;
        }

        // collect tokens that may be removed
        let ws = leading_ws(line);
        let mut kept: Vec<String> = Vec::new();
        let start_idx = if is_group_header || single_line_group { 3.min(toks.len()) } else { 0 };
        for (idx, t) in toks.iter().enumerate() {
            if t == "{" || t == "}" {
                kept.push(t.clone());
                continue;
            }
            if idx < start_idx {
                kept.push(t.clone());
                continue;
            }
            if token_is_target(t, &targets) {
                removed += 1;
            } else {
                kept.push(t.clone());
            }
        }
        if kept.len() == toks.len() {
            out_lines.push(line.to_string());
        } else {
            // rebuild line, keep comment
            let mut s = format!("{ws}{}", kept.join(" "));
            if let Some(c) = comment {
                s.push(' ');
                s.push_str(c);
            }
            if !is_group_header && !single_line_group {
                // plain content line: empty content line is kept as blank
                if kept.is_empty() {
                    out_lines.push(String::new());
                } else {
                    out_lines.push(s);
                }
            } else {
                out_lines.push(s);
            }
        }
        if is_group_header {
            // opening brace on header; if single line it is closed already
            in_group = !single_line_group;
        }
    }
    if removed == 0 {
        return Err(format!("not found in config: {}", targets.iter().cloned().collect::<Vec<_>>().join(" ")));
    }
    let mut out = out_lines.join("\n");
    out.push('\n');
    Ok((out, removed))
}

/// Set or clear (`version = None`) the version pin of `name` wherever it appears.
/// Keeps `aur:` prefix and comments. Returns the new text and number of tokens changed.
pub fn edit_pin(src: &str, name: &str, version: Option<&str>) -> Result<(String, usize), String> {
    let mut changed = 0usize;
    let mut out_lines = Vec::new();
    let mut in_group = false;
    let mut in_block = false;
    for line in src.lines() {
        if in_block {
            out_lines.push(line.to_string());
            if line.trim() == "}" {
                in_block = false;
            }
            continue;
        }
        let (code, comment) = match line.find('#') {
            Some(i) => (&line[..i], Some(&line[i..])),
            None => (line, None),
        };
        let toks = tokenize(code);
        if toks.is_empty() {
            out_lines.push(line.to_string());
            continue;
        }
        let first = toks.first().map(String::as_str).unwrap_or("");
        if !in_group && matches!(first, "services" | "aliases" | "bashrc") {
            out_lines.push(line.to_string());
            if !toks.iter().any(|t| t == "}") {
                in_block = true;
            }
            continue;
        }
        let is_use = !in_group && first == "use";
        let is_group_header = !in_group && first == "group";
        let is_close = in_group && first == "}";
        let single_line_group = is_group_header && toks.iter().any(|t| t == "}");
        if is_use || is_close {
            out_lines.push(line.to_string());
            if is_close {
                in_group = false;
            }
            continue;
        }
        let ws = leading_ws(line);
        let start_idx = if is_group_header { 3.min(toks.len()) } else { 0 };
        let mut rebuilt = Vec::new();
        let mut line_changed = false;
        for (idx, t) in toks.iter().enumerate() {
            if t == "{" || t == "}" || idx < start_idx {
                rebuilt.push(t.clone());
                continue;
            }
            let sp = spec(t);
            if sp.name == name {
                let prefix = if sp.forced_aur && !name.starts_with("aur:") { "aur:" } else { "" };
                let nv = match version {
                    Some(v) => format!("{prefix}{name}={v}"),
                    None => format!("{prefix}{name}"),
                };
                if &nv != t {
                    changed += 1;
                    line_changed = true;
                }
                rebuilt.push(nv);
            } else {
                rebuilt.push(t.clone());
            }
        }
        if line_changed {
            let mut s = format!("{ws}{}", rebuilt.join(" "));
            if let Some(c) = comment {
                s.push(' ');
                s.push_str(c);
            }
            out_lines.push(s);
        } else {
            out_lines.push(line.to_string());
        }
        if is_group_header {
            in_group = !single_line_group;
        }
    }
    if changed == 0 {
        return Err(format!("package '{name}' not found in config (or already has that version)"));
    }
    let mut out = out_lines.join("\n");
    out.push('\n');
    Ok((out, changed))
}


// ---------------------------------------------------------------------------
// Formatter
// ---------------------------------------------------------------------------

/// Canonical `.conf` layout: 2-space indent, single spaces between package
/// tokens, lines wrapped at 88 columns, `use { ... }` on one line, at most one
/// blank line in a row. Comments, order, pins and duplicates kept. `bashrc`
/// blocks are preserved verbatim (shell functions must not be reflowed).
pub fn format(src: &str) -> Result<String, Vec<ConfigError>> {
    Config::parse(src)?;

    #[derive(PartialEq)]
    enum St {
        Top,
        Group,
        Services,
        Aliases,
        Bashrc(i32),
    }

    fn flush(out: &mut Vec<String>, blank: &mut bool) {
        if *blank && !out.is_empty() {
            out.push(String::new());
        }
        *blank = false;
    }

    fn wrap_tokens(out: &mut Vec<String>, blank: &mut bool, indent: &str, tokens: &[&str], sep: &str) {
        let mut line = String::new();
        for t in tokens {
            let extra = if line.is_empty() { 0 } else { sep.len() } + t.len();
            if !line.is_empty() && indent.len() + line.len() + extra > 88 {
                flush(out, blank);
                out.push(format!("{indent}{line}"));
                line = String::new();
            }
            if !line.is_empty() {
                line.push_str(sep);
            }
            line.push_str(t);
        }
        if !line.is_empty() {
            flush(out, blank);
            out.push(format!("{indent}{line}"));
        }
    }

    let mut out: Vec<String> = Vec::new();
    let mut blank = false;
    let mut st = St::Top;

    for raw in src.lines() {
        let line = raw.trim_end();
        let t = line.trim();
        match st {
            St::Bashrc(depth) => {
                out.push(line.to_string());
                let d = (depth + brace_delta(t)).max(0);
                if t == "}" && d == 0 {
                    st = St::Top;
                } else {
                    st = St::Bashrc(d);
                }
                continue;
            }
            _ => {}
        }
        if t.is_empty() {
            blank = true;
            continue;
        }
        if t.starts_with('#') {
            flush(&mut out, &mut blank);
            let indent = if st == St::Top { "" } else { "  " };
            out.push(format!("{indent}{t}"));
            continue;
        }
        if t == "}" {
            flush(&mut out, &mut blank);
            out.push("}".to_string());
            st = St::Top;
            continue;
        }
        match st {
            St::Top => {
                let head = t.split_whitespace().next().unwrap_or("");
                let inner = t
                    .strip_prefix(head)
                    .unwrap_or("")
                    .trim()
                    .trim_start_matches('{')
                    .trim_end_matches('}')
                    .trim();
                let mut toks: Vec<&str> = Vec::new();
                if !inner.is_empty() {
                    toks.extend(inner.split_whitespace());
                }
                flush(&mut out, &mut blank);
                let closed = t.ends_with('}');
                match head {
                    "use" => {
                        let mut l = String::from("use {");
                        for tk in &toks {
                            l.push(' ');
                            l.push_str(tk);
                        }
                        l.push_str(" }");
                        out.push(l);
                    }
                    "group" => {
                        let toks = if closed { &toks[..toks.len().saturating_sub(1)] } else { &toks[..] };
                        if closed {
                            out.push(format!("group {} {{ }}", toks.join(" ")));
                        } else {
                            out.push(format!("group {} {{", toks.join(" ")));
                            st = St::Group;
                        }
                    }
                    "services" | "aliases" | "bashrc" => {
                        let toks = if closed { &toks[..toks.len().saturating_sub(1)] } else { &toks[..] };
                        if closed && toks.is_empty() {
                            out.push(format!("{head} {{ }}"));
                        } else {
                            out.push(format!("{head} {{"));
                            st = match head {
                                "services" => St::Services,
                                "aliases" => St::Aliases,
                                _ => {
                                    let d = 1 + toks.iter().map(|x| brace_delta(x)).sum::<i32>();
                                    if d <= 0 {
                                        st = St::Top;
                                    } else {
                                        st = St::Bashrc(d);
                                    }
                                    continue;
                                }
                            };
                            if !toks.is_empty() {
                                let sep = if head == "aliases" { " " } else { " " };
                                wrap_tokens(&mut out, &mut blank, "  ", toks, sep);
                            }
                        }
                    }
                    _ => out.push(t.to_string()),
                }
            }
            St::Group => {
                let toks: Vec<&str> = t.split_whitespace().collect();
                wrap_tokens(&mut out, &mut blank, "  ", &toks, " ");
            }
            St::Services => {
                let toks: Vec<&str> = t.split_whitespace().collect();
                wrap_tokens(&mut out, &mut blank, "  ", &toks, " ");
            }
            St::Aliases => {
                flush(&mut out, &mut blank);
                out.push(format!("  {}", t.split_whitespace().collect::<Vec<_>>().join(" ")));
            }
            St::Bashrc(_) => unreachable!(),
        }
    }
    while out.last().map(|l| l.is_empty()).unwrap_or(false) {
        out.pop();
    }
    let mut s = out.join("\n");
    s.push('\n');
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"
# my config
use { base kde }   # active

group base {
  base linux linux-firmware   # core
  base-devel
}

group kde {
  plasma-desktop sddm
}

group empty {
}

group aur {
  aur:spotify spotify
}
"#;

    #[test]
    fn parses_valid() {
        let c = Config::parse(SAMPLE).unwrap();
        assert_eq!(c.use_names(), vec!["base", "kde"]);
        assert_eq!(c.group("base").unwrap().len(), 4);
        assert!(c.warnings.iter().any(|w| w.message.contains("empty")));
        let active = c.active().unwrap();
        assert_eq!(
            active,
            vec!["base", "linux", "linux-firmware", "base-devel", "plasma-desktop", "sddm"]
        );
    }

    #[test]
    fn multiline_use() {
        let c = Config::parse("use {\n base\n kde\n}\ngroup base { a }\ngroup kde { b }\n").unwrap();
        assert_eq!(c.use_names(), vec!["base", "kde"]);
    }

    #[test]
    fn reports_multiple_errors() {
        let src = "use { base gnmo }\ngroup base {\n a b\n";
        let errs = Config::parse(src).unwrap_err();
        assert!(errs.iter().any(|e| e.message.contains("unknown group 'gnmo'")));
        assert!(errs.iter().any(|e| e.message.contains("unbalanced")));
    }

    #[test]
    fn rejects_bad_tokens() {
        let errs = Config::parse("use { base }\ngroup base {\n a b;c aur:\n -x\n}\n").unwrap_err();
        assert_eq!(errs.len(), 3);
    }

    #[test]
    fn rejects_unknown_keyword_and_trailing() {
        let errs = Config::parse("gruop x { a }\nuse { base } extra\ngroup base { a }\n").unwrap_err();
        assert!(errs.iter().any(|e| e.message.contains("unknown keyword")));
        assert!(errs.iter().any(|e| e.message.contains("trailing tokens")));
    }

    #[test]
    fn rejects_duplicate_group_and_use() {
        let errs = Config::parse("use { base base }\ngroup base { a }\ngroup base { b }\n").unwrap_err();
        assert!(errs.iter().any(|e| e.message.contains("twice in use")));
        assert!(errs.iter().any(|e| e.message.contains("defined twice")));
    }

    #[test]
    fn active_requires_use() {
        let c = Config::parse("group base { a }\n").unwrap();
        assert!(c.active().is_err());
    }

    #[test]
    fn dedupes_across_active_groups() {
        let c = Config::parse("use { a b }\ngroup a { x aur:y }\ngroup b { x y }\n").unwrap();
        assert_eq!(c.active().unwrap(), vec!["x", "aur:y"]);
    }

    #[test]
    fn edit_use_replaces_block() {
        let src = "use { base kde }\ngroup base { a }\ngroup gnome { b }\n";
        let out = edit_use(src, &["base".into(), "gnome".into()]);
        assert!(out.starts_with("use { base gnome }\n"));
        assert!(Config::parse(&out).is_ok());
        let multi = "use {\n base\n kde\n}\ngroup base { a }\n";
        let out = edit_use(multi, &["base".into()]);
        assert_eq!(out.lines().next().unwrap(), "use { base }");
        assert!(!out.contains("kde"));
    }

    #[test]
    fn edit_use_inserts_when_missing() {
        let out = edit_use("group base { a }\n", &["base".into()]);
        assert_eq!(out.lines().next().unwrap(), "use { base }");
    }

    #[test]
    fn edit_add_appends_and_skips_dupes() {
        let src = "use { base }\ngroup base {\n  a\n}\n";
        let (out, n) = edit_add(src, "base", &["b".into(), "a".into()]).unwrap();
        assert_eq!(n, 1);
        let c = Config::parse(&out).unwrap();
        assert_eq!(c.group("base").unwrap(), &["a".to_string(), "b".to_string()]);
        // unknown group is created on demand
        let (out, n) = edit_add(src, "extra", &["x".into()]).unwrap();
        assert_eq!(n, 1);
        let c = Config::parse(&out).unwrap();
        assert_eq!(c.group("extra").unwrap(), &["x".to_string()]);
    }

    #[test]
    fn edit_add_single_line_group() {
        let (out, n) = edit_add("use { base }\ngroup base { a }\n", "base", &["b".into()]).unwrap();
        assert_eq!(n, 1);
        let c = Config::parse(&out).unwrap();
        assert_eq!(c.group("base").unwrap(), &["a".to_string(), "b".to_string()]);
    }

    #[test]
    fn edit_remove_keeps_comments() {
        let src = "use { base }\ngroup base {\n  a b   # keep this\n  aur:c\n}\n";
        let (out, n) = edit_remove(src, &["b".into(), "c".into()]).unwrap();
        assert_eq!(n, 2);
        assert!(out.contains("# keep this"));
        let c = Config::parse(&out).unwrap();
        assert_eq!(c.group("base").unwrap(), &["a".to_string()]);
        assert!(edit_remove(src, &["zzz".into()]).is_err());
    }

    #[test]
    fn edit_remove_single_line_group() {
        let (out, n) = edit_remove("use { base }\ngroup base { a b }\n", &["a".into()]).unwrap();
        assert_eq!(n, 1);
        let c = Config::parse(&out).unwrap();
        assert_eq!(c.group("base").unwrap(), &["b".to_string()]);
    }
    #[test]
    fn local_tokens_validate_and_edit() {
        assert!(validate_pkg("local:~/Projects/ai-apps/pakt").is_ok());
        assert!(validate_pkg("local:/srv/pkg-dir").is_ok());
        assert!(validate_pkg("local:").is_err());
        assert!(validate_pkg("local:-bad").is_err());
        assert!(validate_pkg("local:/a b").is_err());
        let src = "use { base }\ngroup base {\n  base\n  local:/tmp/pgx\n}\n";
        let (out, n) = edit_add(src, "base", &["local:/tmp/pgx".to_string()]).unwrap();
        assert_eq!(n, 0, "duplicate local token skipped");
        assert_eq!(out, src);
        let (out, n) = edit_remove(src, &["pgx".to_string()]).unwrap();
        assert_eq!(n, 1);
        assert!(!out.contains("local:"));
        let (out, n) = edit_remove(src, &["local:/tmp/pgx".to_string()]).unwrap();
        assert_eq!(n, 1);
        assert!(!out.contains("local:"));
    }

    #[test]
    fn version_pins_parse() {
        let c = Config::parse("use { base }\ngroup base {\n  jq=1.8.1-2 helix aur:spotify=1.2-1\n}\n").unwrap();
        let pk = c.group("base").unwrap();
        assert_eq!(pk.len(), 3);
        let s = spec(&pk[0]);
        assert_eq!((s.name, s.version), ("jq", Some("1.8.1-2")));
        let s = spec(&pk[2]);
        assert!(s.forced_aur);
        assert_eq!((s.name, s.version), ("spotify", Some("1.2-1")));
        assert_eq!(pkg_name(&pk[2]), "spotify");
        assert!(validate_pkg("jq=").is_err());
        assert!(validate_pkg("jq=1=2").is_err());
        assert!(validate_pkg("jq=1.0/2").is_err());
        assert!(validate_pkg("jq=1:2.0-3").is_ok());
    }

    #[test]
    fn edit_pin_and_unpin() {
        let src = "use { base }\ngroup base {\n  jq helix=25.01-1   # tools\n  aur:spotify\n}\n";
        let (out, n) = edit_pin(src, "jq", Some("1.8.1-2")).unwrap();
        assert_eq!(n, 1);
        assert!(out.contains("jq=1.8.1-2 helix=25.01-1 # tools"));
        let (out, n) = edit_pin(&out, "helix", None).unwrap();
        assert_eq!(n, 1);
        assert!(out.contains("jq=1.8.1-2 helix"));
        assert!(out.contains("# tools"));
        let (out, n) = edit_pin(&out, "spotify", Some("1.2-1")).unwrap();
        assert_eq!(n, 1);
        assert!(out.contains("aur:spotify=1.2-1"));
        let (out, n) = edit_pin(&out, "spotify", None).unwrap();
        assert_eq!(n, 1);
        assert!(out.contains("aur:spotify\n"));
        assert!(edit_pin(&out, "spotify", None).is_err());
        // pinned tokens are removed by plain name
        let (out, n) = edit_remove(src, &["helix".into()]).unwrap();
        assert_eq!(n, 1);
        assert!(!out.contains("helix"));
    }

    #[test]
    fn parses_services_aliases_bashrc() {
        let src = "use { base }\ngroup base { a }\nservices {\n  enable docker.service\n  disable bluetooth\n  mask bad@.service\n}\naliases {\n  ll=ls -l\n  gs=git status\n}\nbashrc {\n  export EDITOR=helix\n  alias_room=$(echo hi)\n}\n";
        let c = Config::parse(src).unwrap();
        assert_eq!(c.services.len(), 3);
        assert_eq!(c.services[0].action, ServiceAction::Enable);
        assert_eq!(c.services[0].unit, "docker.service");
        assert_eq!(c.services[1].action, ServiceAction::Disable);
        assert_eq!(c.services[2].action, ServiceAction::Mask);
        assert_eq!(c.aliases, vec![("ll".into(), "ls -l".into()), ("gs".into(), "git status".into())]);
        assert_eq!(c.bashrc, vec!["  export EDITOR=helix", "  alias_room=$(echo hi)"]);
        assert!(Config::parse("services {\n enable\n}\n").is_err());
        assert!(Config::parse("services {\n start foo\n}\n").is_err());
        assert!(Config::parse("aliases {\n not-an-alias\n}\n").is_err());
    }

    #[test]
    fn bashrc_functions_do_not_close_block() {
        let src = "bashrc {\nfoo() {\n  echo hi\n}\n# }\nbar() {\n  echo \"}\"\n}\nexport PATH=\"$HOME/.bun/bin:$PATH\"\n}\nservices {\n  enable docker.service\n}\n";
        let c = Config::parse(src).unwrap();
        assert_eq!(
            c.bashrc,
            vec![
                "foo() {",
                "  echo hi",
                "}",
                "# }",
                "bar() {",
                "  echo \"}\"",
                "}",
                "export PATH=\"$HOME/.bun/bin:$PATH\"",
            ]
        );
        assert_eq!(c.services.len(), 1);
        assert_eq!(c.services[0].unit, "docker.service");
    }

    #[test]
    fn edits_skip_extra_blocks() {
        let src = "use { base }\ngroup base {\n  a\n}\nservices {\n  enable a.service\n}\naliases {\n  a=echo a\n}\nbashrc {\n  a=1\n}\n";
        // Removing a must not touch service/alias/bashrc lines that mention a.
        let (out, n) = edit_remove(src, &["a".into()]).unwrap();
        assert_eq!(n, 1);
        assert!(out.contains("enable a.service"));
        assert!(out.contains("a=echo a"));
        assert!(out.contains("a=1"));
        let c = Config::parse(&out).unwrap();
        assert_eq!(c.group("base").unwrap().len(), 0);
    }

    #[test]
    fn edit_use_preserves_comments() {
        let src = "# top\nuse { base }  # active groups\ngroup base { a }\n";
        let out = edit_use(src, &["base".into(), "kde".into()]);
        assert!(out.contains("use { base kde }  # active groups"));
        assert!(out.contains("# top"));
        let src2 = "use {\n  # keep me\n  base\n}\ngroup base { a }\n";
        let out2 = edit_use(src2, &["base".into()]);
        assert!(out2.contains("# keep me"));
        assert!(out2.contains("use { base }"));
    }
}
