//! Structural facts about `mc-core` production code, read with `syn`.
//!
//! The walk follows `mod` declarations (`#[path]` included) from `lib.rs`, so
//! only reachable files count. Test code is skipped only when an item or file
//! is gated by `#[cfg(test)]`, `#[cfg(all(test, ..))]`, or `#[test]`; a file
//! name alone does not make production code test-only. Attributes are inspected
//! only for dead-code lint suppressions; comments do not reach `syn`.
//!
//! `syn` does not look inside macro invocations. A macro body that parses as
//! comma-separated expressions (`format!`, `matches!`, `assert!`, ...) is
//! visited like any other code. Any other body (`macro_rules!` templates,
//! `vec![x; n]`, `tracing` fields) is read token by token: string literals,
//! `panic!`, `crate::`/`super::` paths and the call shapes in `macro_tokens`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use proc_macro2::{Delimiter, Group, Span, TokenStream, TokenTree};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Arm, Attribute, BinOp, Expr, ExprBinary, ExprMethodCall, Field, ImplItem, Item, ItemMod,
    ItemUse, Lit, LitStr, Local, Macro, Member, Meta, Stmt, Token, TraitItem, UseTree, Variant,
    Visibility,
};

/// The anti-pattern counters, in report order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Counter {
    /// String literal whose value starts with `minecraft:`.
    VanillaIdLiteral,
    /// `==`/`!=` with a `.path()` call on either side.
    PathEquality,
    /// `panic!` invocation.
    Panic,
    /// `.push(..)` on a field or variable named `merge_block_writes`.
    MergeBlockWritePush,
    /// `.projects`/`.orders` outside the construction owner and its children.
    ConstructionFieldAccess,
    /// An attribute suppressing the compiler's dead-code warning.
    DeadCodeSuppression,
}

impl Counter {
    pub(super) const ALL: [Counter; 6] = [
        Counter::VanillaIdLiteral,
        Counter::PathEquality,
        Counter::Panic,
        Counter::MergeBlockWritePush,
        Counter::ConstructionFieldAccess,
        Counter::DeadCodeSuppression,
    ];
}

#[derive(Debug, Default)]
pub(super) struct ModuleFacts {
    pub(super) name: String,
    /// Production lines of the files this module owns, `#[cfg(test)]` items
    /// excluded.
    pub(super) lines: usize,
    /// Referenced top-level module index → number of references.
    pub(super) refs: BTreeMap<usize, usize>,
    pub(super) metrics: super::structure::Metrics,
    counts: [usize; Counter::ALL.len()],
}

impl ModuleFacts {
    pub(super) fn count(&self, counter: Counter) -> usize {
        self.counts[counter as usize]
    }
}

pub(super) struct CoreFacts {
    /// The children of `lib.rs`, sorted by name; index = graph node.
    pub(super) modules: Vec<ModuleFacts>,
    /// `lib.rs` itself: part of the anti-pattern totals, not a graph node.
    pub(super) root: ModuleFacts,
    /// Production items (including associated items) plus non-item statements,
    /// keyed by source path. Item statements count once, as declarations.
    pub(super) files: BTreeMap<PathBuf, usize>,
    /// Named production paths crossing into the D65 move set, below the
    /// top-level graph's granularity. This never changes the SCC metric.
    pub(super) domain_refs: Vec<super::domain_boundary::Reference>,
    pub(super) warnings: Vec<super::cost::Warning>,
}

impl CoreFacts {
    pub(super) fn edges(&self) -> Vec<Vec<usize>> {
        self.modules
            .iter()
            .map(|module| module.refs.keys().copied().collect())
            .collect()
    }

    pub(super) fn total(&self, counter: Counter) -> usize {
        self.modules
            .iter()
            .chain([&self.root])
            .map(|module| module.count(counter))
            .sum()
    }
}

