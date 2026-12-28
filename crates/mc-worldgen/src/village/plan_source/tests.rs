use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use super::*;
use crate::village::RandomSpreadPlacement;
use crate::village_plan_source_tests::synthetic_source_with_template;

// One projected rigid piece at every ninth chunk. Chunk (8, 0) looks
// up exactly (0, 0) and (9, 0), and is reached by the second piece.
fn fixture() -> Arc<VillagePlanSource> {
    synthetic_source_with_template(
        7,
        [3, 4, 3],
        RandomSpreadPlacement {
            spacing: 9,
            separation: 8,
            salt: 42,
            triangular: false,
        },
        Vec::new(),
        Vec::new(),
    )
    .0
}

fn plains(_: i32, _: i32, _: i32) -> Identifier {
    Identifier::parse("minecraft:plains").unwrap()
}

#[test]
fn pending_rejection_does_not_block_or_duplicate_the_other_start() {
    let source = fixture();
    let (began, first) = mpsc::channel();
    let (progress, second) = mpsc::channel();
    let projections = AtomicUsize::new(0);
    let projected = |x: i32| {
        projections.fetch_add(1, Ordering::Relaxed);
        if x > 100 { 75 } else { 320 }
    };
    std::thread::scope(|scope| {
        let source = source.as_ref();
        let owner = scope.spawn(move || {
            source.plan_for_start_chunk(
                0,
                0,
                &|x, _| {
                    began.send(()).unwrap();
                    second.recv_timeout(Duration::from_secs(10)).unwrap();
                    projected(x)
                },
                &plains,
            )
        });
        first.recv().unwrap();
        let height = |x: i32, _: i32| {
            if x > 100 {
                progress.send(()).unwrap();
            }
            projected(x)
        };
        let set = source.plans_for_chunk(8, 0, &height, &plains).unwrap();
        assert!(owner.join().unwrap().is_none());
        assert_eq!(set.plans().len(), 1);
        assert_eq!(set.plans()[0].start_chunk(), (9, 0));
        assert_eq!(set.plans()[0].assembly().origin.y, 75);
        let again = source.plans_for_chunk(8, 0, &height, &plains).unwrap();
        assert!(Arc::ptr_eq(&set.plans()[0], &again.plans()[0]));
    });
    assert_eq!(projections.load(Ordering::Relaxed), 2);
}

#[test]
fn waiting_chunk_can_finish_two_reserved_but_unstarted_solves_inline() {
    let source = fixture();
    let claims = [(0, 0), (9, 0)].map(|start| source.plans.lookup(start));
    let projections = Cell::new(0);
    let height = |_, _| {
        projections.set(projections.get() + 1);
        73
    };
    let set = source.plans_for_chunk(8, 0, &height, &plains).unwrap();
    let [left, right] = claims.map(|lookup| source.resolve(lookup, &height, &plains).unwrap());
    assert!(!left.affects_chunk(8, 0));
    assert_eq!(set.plans(), &[right]);
    assert_eq!(projections.get(), 2);
}

#[test]
fn recursive_height_fails_before_wait_and_unwind_leaves_the_start_solvable() {
    let source = fixture();
    let recursive = |_, _| {
        source
            .plan_for_start_chunk(0, 0, &|_, _| 72, &plains)
            .unwrap()
            .assembly()
            .origin
            .y
    };
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            source.plan_for_start_chunk(0, 0, &recursive, &plains)
        }))
        .is_err()
    );
    let plan = source
        .plan_for_start_chunk(0, 0, &|_, _| 72, &plains)
        .unwrap();
    assert_eq!(plan.assembly().origin.y, 72);
}

#[test]
fn incompatible_terrain_is_separate_even_with_identical_seed_and_assets() {
    let a = fixture();
    let b = VillagePlanSource::new(
        Arc::clone(&a.closure),
        Arc::clone(&a.decor),
        a.seed,
        Arc::clone(&a.blocks),
        Arc::clone(&a.block_tags),
        Arc::clone(&a.biome_tags),
    )
    .unwrap();
    let low = |_, _| 72;
    let high = |_, _| 91;
    std::thread::scope(|scope| {
        let left = scope.spawn(|| a.plan_for_start_chunk(0, 0, &low, &plains).unwrap());
        let right = b.plan_for_start_chunk(0, 0, &high, &plains).unwrap();
        assert_eq!(left.join().unwrap().assembly().origin.y, 72);
        assert_eq!(right.assembly().origin.y, 91);
    });
}

#[test]
fn saturation_cannot_evict_a_claim_or_prevent_an_independent_solve() {
    let source = fixture();
    let start = |i: usize| (9 * i as i32, 0);
    let mut pinned: Vec<_> = (0..memo::CAPACITY)
        .map(|i| source.plans.lookup(start(i)))
        .collect();
    let calls = Cell::new(0);
    let height = |_, _| {
        calls.set(calls.get() + 1);
        72
    };
    let resolve = |i| {
        let lookup = source.plans.lookup(start(i));
        source.resolve(lookup, &height, &plains).unwrap()
    };
    let extra = resolve(memo::CAPACITY);
    let first = resolve(0);
    // Releasing one slot admits a new key without invalidating any other
    // ticket. A delayed consumer must see the original shared plan.
    drop(pinned.pop());
    assert_eq!(resolve(memo::CAPACITY), extra);
    assert_eq!(resolve(memo::CAPACITY), extra);
    let again = source.resolve(pinned.remove(0), &height, &plains).unwrap();
    assert!(Arc::ptr_eq(&first, &again));
    assert_eq!(calls.get(), 3);
}

