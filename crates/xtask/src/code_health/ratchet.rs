//! Coherence ratchets for `mc-core` production code, measured on the syntax
//! tree (`core_ast`) and the module graph (`module_graph`), never on text.
//!
//! Each ceiling is the value measured when it was last set. A measurement
//! above its ceiling fails code-health. A measurement below it prints
//! `ceiling can drop to N`: lower the constant in the same change. Raising a
//! ceiling is an explicit edit of the constant with a reason comment next to
//! it; there is no flag or environment override. Anti-pattern crate totals
//! survive file splits and crate splits (the split crates keep counting); the
//! hot-file ceilings deliberately reward extraction.

use std::path::Path;

use super::Finding;
use super::core_ast::{self, CoreFacts, Counter};
use super::module_graph;
use super::{Analysis, Input};

#[derive(Clone, Copy, Debug)]
pub(super) struct Ceilings {
    /// Modules in the largest strongly connected component of the top-level
    /// module graph: no module may join the cycle.
    pub(super) cycle_modules: usize,
    pub(super) vanilla_id_literals: usize,
    pub(super) path_equality: usize,
    pub(super) panics: usize,
    pub(super) merge_block_write_pushes: usize,
    pub(super) construction_field_accesses: usize,
    pub(super) dead_code_suppressions: usize,
    /// Paths relative to `crates/mc-core/src`.
    pub(super) hot_files: &'static [(&'static str, usize)],
    /// Domain crates split out of `mc-core` (ADR 0021), as `crates/<name>`:
    /// their production code counts toward every anti-pattern ceiling, so a
    /// move never loosens one. The module cycle and hot files stay mc-core's.
    pub(super) split_crates: &'static [&'static str],
}