/// Reads the crate whose root is `src/lib.rs`.
pub(super) fn collect(src: &Path, input: &mut super::Input) -> Result<CoreFacts, String> {
    let lib = src.join("lib.rs");
    let (file, lines) = parse(&lib, input)?;
    let mut modules = BTreeMap::new();
    let mut root_uses = Vec::new();
    for item in &file.items {
        match item {
            Item::Mod(module) if !is_test_only(&module.attrs) => {
                // A missing or unparsable file is reported by the walk below.
                let test_file = module.content.is_none()
                    && module_file(&lib, src, false, module, input).is_ok_and(|(path, _)| {
                        is_test_file(&path)
                            && parse(&path, input).is_ok_and(|(file, _)| is_test_only(&file.attrs))
                    });
                if !test_file {
                    modules.insert(module.ident.to_string(), 0);
                }
            }
            Item::Use(item_use) if !is_test_only(&item_use.attrs) => root_uses.push(item_use),
            _ => {}
        }
    }
    for (index, slot) in modules.values_mut().enumerate() {
        *slot = index;
    }
    let mut aliases = BTreeMap::new();
    for item_use in root_uses {
        root_aliases(&modules, &item_use.tree, None, &mut aliases);
    }
    let resolver = Resolver { modules, aliases };

    let mut facts: Vec<ModuleFacts> = resolver
        .modules
        .keys()
        .map(|name| ModuleFacts {
            name: name.clone(),
            ..ModuleFacts::default()
        })
        .collect();
    facts.push(ModuleFacts {
        name: "lib.rs".into(),
        ..ModuleFacts::default()
    });
    let mut errors = Vec::new();
    let mut files = BTreeMap::new();
    let input_structure = input.structure;
    let mut collector = Collector {
        input,
        src,
        resolver: &resolver,
        current: facts.len() - 1,
        facts: &mut facts,
        files: &mut files,
        file_nodes: 0,
        in_construction: false,
        scope: Vec::new(),
        inline_depth: 0,
        file: PathBuf::new(),
        child_dir: PathBuf::new(),
        test_lines: Vec::new(),
        errors: &mut errors,
        domain_refs: super::domain_boundary::Index::default(),
        structure: input_structure,
        slots: src
            .ends_with("crates/mc-core/src")
            .then(super::cost::slots::Searches::default),
        warnings: Vec::new(),
        cost_sites: 0,
        legacy_struct: false,
        legacy_suppression_seen: false,
        block_depth: 0,
        field: None,
    };
    collector.walk_file(&file, lines, &lib, src.to_path_buf());
    if let Some(searches) = collector.slots.take() {
        searches.finish(&mut collector.warnings);
    }
    let domain_refs = std::mem::take(&mut collector.domain_refs).finish();
    let warnings = collector.warnings;
    if !errors.is_empty() {
        return Err(errors.join("; "));
    }
    let root = facts.pop().unwrap_or_default();
    Ok(CoreFacts {
        modules: facts,
        root,
        files,
        domain_refs,
        warnings,
    })
}

fn parse(path: &Path, input: &mut super::Input) -> Result<(syn::File, usize), String> {
    let source = match &mut input.tree {
        Some(tree) => tree.read(path),
        None => fs::read_to_string(path),
    }
    .map_err(|err| format!("{}: read failed: {err}", path.display()))?;
    let file = syn::parse_file(&source)
        .map_err(|err| format!("{}: parse failed: {err}", path.display()))?;
    Ok((file, source.lines().count()))
}

fn is_test_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with("_tests.rs") || name == "tests.rs")
}

/// `#[cfg(test)]`, `#[cfg(all(.., test, ..))]` or `#[test]`.
pub(super) fn is_test_only(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        let path = attr.path();
        path.segments
            .last()
            .is_some_and(|last| last.ident == "test")
            || (path.is_ident("cfg") && attr.parse_args::<Meta>().is_ok_and(|m| requires_test(&m)))
    })
}

