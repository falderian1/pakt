//! Per-user systemd unit reconciliation via `systemctl --user`.
//! Never touches system units; no sudo required.

use crate::config::{Config, ServiceAction, ServiceSpec};
use crate::util::Res;
use std::collections::BTreeMap;
use std::process::Command;

#[derive(Debug, Clone)]
pub struct ServiceChange {
    pub action: ServiceAction,
    pub unit: String,
}

#[derive(Debug, Default)]
pub struct ServicePlan {
    pub changes: Vec<ServiceChange>,
    pub dirty: bool,
}

impl ServicePlan {
    pub fn summary(&self) -> String {
        self.changes
            .iter()
            .map(|c| format!("{} {}", crate::config::service_action_str(c.action), c.unit))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

fn user_systemctl(args: &[&str]) -> Result<std::process::Output, String> {
    Command::new("systemctl")
        .arg("--user")
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("cannot run systemctl --user: {e}"))
}

/// State reported by `systemctl --user is-enabled` (enabled/disabled/masked/static/not-found).
pub fn unit_state(unit: &str) -> Res<String> {
    let o = user_systemctl(&["is-enabled", "--", unit])?;
    let out = String::from_utf8_lossy(&o.stdout).trim().to_string();
    if !out.is_empty() {
        return Ok(out);
    }
    let err = String::from_utf8_lossy(&o.stderr);
    if err.contains("No such file") || err.contains("not found") || err.contains("not-loaded") {
        return Ok("not-found".into());
    }
    Err(format!("systemctl --user is-enabled {unit} failed: {}", err.trim()))
}

fn desired_change(action: ServiceAction, state: &str) -> bool {
    match action {
        ServiceAction::Enable => !matches!(state, "enabled" | "enabled-runtime"),
        ServiceAction::Disable => !matches!(state, "disabled" | "masked"),
        ServiceAction::Mask => state != "masked",
        ServiceAction::Unmask => state == "masked",
    }
}

/// Last declaration per unit wins.
fn desired_units(specs: &[ServiceSpec]) -> BTreeMap<String, ServiceAction> {
    let mut map = BTreeMap::new();
    for s in specs {
        map.insert(s.unit.clone(), s.action);
    }
    map
}

pub fn plan(cfg: &Config) -> Res<ServicePlan> {
    let mut p = ServicePlan::default();
    if cfg.services.is_empty() {
        return Ok(p);
    }
    for (unit, action) in desired_units(&cfg.services) {
        let state = unit_state(&unit)?;
        if desired_change(action, &state) {
            p.changes.push(ServiceChange { action, unit });
        }
    }
    p.dirty = !p.changes.is_empty();
    Ok(p)
}

pub fn print_plan(p: &ServicePlan) {
    for c in &p.changes {
        println!(
            "service   {} {} (user)",
            crate::config::service_action_str(c.action),
            c.unit
        );
    }
}

fn run_unit(action: &str, unit: &str) -> Res<()> {
    let mut args: Vec<&str> = vec![action];
    if matches!(action, "enable" | "disable") {
        args.push("--now");
    }
    args.push("--");
    args.push(unit);
    let o = user_systemctl(&args)?;
    if o.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&o.stderr);
        Err(format!(
            "systemctl --user {action} {unit} failed ({}): {}",
            o.status,
            err.trim()
        ))
    }
}

/// Apply only the changes still needed at call time.
pub fn apply(cfg: &Config) -> Res<()> {
    if cfg.services.is_empty() {
        return Ok(());
    }
    let p = plan(cfg)?;
    for c in &p.changes {
        let state = unit_state(&c.unit)?;
        match c.action {
            ServiceAction::Enable => {
                if state == "masked" {
                    run_unit("unmask", &c.unit)?;
                }
                run_unit("enable", &c.unit)?;
            }
            ServiceAction::Disable => {
                if state == "masked" {
                    continue;
                }
                run_unit("disable", &c.unit)?;
            }
            ServiceAction::Mask => {
                run_unit("mask", &c.unit)?;
            }
            ServiceAction::Unmask => {
                run_unit("unmask", &c.unit)?;
            }
        }
    }
    Ok(())
}
