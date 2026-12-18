use super::{Analysis, Finding, Input, baseline, display_path, ratchet};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Command;

const RULES: [(&str, &str); 5] = [
    (
        "PERF001",
        "Repeated retain then push: count visits before compacting writes; preserve ordering and intermediate effects.",
    ),
    (
        "PERF002",
        "Repeated full slot reduction: count actual searches and scanned slots; compare indexed lookup including upkeep and ties.",
    ),
    (
        "PERF014",
        "Filtering before a limited page and continuation can still exhaust the source. Bound visits without dropping matches.",
    ),
    (
        "ARCH017",
        "At least two same-module tail calls forward all plain arguments in order through private intermediates. Check callers, coercions and API boundaries before collapsing a layer.",
    ),
    (
        "ARCH023",
        "One inherent impl contains separate groups of receiver methods linked by named self fields or direct self calls. Check other impls, shared protocols and invariants before extraction.",
    ),
];

#[derive(Default)]
pub(super) struct Options {
    pub root: Option<PathBuf>,
    report: Option<PathBuf>,
    json: bool,
    view: String,
    explain: Option<(&'static str, &'static str)>,
    base: Option<String>,
    semantic: Option<String>,
}

impl Options {
    pub fn parse(args: impl Iterator<Item = String>) -> Result<Self, String> {
        let mut opts = Self::default();
        let mut args = args.peekable();
        while let Some(arg) = args.next() {
            let value = |args: &mut std::iter::Peekable<_>| {
                args.next_if(|s: &String| !s.starts_with("--") && !s.is_empty())
            };
            let required = |v: Option<String>| v.ok_or_else(|| format!("missing value for {arg}"));
            match arg.as_str() {
                "--root" if opts.root.is_none() => {
                    opts.root = Some(required(value(&mut args))?.into())
                }
                "--report" if opts.report.is_none() => {
                    opts.report = Some(required(value(&mut args))?.into())
                }
                "--format" if !opts.json && value(&mut args).as_deref() == Some("json") => {
                    opts.json = true
                }
                "--diff" if opts.base.is_none() => {
                    opts.base = Some(value(&mut args).unwrap_or_else(|| "HEAD".into()))
                }
                "--explain" if opts.explain.is_none() => {
                    let id = required(value(&mut args))?;
                    opts.explain = Some(
                        RULES
                            .into_iter()
                            .find(|(rule, _)| *rule == id)
                            .ok_or_else(|| format!("unknown rule {id}"))?,
                    );
                }
                "--quick" | "--architecture" | "--complexity" | "--performance" | "--semantic"
                    if opts.view.is_empty() =>
                {
                    if arg == "--semantic" {
                        opts.semantic = Some(value(&mut args).unwrap_or_else(|| "mc-core".into()));
                    }
                    opts.view = arg;
                }
                _ => return Err(format!("invalid option {arg:?}")),
            }
        }
        if opts.base.is_some()
            && matches!(
                opts.view.as_str(),
                "--quick" | "--semantic" | "--performance"
            )
        {
            return Err(
                "--diff requires the full syntax scan; use --diff [tree] without that view".into(),
            );
        }
        if let Some((rule, _)) = opts.explain
            && !opts.includes(rule)
        {
            return Err(format!("{rule} outside selected view"));
        }
        Ok(opts)
    }

    fn includes(&self, rule: &str) -> bool {
        !matches!(self.view.as_str(), "--quick" | "--performance") || rule.starts_with("PERF")
    }

    pub fn analyze(self, root: &Path, mut failures: Vec<Finding>) -> Result<(), i32> {
        if !self.json {
            println!("Krasnokamen code-health report ({})\n", root.display());
        }
        let mut input = Input {
            tree: None,
            structure: self.includes("ARCH017"),
            text: !self.json && self.view.is_empty() && self.explain.is_none(),
        };
        let analysis = ratchet::check(root, &ratchet::CEILINGS, &mut failures, &mut input);
        let mut document = analysis.document();
        if let Some((rule, why)) = self.explain {
            document["explanation"] = json!({"rule":rule,"confidence":"syntax","reason":why});
        }
        if analysis_complete(&document) {
            if let Some(rev) = &self.base {
                match comparison(root, rev, &document) {
                    Ok(diff) => document["diff"] = diff,
                    Err(e) => {
                        document["complete"] = false.into();
                        failures.push(Finding {
                            path: root.to_owned(),
                            line: 0,
                            message: format!("cannot compare base {rev}: {e}"),
                        });
                    }
                }
            }
            if let Some(package) = &self.semantic {
                match semantic_graph(root, package) {
                    Ok(graph) => {
                        document["semantic"] =
                            json!({"package":package,"provider":"cargo-modules","uses_dot":graph})
                    }
                    Err(e) => {
                        document["complete"] = false.into();
                        failures.push(Finding {
                            path: root.to_owned(),
                            line: 0,
                            message: format!("cannot analyze {package} with cargo modules: {e}"),
                        });
                    }
                }
            }
        }
        failures.sort_unstable();
        let sites = document["findings"].as_array_mut().unwrap();
        for finding in &failures {
            let path = display_path(root, &finding.path);
            let text = if finding.line == 0 {
                format!("FAIL: {path}: {}", finding.message)
            } else {
                format!("FAIL: {path}:{}: {}", finding.line, finding.message)
            };
            sites.push(json!({"severity":"fail","path":path,"line":finding.line,"text":text}));
        }
        if self.json || self.report.is_some() {
            let body = document.to_string();
            if self.json {
                println!("{body}");
            }
            if let Some(path) = &self.report {
                std::fs::write(path, body).map_err(|e| {
                    eprintln!("code-health: cannot write report {}: {e}", path.display());
                    2
                })?;
            }
        }
        if !self.json {
            self.print(&document, failures.len());
        }
        if failures.is_empty() { Ok(()) } else { Err(1) }
    }