pub(super) const CEILINGS: Ceilings = Ceilings {
    // Original ceilings measured on ffd52010, 2026-11-07.
    // Config owns block-log policy, 2026-11-09: config, debt and carrier
    // blocks leave the cycle without moving runtime state.
    // Settled-block orchestration is a tick child: 185 modules, 2026-11-09.
    // Books is a pure encoding leaf: 184 modules, 2026-11-09.
    // Merge ec3a463a (LedgerMobsB01) adds the sniffer, parrot and strider tick
    // modules, all of which drive TickState: 187 modules, 2026-11-12.
    // D9 entity-view ownership, 2026-11-17: `entity_views` was the page
    // container for `boundary::EntityView` records with a single out-edge back
    // to `boundary` and no algorithm of its own; as `boundary::views` it stops
    // being a false top-level cycle node: 186 modules.
    // D124 `EntityId` in mc-domain, 2026-11-27: `target_grid` named only that
    // id from the cycle and leaves it: 185 modules.
    // D128 cut 3 (mc-light), 2026-11-27: the light module left mc-core; its only
    // out-edge was the `TickState::{brightness, raw_brightness}` impl, which now
    // lives in `world.rs` (already in the cycle): 184 modules.
    // D128 cut 2 (mc-placement, 2026-11-27): placement, placement_shapes and
    // chests leave core as the pure `&BlockRegistry` placement-state owner,
    // together with the copper family tables and the concrete rule. On the
    // tree merged with cut 3: 182 modules, 196 top-level modules, 245,946
    // production lines.
    // D124 inventory combined with the sealed batch 2 cuts: 178 modules.
    // D128 chunk-loader combined with that batch: 176 modules.
    // D124 survival combined with inventory, placement, light and chunk-loader: 174 modules.
    // D161 mc-blueprint leaves the cycle at 174: blueprint and species were already outside it.
    // mc-entity-motion takes the motion kernel and its dolphin air edge out of core (173);
    // D162 plants and chorus move below core as well; write settlement belongs to tick (172 combined).
    // Block loot moves below core; only tick-side custody and settlement remain (171).
    cycle_modules: 171,
    // Offline conversion/tools moved above core, 2026-11-08:
    // canonical code-health measured 2617 literals and 114 path comparisons.
    // Canonical ITEM_REGISTRY cutover, 2026-11-11: measured 2598, no spare headroom.
    // Merge ec3a463a (LedgerMobsB01) adds 29 mob-behaviour ids (armadillo,
    // blueprint, loot, frog, mounts, parrot, sleep, sniffer, strider): 2646, 2026-11-12.
    // Q04 climate variants, 2026-11-11: +1 (2647). The cow, pig, chicken and
    // zombie_nautilus identifiers live once as blueprint::VARIANT_* constants
    // that key both the registry mapping and the capture path.
    // CivSimLanding merge of main 71d1c127, 2026-11-12: the ITEM_REGISTRY
    // cutover and main's mob ids measure 2628 together, no spare headroom.
    // Kelp-wash fix a5a8a865 and villager doors b293281d, 2026-11-13: the
    // `washed_away_by_fluids` and `mob_interactable_doors` block tags resolve
    // once at registry load (the remedy this ratchet asks for): 2631.
    // Drowned joins the `hunts_villagers` capability table next to zombie,
    // zombie_villager and husk (vanilla Drowned targets AbstractVillager),
    // 2026-11-13: 2632.
    // R6 G1 (CrowdPush, 2026-11-18): the player and falling-block body sizes are
    // contract lookups, and their type names live once as
    // `blueprint::PLAYER_TYPE_NAME` / `FALLING_BLOCK_TYPE_NAME`, which the
    // existing loot and falling-block sites reuse: no headroom taken.
    // D10 whole-tree evidence resolves log/soil tags at load; BLOCK_REGISTRY
    // reuse and the already-resolved dirt state remove one net literal, 2026-11-17: 2631.
    // MotionYaw 2026-11-18: the head-controller capability names shulker,
    // phantom and happy_ghast once, whose vanilla BodyRotationControl overrides
    // keep the head on the body: +3, 2634.
    // canonical extraction-tool data table (31 tools), PrepPortions 2026-11-18:
    // +29, 2663 with MotionYaw; moves to mc-data with typed CoreRegistry
    // resolution after the 19:00 cut (PLAN post-cut queue).
    // D123Battle 2026-11-23: the slime/magma-cube hop and dolphin
    // located-treasure regressions name their vanilla fixtures directly
    // (`minecraft:slime`, `minecraft:magma_cube`, `minecraft:chest`,
    // `minecraft:shipwreck`): +5, 2668. Resolving them through typed registry
    // ids in the fixtures is the follow-up that returns this to 2663.
    // D123 integration 2026-11-24: the predicate refusal names its registry
    // once (`minecraft:predicate`, command_context.rs, review Mechanics7 N1:
    // the translated error carries the id and the registry): +1, 2669.
    // D124 block-drops cut, 2026-12-02: integrated split-crate total measures 2667.
    vanilla_id_literals: 2_667,
    // Measured 113 on 87c33206, 2026-11-13.
    path_equality: 113,
    panics: 5,
    merge_block_write_pushes: 17,
    // D9 baseline on b58021e61, 2026-11-17, was 31 field accesses; D8 moved
    // every read outside the construction module behind
    // `settlements/construction_access.rs` and renamed the fields to
    // `projects`/`orders` in the same change, so the matcher follows the names
    // in use. 0 on the D8 branch; any new access outside
    // `settlements/construction*.rs` fails.
    construction_field_accesses: 0,
    // The one retained legacy field is individually fenced by core_ast.
    dead_code_suppressions: 0,
    hot_files: &[
        // MotionYaw 2026-11-18: the early-rest head guard, the ReadRow
        // head-controller capability and its initializer: 737. CutTick
        // (ADR 0021 Step 3) moved its owners into `tick/entity_phase/*`:
        // 260 measured on the CutTick merge with main 30418aee2, 2026-11-19.
        // D123Battle 2026-11-23: 261. The step lane now borrows one
        // dimension-filtered dolphin target map per phase (`let dolphin_targets`
        // next to its `StepCtx` field) instead of allocating an `Arc<HashMap>`
        // per tick. Removing the allocation costs the one local binding.
        // D123Battle 2026-11-24: 262. ENTITY-READ-ROW-RARE-TARGET-FIELDS-ON-THE-HOT-ROW
        // replaces the two `Option<[f64; 3]>` fields (64 B per admitted row) with
        // the one `RareMotion` enum and its doc comment: the hot row loses 32 B
        // and the file gains one item. A `rare_motion` submodule would cost the
        // `mod` item it saves, so the enum stays beside the row it belongs to.
        ("tick/entity_phase.rs", 262),
        // D8 moved the record's construction fields behind
        // `settlements/construction_access.rs`; 1028 after the split, measured
        // on the D8 branch, 2026-11-17. The store flip and the queue rules
        // (S1b) took it to 1058. S2 (joint per-project bills, binding liveness,
        // per-project stall watch, addressed queue API) adds 69: 1127. The
        // wave-1 site refactor (SpainLevel's whole-plan sweep, SpainD7Rest's
        // candidate ranking) merged in adds 23: 1150. Review round 1
        // (binding-only incumbent, a joint gate for walls and lamps, and a
        // submission-sequenced retry) adds 51: 1201. The relayout slice
        // (SpainRoads, D10 village re-lay) adds its module declaration and the
        // re-lay vetoes inside the scan: 1214. D8 review round 2 adds 54 (the
        // neighbour-footprint helpers, the per-project summary split, the
        // submission-sequence stamp, the joint-proof funding cause), round 4
        // adds 41 (the persisted carry debt) and the liquid ledger key adds its
        // scan hooks: 1320. The next extraction candidate is the stall watch
        // plus carry recovery, which belong in a construction_recovery module.
        // D8S3's extracted upgrade guard adds six residual statements/items: 1326.
        // Measured 1279 on the PreFinal main+Prep merge, 2026-11-18; 1272
        // after the PrepTerritory/PrepRollover/PrepPortions finals. D42 moves
        // owner-order admission turns into construction_site_turn.rs: 1228;
        // its replanting proof into construction_replant.rs: 1209. Measured
        // 1136 on main 31c50392e (drift after the 1209 entry: the SpainBuilders
        // site withdrawal and the wave-1 relayout merges), 2026-11-19.
        // CIV-UNFUNDED-SITE-SWEEP (D123), 2026-11-23: a sweep's slot hold is
        // scoped to the kinds the pass advanced (`advanced`, `house_advanced`
        // and the ordinary-revisit merge): 1142. The next extraction candidate
        // is `site_project` itself, which belongs beside the sweeps it drives
        // in `construction_site_refusals.rs`.
        // ISSUE-1-17-NO-PERIMETER-WALL-GATE-OR-WELL / F12 gatherer guard (D123, 2026-11-25):
        // a staffed gatherer holds back the street work only; the fortification site is
        // tried first and the `gathering` early return now guards the streets alone: 1144.
        // The ordering is pinned by that row's control patch (its `+` comment lines), so the
        // arm cannot shrink without re-generating it.
        // The house-upgrade lane (D123, 2026-11-25) adds 16: the shared certificate geometry
        // (`certificate_bounds`, read by the completion pass and by the pure
        // `certificate_missing`) and the repair-stage accounting on the certificate tail
        // (1142 -> 1158). The refusal itself writes nothing: `watch_project` names its cause
        // and the missing requirement once per stall shift (`construction.rs:2364-2374`), which
        // is where `missing=` comes from, and the completion pass runs on every stall tick -
        // that is why it warns nothing. Measured 1158 on the D123UpgradeCell tree
        // (code-health 20261125T170814). The certificate/refusal tail is the next extraction
        // candidate: it belongs in a `construction_certificate` module beside `buildings.rs`.
        // Merged tree (Main, D123 integration): F12's +2 above and the upgrade lane's +16
        // stack (1142 + 2 + 16 = 1160, code-health 20261126T003152 passed at 1160).
        // CivStock's log-only diagnostics add 4 (`priority house scan` declines, the
        // refusal line's cursor/sweeps): 1164, measured by code-health on the merged tree.
        // The diagnostics are temporary - remove them (and these 4) once the House
        // milestone's missing-site mechanism is proven and fixed (HANDOFF-49/50).
        // CivStock's site-selection fix (D123, 2026-11-26) adds 5 (the per-kind budget
        // remainder hand-out in `site_project`, the dedicated tree-without-route
        // refusal plumbing): 1169, measured by code-health 20261126T034810 on the
        // merged tree. The next extraction candidate is `site_project`'s sweep
        // hand-out, which belongs in `construction_site_refusals.rs`.
        ("settlements/construction.rs", 1_169),
        // B3 (EdgeScale, 2026-11-18): the edge-visible unlocked-session mirror
        // is projected only when its inputs move, so `Connections` carries one
        // membership generation and advances it in `insert`,
        // `remove_by_connection` and `transfer_to` (834 -> 841). The lock set's
        // own type was extracted to `tick/session_locks.rs` instead. CutTick
        // (ADR 0021 Step 3) moved its owners into `tick/*`: 261 measured on the
        // CutTick merge with main 30418aee2, 2026-11-19.
        ("tick.rs", 261),
        // MotionYaw 2026-11-18: `set_facing`, the full [yaw, pitch, head]
        // setter that `set_rot` now delegates to: 925.
        // D9 motion-gate extraction, 2026-11-17: the native motion gate policy
        // moved byte-for-byte to its owner `entities/motion_gate.rs`; measured
        // 864 on the CutLand integration tree (main 31c50392e + D9), 2026-11-19.
        // D123 drift: 852 measured on the integrated tree, 2026-11-25.
        ("entities.rs", 852),
    ],
    // Domain crates split from core keep contributing to the anti-pattern counts.
    split_crates: &[
        "mc-block-drops",
        "mc-carrier-blocks",
        "mc-block-ticks",
        "mc-blueprint",
        "mc-books",
        "mc-command-args",
        "mc-command-feedback",
        "mc-command-nbt-path",
        "mc-command-snbt",
        "mc-chunk-loader",
        "mc-entity-motion",
        "mc-inventory",
        "mc-item-perf",
        "mc-light",
        "mc-placement",
        "mc-plants",
        "mc-survival",
        "mc-target-grid",
        "mc-villager",
    ],
};

