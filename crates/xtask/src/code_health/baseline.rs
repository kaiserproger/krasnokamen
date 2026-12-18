//! Read only blobs reachable by the analyzer. No checkout, filters, build scripts or base tooling.
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};

pub(super) struct Tree {
    pub id: String,
    files: BTreeMap<PathBuf, String>,
    process: Child,
    output: BufReader<ChildStdout>,
}

impl Tree {
    pub fn open(root: &Path, rev: &str) -> Result<Self, String> {
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .current_dir(root)
                .args(args)
                .output()
                .map_err(|e| e.to_string())?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).into_owned());
            }
            String::from_utf8(out.stdout).map_err(|e| e.to_string())
        };
        let id = git(&[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{rev}^{{tree}}"),
        ])?
        .trim()
        .to_owned();
        let mut files = BTreeMap::new();
        let entries = git(&["ls-tree", "-rz", "--full-tree", &id, "--", "crates"])?;
        for entry in entries.split_terminator('\0') {
            let (meta, path) = entry.split_once('\t').ok_or("invalid git ls-tree entry")?;
            if meta.starts_with("100") {
                files.insert(
                    path.into(),
                    meta.split_whitespace()
                        .nth(2)
                        .ok_or("missing blob id")?
                        .to_owned(),
                );
            }
        }
        let mut process = Command::new("git")
            .current_dir(root)
            .args(["cat-file", "--batch"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let output = BufReader::new(process.stdout.take().expect("piped stdout"));
        Ok(Self {
            id,
            files,
            process,
            output,
        })
    }

    fn blob(&self, path: &Path) -> Option<&String> {
        let mut key = PathBuf::new();
        for part in path.components() {
            match part {
                Component::Normal(p) => key.push(p),
                Component::CurDir => (),
                Component::ParentDir if key.pop() => (),
                _ => return None,
            }
        }
        self.files.get(&key)
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.blob(path).is_some()
    }

    pub fn read(&mut self, path: &Path) -> io::Result<String> {
        let oid = self
            .blob(path)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, "not a regular file in base tree")
            })?
            .clone();
        writeln!(self.process.stdin.as_mut().expect("piped stdin"), "{oid}")?;
        let mut header = String::new();
        self.output.read_line(&mut header)?;
        let size = header
            .trim()
            .strip_prefix(&format!("{oid} blob "))
            .and_then(|n| n.parse::<usize>().ok())
            .ok_or_else(|| io::Error::other(format!("git cat-file: {header}")))?;
        let mut bytes = vec![0; size + 1];
        self.output.read_exact(&mut bytes)?;
        if bytes.pop() != Some(b'\n') {
            return Err(io::Error::other("missing git blob delimiter"));
        }
        String::from_utf8(bytes).map_err(io::Error::other)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        drop(self.process.stdin.take());
        let _ = self.process.wait();
    }
}

// Multiset subtraction: shifting lines is not a regression, repeating a site is.
pub(super) fn compare(id: &str, base: &Value, current: &Value) -> Value {
    let mut old = BTreeMap::<String, Vec<usize>>::new();
    let warnings = |report: &Value| report["findings"].as_array().unwrap().len();
    for i in (0..warnings(base)).rev() {
        let site = &base["findings"][i];
        if site["severity"] == "warn" {
            old.entry(identity(site)).or_default().push(i);
        }
    }
    let mut added = Vec::new();
    for i in 0..warnings(current) {
        let site = &current["findings"][i];
        if site["severity"] == "warn" && old.get_mut(&identity(site)).and_then(Vec::pop).is_none() {
            added.push(i);
        }
    }
    let removed = old
        .into_values()
        .flatten()
        .map(|i| &base["findings"][i])
        .collect::<Vec<_>>();
    let before = &base["architecture"];
    let after = &current["architecture"];
    let mut crates = BTreeMap::new();
    for (name, prior) in before["crates"].as_object().unwrap() {
        let now = &after["crates"][name];
        if prior != now {
            crates.insert(name, [prior, now]);
        }
    }
    let mut modules = BTreeMap::new();
    for name in [before, after]
        .into_iter()
        .flat_map(|a| a["modules"].as_object().unwrap().keys())
        .collect::<BTreeSet<_>>()
    {
        let a = &before["modules"][name];
        let b = &after["modules"][name];
        let mut changes = BTreeMap::new();
        for key in [
            "fan_in",
            "fan_out",
            "reachable_including_self",
            "functions",
            "pub_functions",
            "forwarders",
            "cyclomatic_sum",
            "nesting_cost",
        ] {
            if a[key] != b[key] {
                changes.insert(key, json!([a[key], b[key]]));
            }
        }
        if a["dependencies"] != b["dependencies"] {
            for (key, source, other) in
                [("added_dependencies", b, a), ("removed_dependencies", a, b)]
            {
                let only = source["dependencies"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|d| {
                        !other["dependencies"]
                            .as_array()
                            .is_some_and(|list| list.contains(d))
                    })
                    .collect::<Vec<_>>();
                if !only.is_empty() {
                    changes.insert(key, json!(only));
                }
            }
        }
        if !changes.is_empty() {
            modules.insert(name, changes);
        }
    }
    json!({"base_tree":id,"new_warning_indices":added,"removed_warnings":removed,"modules":modules,"crates":crates,
           "ccd":[&before["ccd"],&after["ccd"]],"largest_component":[&before["largest_component"],&after["largest_component"]]})
}

fn identity(site: &Value) -> String {
    json!([
        site["rule"],
        site["path"],
        site["symbol"],
        site["receiver"],
        site["helper"],
        site["expression"],
        site["chain"],
        site["groups"],
        site["fields"]
    ])
    .to_string()
}
