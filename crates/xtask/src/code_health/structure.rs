//! Review signals, never gates. Work on the same production modules as the cycle ratchet.
use super::{core_ast::CoreFacts, cost::gated, module_graph};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use syn::visit::{self, Visit};
use syn::{Expr, FnArg, ImplItem, Item, ItemFn, ItemImpl, Pat, Stmt, Type, Visibility};

#[derive(Default, Debug)]
pub(super) struct Metrics {
    functions: usize,
    public_functions: usize,
    wrappers: usize,
    decisions: usize,
    cognitive: usize,
    peak: Option<Peak>,
    pub(super) warnings: Vec<Value>,
}

#[derive(Debug)]
struct Peak {
    score: usize,
    symbol: String,
    path: String,
    line: usize,
    cyclomatic: usize,
}

#[derive(Default)]
struct Body {
    branches: usize,
    cognitive: usize,
    depth: usize,
    fields: BTreeSet<String>,
    calls: BTreeSet<String>,
    opaque: bool,
}

fn direct(expr: &Expr) -> Option<&syn::Ident> {
    let Expr::Path(p) = expr else { return None };
    p.path.get_ident().filter(|_| p.qself.is_none())
}

impl<'a> Visit<'a> for Body {
    fn visit_item(&mut self, _: &'a Item) {}

    fn visit_stmt(&mut self, stmt: &'a Stmt) {
        if matches!(stmt, Stmt::Local(l) if gated(&l.attrs)) {
            return;
        }
        visit::visit_stmt(self, stmt);
    }

    fn visit_macro(&mut self, _: &'a syn::Macro) {
        self.opaque = true;
    }

    fn visit_expr(&mut self, expr: &'a Expr) {
        let branches = match expr {
            Expr::If(_) | Expr::ForLoop(_) | Expr::While(_) | Expr::Loop(_) => 1,
            Expr::Match(m) => m
                .arms
                .iter()
                .filter(|a| !gated(&a.attrs))
                .count()
                .saturating_sub(1),
            Expr::Binary(e) if matches!(e.op, syn::BinOp::And(_) | syn::BinOp::Or(_)) => 1,
            _ => 0,
        };
        self.branches += branches;
        let depth = usize::from(branches != 0);
        if depth != 0 {
            self.cognitive += self.depth + 1;
        }
        self.depth += depth;
        match expr {
            Expr::Field(f) if direct(&f.base).is_some_and(|i| i == "self") => {
                if let syn::Member::Named(field) = &f.member {
                    self.fields.insert(field.to_string());
                } else {
                    self.opaque = true;
                }
            }
            Expr::MethodCall(c) if direct(&c.receiver).is_some_and(|i| i == "self") => {
                self.calls.insert(c.method.to_string());
                for arg in &c.args {
                    self.visit_expr(arg);
                }
            }
            Expr::Path(_) if direct(expr).is_some_and(|i| i == "self") => self.opaque = true,
            _ => visit::visit_expr(self, expr),
        }
        self.depth -= depth;
    }

    fn visit_arm(&mut self, arm: &'a syn::Arm) {
        if !gated(&arm.attrs) {
            visit::visit_arm(self, arm);
        }
    }
}

// A single tail call forwarding every plain parameter once, in order. No conversions,
// generic/async adapters, methods, effects or error translation.
fn forwarded(f: &ItemFn) -> Option<String> {
    let sig = &f.sig;
    if sig.asyncness.is_some()
        || sig.constness.is_some()
        || sig.unsafety.is_some()
        || sig.abi.is_some()
        || !sig.generics.params.is_empty()
        || sig.inputs.is_empty()
        || f.attrs.iter().any(|a| !a.path().is_ident("doc"))
    {
        return None;
    }
    let [Stmt::Expr(Expr::Call(call), None)] = f.block.stmts.as_slice() else {
        return None;
    };
    let target = direct(&call.func)?;
    if !call.attrs.is_empty() || sig.inputs.len() != call.args.len() {
        return None;
    }
    for (arg, value) in sig.inputs.iter().zip(&call.args) {
        let FnArg::Typed(t) = arg else { return None };
        let Pat::Ident(id) = &*t.pat else { return None };
        if id.by_ref.is_some()
            || id.subpat.is_some()
            || id.ident == *target
            || id.ident != *direct(value)?
        {
            return None;
        }
    }
    Some(target.to_string())
}

impl Metrics {
    fn function(
        &mut self,
        path: &str,
        symbol: &str,
        vis: &Visibility,
        sig: &syn::Signature,
        block: &syn::Block,
    ) -> Body {
        let mut body = Body::default();
        body.visit_block(block);
        self.functions += 1;
        self.public_functions += usize::from(matches!(vis, Visibility::Public(_)));
        self.decisions += body.branches;
        self.cognitive += body.cognitive;
        if self.peak.as_ref().is_none_or(|p| p.score < body.cognitive) {
            self.peak = Some(Peak {
                score: body.cognitive,
                symbol: format!("{symbol}{}", sig.ident),
                path: path.to_owned(),
                line: sig.ident.span().start().line,
                cyclomatic: body.branches + 1,
            });
        }
        body
    }