fn requires_test(meta: &Meta) -> bool {
    match meta {
        Meta::Path(path) => path.is_ident("test"),
        Meta::List(list) if list.path.is_ident("all") => list
            .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            .is_ok_and(|items| items.iter().any(requires_test)),
        _ => false,
    }
}

/// Count lint suppressions, including conditional ones, without evaluating cfg.
fn dead_code_suppressions(meta: &Meta) -> usize {
    match meta {
        Meta::List(list) if list.path.is_ident("allow") || list.path.is_ident("expect") => list
            .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            .map(|items| {
                items.iter().filter(|item| matches!(item, Meta::Path(path)
                    if path.is_ident("dead_code") || path.is_ident("unused") || path.is_ident("warnings"))).count()
            })
            .unwrap_or(0),
        Meta::List(list) if list.path.is_ident("cfg_attr") => list
            .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            .map(|items| items.iter().skip(1).map(dead_code_suppressions).sum())
            .unwrap_or(0),
        _ => 0,
    }
}

/// The file behind `mod name;` declared in `file`, and the directory its own
/// child modules resolve against (rustc's rules: `#[path]` is relative to the
/// declaring file's directory, or to the module directory inside an inline
/// module; a `#[path]` file owns its directory like `mod.rs`).
fn module_file(
    file: &Path,
    child_dir: &Path,
    inline: bool,
    module: &ItemMod,
    input: &super::Input,
) -> Result<(PathBuf, PathBuf), String> {
    let name = module.ident.to_string();
    let explicit = module.attrs.iter().find_map(|attr| match &attr.meta {
        Meta::NameValue(pair) if pair.path.is_ident("path") => match &pair.value {
            Expr::Lit(lit) => match &lit.lit {
                Lit::Str(value) => Some(value.value()),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    });
    if let Some(relative) = explicit {
        let base = if inline {
            child_dir.to_path_buf()
        } else {
            file.parent().map(Path::to_path_buf).unwrap_or_default()
        };
        let path = base.join(relative);
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        return Ok((path, dir));
    }
    let exists = |path: &Path| match &input.tree {
        Some(tree) => tree.contains(path),
        None => path.is_file(),
    };
    let flat = child_dir.join(format!("{name}.rs"));
    if exists(&flat) {
        return Ok((flat, child_dir.join(&name)));
    }
    let nested = child_dir.join(&name).join("mod.rs");
    if exists(&nested) {
        return Ok((nested, child_dir.join(&name)));
    }
    Err(format!(
        "{}: no file for `mod {name};` (looked for {} and {})",
        file.display(),
        flat.display(),
        nested.display()
    ))
}

/// Root re-exports (`pub use tick::Foo as Bar;`) name a top-level module.
fn root_aliases(
    modules: &BTreeMap<String, usize>,
    tree: &UseTree,
    module: Option<usize>,
    aliases: &mut BTreeMap<String, usize>,
) {
    match tree {
        UseTree::Path(path) => {
            let segment = path.ident.to_string();
            let module = match module {
                Some(module) => Some(module),
                None if segment == "crate" || segment == "self" => None,
                None => match modules.get(&segment) {
                    Some(&index) => Some(index),
                    None => return,
                },
            };
            root_aliases(modules, &path.tree, module, aliases);
        }
        UseTree::Name(name) => {
            if let Some(module) = module {
                aliases.insert(name.ident.to_string(), module);
            }
        }
        UseTree::Rename(rename) => {
            if let Some(module) = module {
                aliases.insert(rename.rename.to_string(), module);
            }
        }
        UseTree::Glob(_) => {}
        UseTree::Group(group) => {
            for tree in &group.items {
                root_aliases(modules, tree, module, aliases);
            }
        }
    }
}

struct Resolver {
    modules: BTreeMap<String, usize>,
    aliases: BTreeMap<String, usize>,
}

impl Resolver {
    fn root_name(&self, name: &str) -> Option<usize> {
        self.modules
            .get(name)
            .or_else(|| self.aliases.get(name))
            .copied()
    }
}

struct Collector<'a> {
    input: &'a mut super::Input,
    src: &'a Path,
    resolver: &'a Resolver,
    facts: &'a mut [ModuleFacts],
    files: &'a mut BTreeMap<PathBuf, usize>,
    file_nodes: usize,
    in_construction: bool,
    /// Index into `facts` the code being visited belongs to.
    current: usize,
    /// Module path below the crate root, e.g. `["tick", "players"]`.
    scope: Vec<String>,
    inline_depth: usize,
    file: PathBuf,
    child_dir: PathBuf,
    /// Inclusive line ranges of skipped test items in `file`.
    test_lines: Vec<(usize, usize)>,
    errors: &'a mut Vec<String>,
    domain_refs: super::domain_boundary::Index,
    structure: bool,
    slots: Option<super::cost::slots::Searches>,
    warnings: Vec<super::cost::Warning>,
    cost_sites: usize,
    field: Option<String>,
    legacy_struct: bool,
    legacy_suppression_seen: bool,
    block_depth: usize,
}

impl Collector<'_> {
    fn check_cost(&mut self, before: usize, sig: &syn::Signature, body: &syn::Block) {
        if self.cost_sites != before {
            super::cost::scan(sig, body, &self.file, &self.scope, &mut self.warnings);
        }
    }

    fn walk_file(&mut self, file: &syn::File, lines: usize, path: &Path, child_dir: PathBuf) {
        if is_test_only(&file.attrs) {
            return;
        }
        let file_path = std::mem::replace(&mut self.file, path.to_path_buf());
        let dir = std::mem::replace(&mut self.child_dir, child_dir);
        let tests = std::mem::take(&mut self.test_lines);
        let depth = std::mem::take(&mut self.inline_depth);
        let nodes = std::mem::take(&mut self.file_nodes);
        let in_construction = self.in_construction;
        self.in_construction |= path.parent().and_then(Path::file_name).is_some_and(|name| {
            name == "settlements"
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("construction") && name.ends_with(".rs"))
        });
        for attr in &file.attrs {
            self.visit_attribute(attr);
        }
        for item in &file.items {
            self.visit_item(item);
        }
        if let Some(searches) = &mut self.slots {
            searches.observe(file, path, &self.scope);
        }
        if !super::cost::gated(&file.attrs) {
            self.observe_structure(&file.items);
        }
        let skipped = covered_lines(&mut self.test_lines);
        self.facts[self.current].lines += lines.saturating_sub(skipped);
        let path = std::mem::replace(&mut self.file, file_path);
        self.files
            .insert(path, std::mem::replace(&mut self.file_nodes, nodes));
        self.in_construction = in_construction;
        self.child_dir = dir;
        self.test_lines = tests;
        self.inline_depth = depth;
    }

    fn observe_structure(&mut self, items: &[Item]) {
        if self.structure {
            self.facts[self.current]
                .metrics
                .observe(items, &self.file, self.src, &self.scope);
        }
    }

    fn skip(&mut self, span: Span) {
        self.test_lines.push((span.start().line, span.end().line));
    }

    fn count(&mut self, counter: Counter) {
        self.facts[self.current].counts[counter as usize] += 1;
    }

    fn literal(&mut self, lit: &LitStr) {
        if lit.value().starts_with("minecraft:") {
            self.count(Counter::VanillaIdLiteral);
        }
    }

    /// Records a reference to another top-level module. `segments` is a path
    /// as written; only `crate::` and `super::` paths can leave the current
    /// top-level module (`self::` stays inside it, and a bare name is a local
    /// or extern item, or an import whose `use` was already recorded).
    fn reference(&mut self, names: &[String]) {
        self.domain_refs
            .record(&self.scope, names, &self.file, self.field.as_deref());
        let mut segments = names.iter().map(String::as_str);
        if self.scope.is_empty() {
            return; // `lib.rs` is not a graph node.
        }
        let mut depth = self.scope.len();
        let mut next = segments.next();
        match next {
            Some("crate") => {
                depth = 0;
                next = segments.next();
            }
            Some("super") => {
                while next == Some("super") {
                    let Some(up) = depth.checked_sub(1) else {
                        return;
                    };
                    depth = up;
                    next = segments.next();
                }
            }
            _ => return,
        }
        if depth > 0 {
            return; // Still inside the current top-level module.
        }
        let Some(target) = next.and_then(|name| self.resolver.root_name(name)) else {
            return;
        };
        if target != self.current {
            *self.facts[self.current].refs.entry(target).or_default() += 1;
        }
    }

    /// Fallback for macro bodies that are not comma-separated expressions.
    /// Token shapes stand in for the expression checks here: `x.path() ==`
    /// or `!=` (left operand only: a right operand has no token boundary),
    /// `merge_block_writes.push(..)` and `panic!`.
    fn macro_tokens(&mut self, tokens: TokenStream) {
        let tokens: Vec<TokenTree> = tokens.into_iter().collect();
        let at = |offset: usize| tokens.get(offset);
        let mut index = 0;
        while index < tokens.len() {
            match &tokens[index] {
                TokenTree::Group(group) => self.macro_tokens(group.stream()),
                TokenTree::Literal(literal) => {
                    if let Lit::Str(lit) = Lit::new(literal.clone()) {
                        self.literal(&lit);
                    }
                }
                TokenTree::Punct(punct) => {
                    if punct.as_char() == '.'
                        && is_ident(at(index + 1), "path")
                        && parens(at(index + 2)).is_some_and(|args| args.stream().is_empty())
                        && (is_punct(at(index + 3), '=') || is_punct(at(index + 3), '!'))
                        && is_punct(at(index + 4), '=')
                    {
                        self.count(Counter::PathEquality);
                    }
                }
                TokenTree::Ident(ident) => {
                    if ident == "panic" && is_punct(at(index + 1), '!') {
                        self.count(Counter::Panic);
                    }
                    if ident == "merge_block_writes"
                        && is_punct(at(index + 1), '.')
                        && is_ident(at(index + 2), "push")
                        && parens(at(index + 3)).is_some()
                    {
                        self.count(Counter::MergeBlockWritePush);
                    }
                    if ident == "crate" || ident == "super" {
                        let mut segments = vec![ident.to_string()];
                        while is_punct(at(index + 1), ':') && is_punct(at(index + 2), ':') {
                            let Some(TokenTree::Ident(next)) = at(index + 3) else {
                                break;
                            };
                            segments.push(next.to_string());
                            index += 3;
                        }
                        self.reference(&segments);
                    }
                }
            }
            index += 1;
        }
    }
}

