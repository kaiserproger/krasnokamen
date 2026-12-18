//! Cost advisories are syntactic witnesses, not type or complexity proofs.

use std::path::{Path, PathBuf};

use syn::visit::{self, Visit};
use syn::{Block, Expr, FnArg, Ident, Pat, Stmt, Type};

use super::core_ast::is_test_only;

mod pages;
pub(super) mod slots;

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Warning {
    pub path: PathBuf,
    pub line: usize,
    pub column: usize,
    pub loop_line: usize,
    pub symbol: String,
    pub receiver: String,
    pub evidence: Evidence,
    pub expression: String,
}

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Evidence {
    Retain {
        growth_line: usize,
    },
    FullScan {
        helper: String,
        call_line: usize,
        consumer_line: usize,
    },
    FilteredPage {
        take_line: usize,
        lookahead_line: usize,
    },
}

impl Warning {
    pub(super) fn rule(&self) -> &'static str {
        match self.evidence {
            Evidence::Retain { .. } => "PERF001",
            Evidence::FullScan { .. } => "PERF002",
            Evidence::FilteredPage { .. } => "PERF014",
        }
    }

    pub(super) fn report(&self, root: &Path, output: &mut Vec<serde_json::Value>) {
        let path = super::display_path(root, &self.path);
        let rule = self.rule();
        let (chain, condition, visits, suggestion, plan, test) = match &self.evidence {
            Evidence::Retain { growth_line } => (
                format!("{}.retain then push at line {growth_line}", self.receiver),
                "B initial entries and W retain/push pairs with no removals or other writes",
                "B*W + W*(W-1)/2",
                "If no intermediate reader, compact only publication in last-write order; preserve untouched prefix duplicates and effect timing.",
                "V07",
                "perf001_repeated_writes",
            ),
            Evidence::FullScan {
                helper,
                call_line,
                consumer_line,
            } => (
                format!(
                    "{helper} at line {call_line} -> {}.slots -> filter_map -> min_by at line {consumer_line}",
                    self.receiver
                ),
                "G searches reaching the scan after guards, with E dense slots per search",
                "G*E (sum E_j if the store changes)",
                "For item-only searches compare ordered item_slots (G*I before filtering). Check index upkeep, eligibility, slot moves, ties and earlier claims.",
                "H2",
                "perf002_consumed_source_in_repeated_helper",
            ),
            Evidence::FilteredPage {
                take_line,
                lookahead_line,
            } => (
                format!(
                    "filter -> {}.by_ref().take(L) at line {take_line} -> collect -> {}.next() at line {lookahead_line}",
                    self.receiver, self.receiver
                ),
                "With standard iterators, final pages capped at L results over N input records",
                "N (including lookahead)",
                "Count before filtering through the continuation probe. Compare an ordered live range including upkeep; preserve entries and cursor. Moving take before filter can drop matches.",
                "H7",
                "perf014_filtered_page_and_continuation",
            ),
        };
        let test = format!("crates/xtask/src/code_health/ratchet_tests.rs::{test}");
        let site = match self.evidence {
            Evidence::FilteredPage { .. } => "from iterator",
            _ => "in loop",
        };
        let text = format!(
            "WARN {rule}: {path}:{}:{}: {} (syntax): {chain} {site} at line {}; \
             {condition} cost {visits} visits. {suggestion} See docs/architecture/vector-execution.md ({plan}), {test}",
            self.line, self.column, self.symbol, self.loop_line,
        );
        let mut finding = serde_json::json!({
            "expression": self.expression,
            "severity": "warn", "rule": rule, "confidence": "syntax", "path": path,
            "line": self.line, "column": self.column, "symbol": self.symbol, "receiver": self.receiver,
            "loop_line": self.loop_line, "text": text,
            "condition": condition, "visits": visits, "suggestion": suggestion, "test": test,
        });
        match &self.evidence {
            Evidence::Retain { growth_line } => finding["growth_line"] = (*growth_line).into(),
            Evidence::FullScan {
                helper,
                call_line,
                consumer_line,
            } => {
                finding["helper"] = helper.as_str().into();
                finding["call_line"] = (*call_line).into();
                finding["consumer_line"] = (*consumer_line).into();
                finding["source"] = "EntityStore::slots".into();
                finding["consumer"] = "min_by".into();
            }
            Evidence::FilteredPage {
                take_line,
                lookahead_line,
            } => {
                finding["source"] = "iter".into();
                finding["consumer"] = "collect + next".into();
                finding["take_line"] = (*take_line).into();
                finding["lookahead_line"] = (*lookahead_line).into();
            }
        }
        output.push(finding);
    }
}