/// The cycle's production lines on ffd52010: the reference of a diagnostic
/// trend, never a ceiling (every feature in a cycle module adds lines).
const CYCLE_LINES_REFERENCE: (usize, &str) = (188_451, "ffd52010");

impl Ceilings {
    fn counter(&self, counter: Counter) -> usize {
        match counter {
            Counter::VanillaIdLiteral => self.vanilla_id_literals,
            Counter::PathEquality => self.path_equality,
            Counter::Panic => self.panics,
            Counter::MergeBlockWritePush => self.merge_block_write_pushes,
            Counter::ConstructionFieldAccess => self.construction_field_accesses,
            Counter::DeadCodeSuppression => self.dead_code_suppressions,
        }
    }
}

/// (name, why it is an anti-pattern, known false positives).
fn describe(counter: Counter) -> (&'static str, &'static str, &'static str) {
    match counter {
        Counter::VanillaIdLiteral => (
            "`\"minecraft:..\"` string literals",
            "inline vanilla id; resolve a typed kind or tag once at load",
            "data and registry tables, protocol/NBT/Anvil schema keys and wire \
             registry names hold vanilla ids legitimately; the module breakdown \
             shows where they concentrate",
        ),
        Counter::PathEquality => (
            "`.path()` compared with `==`/`!=`",
            "stringly-typed block/item identity; compare a typed kind",
            "the method is matched by name without its receiver type, so `path()` \
             on a file path or URL type counts too",
        ),
        Counter::Panic => (
            "`panic!` invocations",
            "crash path; persisted or external data must return an error",
            "a panic on a truly impossible internal state is legitimate",
        ),
        Counter::MergeBlockWritePush => (
            "`merge_block_writes.push(..)` calls",
            "hand-rolled block write; use `TickState::write_block`",
            "the push inside `TickState::write_block` itself counts, and so does \
             any receiver named `merge_block_writes` whatever its type",
        ),
        Counter::ConstructionFieldAccess => (
            "`.projects`/`.orders` accesses outside construction",
            "construction state escapes its owner; use the construction interface",
            "field names are a structural proxy for SettlementRecord, without \
             receiver type resolution; unrelated same-named fields count too",
        ),
        Counter::DeadCodeSuppression => (
            "dead-code lint suppressions",
            "remove unused production code instead of silencing its warning",
            "conditionally compiled or externally consumed items may need an explicit exception",
        ),
    }
}