/// Expand groups and renames once, letting each consumer choose its lexical
/// scope. Glob imports are references but do not establish a named binding.
pub(super) fn imports(item: &ItemUse, mut emit: impl FnMut(&[String], Option<&str>)) {
    fn walk(
        tree: &UseTree,
        prefix: &mut Vec<String>,
        emit: &mut impl FnMut(&[String], Option<&str>),
    ) {
        match tree {
            UseTree::Path(path) => {
                prefix.push(path.ident.to_string());
                walk(&path.tree, prefix, emit);
                prefix.pop();
            }
            UseTree::Name(name) => {
                prefix.push(name.ident.to_string());
                emit(prefix, prefix.last().map(String::as_str));
                prefix.pop();
            }
            UseTree::Rename(rename) => {
                prefix.push(rename.ident.to_string());
                emit(prefix, Some(&rename.rename.to_string()));
                prefix.pop();
            }
            UseTree::Glob(_) => emit(prefix, None),
            UseTree::Group(group) => {
                for tree in &group.items {
                    walk(tree, prefix, emit);
                }
            }
        }
    }
    if item.leading_colon.is_none() {
        walk(&item.tree, &mut Vec::new(), &mut emit);
    }
}

fn is_punct(token: Option<&TokenTree>, ch: char) -> bool {
    matches!(token, Some(TokenTree::Punct(punct)) if punct.as_char() == ch)
}

