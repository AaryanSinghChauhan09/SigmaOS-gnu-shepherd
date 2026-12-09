//! gnu-shepherd — service status parser, dependency graph, and
//! backend dispatch for the shepherd daemon.
//!
//! Models `shepherd`/`shepherdctl status` output, service state
//! transitions, and `(requirement ...)` dependencies extracted from
//! shepherd service definitions.
#![forbid(unsafe_code)]
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command, ExitStatus};

/// Locate a backend binary on PATH or in sbin dirs.
pub fn find_backend(name: &str) -> Option<String> {
    let mut cands = vec![name.to_string()];
    for d in [
        "/usr/sbin",
        "/sbin",
        "/usr/bin",
        "/usr/local/sbin",
        "/usr/local/bin",
    ] {
        cands.push(format!("{d}/{name}"));
    }
    cands.into_iter().find(|c| PathBuf::from(c).exists())
}

/// Run backend with args.
pub fn run_backend(name: &str, args: &[OsString]) -> std::io::Result<Option<ExitStatus>> {
    match find_backend(name) {
        Some(b) => Ok(Some(Command::new(b).args(args).status()?)),
        None => Ok(None),
    }
}

// ---------- shepherd status model ----------

/// Service lifecycle state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ServiceState {
    /// Stopped, will be started on demand or by dependencies.
    Stopped,
    /// Currently starting (transient).
    Starting,
    /// Actively running.
    Running,
    /// Stopping (transient).
    Stopping,
    /// Failed; will retry per restart policy.
    Failed,
    /// Disabled — not managed until enabled.
    Disabled,
    Unknown,
}

impl ServiceState {
    fn parse(s: &str) -> Self {
        let s = s.trim().to_lowercase();
        match s.as_str() {
            "stopped" | "one-shot" => ServiceState::Stopped,
            "starting" | "start" => ServiceState::Starting,
            "running" => ServiceState::Running,
            "stopping" | "stop" => ServiceState::Stopping,
            "failed" | "exited" | "terminated" => ServiceState::Failed,
            "disabled" => ServiceState::Disabled,
            _ => ServiceState::Unknown,
        }
    }
}

/// One service entry from `shepherd status` output.
#[derive(Debug, Clone, PartialEq)]
pub struct Service {
    pub name: String,
    pub state: ServiceState,
    /// PID when running, if reported.
    pub pid: Option<u32>,
    /// Extra status text (e.g. `running (pid: 123)`).
    pub detail: String,
}

/// Parse `shepherd status` / `shepherdctl status` output.
///
/// Tolerant format covering common layouts:
/// ```text
/// Service root is running
///   root
///   sshd: running (pid: 1234)
///   cron: stopped
/// ```
/// or `Status of service sshd: running (pid: 1234)`.
pub fn parse_status(text: &str) -> Vec<Service> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty()
            || line.starts_with('#')
            || line.to_lowercase().starts_with("service root")
            || line.eq_ignore_ascii_case("status")
        {
            continue;
        }
        // "Status of service NAME: STATE (detail)" form
        if let Some(rest) = line
            .strip_prefix("Status of service ")
            .or_else(|| line.strip_prefix("status of service "))
        {
            if let Some((name, detail)) = rest.split_once(':') {
                let detail = detail.trim();
                let (state_word, _) = detail.split_once(' ').unwrap_or((detail, ""));
                out.push(Service {
                    name: name.trim().to_string(),
                    state: ServiceState::parse(state_word),
                    pid: extract_pid(detail),
                    detail: detail.to_string(),
                });
                continue;
            }
        }
        // "NAME: state (detail)" indented form
        if let Some((name, detail)) = line.split_once(':') {
            let name = name.trim();
            let detail = detail.trim();
            // skip lines without a recognizable state word
            let (state_word, _) = detail.split_once(' ').unwrap_or((detail, ""));
            let state = ServiceState::parse(state_word);
            if state != ServiceState::Unknown || detail.eq_ignore_ascii_case("stopped") {
                out.push(Service {
                    name: name.to_string(),
                    state,
                    pid: extract_pid(detail),
                    detail: detail.to_string(),
                });
            }
        }
    }
    out
}