mod clipping {
    use super::*;
    use crate::structures::{StructureTemplate, TemplateBlock};

    fn replacement(input: &str, output: &str) -> StructureProcessorSpec {
        use mc_data::vanilla_feature_closure::BlockStateSpec;
        use mc_data::village_data::{PosRuleTestSpec, ProcessorRuleSpec, RuleTestSpec};

        StructureProcessorSpec::Rule {
            rules: vec![ProcessorRuleSpec {
                input_predicate: RuleTestSpec::BlockMatch {
                    block: Identifier::parse(input).unwrap(),
                },
                location_predicate: RuleTestSpec::AlwaysTrue,
                position_predicate: PosRuleTestSpec::AlwaysTrue,
                output_state: BlockStateSpec {
                    block: Identifier::parse(output).unwrap(),
                    properties: Default::default(),
                },
                append_loot: None,
            }],
        }
    }

    fn street(
        source: &VillagePlanSource,
        template: &StructureTemplate,
        processor: &StructureProcessorSpec,
        clip: BlockClip,
    ) -> Chunk {
        let blocks = &source.blocks;
        let air = blocks
            .block(&Identifier::parse("minecraft:air").unwrap())
            .unwrap()
            .default;
        let mut chunk = Chunk::empty(mc_world::ChunkPos { x: 0, z: 0 }, air, plains(0, 0, 0));
        // Before gravity, even the on-chunk cells are outside the vertical clip.
        let position = BlockPos { x: 0, y: 120, z: 0 };
        let settings = PieceSettings {
            position,
            reference_pos: position,
            rotation: Rotation::None,
            mirror: Mirror::None,
            projection: Projection::TerrainMatching,
            element: PieceElement::LegacySingle,
            processors: std::slice::from_ref(processor),
            owner: &source.closure.structure_set,
            liquid_settings: mc_data::village_data::LiquidSettings::ApplyWaterlogging,
            clip: Some(clip),
        };
        let mut writer = ChunkPieceWriter {
            chunk: &mut chunk,
            touched: &mut [false; 256],
            surface: &|_, _| 63,
            air,
            registry: blocks,
            inhabitants: &mut Vec::new(),
        };
        place_piece(
            &BlockSemantics::new(blocks, source.block_tags.as_ref()),
            template,
            &settings,
            &mut writer,
            None,
        )
        .unwrap();
        chunk
    }

    #[test]
    fn projected_water_keeps_its_off_chunk_wall_after_a_rule() {
        let source = fixture();
        let state = |name| {
            source
                .blocks
                .block(&Identifier::parse(name).unwrap())
                .unwrap()
                .default
        };
        let stone = state("minecraft:stone");
        let water = state("minecraft:water");
        let rule = replacement("minecraft:dirt", "minecraft:water");
        let clip = BlockClip::new([0, 63, 0], [15, 64, 15]);
        let mut blocks = vec![TemplateBlock {
            pos: [15, 1, 1],
            state: state("minecraft:dirt"),
        }];
        blocks.extend(
            [[15, 0, 1], [14, 1, 1], [15, 1, 0], [15, 1, 2]]
                .map(|pos| TemplateBlock { pos, state: stone }),
        );
        let place = |blocks| {
            street(
                &source,
                &StructureTemplate::new([17, 2, 3], blocks),
                &rule,
                clip,
            )
        };
        let open = place(blocks.clone());
        let dry = open.get_block(15, 64, 1).unwrap();
        assert_eq!(
            source.blocks.by_id(dry).unwrap().block.id.path(),
            "farmland"
        );
        blocks.push(TemplateBlock {
            pos: [16, 1, 1],
            state: stone,
        });
        assert_eq!(place(blocks).get_block(15, 64, 1), Some(water));
    }

    #[test]
    fn capped_selection_is_shared_across_clips_after_gravity() {
        let source = fixture();
        let stone = source
            .blocks
            .block(&Identifier::parse("minecraft:stone").unwrap())
            .unwrap()
            .default;
        let template = StructureTemplate::new(
            [16, 1, 1],
            (0..16)
                .map(|x| TemplateBlock {
                    pos: [x, 0, 0],
                    state: stone,
                })
                .collect(),
        );
        let capped = StructureProcessorSpec::Capped {
            delegate: Box::new(replacement("minecraft:stone", "minecraft:dirt")),
            limit: 1,
        };
        let place = |a, b| {
            street(
                &source,
                &template,
                &capped,
                BlockClip::new([a, 63, 0], [b, 63, 0]),
            )
        };
        let full = place(0, 15);
        let halves = [place(0, 7), place(8, 15)];
        let mut changed = 0;
        for x in 0..16 {
            let actual = halves[usize::from(x / 8)].get_block(x, 63, 0);
            assert_eq!(actual, full.get_block(x, 63, 0));
            changed += usize::from(actual != Some(stone));
        }
        assert_eq!(changed, 1);
    }
}