fn is_ident(token: Option<&TokenTree>, name: &str) -> bool {
    matches!(token, Some(TokenTree::Ident(ident)) if ident == name)
}

fn parens(token: Option<&TokenTree>) -> Option<&Group> {
    match token {
        Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Parenthesis => Some(group),
        _ => None,
    }
}

/// Number of distinct lines covered by the inclusive `ranges`.
fn covered_lines(ranges: &mut [(usize, usize)]) -> usize {
    ranges.sort_unstable();
    let mut covered = 0;
    let mut next_free = 0;
    for &(start, end) in ranges.iter() {
        let start = start.max(next_free);
        if end >= start {
            covered += end - start + 1;
            next_free = end + 1;
        }
    }
    covered
}

fn item_attrs(item: &Item) -> &[Attribute] {
    match item {
        Item::Const(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::ExternCrate(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::ForeignMod(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Struct(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::TraitAlias(item) => &item.attrs,
        Item::Type(item) => &item.attrs,
        Item::Union(item) => &item.attrs,
        Item::Use(item) => &item.attrs,
        _ => &[],
    }
}

fn impl_item_attrs(item: &ImplItem) -> &[Attribute] {
    match item {
        ImplItem::Const(item) => &item.attrs,
        ImplItem::Fn(item) => &item.attrs,
        ImplItem::Type(item) => &item.attrs,
        ImplItem::Macro(item) => &item.attrs,
        _ => &[],
    }
}

fn trait_item_attrs(item: &TraitItem) -> &[Attribute] {
    match item {
        TraitItem::Const(item) => &item.attrs,
        TraitItem::Fn(item) => &item.attrs,
        TraitItem::Type(item) => &item.attrs,
        TraitItem::Macro(item) => &item.attrs,
        _ => &[],
    }
}

fn is_path_call(expr: &Expr) -> bool {
    match expr {
        Expr::MethodCall(call) => call.method == "path" && call.args.is_empty(),
        Expr::Paren(inner) => is_path_call(&inner.expr),
        _ => false,
    }
}

fn names_merge_block_writes(expr: &Expr) -> bool {
    match expr {
        Expr::Field(field) => {
            matches!(&field.member, Member::Named(name) if name == "merge_block_writes")
        }
        Expr::Path(path) => path.path.is_ident("merge_block_writes"),
        Expr::Paren(inner) => names_merge_block_writes(&inner.expr),
        _ => false,
    }
}

fn is_panic_path(path: &syn::Path) -> bool {
    let mut names = path
        .segments
        .iter()
        .map(|segment| segment.ident.to_string());
    match (names.next(), names.next(), names.next()) {
        (Some(only), None, None) => only == "panic",
        (Some(krate), Some(name), None) => (krate == "std" || krate == "core") && name == "panic",
        _ => false,
    }
}

impl<'ast> Visit<'ast> for Collector<'_> {
    fn visit_attribute(&mut self, attr: &'ast Attribute) {
        let mut count = dead_code_suppressions(&attr.meta);
        let legacy_field = self.legacy_struct && self.field.as_deref() == Some("vertical");
        let directly_allows_dead_code = matches!(&attr.meta, Meta::List(list)
            if list.path.is_ident("allow")
                && list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
                    .is_ok_and(|items| items.iter().any(|item|
                        matches!(item, Meta::Path(path) if path.is_ident("dead_code")))));
        if legacy_field && directly_allows_dead_code && !self.legacy_suppression_seen {
            // Old saved records include this field; deny_unknown_fields must still accept it.
            self.legacy_suppression_seen = true;
            count -= 1;
        }
        self.facts[self.current].counts[Counter::DeadCodeSuppression as usize] += count;
    }

    fn visit_visibility(&mut self, _: &'ast Visibility) {}

    fn visit_item(&mut self, item: &'ast Item) {
        if is_test_only(item_attrs(item)) {
            self.skip(item.span());
            return;
        }
        if !matches!(item, Item::Mod(_)) {
            self.file_nodes += 1;
        }
        let gated_module = matches!(item, Item::Mod(m) if super::cost::gated(&m.attrs));
        let collect_structure = self.structure;
        let suspended = if gated_module {
            self.structure = false;
            self.slots.take()
        } else {
            None
        };
        let before = self.cost_sites;
        visit::visit_item(self, item);
        if gated_module {
            self.structure = collect_structure;
            self.slots = suspended;
        }
        if let Item::Fn(f) = item {
            self.check_cost(before, &f.sig, &f.block);
        }
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        if is_test_only(impl_item_attrs(item)) {
            self.skip(item.span());
            return;
        }
        self.file_nodes += 1;
        let before = self.cost_sites;
        visit::visit_impl_item(self, item);
        if let ImplItem::Fn(f) = item {
            self.check_cost(before, &f.sig, &f.block);
        }
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        if is_test_only(trait_item_attrs(item)) {
            self.skip(item.span());
            return;
        }
        self.file_nodes += 1;
        let before = self.cost_sites;
        visit::visit_trait_item(self, item);
        if let TraitItem::Fn(f) = item
            && let Some(body) = &f.default
        {
            self.check_cost(before, &f.sig, body);
        }
    }

    fn visit_foreign_item(&mut self, item: &'ast syn::ForeignItem) {
        let attrs = match item {
            syn::ForeignItem::Fn(item) => &item.attrs[..],
            syn::ForeignItem::Static(item) => &item.attrs[..],
            syn::ForeignItem::Type(item) => &item.attrs[..],
            syn::ForeignItem::Macro(item) => &item.attrs[..],
            _ => &[],
        };
        if is_test_only(attrs) {
            self.skip(item.span());
            return;
        }
        self.file_nodes += 1;
        visit::visit_foreign_item(self, item);
    }

    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        let previous = self.legacy_struct;
        self.legacy_struct = item.ident == "StoredProgress"
            && self.file.ends_with("crates/mc-core/src/villager/lumber.rs")
            && self.scope == ["villager", "lumber"]
            && self.block_depth == 0;
        visit::visit_item_struct(self, item);
        self.legacy_struct = previous;
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.block_depth += 1;
        visit::visit_block(self, block);
        self.block_depth -= 1;
    }

    fn visit_field(&mut self, field: &'ast Field) {
        if is_test_only(&field.attrs) {
            self.skip(field.span());
            return;
        }
        let previous = std::mem::replace(
            &mut self.field,
            field.ident.as_ref().map(ToString::to_string),
        );
        visit::visit_field(self, field);
        self.field = previous;
    }

    fn visit_variant(&mut self, variant: &'ast Variant) {
        if is_test_only(&variant.attrs) {
            self.skip(variant.span());
            return;
        }
        visit::visit_variant(self, variant);
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        if is_test_only(&arm.attrs) {
            self.skip(arm.span());
            return;
        }
        visit::visit_arm(self, arm);
    }

    fn visit_local(&mut self, local: &'ast Local) {
        if is_test_only(&local.attrs) {
            self.skip(local.span());
            return;
        }
        visit::visit_local(self, local);
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        let attrs = match stmt {
            Stmt::Local(local) => &local.attrs[..],
            Stmt::Macro(mac) => &mac.attrs[..],
            _ => &[],
        };
        if is_test_only(attrs) {
            self.skip(stmt.span());
            return;
        }
        if !matches!(stmt, Stmt::Item(_)) {
            self.file_nodes += 1;
        }
        visit::visit_stmt(self, stmt);
    }

    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        let name = module.ident.to_string();
        self.domain_refs.module(&self.scope, &name);
        let parent = self.current;
        if self.scope.is_empty() {
            match self.resolver.modules.get(&name) {
                Some(&index) => self.current = index,
                None => {
                    self.skip(module.span()); // A file gated by `#![cfg(test)]`.
                    return;
                }
            }
        }
        for attr in &module.attrs {
            self.visit_attribute(attr);
        }
        let in_construction = self.in_construction;
        self.in_construction |=
            self.scope.len() == 1 && self.scope[0] == "settlements" && name == "construction";
        match &module.content {
            Some((_, items)) => {
                self.file_nodes += 1;
                self.scope.push(name.clone());
                self.inline_depth += 1;
                self.observe_structure(items);
                let dir = self.child_dir.join(&name);
                let dir = std::mem::replace(&mut self.child_dir, dir);
                for item in items {
                    self.visit_item(item);
                }
                self.child_dir = dir;
                self.inline_depth -= 1;
                self.scope.pop();
            }
            None => match module_file(
                &self.file,
                &self.child_dir,
                self.inline_depth > 0,
                module,
                self.input,
            ) {
                Ok((path, child_dir)) => match parse(&path, self.input) {
                    Ok((file, lines)) => {
                        if !is_test_only(&file.attrs) {
                            self.file_nodes += 1;
                        }
                        self.scope.push(name);
                        self.walk_file(&file, lines, &path, child_dir);
                        self.scope.pop();
                    }
                    Err(err) => self.errors.push(err),
                },
                Err(err) => self.errors.push(err),
            },
        }
        self.current = parent;
        self.in_construction = in_construction;
    }

    fn visit_expr_field(&mut self, field: &'ast syn::ExprField) {
        if !self.in_construction
            && matches!(&field.member, syn::Member::Named(name)
                if name == "projects" || name == "orders")
        {
            self.count(Counter::ConstructionFieldAccess);
        }
        visit::visit_expr_field(self, field);
    }

    fn visit_item_use(&mut self, item: &'ast ItemUse) {
        for attr in &item.attrs {
            self.visit_attribute(attr);
        }
        imports(item, |prefix, binding| {
            if let Some(alias) = binding {
                self.domain_refs.import(&self.scope, prefix, alias);
            }
            self.reference(prefix);
        });
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        if path.leading_colon.is_none() && path.segments.len() > 1 {
            let names: Vec<String> = path
                .segments
                .iter()
                .map(|segment| segment.ident.to_string())
                .collect();
            self.reference(&names);
        }
        visit::visit_path(self, path);
    }

    fn visit_lit_str(&mut self, lit: &'ast LitStr) {
        self.literal(lit);
    }

    fn visit_expr_binary(&mut self, expr: &'ast ExprBinary) {
        if matches!(expr.op, BinOp::Eq(_) | BinOp::Ne(_))
            && (is_path_call(&expr.left) || is_path_call(&expr.right))
        {
            self.count(Counter::PathEquality);
        }
        visit::visit_expr_binary(self, expr);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if call.method == "retain" || call.method == "by_ref" {
            self.cost_sites += 1;
        }
        if call.method == "push" && names_merge_block_writes(&call.receiver) {
            self.count(Counter::MergeBlockWritePush);
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        if is_panic_path(&mac.path) {
            self.count(Counter::Panic);
        }
        self.visit_path(&mac.path);
        match mac.parse_body_with(Punctuated::<Expr, Token![,]>::parse_terminated) {
            Ok(exprs) => {
                for expr in &exprs {
                    Visit::visit_expr(self, expr);
                }
            }
            Err(_) => self.macro_tokens(mac.tokens.clone()),
        }
    }
}