    pub(super) fn observe(&mut self, items: &[Item], file: &Path, src: &Path, scope: &[String]) {
        let path = super::display_path(src.ancestors().nth(3).expect("workspace root"), file)
            .replace('\\', "/");
        let prefix = if scope.is_empty() {
            String::new()
        } else {
            format!("{}::", scope.join("::"))
        };
        let mut functions = BTreeMap::new();
        let mut forwards = BTreeMap::new();
        for item in items {
            match item {
                Item::Fn(f) if !gated(&f.attrs) => {
                    self.function(&path, &prefix, &f.vis, &f.sig, &f.block);
                    let name = f.sig.ident.to_string();
                    functions.insert(name.clone(), f);
                    if let Some(to) = forwarded(f) {
                        forwards.insert(name, to);
                    }
                }
                Item::Impl(i) if !gated(&i.attrs) => self.implementation(&path, &prefix, i),
                _ => (),
            }
        }
        if forwards.is_empty() {
            return;
        }
        forwards.retain(|_, target| functions.contains_key(target));
        self.wrappers += forwards.len();
        let targets = forwards.values().collect::<BTreeSet<_>>();
        for entry in forwards.keys().filter(|k| !targets.contains(k)) {
            let mut chain = vec![entry.as_str()];
            let mut next = entry;
            while let Some(to) = forwards.get(next) {
                if chain.contains(&to.as_str()) || chain.len() >= 32 {
                    chain.clear();
                    break;
                }
                if forwards.contains_key(to) && !matches!(functions[to].vis, Visibility::Inherited)
                {
                    chain.clear();
                    break;
                }
                chain.push(to);
                next = to;
            }
            if chain.len() < 3 {
                continue;
            }
            let line = functions[entry].sig.ident.span().start().line;
            let symbol = format!("{prefix}{entry}");
            let text = format!(
                "WARN ARCH017: {path}:{line}: {symbol} (syntax): {}. Check callers and ownership before collapsing private forwarding layers.",
                chain.join(" -> ")
            );
            let expression = chain[..chain.len() - 1]
                .iter()
                .map(|&name| {
                    let call = &functions[name].block;
                    quote::quote!(#call).to_string()
                })
                .collect::<Vec<_>>();
            self.warnings.push(json!({"severity":"warn","confidence":"syntax","rule":"ARCH017","path":path,"line":line,"symbol":symbol,"text":text,"chain":chain,"depth":chain.len()-1,"expression":expression}));
        }
    }

    fn implementation(&mut self, path: &str, prefix: &str, i: &ItemImpl) {
        let Type::Path(ty) = &*i.self_ty else { return };
        let Some(name) = ty.path.segments.last() else {
            return;
        };
        let owner = format!("{prefix}{}", name.ident);
        let prefix = format!("{owner}::");
        let mut methods = BTreeMap::new();
        for item in &i.items {
            if let ImplItem::Fn(f) = item
                && !gated(&f.attrs)
            {
                let b = self.function(path, &prefix, &f.vis, &f.sig, &f.block);
                if i.trait_.is_none() && f.sig.receiver().is_some() {
                    methods.insert(f.sig.ident.to_string(), b);
                }
            }
        }
        if methods.len() < 4
            || methods
                .values()
                .any(|b| b.opaque || b.calls.iter().any(|m| !methods.contains_key(m)))
        {
            return;
        }
        // Connected components of methods sharing a named field or calling each other.
        let mut groups = Vec::<Vec<&str>>::new();
        let mut unseen = methods.keys().map(String::as_str).collect::<BTreeSet<_>>();
        while let Some(start) = unseen.pop_first() {
            let mut group = vec![start];
            let mut at = 0;
            while at < group.len() {
                let current = group[at];
                let a = &methods[current];
                at += 1;
                unseen.retain(|&other| {
                    let b = &methods[other];
                    let linked = !a.fields.is_disjoint(&b.fields)
                        || a.calls.contains(other)
                        || b.calls.contains(current);
                    if linked {
                        group.push(other);
                    }
                    !linked
                });
            }
            if group.len() > 1 && group.iter().any(|&m| !methods[m].fields.is_empty()) {
                groups.push(group);
            }
        }
        if groups.len() < 2 {
            return;
        }
        let line = i.impl_token.span.start().line;
        let text = format!(
            "WARN ARCH023: {path}:{line}: {owner} (syntax): independent method groups {groups:?}. Check shared invariants and other impls before separating responsibilities."
        );
        let fields = groups
            .iter()
            .flatten()
            .map(|&m| (m, &methods[m].fields))
            .collect::<BTreeMap<_, _>>();
        self.warnings.push(json!({"severity":"warn","confidence":"syntax","rule":"ARCH023","path":path,"line":line,"symbol":owner,"text":text,"groups":groups,"fields":fields}));
    }
}

pub(super) fn report(
    facts: &CoreFacts,
    edges: &[Vec<usize>],
    cycle: &[usize],
    split: &[(&str, CoreFacts)],
) -> Value {
    let mut crates = BTreeMap::new();
    for (name, krate) in
        std::iter::once(("mc-core", facts)).chain(split.iter().map(|(name, f)| (*name, f)))
    {
        let nodes = krate.files.values().sum::<usize>();
        let mut functions = 0;
        let mut public = 0;
        for module in krate.modules.iter().chain([&krate.root]) {
            functions += module.metrics.functions;
            public += module.metrics.public_functions;
        }
        crates.insert(
            name,
            json!({"items_and_statements":nodes,"functions":functions,"pub_functions":public}),
        );
    }
    let mut modules = BTreeMap::new();
    let mut total = 0;
    let nodes = (0..edges.len()).collect::<Vec<_>>();
    let mut visited = vec![usize::MAX; nodes.len()];
    let mut stack = Vec::new();
    for degree in module_graph::degrees(edges, &nodes) {
        let id = degree.node;
        stack.push(id);
        let mut reachable = 0;
        while let Some(next) = stack.pop() {
            if visited[next] != id {
                visited[next] = id;
                reachable += 1;
                stack.extend_from_slice(&edges[next]);
            }
        }
        total += reachable;
        let module = &facts.modules[id];
        let m = &module.metrics;
        let peak=m.peak.as_ref().map(|p|json!({"symbol":p.symbol,"path":p.path,"line":p.line,"nesting_cost":p.score,"cyclomatic":p.cyclomatic}));
        let targets = degree
            .outgoing
            .iter()
            .map(|&n| facts.modules[n].name.as_str())
            .collect::<Vec<_>>();
        modules.insert(&module.name,json!({"fan_in":degree.incoming.len(),"fan_out":targets.len(),"dependencies":targets,"reachable_including_self":reachable,"functions":m.functions,"pub_functions":m.public_functions,"forwarders":m.wrappers,"cyclomatic_sum":m.functions+m.decisions,"nesting_cost":m.cognitive,"peak":peak}));
    }
    let largest = cycle
        .iter()
        .map(|&id| &facts.modules[id].name)
        .collect::<Vec<_>>();
    json!({"scope":"mc-core module graph and ratcheted crate sizes; syntax, not resolved types or execution frequency","crates":crates,"modules":modules,"largest_component":largest,"ccd":total})
}