pub(super) fn gated(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("cfg") || a.path().is_ident("cfg_attr") || a.path().is_ident("test")
    })
}

fn method<'a>(expr: &'a Expr, wanted: &str) -> Option<&'a syn::ExprMethodCall> {
    let Expr::MethodCall(m) = expr else {
        return None;
    };
    (m.method == wanted && !gated(&m.attrs)).then_some(m)
}

/// Inspect only functions where the production walk encountered retain or by_ref.
pub(super) fn scan(
    sig: &syn::Signature,
    body: &Block,
    file: &Path,
    scope: &[String],
    warnings: &mut Vec<Warning>,
) {
    let mut scan = Scan {
        file,
        scope,
        function: &sig.ident,
        bindings: Vec::new(),
        loops: Vec::new(),
        warnings,
    };
    for arg in &sig.inputs {
        if let FnArg::Typed(arg) = arg {
            scan.bind(&arg.pat, vector_type(&arg.ty));
        }
    }
    scan.visit_block(body);
}

fn vector_type(ty: &Type) -> bool {
    match ty {
        Type::Reference(r) => r.mutability.is_some() && vector_type(&r.elem),
        Type::Path(p) => p.path.segments.last().is_some_and(|s| s.ident == "Vec"),
        _ => false,
    }
}

fn vector_init(expr: &Expr) -> bool {
    let Expr::Call(call) = expr else { return false };
    let Expr::Path(path) = &*call.func else {
        return false;
    };
    let mut segments = path.path.segments.iter().rev();
    segments
        .next()
        .is_some_and(|s| s.ident == "new" || s.ident == "with_capacity")
        && segments.next().is_some_and(|s| s.ident == "Vec")
}

fn small(expr: &Expr) -> bool {
    matches!(expr, Expr::Lit(lit) if matches!(&lit.lit, syn::Lit::Int(n) if n.base10_parse::<u32>().is_ok_and(|v| v <= 64)))
}

fn fixed_trip_count(expr: &Expr) -> bool {
    match expr {
        Expr::Range(r) => {
            r.end.as_deref().is_some_and(small) && r.start.as_deref().is_some_and(small)
        }
        Expr::Array(a) => a.elems.len() <= 64,
        Expr::Repeat(a) => small(&a.len),
        Expr::MethodCall(c) if c.method == "take" => c.args.first().is_some_and(small),
        _ => false,
    }
}

fn name(expr: &Expr) -> Option<&Ident> {
    let Expr::Path(path) = expr else { return None };
    path.path.get_ident()
}

fn symbol(scope: &[String], function: &Ident) -> String {
    let mut symbol = scope.join("::");
    if !symbol.is_empty() {
        symbol.push_str("::");
    }
    symbol.push_str(&function.to_string());
    symbol
}

struct Binding<'ast> {
    name: &'ast Ident,
    // First potentially unbounded loop entered *after* this binding was created.
    depth: usize,
    vector: bool,
    guarded: bool,
    sites: Vec<Warning>,
}

struct Scan<'ast, 'out> {
    file: &'out Path,
    scope: &'out [String],
    function: &'ast Ident,
    bindings: Vec<Binding<'ast>>,
    loops: Vec<(usize, &'ast Expr)>,
    warnings: &'out mut Vec<Warning>,
}

impl<'ast> Scan<'ast, '_> {
    fn bind(&mut self, pat: &'ast Pat, vector: bool) {
        self.visit_pat(pat);
        if vector && matches!(pat, Pat::Ident(id) if id.subpat.is_none()) {
            self.bindings.last_mut().expect("visited ident").vector = true;
        }
    }

    fn repeating(&mut self, line: usize, expr: &'ast Expr) {
        let before = self.bindings.len();
        self.loops.push((line, expr));
        visit::visit_expr(self, expr);
        self.loops.pop();
        self.bindings.truncate(before);
        for binding in &mut self.bindings {
            if binding.depth == self.loops.len() {
                if !binding.guarded {
                    self.warnings.append(&mut binding.sites);
                }
                binding.sites.clear();
                binding.guarded = false;
            }
        }
    }

    fn guard(&mut self, expr: &Expr) {
        if let Some(id) = name(expr)
            && let Some(binding) = self.bindings.iter_mut().rev().find(|b| b.name == id)
            && binding.depth < self.loops.len()
        {
            binding.guarded = true;
        }
    }

