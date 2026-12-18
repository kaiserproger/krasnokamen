use std::fs;
use std::path::PathBuf;

use super::{Ceilings, breakdown, check};
use crate::code_health::core_ast::{self, Counter};
use crate::code_health::cost::Evidence;
use crate::code_health::module_graph::{decoupling_hints, largest_component, strongly_connected};

/// A throwaway workspace with `crates/mc-core/src/<path>` files.
struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let root =
            std::env::temp_dir().join(format!("xtask-ratchet-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for (path, body) in files {
            let path = root.join("crates/mc-core/src").join(path);
            fs::create_dir_all(path.parent().expect("fixture file has a parent"))
                .expect("create fixture dir");
            fs::write(&path, body).expect("write fixture file");
        }
        Fixture(root)
    }

    fn facts(&self) -> core_ast::CoreFacts {
        core_ast::collect(
            &self.0.join("crates/mc-core/src"),
            &mut super::Input::default(),
        )
        .expect("fixture parses")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn domain_boundary_resolves_children_aliases_and_explicit_reexports() {
    let fixture = Fixture::new(
        "domain-paths",
        &[(
            "lib.rs",
            r#"
        mod villager {
            pub mod brain { pub fn tick() {} }
            mod persistence { fn f() { super::brain::tick(); } }
            fn f() { brain::tick(); }
        }
        mod bridge { pub use crate::villager::brain as ai; }
        mod host {
            use crate::bridge::ai as resident_ai;
            fn f() { resident_ai::tick(); }
        }
    "#,
        )],
    );
    let facts = fixture.facts();
    assert_eq!(facts.domain_refs.len(), 5);
    assert!(
        facts
            .domain_refs
            .iter()
            .all(|reference| reference.target.starts_with("villager::brain"))
    );
}

#[test]
fn domain_boundary_ast_negative_control_is_independent_of_scc() {
    let ceiling = crate::code_health::domain_boundary::CEILING;
    let calls = "crate::villager::brain::tick();".repeat(ceiling);
    let host = format!(
        "fn f() {{ {calls} }}\n\
         #[cfg(test)] fn excluded() {{ crate::villager::brain::tick(); }}\n"
    );
    let fixture = Fixture::new(
        "domain-boundary",
        &[
            (
                "lib.rs",
                "mod host; mod villager { pub mod brain { pub fn tick() {} } } mod settlements { pub struct Registry; }",
            ),
            ("host.rs", &host),
        ],
    );
    let facts = fixture.facts();
    assert_eq!(facts.domain_refs.len(), ceiling);
    assert_eq!(largest_component(&facts.edges()).len(), 1);
    let mut findings = Vec::new();
    crate::code_health::domain_boundary::check(
        &fixture.0,
        &facts.domain_refs,
        &mut findings,
        false,
    );
    assert!(findings.is_empty());
    // This additional import is a named dependency, even without a call. No
    // runtime compilation or unrelated SCC growth is needed to catch it.
    fs::write(
        fixture.0.join("crates/mc-core/src/host.rs"),
        format!("{host}\nuse crate::settlements::Registry as NewOwner;\n"),
    )
    .unwrap();
    let changed = fixture.facts();
    assert_eq!(changed.domain_refs.len(), ceiling + 1);
    assert_eq!(largest_component(&changed.edges()).len(), 1);
    crate::code_health::domain_boundary::check(
        &fixture.0,
        &changed.domain_refs,
        &mut findings,
        false,
    );
    assert_eq!(findings.len(), 1);
    assert!(findings[0].message.contains("D65 inbound domain paths"));
}

#[test]
fn tarjan_finds_every_component() {
    // 0 -> 1 -> 2 -> 0 is a cycle, 2 -> 3, 3 <-> 4 is a second one, 5 is alone.
    let edges = vec![vec![1], vec![2], vec![0, 3], vec![4], vec![3], vec![]];
    let mut components = strongly_connected(&edges);
    components.sort();
    assert_eq!(components, vec![vec![0, 1, 2], vec![3, 4], vec![5]]);
    assert_eq!(largest_component(&edges), vec![0, 1, 2]);
    assert_eq!(largest_component(&[vec![], vec![]]), vec![0]);
}

#[test]
fn decoupling_hints_rank_modules_by_modules_leaving_per_cut_edge() {
    // Ring 0 -> 1 -> 2 -> 0 plus 3 hanging on it (2 -> 3 -> 0). Cutting the
    // one edge 0 -> 1 breaks every cycle; moving 3 out frees only itself.
    let edges = vec![vec![1], vec![2], vec![0, 3], vec![0]];
    let cycle = largest_component(&edges);
    assert_eq!(cycle, vec![0, 1, 2, 3]);
    let hints = decoupling_hints(&edges, &cycle);
    assert_eq!(hints[0].node, 0);
    assert_eq!(hints[0].cut, vec![(0, 1)]);
    assert_eq!(hints[0].leaving, 4);
    let last = hints.last().expect("one hint per module");
    assert_eq!((last.node, last.leaving), (3, 1));
}

#[test]
fn test_code_is_not_production() {
    let a = "\
pub fn f() -> &'static str {
    crate::b::G
}
#[cfg(any(test, feature = \"bench\"))]
pub fn bench() {
    panic!(\"bench builds keep this\");
}
#[cfg(test)]
mod tests {
    fn t() {
        let _ = \"minecraft:test_only\";
        panic!(\"test\");
    }
}
#[cfg(all(test, feature = \"x\"))]
fn only_tests() {
    panic!(\"test\");
}
#[test]
fn bare_test() {
    panic!(\"test\");
}
pub struct S;
impl S {
    #[cfg(test)]
    fn helper() {
        panic!(\"test\");
    }
}
";
    let b = "\
pub const G: &str = \"minecraft:stone\";
#[cfg(test)]
fn uses_a() {
    let _ = crate::a::f();
}
";
    let test_file = "pub fn x() { panic!(\"x\"); let _ = \"minecraft:a\"; crate::a::f(); }\n";
    let fixture = Fixture::new(
        "tests",
        &[
            (
                "lib.rs",
                "mod a;\nmod b;\n#[cfg(test)]\nmod a_tests;\n#[cfg(test)]\nmod helpers_tests;\n",
            ),
            ("a.rs", a),
            ("b.rs", b),
            ("a_tests.rs", test_file),
            ("helpers_tests.rs", test_file),
        ],
    );
    let facts = fixture.facts();
    let names: Vec<&str> = facts.modules.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(facts.total(Counter::VanillaIdLiteral), 1);
    assert_eq!(
        facts.total(Counter::Panic),
        1,
        "only the cfg(any(test, ..)) fn"
    );
    assert_eq!(facts.edges(), vec![vec![1], vec![]], "b -> a is test-only");
    assert_eq!((facts.modules[0].lines, facts.modules[1].lines), (10, 1));
    assert_eq!(facts.root.lines, 2);
}

#[test]
fn production_module_cannot_hide_behind_a_test_filename() {
    let fixture = Fixture::new(
        "production-test-filename",
        &[
            (
                "lib.rs",
                "#[path = \"legacy_tests.rs\"] pub mod legacy;\n#[cfg(test)] mod safe_tests;",
            ),
            (
                "legacy_tests.rs",
                "#![allow(dead_code)]\npub fn obsolete() {}",
            ),
            ("safe_tests.rs", "#![allow(dead_code)]\nfn helper() {}"),
        ],
    );
    let facts = fixture.facts();
    assert_eq!(facts.total(Counter::DeadCodeSuppression), 1);
    let ceilings = Ceilings {
        dead_code_suppressions: 0,
        hot_files: &[],
        split_crates: &[],
        ..super::CEILINGS
    };
    let mut findings = Vec::new();
    check(
        &fixture.0,
        &ceilings,
        &mut findings,
        &mut super::Input::default(),
    );
    assert!(
        findings.iter().any(|f| f
            .message
            .contains("dead-code lint suppressions: 1 is above its ceiling 0")),
        "{findings:?}"
    );
}

#[test]
fn comments_and_attributes_are_not_counted() {
    let a = "\
// let x = \"minecraft:line_comment\";
/// \"minecraft:doc_comment\"
/* \"minecraft:block_comment\" */
#[doc = \"minecraft:doc_attribute\"]
pub fn f() -> &'static str {
    \"minecraft:real\" // \"minecraft:trailing\"
}
";
    let fixture = Fixture::new("comments", &[("lib.rs", "mod a;\n"), ("a.rs", a)]);
    assert_eq!(fixture.facts().total(Counter::VanillaIdLiteral), 1);
}

#[test]
fn dead_code_suppressions_are_ratcheted_in_production_and_split_crates() {
    let fixture = Fixture::new(
        "dead-code-suppressions",
        &[
            (
                "lib.rs",
                "#![allow(dead_code)]\nmod a;\n#[cfg(test)] mod tests;\n",
            ),
            ("tests.rs", "#![allow(dead_code)]\nfn helper() {}"),
            (
                "a.rs",
                r#"
                #[allow(dead_code, unused_variables)] fn a() {}
                #[cfg_attr(feature = "x", allow(unused))] fn b() {}
                #[expect(warnings)] fn c() {}
                #[allow(unused_variables)] fn d() {}
                #[cfg(test)] #[allow(dead_code)] fn test_only() {}
                struct S { #[allow(dead_code)] field: u8 }
            "#,
            ),
        ],
    );
    let split = fixture.0.join("crates/mc-split/src");
    fs::create_dir_all(&split).unwrap();
    fs::write(split.join("lib.rs"), "#![allow(dead_code)]\n").unwrap();
    let ceilings = Ceilings {
        dead_code_suppressions: 6,
        hot_files: &[],
        split_crates: &["mc-split"],
        ..super::CEILINGS
    };
    let mut findings = Vec::new();
    check(
        &fixture.0,
        &ceilings,
        &mut findings,
        &mut super::Input::default(),
    );
    assert!(findings.is_empty(), "{findings:?}");

    // Two new suppressions inside one cfg_attr must both count.
    fs::write(
        split.join("lib.rs"),
        "#![allow(dead_code)]\n#[cfg_attr(not(test), allow(dead_code, unused))] fn hidden() {}\n",
    )
    .unwrap();
    check(
        &fixture.0,
        &ceilings,
        &mut findings,
        &mut super::Input::default(),
    );
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(
        findings[0]
            .message
            .contains("dead-code lint suppressions: 8 is above its ceiling 6"),
        "{findings:?}"
    );
}

#[test]
fn legacy_field_exception_cannot_be_traded_for_a_new_suppression() {
    let fixture = Fixture::new(
        "legacy-suppression",
        &[
            ("lib.rs", "mod villager;"),
            ("villager.rs", "mod lumber;"),
            (
                "villager/lumber.rs",
                "struct StoredProgress { #[allow(dead_code)] vertical: u32 }",
            ),
        ],
    );
    let ceilings = Ceilings {
        dead_code_suppressions: 0,
        hot_files: &[],
        split_crates: &[],
        ..super::CEILINGS
    };
    let mut findings = Vec::new();
    check(
        &fixture.0,
        &ceilings,
        &mut findings,
        &mut super::Input::default(),
    );
    assert!(findings.is_empty(), "{findings:?}");

    // Moving the suppression away from the legacy field must fail at the same total.
    fs::write(
        fixture.0.join("crates/mc-core/src/villager/lumber.rs"),
        "struct StoredProgress { vertical: u32 }\n#[allow(dead_code)] fn new_unused() {}",
    )
    .unwrap();
    check(
        &fixture.0,
        &ceilings,
        &mut findings,
        &mut super::Input::default(),
    );
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(
        findings[0]
            .message
            .contains("dead-code lint suppressions: 1 is above its ceiling 0")
    );

    // The legacy field may not hide a second, wider suppression either.
    fs::write(
        fixture.0.join("crates/mc-core/src/villager/lumber.rs"),
        "struct StoredProgress { #[allow(dead_code, unused)] vertical: u32 }",
    )
    .unwrap();
    findings.clear();
    check(
        &fixture.0,
        &ceilings,
        &mut findings,
        &mut super::Input::default(),
    );
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(
        findings[0]
            .message
            .contains("dead-code lint suppressions: 1 is above its ceiling 0")
    );

    for shadow in [
        "mod abandoned { struct StoredProgress { #[allow(dead_code)] vertical: u32 } }",
        "fn abandoned() { struct StoredProgress { #[allow(dead_code)] vertical: u32 } }",
    ] {
        fs::write(
            fixture.0.join("crates/mc-core/src/villager/lumber.rs"),
            shadow,
        )
        .unwrap();
        findings.clear();
        check(
            &fixture.0,
            &ceilings,
            &mut findings,
            &mut super::Input::default(),
        );
        assert_eq!(findings.len(), 1, "{shadow}: {findings:?}");
        assert!(
            findings[0]
                .message
                .contains("dead-code lint suppressions: 1 is above its ceiling 0")
        );
    }
}

#[test]
fn macro_bodies_are_counted() {
    let a = "\
macro_rules! template {
    () => {
        \"minecraft:in_template\"
    };
}
pub fn g(id: &str, block: &Block, state: &mut State) -> usize {
    let s = format!(\"{}\", \"minecraft:fmt\");
    let v = vec![String::from(\"minecraft:vec\"); 2];
    assert!(matches!(id, \"minecraft:a\" | \"minecraft:b\"), \"{}\", \"minecraft:c\");
    log!(target: \"minecraft:t\", x = %id);
    assert!(block.path() == \"x\" && \"y\" != block.path());
    log!(target: \"t\", state.merge_block_writes.push((1, 2)), block.path() != \"z\", panic!(\"t\"));
    state.merge_block_writes.push((3, 4));
    let _ = Some(1).unwrap_or_else(|| panic!(\"in closure\"));
    s.len() + v.len()
}
";
    let fixture = Fixture::new("macros", &[("lib.rs", "mod a;\n"), ("a.rs", a)]);
    let facts = fixture.facts();
    // template, fmt, vec, a, b, c (a macro inside a macro), t.
    assert_eq!(facts.total(Counter::VanillaIdLiteral), 7);
    assert_eq!(facts.total(Counter::PathEquality), 3);
    assert_eq!(facts.total(Counter::MergeBlockWritePush), 2);
    assert_eq!(facts.total(Counter::Panic), 2);
}

#[test]
fn module_references_resolve_through_super_path_attributes_and_root_reexports() {
    let fixture = Fixture::new(
        "resolve",
        &[
            (
                "lib.rs",
                "mod a;\nmod b;\nmod c;\npub use b::Thing as Alias;\n",
            ),
            (
                "a.rs",
                "mod inner;\n#[path = \"a_extra.rs\"]\nmod extra;\npub fn f() {}\n",
            ),
            (
                "a/inner.rs",
                "use super::super::b::Thing;\npub fn g(_: Thing) {}\n",
            ),
            ("a_extra.rs", "pub fn h() { crate::c::k(); }\n"),
            (
                "b.rs",
                "pub struct Thing;\npub fn uses() { super::c::k(); }\n",
            ),
            (
                "c.rs",
                "pub fn k() { let _: Option<crate::Alias> = None; self::local(); }\nfn local() {}\n",
            ),
        ],
    );
    let facts = fixture.facts();
    assert_eq!(facts.edges(), vec![vec![1, 2], vec![2], vec![1]]);
    assert_eq!(largest_component(&facts.edges()), vec![1, 2]);
    assert_eq!(facts.modules[0].lines, 4 + 2 + 1, "a owns its #[path] file");
}

#[test]
fn a_ratchet_above_its_ceiling_fails() {
    let fixture = Fixture::new(
        "gate",
        &[
            ("lib.rs", "mod a;\nmod b;\n"),
            (
                "a.rs",
                "pub fn f() -> &'static str {\n    crate::b::g();\n    \"minecraft:stone\"\n}\n",
            ),
            (
                "b.rs",
                "pub fn g() {\n    if false {\n        crate::a::f();\n    }\n    panic!(\"x\");\n}\n",
            ),
        ],
    );
    let facts = fixture.facts();
    assert_eq!(breakdown(&facts, Counter::VanillaIdLiteral), "a 1");
    let measured = Ceilings {
        cycle_modules: 2,
        vanilla_id_literals: 1,
        path_equality: 0,
        panics: 1,
        merge_block_write_pushes: 0,
        construction_field_accesses: 0,
        dead_code_suppressions: 0,
        hot_files: &[],
        split_crates: &[],
    };
    let mut findings = Vec::new();
    check(
        &fixture.0,
        &measured,
        &mut findings,
        &mut super::Input::default(),
    );
    assert!(findings.is_empty(), "{findings:?}");

    // Negative control: each ceiling one below its measurement fails alone.
    let lowered = [
        (
            "largest module cycle (modules)",
            Ceilings {
                cycle_modules: 1,
                ..measured
            },
        ),
        (
            "string literals",
            Ceilings {
                vanilla_id_literals: 0,
                ..measured
            },
        ),
        (
            "`panic!` invocations",
            Ceilings {
                panics: 0,
                ..measured
            },
        ),
    ];
    for (name, ceilings) in lowered {
        let mut findings = Vec::new();
        check(
            &fixture.0,
            &ceilings,
            &mut findings,
            &mut super::Input::default(),
        );
        assert_eq!(findings.len(), 1, "{name}: {findings:?}");
        assert!(
            findings[0].message.contains(name) && findings[0].message.contains("above its ceiling"),
            "{name}: {}",
            findings[0].message
        );
    }
}

#[test]
fn split_crate_code_keeps_counting_toward_the_ceilings() {
    let fixture = Fixture::new(
        "split-crate",
        &[
            ("lib.rs", "mod a;\n"),
            (
                "a.rs",
                "pub fn f() -> &'static str {\n    \"minecraft:stone\"\n}\n",
            ),
        ],
    );
    let split = fixture.0.join("crates/mc-split/src");
    fs::create_dir_all(&split).unwrap();
    fs::write(split.join("lib.rs"), "mod b;\n").unwrap();
    fs::write(
        split.join("b.rs"),
        "pub fn g() -> &'static str {\n    \"minecraft:dirt\"\n}\n",
    )
    .unwrap();
    let ceilings = Ceilings {
        cycle_modules: 1,
        vanilla_id_literals: 2,
        path_equality: 0,
        panics: 0,
        merge_block_write_pushes: 0,
        construction_field_accesses: 0,
        dead_code_suppressions: 0,
        hot_files: &[],
        split_crates: &["mc-split"],
    };
    let mut findings = Vec::new();
    check(
        &fixture.0,
        &ceilings,
        &mut findings,
        &mut super::Input::default(),
    );
    assert!(findings.is_empty(), "{findings:?}");

    // Negative control: a literal added in the split crate fails mc-core's ceiling.
    fs::write(
        split.join("b.rs"),
        "pub fn g() -> [&'static str; 2] {\n    [\"minecraft:dirt\", \"minecraft:sand\"]\n}\n",
    )
    .unwrap();
    check(
        &fixture.0,
        &ceilings,
        &mut findings,
        &mut super::Input::default(),
    );
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(
        findings[0]
            .message
            .contains("string literals: 3 is above its ceiling 2"),
        "{}",
        findings[0].message
    );

    // A listed crate that does not exist fails closed.
    let mut findings = Vec::new();
    let missing = Ceilings {
        split_crates: &["mc-gone"],
        ..ceilings
    };
    check(
        &fixture.0,
        &missing,
        &mut findings,
        &mut super::Input::default(),
    );
    assert!(
        findings
            .iter()
            .any(|finding| finding.message.contains("cannot read split crate mc-gone")),
        "{findings:?}"
    );
}

#[test]
fn hot_file_counts_ignore_layout_and_test_code() {
    let fixture = Fixture::new(
        "hot-file-filter",
        &[
            ("lib.rs", "mod a; mod b; #[cfg(test)] mod ignored_tests;"),
            (
                "a.rs",
                r#"
                // let fake = "statements in a comment";
                #[doc = "fn fake() {}"]
                pub fn f() {
                    #[cfg(test)] let ignored = 1;
                    #[cfg(test)] assert!(false);
                    let keep = 1;
                }
                #[cfg(test)] fn test_only() { panic!("ignored"); }
                #[test] fn another_test() { panic!("ignored"); }
                #[cfg(test)] mod tests { fn hidden() {} }
                "#,
            ),
            (
                "b.rs",
                r#"
                struct S;
                impl S {
                    fn production() {}
                    #[cfg(test)] fn hidden() {}
                }
                trait T {
                    fn production();
                    #[cfg(test)] fn hidden();
                }
                unsafe extern "C" {
                    fn production();
                    #[cfg(test)] fn hidden();
                }
                "#,
            ),
            ("ignored_tests.rs", "fn hidden() { let ignored = 1; }"),
        ],
    );
    let facts = fixture.facts();
    let src = fixture.0.join("crates/mc-core/src");
    assert_eq!(facts.files[&src.join("lib.rs")], 2);
    assert_eq!(facts.files[&src.join("a.rs")], 2);
    assert_eq!(facts.files[&src.join("b.rs")], 7);
    assert!(!facts.files.contains_key(&src.join("ignored_tests.rs")));

    fs::write(src.join("a.rs"), "\n\npub fn f() { let keep = 1; }\n").unwrap();
    assert_eq!(fixture.facts().files[&src.join("a.rs")], 2);
}

#[test]
fn hot_file_growth_above_its_measured_ceiling_fails() {
    let fixture = Fixture::new(
        "hot-file-growth",
        &[("lib.rs", "mod a;"), ("a.rs", "fn f() { let first = 1; }")],
    );
    let ceilings = Ceilings {
        hot_files: &[("a.rs", 2)],
        split_crates: &[],
        ..super::CEILINGS
    };
    let mut findings = Vec::new();
    check(
        &fixture.0,
        &ceilings,
        &mut findings,
        &mut super::Input::default(),
    );
    assert!(findings.is_empty(), "{findings:?}");

    // Negative control: one new production statement, not a line-count change.
    fs::write(
        fixture.0.join("crates/mc-core/src/a.rs"),
        "fn f() { let first = 1; let second = 2; }",
    )
    .unwrap();
    check(
        &fixture.0,
        &ceilings,
        &mut findings,
        &mut super::Input::default(),
    );
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(
        findings[0]
            .message
            .contains("a.rs: 3 is above its ceiling 2")
    );
}

#[test]
fn construction_accesses_count_only_outside_the_owner_and_children() {
    let fixture = Fixture::new(
        "construction-access",
        &[
            (
                "lib.rs",
                "mod settlements; mod other; fn f() { show!(r.projects); }",
            ),
            (
                "settlements.rs",
                "mod construction; #[path = \"settlements/construction_extra.rs\"] \
                 mod legacy; mod registry;",
            ),
            (
                "settlements/construction.rs",
                "mod child; fn f() { r.projects; r.orders; }",
            ),
            (
                "settlements/construction/child.rs",
                "fn f() { r.projects; }",
            ),
            (
                "settlements/construction_extra.rs",
                "#[path = \"legacy_child.rs\"] mod child; fn f() { r.projects; }",
            ),
            ("settlements/legacy_child.rs", "fn f() { r.orders; }"),
            (
                "settlements/registry.rs",
                r#"
                fn f() { r.projects; r.orders; }
                #[cfg(test)] fn hidden() { r.projects; }
                const TEXT: &str = "r.projects r.orders";
                "#,
            ),
            ("other.rs", "mod construction;"),
            ("other/construction.rs", "fn f() { r.projects; }"),
        ],
    );
    assert_eq!(fixture.facts().total(Counter::ConstructionFieldAccess), 4);
    let measured = Ceilings {
        construction_field_accesses: 4,
        hot_files: &[],
        split_crates: &[],
        ..super::CEILINGS
    };
    let mut findings = Vec::new();
    check(
        &fixture.0,
        &measured,
        &mut findings,
        &mut super::Input::default(),
    );
    assert!(findings.is_empty(), "{findings:?}");
    check(
        &fixture.0,
        &Ceilings {
            construction_field_accesses: 3,
            ..measured
        },
        &mut findings,
        &mut super::Input::default(),
    );
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert!(
        findings[0]
            .message
            .contains("accesses outside construction")
    );

    let inline = Fixture::new(
        "construction-inline",
        &[(
            "lib.rs",
            "mod settlements { mod construction { mod child { fn f() { r.projects; } } } \
             mod registry { fn f() { r.orders; } } }",
        )],
    );
    assert_eq!(inline.facts().total(Counter::ConstructionFieldAccess), 1);
}

#[test]
fn perf001_repeated_writes() {
    let fixture = Fixture::new(
        "growing-writes",
        &[(
            "lib.rs",
            r#"mod farm {
                fn run(writes: &mut Vec<i32>, changes: Vec<[i32; 3]>) {
                    for change in changes {
                        for pos in change {
                            writes.retain(|&old| old != pos);
                            writes.push(pos);
                        }
                    }
                }
                struct Feed;
                impl Feed {
                    fn flush(&self, mut input: Vec<i32>) {
                        let mut output = Vec::with_capacity(8);
                        while let Some(pos) = input.pop() {
                            output.retain(|&old| old != pos);
                            output.push(pos);
                            output.retain(|&old| old != pos);
                            output.push(pos);
                        }
                    }
                }
            }"#,
        )],
    );
    let warnings = fixture.facts().warnings;
    let sites: Vec<_> = warnings
        .iter()
        .map(|w| (w.symbol.as_str(), w.receiver.as_str(), w.line, &w.evidence))
        .collect();
    assert_eq!(
        sites,
        [
            (
                "farm::run",
                "writes",
                5,
                &Evidence::Retain { growth_line: 6 }
            ),
            (
                "farm::flush",
                "output",
                15,
                &Evidence::Retain { growth_line: 16 }
            ),
            (
                "farm::flush",
                "output",
                17,
                &Evidence::Retain { growth_line: 18 }
            ),
        ]
    );
}

#[test]
fn perf001_needs_a_repeated_pair_on_the_same_unbounded_binding() {
    let fixture = Fixture::new(
        "non-growing",
        &[(
            "lib.rs",
            r#"fn publish(v: &mut Vec<i32>, other: &mut Vec<i32>, items: Vec<Vec<i32>>) {
                v.retain(|&x| x > 0); v.push(1);
                for n in 0..8 { v.retain(|&x| x != n); v.push(n); }
                for mut v in items { v.retain(|&x| x > 0); v.push(1); }
                for n in 0.. {
                    v.retain(|&x| x != n); other.push(n);
                    v.retain(|&x| x != n); let mut v = Vec::new(); v.push(n);
                    v.retain(|&x| x != n); v.push(n);
                }
                for n in 0.. {
                    let alias = &mut *v;
                    alias.retain(|&x| x != n); alias.push(n);
                    fn later(v: &mut Vec<i32>) { v.retain(|&x| x > 0); v.push(1); }
                    let _later = || { v.retain(|&x| x > 0); v.push(n); };
                }
                while v.len() < 4 { v.retain(|&x| x > 0); v.push(1); }
                for n in 0.. {
                    v.retain(|&x| x != n); v.push(n);
                    v.truncate(4);
                }
                for n in 0.. {
                    let mut v = Vec::new();
                    v.retain(|&x| x != n); v.push(n);
                }
            }
            #[cfg(test)] fn sample(mut v: Vec<i32>) {
                loop { v.retain(|&x| x > 0); v.push(1); }
            }"#,
        )],
    );
    assert!(fixture.facts().warnings.is_empty());
}

#[test]
fn perf014_filtered_page_and_continuation() {
    let scan = r#"fn page(owner: Option<&Vec<u8>>, limit: usize) {
    let mut live = owner.into_iter().flat_map(|rows| rows.iter())
        .filter(|&&v| v != 0);
    let page: Vec<_> = live.by_ref().take(limit).map(|v| *v).collect();
    let cursor = live.next().is_some();
}"#;
    let fixture = Fixture::new("page-cost", &[("lib.rs", scan)]);
    let warnings = fixture.facts().warnings;
    let [warning] = &warnings[..] else {
        panic!("{warnings:?}")
    };
    assert_eq!(warning.rule(), "PERF014");
    assert_eq!(warning.symbol, "page");
    assert_eq!(warning.receiver, "live");
    assert_eq!((warning.loop_line, warning.line), (2, 3));
    assert_eq!(
        warning.evidence,
        Evidence::FilteredPage {
            take_line: 4,
            lookahead_line: 5,
        }
    );

    for (case, from, to) in [
        ("bounded", "rows.iter()", "rows.iter().take(8)"),
        ("prefetched", ".filter(", ".take(8).filter("),
        ("indexed", ".filter(|&&v| v != 0)", ""),
        ("different", "live.next()", "owner.into_iter().next()"),
        (
            "lazy",
            "let page: Vec<_> = live.by_ref().take(limit).map(|v| *v).collect();",
            "let page = live.by_ref().take(limit);",
        ),
        (
            "shadow",
            "let cursor",
            "let mut live = page.iter(); let cursor",
        ),
        (
            "callback",
            "live.next().is_some()",
            "page.iter().any(|_| live.next().is_some())",
        ),
        ("gated", "let cursor", "#[cfg(test)] let cursor"),
        ("test-only", "fn page", "#[cfg(test)] fn page"),
    ] {
        let source = scan.replace(from, to);
        let negative = Fixture::new(&format!("page-{case}"), &[("lib.rs", &source)]);
        assert!(negative.facts().warnings.is_empty(), "{case}");
    }
}

fn slot_fixture(name: &str, query: &str, field_type: &str) -> Fixture {
    Fixture::new(
        name,
        &[
            (
                "lib.rs",
                "mod query; mod entities { pub struct EntityStore; } mod tick;",
            ),
            (
                "tick.rs",
                &format!(
                    "use crate::entities::EntityStore; pub struct TickState {{ pub entities: {field_type} }}"
                ),
            ),
            ("query.rs", query),
        ],
    )
}

#[test]
fn perf002_consumed_source_in_repeated_helper() {
    let query = r#"use crate::tick::TickState as State;
fn select(world: &mut State, actors: Vec<Slot>) {
    for actor in actors {
        let Some(item) = choose(world, actor) else { continue };
        apply(world, item);
    }
}
fn choose(view: &State, actor: Slot) -> Option<Id> {
    if !active(actor) { return None; }
    view.entities.slots()
        .filter_map(|s| candidate(s, actor))
        .min_by(closer)
        .map(|v| v.id)
}"#;
    let fixture = slot_fixture("consumed", query, "EntityStore");
    let warnings = fixture.facts().warnings;
    let [warning] = &warnings[..] else {
        panic!("{warnings:?}")
    };
    assert_eq!(warning.rule(), "PERF002");
    assert_eq!(warning.symbol, "query::select");
    assert_eq!(warning.receiver, "view.entities");
    assert_eq!((warning.loop_line, warning.line), (3, 10));
    assert_eq!(
        warning.evidence,
        Evidence::FullScan {
            helper: "query::choose".into(),
            call_line: 4,
            consumer_line: 12,
        }
    );
    // Same names on an unrelated store do not establish the source contract.
    assert!(
        slot_fixture("different-store", query, "LocalStore")
            .facts()
            .warnings
            .is_empty()
    );
}

#[test]
fn perf002_block_imports_cannot_rebind_module_types() {
    let body = r#"
fn choose(s: &State, a: u8) -> Option<u8> {
    s.entities.slots().filter_map(|n| (n >= a).then_some(n)).min_by(u8::cmp)
}
fn caller(s: &State, actors: Vec<u8>) {
    for a in actors { let _ = choose(s, a); }
}"#;
    let lib = r#"
mod entities {
    pub struct EntityStore;
    impl EntityStore { pub fn slots(&self) -> std::ops::Range<u8> { 0..10 } }
}
mod tick;
mod queries;
mod fake {
    pub struct State { pub entities: Single }
    pub struct Single;
    impl Single { pub fn slots(&self) -> std::ops::Range<u8> { 0..1 } }
}"#;
    let module = "use crate::tick::TickState as State;";
    let unrelated = "use crate::fake::State;";
    let tick =
        "use crate::entities::EntityStore; pub struct TickState { pub entities: EntityStore }";
    for (outer, inner, warn) in [(unrelated, module, false), (module, unrelated, true)] {
        for local in ["", inner] {
            let query = format!(
                "{outer}{body}\nfn unrelated() {{ {local} let _ = std::mem::size_of::<State>(); }}"
            );
            let fixture = Fixture::new(
                "slot-module-binding",
                &[("lib.rs", lib), ("tick.rs", tick), ("queries.rs", &query)],
            );
            let warnings = fixture.facts().warnings;
            assert_eq!(
                warnings.iter().any(|w| w.rule() == "PERF002"),
                warn,
                "{query}"
            );
        }
    }
    let query = format!("{module}{body}");
    let tick = "use crate::fake::Single as EntityStore; pub struct TickState { pub entities: EntityStore }
                fn unrelated() { use crate::entities::EntityStore; let _ = std::mem::size_of::<EntityStore>(); }";
    let fixture = Fixture::new(
        "slot-field-binding",
        &[("lib.rs", lib), ("tick.rs", tick), ("queries.rs", &query)],
    );
    assert!(fixture.facts().warnings.is_empty());
}

#[test]
fn perf002_requires_an_unshadowed_repeated_call_and_full_consumption() {
    let query = r#"use crate::tick::TickState;
fn nearest(s: &TickState, a: Slot) -> Option<Slot> {
    s.entities.slots().filter_map(|i| candidate(i,a)).min_by(closer)
}
fn run(s: &mut TickState, actors: Vec<Slot>) {
    let once = nearest(s, origin());
    for a in actors {
        let later = || nearest(s, a);
        let future = async { nearest(s, a) };
        let _ = once;
    }
}"#;
    let repeated = "for a in actors { let _ = nearest(s, a); }";
    let direct = format!("{query}\nfn other(s: &TickState, actors: Vec<Slot>) {{ {repeated} }}");
    let fixture = slot_fixture("direct", &direct, "EntityStore");
    let warnings = fixture.facts().warnings;
    assert_eq!(
        warnings
            .iter()
            .map(|w| w.symbol.as_str())
            .collect::<Vec<_>>(),
        ["query::other"]
    );
    for (case, declaration) in [
        ("wrapper", "fn nearest(s: &Wrapper"),
        ("generic", "fn nearest<TickState>(s: &TickState"),
        (
            "gated-helper",
            "#[cfg(feature = \"only\")] fn nearest(s: &TickState",
        ),
        ("test-helper", "#[cfg(test)] fn nearest(s: &TickState"),
        ("future", "async fn nearest(s: &TickState"),
    ] {
        let source = direct.replace("fn nearest(s: &TickState", declaration);
        assert!(
            slot_fixture(case, &source, "EntityStore")
                .facts()
                .warnings
                .is_empty(),
            "{case}"
        );
    }
    for (case, body, chain) in [
        ("one-per-phase", "", ""),
        ("small", "for a in 0..4 { nearest(s, a); }", ""),
        (
            "closure",
            "for a in actors { let nearest = override_fn; nearest(s, a); }",
            "",
        ),
        (
            "local-item",
            "for a in actors { fn nearest() {} nearest(s, a); }",
            "",
        ),
        (
            "deferred",
            "for a in actors { register(|| nearest(s, a)); }",
            "",
        ),
        (
            "test",
            "for a in actors { #[cfg(test)] let _ = nearest(s, a); }",
            "",
        ),
        (
            "conditional",
            "#[cfg(feature = \"only\")] for a in actors { nearest(s, a); }",
            "",
        ),
        (
            "shadow",
            "for a in actors { let s = other(); nearest(s, a); }",
            "",
        ),
        ("macro", "for a in actors { invoke!(nearest(s, a)); }", ""),
        (
            "indexed",
            repeated,
            "s.entities.item_slots().filter_map(f).min_by(closer)",
        ),
        (
            "bounded",
            repeated,
            "s.entities.slots().take(8).filter_map(f).min_by(closer)",
        ),
        ("lazy", repeated, "s.entities.slots().filter_map(f)"),
        (
            "short-circuit",
            repeated,
            "s.entities.slots().filter_map(f).next()",
        ),
        (
            "other",
            repeated,
            "other.entities.slots().filter_map(f).min_by(closer)",
        ),
        (
            "rebind",
            repeated,
            "let s = other(); s.entities.slots().filter_map(f).min_by(closer)",
        ),
        (
            "ufcs",
            repeated,
            "Other::slots(&s.entities).filter_map(f).min_by(closer)",
        ),
    ] {
        let mut source = query.to_owned();
        source.insert_str(source.rfind('}').unwrap(), body);
        if !chain.is_empty() {
            source = source.replace(
                "s.entities.slots().filter_map(|i| candidate(i,a)).min_by(closer)",
                chain,
            );
        }
        assert!(
            slot_fixture(case, &source, "EntityStore")
                .facts()
                .warnings
                .is_empty(),
            "{case}"
        );
    }
}

#[test]
fn an_unparsable_file_fails_closed() {
    let fixture = Fixture::new(
        "broken",
        &[("lib.rs", "mod a;\nmod missing;\n"), ("a.rs", "pub fn (\n")],
    );
    let mut findings = Vec::new();
    let analysis = check(
        &fixture.0,
        &super::CEILINGS,
        &mut findings,
        &mut super::Input::default(),
    );
    assert!(!analysis.complete);
    assert_eq!(findings.len(), 1);
    assert!(
        findings[0].message.contains("parse failed"),
        "{}",
        findings[0].message
    );
    assert!(findings[0].message.contains("no file for `mod missing;`"));
}