fn extract_pid(detail: &str) -> Option<u32> {
    // "(pid: 1234)" or "pid 1234"
    for pat in ["pid: ", "pid "] {
        if let Some(pos) = detail.find(pat) {
            let rest = &detail[pos + pat.len()..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(p) = digits.parse() {
                return Some(p);
            }
        }
    }
    None
}

// ---------- service dependency model ----------

/// Dependency edges extracted from shepherd `(service ...)` forms or
/// a simple `requirement` list.
#[derive(Debug, Default)]
pub struct ServiceGraph {
    /// service → services it requires to start.
    pub requires: BTreeMap<String, BTreeSet<String>>,
    /// service → services that require it (reverse edges).
    pub required_by: BTreeMap<String, BTreeSet<String>>,
}

impl ServiceGraph {
    pub fn add_requirement(&mut self, service: &str, dep: &str) {
        self.requires
            .entry(service.to_string())
            .or_default()
            .insert(dep.to_string());
        self.required_by
            .entry(dep.to_string())
            .or_default()
            .insert(service.to_string());
    }

    /// Transitive requirements of `service` (excluding itself).
    pub fn closure(&self, service: &str) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let mut stack: Vec<String> = self
            .requires
            .get(service)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default();
        while let Some(s) = stack.pop() {
            if seen.insert(s.clone()) {
                if let Some(deps) = self.requires.get(&s) {
                    stack.extend(deps.iter().cloned());
                }
            }
        }
        seen.remove(service);
        seen
    }

    /// Services that (transitively) require `service`.
    pub fn dependents(&self, service: &str) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let mut stack: Vec<String> = self
            .required_by
            .get(service)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default();
        while let Some(s) = stack.pop() {
            if seen.insert(s.clone()) {
                if let Some(parents) = self.required_by.get(&s) {
                    stack.extend(parents.iter().cloned());
                }
            }
        }
        seen.remove(service);
        seen
    }

    /// Start-order: services with no unmet requirements first.
    /// Returns topological order (deps before dependents); cycles are
    /// broken by insertion order.
    pub fn start_order(&self) -> Vec<String> {
        let mut indeg: BTreeMap<String, usize> = BTreeMap::new();
        for (svc, deps) in &self.requires {
            indeg.entry(svc.clone()).or_insert(0);
            for d in deps {
                indeg.entry(d.clone()).or_insert(0);
            }
        }
        // edge dep -> svc means svc waits for dep
        let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (svc, deps) in &self.requires {
            for d in deps {
                edges.entry(d.clone()).or_default().push(svc.clone());
                *indeg.get_mut(svc).unwrap() += 1;
            }
        }
        let mut ready: Vec<String> = indeg
            .iter()
            .filter(|(_, &d)| d == 0)
            .map(|(s, _)| s.clone())
            .collect();
        ready.sort();
        let mut order = Vec::new();
        while let Some(s) = ready.pop() {
            // pop from end = reverse sorted; acceptable deterministic order
            order.push(s.clone());
            if let Some(next) = edges.get(&s) {
                for n in next {
                    if let Some(d) = indeg.get_mut(n) {
                        *d -= 1;
                        if *d == 0 {
                            ready.push(n.clone());
                        }
                    }
                }
            }
        }
        // append any cycle leftovers
        for (s, d) in &indeg {
            if *d > 0 && !order.contains(s) {
                order.push(s.clone());
            }
        }
        order
    }
}

/// Extract `(requirement ...)` deps from a shepherd service
/// definition (Scheme-ish): `(service (requirement '(a b)) ...)`.
/// Very tolerant: finds `requirement` followed by a quoted list.
pub fn extract_requirements(definition: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = definition;
    while let Some(pos) = rest.find("requirement") {
        rest = &rest[pos + "requirement".len()..];
        // find quoted list '(a b c) or (a b c)
        let Some(q1) = rest.find('\'').or_else(|| rest.find('(')) else {
            break;
        };
        let after = &rest[q1 + 1..];
        // collect atoms until matching close
        let mut depth = 1i32;
        let mut end = 0usize;
        for (i, c) in after.char_indices() {
            match c {
                '(' | '\'' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = i;
                        break;
                    }
                }
                _ => {}
            }
        }
        if end == 0 {
            break;
        }
        let inner = &after[..end];
        for atom in inner.split(|c: char| c.is_whitespace() || c == '(' || c == ')' || c == '\'') {
            let atom = atom.trim();
            if !atom.is_empty()
                && atom
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
            {
                out.push(atom.to_string());
            }
        }
        rest = &after[end..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_colon_status() {
        let text = "Service root is running\n  root\n  sshd: running (pid: 1234)\n  cron: stopped\n  net: failed (exit 1)\n";
        let svcs = parse_status(text);
        assert_eq!(svcs.len(), 3);
        assert_eq!(svcs[0].name, "sshd");
        assert_eq!(svcs[0].state, ServiceState::Running);
        assert_eq!(svcs[0].pid, Some(1234));
        assert_eq!(svcs[1].state, ServiceState::Stopped);
        assert_eq!(svcs[2].state, ServiceState::Failed);
    }

    #[test]
    fn parse_status_of_service() {
        let text = "Status of service nginx: running (pid: 42)\nStatus of service db: stopped\n";
        let svcs = parse_status(text);
        assert_eq!(svcs.len(), 2);
        assert_eq!(svcs[0].name, "nginx");
        assert_eq!(svcs[0].pid, Some(42));
        assert_eq!(svcs[1].state, ServiceState::Stopped);
    }

    #[test]
    fn graph_closure_and_dependents() {
        let mut g = ServiceGraph::default();
        g.add_requirement("web", "db");
        g.add_requirement("web", "cache");
        g.add_requirement("db", "storage");
        let cl = g.closure("web");
        assert!(cl.contains("db") && cl.contains("cache") && cl.contains("storage"));
        assert!(!cl.contains("web"));
        let deps = g.dependents("storage");
        assert!(deps.contains("db") && deps.contains("web"));
    }

    #[test]
    fn start_order_topological() {
        let mut g = ServiceGraph::default();
        g.add_requirement("web", "db");
        g.add_requirement("db", "storage");
        let order = g.start_order();
        let pos = |s: &str| order.iter().position(|x| x == s).unwrap();
        assert!(pos("storage") < pos("db"));
        assert!(pos("db") < pos("web"));
    }

    #[test]
    fn extract_requirements_scheme() {
        let def = "(service (requirement '(db storage)) (start #~(fork)))";
        let reqs = extract_requirements(def);
        assert!(reqs.contains(&"db".to_string()));
        assert!(reqs.contains(&"storage".to_string()));
    }
}