/// What the syntax tree cannot show; these stay outside every number above.
const NOT_SEEN: &[&str] = &[
    "module references by type inference or method resolution: an edge exists only \
     where code names the module (`crate::`, `super::`, a root re-export)",
    "vanilla ids without the `minecraft:` prefix or built at runtime; byte strings",
    "a `.path()` right operand of `==`/`!=`, construction field accesses, and \
     items/statements inside a macro body that is not comma-separated expressions \
     (`macro_rules!` templates, `vec![x; n]`, tracing fields); such bodies are read \
     token by token only for vanilla ids, panics and merge-block-write pushes",
    "construction field destructuring and fields generated by macro expansion",
    "dead code not reported by rustc, including public APIs and code generated in macros",
    "conditional suppressions count without evaluating cfg; lint options passed via Cargo or rustc",
];

struct Limit {
    name: &'static str,
    measured: usize,
    ceiling: usize,
    fix: &'static str,
}

/// Measures `root`'s `mc-core` (and the crates split from it), prints the
/// report and pushes a finding for every ratchet above its ceiling.
pub(super) fn check(
    root: &Path,
    ceilings: &Ceilings,
    findings: &mut Vec<Finding>,
    input: &mut Input,
) -> Analysis {
    let src = root.join("crates/mc-core/src");
    let mut facts = match core_ast::collect(&src, input) {
        Ok(facts) => facts,
        Err(err) => {
            findings.push(Finding {
                path: src,
                line: 0,
                message: format!("cannot read mc-core structure: {err}"),
            });
            return Analysis::default();
        }
    };
    super::domain_boundary::check(&src, &facts.domain_refs, findings, input.text);
    let mut split = Vec::new();
    for &name in ceilings.split_crates {
        let crate_src = root.join("crates").join(name).join("src");
        match core_ast::collect(&crate_src, input) {
            Ok(crate_facts) => split.push((name, crate_facts)),
            Err(err) => {
                findings.push(Finding {
                    path: crate_src,
                    line: 0,
                    message: format!("cannot read split crate {name}: {err}"),
                });
                return Analysis::default();
            }
        }
    }
    let edges = facts.edges();
    let cycle = module_graph::largest_component(&edges);
    if input.text {
        println!("mc-core coherence ratchets (syn, production code; above a ceiling fails):");
        let total_lines: usize =
            facts.modules.iter().map(|m| m.lines).sum::<usize>() + facts.root.lines;
        println!(
            "  {} top-level modules, {total_lines} production lines (lib.rs {})",
            facts.modules.len(),
            facts.root.lines
        );

        let cycle_lines: usize = cycle.iter().map(|&m| facts.modules[m].lines).sum();
        println!(
            "  largest module cycle: {} modules (ceiling {}); {cycle_lines} production lines \
         (diagnostic trend, {} on {})",
            cycle.len(),
            ceilings.cycle_modules,
            CYCLE_LINES_REFERENCE.0,
            CYCLE_LINES_REFERENCE.1
        );
        if cycle.len() > 1 {
            report_cycle(&facts, &edges, &cycle);
        }
        let outside: Vec<&str> = (0..facts.modules.len())
            .filter(|module| cycle.binary_search(module).is_err())
            .map(|module| facts.modules[module].name.as_str())
            .collect();
        println!("    outside it ({}): {}", outside.len(), outside.join(", "));
    }

    let mut limits = vec![Limit {
        name: "largest module cycle (modules)",
        measured: cycle.len(),
        ceiling: ceilings.cycle_modules,
        fix: "a new module reference pulled modules into the cycle; remove it (see the \
              decoupling hints)",
    }];
    for counter in Counter::ALL {
        let (name, why, false_positives) = describe(counter);
        let split_counts: Vec<(&str, usize)> = split
            .iter()
            .map(|(crate_name, crate_facts)| (*crate_name, crate_facts.total(counter)))
            .collect();
        let measured =
            facts.total(counter) + split_counts.iter().map(|&(_, count)| count).sum::<usize>();
        if input.text {
            println!(
                "  {name}: {measured} (ceiling {}) - {why}",
                ceilings.counter(counter)
            );
            println!("    by module: {}", breakdown(&facts, counter));
            if !split_counts.is_empty() {
                let listed: Vec<String> = split_counts
                    .iter()
                    .map(|(crate_name, count)| format!("{crate_name} {count}"))
                    .collect();
                println!("    split crates: {}", listed.join(", "));
            }
            println!("    false positives: {false_positives}");
        }
        limits.push(Limit {
            name,
            measured,
            ceiling: ceilings.counter(counter),
            fix: why,
        });
    }
    for &(path, ceiling) in ceilings.hot_files {
        let measured = facts.files.get(&src.join(path)).copied().unwrap_or(0);
        if input.text {
            println!(
                "  hot file {path}: {measured} production items/statements (ceiling {ceiling})"
            );
        }
        limits.push(Limit {
            name: path,
            measured,
            ceiling,
            fix: "hot-file growth; extract code into its owning module",
        });
    }
    if input.text {
        println!("  not seen by these counts (no structural form):");
        for line in NOT_SEEN {
            println!("    - {line}");
        }
    }

    for limit in limits {
        if limit.measured > limit.ceiling {
            findings.push(Finding {
                path: src.clone(),
                line: 0,
                message: format!(
                    "ratchet {}: {} is above its ceiling {} (+{}): {}, or raise the \
                     ceiling in crates/xtask/src/code_health/ratchet.rs with a reason comment",
                    limit.name,
                    limit.measured,
                    limit.ceiling,
                    limit.measured - limit.ceiling,
                    limit.fix
                ),
            });
        } else if input.text && limit.measured < limit.ceiling {
            println!(
                "  {}: ceiling can drop to {} (now {}); lower it in \
                 crates/xtask/src/code_health/ratchet.rs",
                limit.name, limit.measured, limit.ceiling
            );
        }
    }
    if input.text {
        println!();
    }
    let mut diagnostics = Vec::new();
    let architecture = if input.structure {
        for krate in std::iter::once(&mut facts).chain(split.iter_mut().map(|(_, k)| k)) {
            for module in krate.modules.iter_mut().chain([&mut krate.root]) {
                diagnostics.append(&mut module.metrics.warnings);
            }
        }
        super::structure::report(&facts, &edges, &cycle, &split)
    } else {
        serde_json::Value::Null
    };
    let mut warnings = facts.warnings;
    for (_, split_facts) in split {
        warnings.extend(split_facts.warnings);
    }
    warnings.sort_unstable();
    for warning in warnings {
        warning.report(root, &mut diagnostics);
    }
    Analysis {
        complete: true,
        diagnostics,
        architecture,
    }
}