    fn pair(&mut self, first: &Stmt, second: &Stmt) {
        let Stmt::Expr(Expr::MethodCall(retain), _) = first else {
            return;
        };
        let Stmt::Expr(Expr::MethodCall(push), _) = second else {
            return;
        };
        if retain.method != "retain"
            || push.method != "push"
            || is_test_only(&retain.attrs)
            || is_test_only(&push.attrs)
        {
            return;
        }
        let Some(id) = name(&retain.receiver) else {
            return;
        };
        let Some(binding) = self.bindings.iter_mut().rev().find(|b| b.name == id) else {
            return;
        };
        if !binding.vector || binding.guarded || name(&push.receiver) != Some(id) {
            return;
        }
        let Some(&(loop_line, _)) = self.loops.get(binding.depth) else {
            return;
        };
        let headers = self.loops.iter().map(|(_, expr)| match expr {
            Expr::ForLoop(f) => {
                let (pat, iter) = (&f.pat, &f.expr);
                quote::quote!(for #pat in #iter)
            }
            Expr::While(w) => {
                let cond = &w.cond;
                quote::quote!(while #cond)
            }
            _ => quote::quote!(loop),
        });
        let start = retain.method.span().start();
        binding.sites.push(Warning {
            expression: quote::quote!(#(#headers)* { #first #second }).to_string(),
            path: self.file.to_owned(),
            line: start.line,
            column: start.column + 1,
            evidence: Evidence::Retain {
                growth_line: push.method.span().start().line,
            },
            loop_line,
            symbol: symbol(self.scope, self.function),
            receiver: id.to_string(),
        });
    }
}

impl<'ast> Visit<'ast> for Scan<'ast, '_> {
    fn visit_block(&mut self, block: &'ast Block) {
        let before = self.bindings.len();
        for (i, stmt) in block.stmts.iter().enumerate() {
            if let [source, page, probe, ..] = &block.stmts[i..]
                && let Some(warning) = self.filtered_page(source, page, probe)
            {
                self.warnings.push(warning);
            }
            if !self.loops.is_empty()
                && let Some(next) = block.stmts.get(i + 1)
            {
                self.pair(stmt, next);
            }
            self.visit_stmt(stmt);
        }
        self.bindings.truncate(before);
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if is_test_only(&local.attrs) {
            return;
        }
        if let Some(init) = &local.init {
            self.visit_expr(&init.expr);
        }
        if let Pat::Type(p) = &local.pat {
            self.bind(&p.pat, vector_type(&p.ty));
        } else {
            self.bind(
                &local.pat,
                local.init.as_ref().is_some_and(|i| vector_init(&i.expr)),
            );
        }
    }

    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        self.bindings.push(Binding {
            name: &pat.ident,
            depth: self.loops.len(),
            vector: false,
            guarded: false,
            sites: Vec::new(),
        });
        visit::visit_pat_ident(self, pat);
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        let before = self.bindings.len();
        if !is_test_only(&arm.attrs) {
            visit::visit_arm(self, arm);
        }
        self.bindings.truncate(before);
    }

    fn visit_expr(&mut self, expr: &'ast Expr) {
        let before = self.bindings.len();
        match expr {
            Expr::ForLoop(f) if is_test_only(&f.attrs) => return,
            Expr::Loop(l) if is_test_only(&l.attrs) => return,
            Expr::While(w) if is_test_only(&w.attrs) => return,
            Expr::ForLoop(f) if !fixed_trip_count(&f.expr) => {
                self.repeating(f.for_token.span.start().line, expr)
            }
            Expr::Loop(l) => self.repeating(l.loop_token.span.start().line, expr),
            Expr::While(w) => self.repeating(w.while_token.span.start().line, expr),
            Expr::Closure(_) | Expr::Async(_) | Expr::Const(_) => return,
            Expr::Let(_) => return visit::visit_expr(self, expr),
            _ => visit::visit_expr(self, expr),
        }
        self.bindings.truncate(before);
    }

    fn visit_expr_assign(&mut self, assign: &'ast syn::ExprAssign) {
        self.guard(&assign.left);
        visit::visit_expr_assign(self, assign);
    }

    // A length check or a reset anywhere in the repeating context can bound
    // growth, including *after* the push. Leave those cases to typed analysis.
    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let method = &call.method;
        if method == "len"
            || method == "clear"
            || method == "truncate"
            || method == "pop"
            || method == "remove"
            || method == "drain"
        {
            self.guard(&call.receiver);
        }
        visit::visit_expr_method_call(self, call);
    }

    // Nested function declarations get a separate visit from the production walk.
    fn visit_item(&mut self, _: &'ast syn::Item) {}
}
