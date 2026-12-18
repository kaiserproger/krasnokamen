//! PERF002: join a direct, repeated call to a same-file free function with
//! a known terminal reduction. No method-name-only or deferred-call edges.
use super::{Evidence, Warning, fixed_trip_count, gated, method, name};
use crate::code_health::core_ast::imports;
use crate::code_health::domain_boundary::Index;
use std::collections::BTreeMap;
use std::path::Path;
use syn::visit::{self, Visit};
use syn::{Block, Expr, FnArg, Ident, Item, ItemFn, Pat, Stmt, Type};

#[derive(Default)]
pub(in crate::code_health) struct Searches {
    store_field: bool,
    pending: Vec<Warning>,
}

fn functions(file: &syn::File) -> impl Iterator<Item = &ItemFn> {
    file.items.iter().filter_map(|item| match item {
        Item::Fn(f)
            if !gated(&f.attrs)
                && f.sig.asyncness.is_none()
                && f.sig.generics.params.is_empty() =>
        {
            Some(f)
        }
        _ => None,
    })
}

fn state_arg<'a>(f: &'a ItemFn, scope: &[String], paths: &Index) -> Option<&'a Ident> {
    let FnArg::Typed(arg) = f.sig.inputs.first()? else {
        return None;
    };
    let (Pat::Ident(id), Type::Reference(r)) = (&*arg.pat, &*arg.ty) else {
        return None;
    };
    (id.subpat.is_none() && paths.names_type(scope, &r.elem, ["tick", "TickState"]))
        .then_some(&id.ident)
}

// Only direct statements in the two blocks below can supply a call. A local
// item (even after the call), binding or opaque declaration may hide its name.
fn binds(pat: &Pat, ident: &Ident) -> bool {
    struct Binds<'a>(&'a Ident, bool);
    impl<'ast> Visit<'ast> for Binds<'_> {
        fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
            self.1 |= pat.ident == *self.0;
            visit::visit_pat_ident(self, pat);
        }
    }
    let mut result = Binds(ident, false);
    result.visit_pat(pat);
    result.1
}

fn shadows(block: &Block, ident: &Ident) -> bool {
    block.stmts.iter().any(|stmt| match stmt {
        Stmt::Item(_) | Stmt::Macro(_) => true,
        Stmt::Local(l) => binds(&l.pat, ident),
        Stmt::Expr(..) => false,
    })
}

struct Reduction<'a> {
    tail: &'a Expr,
    receiver: &'a Ident,
    source: &'a Ident,
    consumer: &'a Ident,
}

fn reduction(f: &ItemFn) -> Option<Reduction<'_>> {
    let Stmt::Expr(tail, None) = f.block.stmts.last()? else {
        return None;
    };
    let result = method(tail, "map").map_or(tail, |m| &*m.receiver);
    let consumer = method(result, "min_by")?;
    let filter = method(&consumer.receiver, "filter_map")?;
    let source = method(&filter.receiver, "slots")?;
    let Expr::Field(field) = &*source.receiver else {
        return None;
    };
    let receiver = name(&field.base)?;
    if !matches!(&field.member, syn::Member::Named(id) if id == "entities")
        || !source.args.is_empty()
        || f.sig.inputs.len() != 2
        || shadows(&f.block, receiver)
    {
        return None;
    }
    Some(Reduction {
        tail,
        receiver,
        source: &source.method,
        consumer: &consumer.method,
    })
}

fn direct_call(stmt: &Stmt) -> Option<&syn::ExprCall> {
    let expr = match stmt {
        Stmt::Expr(e, _) => e,
        Stmt::Local(l) if !gated(&l.attrs) => &l.init.as_ref()?.expr,
        _ => return None,
    };
    let Expr::Call(call) = expr else { return None };
    (call.args.len() == 2 && !gated(&call.attrs)).then_some(call)
}

impl Searches {
    pub(in crate::code_health) fn observe(
        &mut self,
        file: &syn::File,
        path: &Path,
        scope: &[String],
    ) {
        if scope.is_empty() || gated(&file.attrs) {
            return;
        }
        // D65 records references inside blocks too. Such imports cannot bind
        // a file-level signature or field. Only build this module view for
        // the owner and files containing a candidate reduction.
        let paths = std::cell::LazyCell::new(|| {
            let mut paths = Index::default();
            for item in &file.items {
                if let Item::Use(u) = item
                    && !gated(&u.attrs)
                {
                    imports(u, |prefix, binding| {
                        if let Some(alias) = binding {
                            paths.import(scope, prefix, alias);
                        }
                    });
                }
            }
            paths
        });
        if scope == ["tick"] {
            self.store_field = file.items.iter().any(|item| {
                matches!(item, Item::Struct(s)
                if s.ident == "TickState" && !gated(&s.attrs) && s.fields.iter().any(|field|
                    field.ident.as_ref().is_some_and(|i| i == "entities") && !gated(&field.attrs)
                    && paths.names_type(scope, &field.ty, ["entities", "EntityStore"])))
            });
        }
        let helpers: BTreeMap<_, _> = functions(file)
            .filter_map(|f| {
                let scan = reduction(f)?;
                (state_arg(f, scope, &paths)? == scan.receiver).then_some((&f.sig.ident, scan))
            })
            .collect();
        if helpers.is_empty() {
            return;
        }
        for f in functions(file) {
            let Some(state) = state_arg(f, scope, &paths) else {
                continue;
            };
            if shadows(&f.block, state) {
                continue;
            }
            for stmt in &f.block.stmts {
                let Stmt::Expr(Expr::ForLoop(repeat), _) = stmt else {
                    continue;
                };
                let Pat::Ident(actor) = &*repeat.pat else {
                    continue;
                };
                if gated(&repeat.attrs)
                    || fixed_trip_count(&repeat.expr)
                    || actor.ident == *state
                    || shadows(&repeat.body, state)
                    || shadows(&repeat.body, &actor.ident)
                {
                    continue;
                }
                for call in repeat.body.stmts.iter().filter_map(direct_call) {
                    let Some(callee) = name(&call.func) else {
                        continue;
                    };
                    let Some(scan) = helpers.get(callee) else {
                        continue;
                    };
                    if name(&call.args[0]) != Some(state)
                        || name(&call.args[1]) != Some(&actor.ident)
                        || shadows(&f.block, callee)
                        || shadows(&repeat.body, callee)
                        || f.sig
                            .inputs
                            .iter()
                            .any(|arg| matches!(arg, FnArg::Typed(a) if binds(&a.pat, callee)))
                    {
                        continue;
                    }
                    let start = scan.source.span().start();
                    let module = scope.join("::");
                    let (pat, iter, tail) = (&repeat.pat, &repeat.expr, scan.tail);
                    self.pending.push(Warning {
                        expression: quote::quote!(for #pat in #iter { #call } #tail).to_string(),
                        path: path.to_owned(),
                        line: start.line,
                        column: start.column + 1,
                        loop_line: repeat.for_token.span.start().line,
                        symbol: format!("{module}::{}", f.sig.ident),
                        receiver: format!("{}.entities", scan.receiver),
                        evidence: Evidence::FullScan {
                            helper: format!("{module}::{callee}"),
                            call_line: callee.span().start().line,
                            consumer_line: scan.consumer.span().start().line,
                        },
                    });
                }
            }
        }
    }

    pub(in crate::code_health) fn finish(self, warnings: &mut Vec<Warning>) {
        if self.store_field {
            warnings.extend(self.pending);
        }
    }
}
