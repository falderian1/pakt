//! Flat state files: `~/.pakt/state` and `~/.pakt/state.prev`.
//!
//! Format: one line per package: `<name>\t<version>\tE|D` (explicit or dependency).

use crate::pacman;
use crate::util::{lines, Res};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct Pkg {
    pub name: String,
    pub version: String,
    pub explicit: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub packages: BTreeMap<String, Pkg>,
}

impl State {
    /// Snapshot the live pacman database.
    pub fn capture() -> Res<State> {
        let installed = pacman::installed()?;
        let explicit = pacman::explicit()?;
        let mut packages = BTreeMap::new();
        for (name, version) in installed {
            let explicit = explicit.contains(&name);
            packages.insert(name.clone(), Pkg { name, version, explicit });
        }
        Ok(State { packages })
    }

    pub fn render(&self) -> String {
        let mut s = String::new();
        for p in self.packages.values() {
            s.push_str(&format!("{}\t{}\t{}\n", p.name, p.version, if p.explicit { 'E' } else { 'D' }));
        }
        s
    }

    pub fn parse(text: &str) -> State {
        let mut packages = BTreeMap::new();
        for l in lines(text) {
            let mut it = l.split('\t');
            let (Some(name), Some(version)) = (it.next(), it.next()) else { continue };
            let explicit = it.next().map(|m| m == "E").unwrap_or(true);
            packages.insert(name.to_string(), Pkg { name: name.to_string(), version: version.to_string(), explicit });
        }
        State { packages }
    }

    pub fn load(path: &Path) -> Res<State> {
        let text = fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        Ok(State::parse(&text))
    }

    pub fn save(&self, path: &Path) -> Res<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        fs::write(path, self.render()).map_err(|e| format!("cannot write {}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let text = "base\t3-4\tE\nbash\t5.2-1\tE\nglibc\t2.41-1\tD\n";
        let s = State::parse(text);
        assert_eq!(s.packages.len(), 3);
        assert!(!s.packages["glibc"].explicit);
        assert_eq!(s.render(), text);
    }
}