    fn print(&self, doc: &Value, failures: usize) {
        let sites = doc["findings"].as_array().unwrap();
        if let Some((rule, why)) = self.explain {
            println!("{rule} (syntax): {why}");
        }
        for site in sites {
            if site["severity"] == "fail"
                || (self.explain.is_none_or(|(rule, _)| site["rule"] == rule)
                    && (self.view != "--architecture"
                        || site["rule"].as_str().is_some_and(|r| r.starts_with("ARCH"))))
            {
                println!("{}", site["text"].as_str().unwrap());
            }
        }
        for (rule, _) in RULES {
            if !self.includes(rule) {
                continue;
            }
            if analysis_complete(doc) {
                let count = sites.iter().filter(|s| s["rule"] == rule).count();
                println!("{rule}: {count} warn (syntax)");
            } else {
                println!("{rule}: incomplete (analysis unavailable)");
            }
        }
        if let Some(modules) = doc["architecture"]["modules"].as_object() {
            if self.view == "--architecture" {
                println!(
                    "mc-core CCD {}, largest SCC {}",
                    doc["architecture"]["ccd"],
                    doc["architecture"]["largest_component"]
                        .as_array()
                        .unwrap()
                        .len()
                );
                for (name, sizes) in doc["architecture"]["crates"].as_object().unwrap() {
                    println!("{name}: {sizes}");
                }
                for (name, m) in modules {
                    println!(
                        "{name}: in/out {}/{}, pub/functions {}/{}, forwarders {}",
                        m["fan_in"],
                        m["fan_out"],
                        m["pub_functions"],
                        m["functions"],
                        m["forwarders"]
                    );
                }
            } else if self.view == "--complexity" {
                let mut peaks = modules
                    .values()
                    .map(|m| &m["peak"])
                    .filter(|p| !p.is_null())
                    .collect::<Vec<_>>();
                peaks.sort_by_key(|p| std::cmp::Reverse(p["nesting_cost"].as_u64()));
                for p in peaks {
                    println!(
                        "{}:{} {}: nesting {}, cyclomatic {}",
                        p["path"].as_str().unwrap(),
                        p["line"],
                        p["symbol"].as_str().unwrap(),
                        p["nesting_cost"],
                        p["cyclomatic"]
                    );
                }
            }
        }
        if let Some(dot) = doc["semantic"]["uses_dot"].as_str() {
            println!("{dot}");
        }
        let diff = &doc["diff"];
        if let Some(indices) = diff["new_warning_indices"].as_array() {
            println!(
                "base {}: CCD {}, {} new and {} removed warning(s)",
                diff["base_tree"],
                diff["ccd"],
                indices.len(),
                diff["removed_warnings"].as_array().unwrap().len()
            );
            for idx in indices {
                println!(
                    "NEW {}",
                    sites[idx.as_u64().unwrap() as usize]["text"]
                        .as_str()
                        .unwrap()
                );
            }
            for (name, sizes) in diff["crates"].as_object().unwrap() {
                println!("{name} [base,current]: {sizes}");
            }
            for (name, metrics) in diff["modules"].as_object().unwrap() {
                println!("{name} [base,current]: {metrics}");
            }
        }
        println!("summary: {failures} fail");
        println!(
            "verdict: {}",
            if failures == 0 {
                "KEEP"
            } else {
                "CLEANUP_REQUIRED"
            }
        );
    }
}

impl Analysis {
    fn document(self) -> Value {
        let mut doc = json!({"schema":1,"complete":self.complete});
        doc["findings"] = Value::Array(self.diagnostics);
        if !self.architecture.is_null() {
            doc["architecture"] = self.architecture;
        }
        doc
    }
}

fn analysis_complete(doc: &Value) -> bool {
    doc["complete"] == true
}

fn comparison(root: &Path, rev: &str, current: &Value) -> Result<Value, String> {
    let tree = baseline::Tree::open(root, rev)?;
    let mut input = Input {
        tree: Some(tree),
        structure: true,
        text: false,
    };
    let mut failures = Vec::new();
    let base = ratchet::check(Path::new(""), &ratchet::CEILINGS, &mut failures, &mut input);
    if !base.complete {
        return Err(failures
            .into_iter()
            .map(|f| f.message)
            .collect::<Vec<_>>()
            .join("; "));
    }
    Ok(baseline::compare(
        &input.tree.as_ref().unwrap().id,
        &base.document(),
        current,
    ))
}

fn semantic_graph(root: &Path, package: &str) -> Result<String, String> {
    let out = Command::new("cargo")
        .current_dir(root)
        .args([
            "modules",
            "dependencies",
            "--lib",
            "--no-externs",
            "--no-sysroot",
            "--no-owns",
            "--max-depth",
            "2",
            "--package",
            package,
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "{}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let dot = String::from_utf8(out.stdout).map_err(|e| e.to_string())?;
    if !dot.trim_start().starts_with("digraph ") || !dot.trim_end().ends_with('}') {
        return Err("missing DOT graph".into());
    }
    Ok(dot)
}