fn report_cycle(facts: &CoreFacts, edges: &[Vec<usize>], cycle: &[usize]) {
    let name = |module: usize| facts.modules[module].name.as_str();
    let mut degrees = module_graph::degrees(edges, cycle);
    degrees.sort_by(|a, b| {
        (b.incoming.len() + b.outgoing.len())
            .cmp(&(a.incoming.len() + a.outgoing.len()))
            .then_with(|| a.node.cmp(&b.node))
    });
    let top: Vec<String> = degrees
        .iter()
        .take(10)
        .map(|d| format!("{} {}/{}", name(d.node), d.incoming.len(), d.outgoing.len()))
        .collect();
    println!(
        "    most connected inside it (in/out module edges): {}",
        top.join(", ")
    );
    println!("    decoupling hints (cut these edges and the modules leave the cycle):");
    for hint in module_graph::decoupling_hints(edges, cycle).iter().take(8) {
        let refs: usize = hint
            .cut
            .iter()
            .map(|&(from, to)| facts.modules[from].refs.get(&to).copied().unwrap_or(0))
            .sum();
        let cut = if hint.cut.len() <= 3 {
            let listed: Vec<String> = hint
                .cut
                .iter()
                .map(|&(from, to)| format!("{} -> {}", name(from), name(to)))
                .collect();
            listed.join(", ")
        } else if hint.cut.iter().all(|&(_, to)| to == hint.node) {
            format!("every edge into {}", name(hint.node))
        } else {
            format!("every edge out of {}", name(hint.node))
        };
        println!(
            "      {}: cut {} edge(s), {refs} reference(s) ({cut}); {} module(s) leave",
            name(hint.node),
            hint.cut.len(),
            hint.leaving
        );
    }
}

fn breakdown(facts: &CoreFacts, counter: Counter) -> String {
    let mut counts: Vec<(&str, usize)> = facts
        .modules
        .iter()
        .chain([&facts.root])
        .map(|module| (module.name.as_str(), module.count(counter)))
        .filter(|&(_, count)| count > 0)
        .collect();
    if counts.is_empty() {
        return "none".into();
    }
    counts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let shown: Vec<String> = counts
        .iter()
        .take(8)
        .map(|(name, count)| format!("{name} {count}"))
        .collect();
    let rest: usize = counts.iter().skip(8).map(|&(_, count)| count).sum();
    if rest > 0 {
        format!(
            "{}, {} more modules {rest}",
            shown.join(", "),
            counts.len() - 8
        )
    } else {
        shown.join(", ")
    }
}

#[cfg(test)]
#[path = "ratchet_tests.rs"]
mod tests;
