//! PERF014: follow one iterator through page collection and the continuation
//! probe. Adjacent locals keep the binding visible without guessing aliases.
use super::{Evidence, Scan, Warning, gated, method, name, symbol};
use syn::{Expr, Ident, Pat, PatIdent, Stmt};

fn local(stmt: &Stmt) -> Option<(&PatIdent, &Expr)> {
    let Stmt::Local(l) = stmt else { return None };
    let pat = match &l.pat {
        Pat::Type(t) => &*t.pat,
        pat => pat,
    };
    let Pat::Ident(id) = pat else { return None };
    let init = l.init.as_ref()?;
    (!gated(&l.attrs) && id.subpat.is_none() && init.diverge.is_none()).then_some((id, &init.expr))
}

// A take on the source, including inside the flat_map, is a different shape.
fn input(expr: &Expr) -> Option<&Ident> {
    let iter = if let Some(flat) = method(expr, "flat_map") {
        method(&flat.receiver, "into_iter")?;
        let Expr::Closure(c) = flat.args.first()? else {
            return None;
        };
        let Pat::Ident(binding) = c.inputs.first()? else {
            return None;
        };
        let iter = method(&c.body, "iter")?;
        if name(&iter.receiver) != Some(&binding.ident) {
            return None;
        }
        iter
    } else {
        method(expr, "iter")?
    };
    iter.args.is_empty().then_some(&iter.method)
}

impl Scan<'_, '_> {
    pub(super) fn filtered_page(
        &self,
        source: &Stmt,
        page: &Stmt,
        probe: &Stmt,
    ) -> Option<Warning> {
        let (rows, init) = local(source)?;
        rows.mutability?;
        let filter = method(init, "filter")?;
        let input_rows = input(&filter.receiver)?;
        let (page, output) = local(page)?;
        let collect = method(output, "collect")?;
        let chain = method(&collect.receiver, "map").map_or(&*collect.receiver, |m| &m.receiver);
        let take = method(chain, "take")?;
        let borrow = method(&take.receiver, "by_ref")?;
        if page.ident == rows.ident
            || name(&borrow.receiver) != Some(&rows.ident)
            || !borrow.args.is_empty()
            || take.args.len() != 1
            || !collect.args.is_empty()
        {
            return None;
        }
        let (_, mut probe) = local(probe)?;
        // Follow only the receiver, never a next() hidden in a callback.
        let next = loop {
            let Expr::MethodCall(call) = probe else {
                return None;
            };
            if gated(&call.attrs) {
                return None;
            }
            if call.method == "next" {
                break call;
            }
            probe = &call.receiver;
        };
        if name(&next.receiver) != Some(&rows.ident) || !next.args.is_empty() {
            return None;
        }
        let start = filter.method.span().start();
        Some(Warning {
            path: self.file.to_owned(),
            line: start.line,
            column: start.column + 1,
            expression: quote::quote!(#init; #output; #next).to_string(),
            loop_line: input_rows.span().start().line,
            symbol: symbol(self.scope, self.function),
            receiver: rows.ident.to_string(),
            evidence: Evidence::FilteredPage {
                take_line: take.method.span().start().line,
                lookahead_line: next.method.span().start().line,
            },
        })
    }
}
