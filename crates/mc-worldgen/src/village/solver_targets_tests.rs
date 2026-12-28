use super::*;
use crate::structures::TemplateJigsaw;

#[test]
fn weighted_draw_and_fallback_preserve_the_expanded_order_and_rng() {
    let pool = |owner, a, b| ClosurePool {
        id: static_id(owner),
        fallback: static_id("test:bottom"),
        elements: vec![
            (a, ClosureElement::Empty),
            (
                b,
                ClosureElement::Feature {
                    placed_feature: static_id("test:oak"),
                    projection: Projection::Rigid,
                },
            ),
        ],
        max_size: 1,
    };
    let primary = pool("test:top", 0, 4);
    let fallback = pool("test:bottom", 3, 2);
    let expanded = |pool: &ClosurePool, indices: &[usize]| {
        indices
            .iter()
            .map(|&i| placed_element(&pool.elements[i].1, &pool.id))
            .collect::<Vec<_>>()
    };
    let top = TargetPool::new(&primary);
    let bottom = TargetPool::new(&fallback);
    let mut random = LegacyRandom::new(420);
    let mut control = random.clone();
    for _ in 0..32 {
        let mut first = expanded(&primary, &[0, 1, 1, 1, 1]);
        let mut last = expanded(&fallback, &[0, 0, 0, 1, 1]);
        assert_eq!(
            pick_random_template(&primary, &mut random).unwrap(),
            first[control.next_int_bounded(5) as usize]
        );
        shuffle(&mut first, &mut control);
        shuffle(&mut last, &mut control);
        let mut actual = Vec::new();
        top.append_shuffled(&mut actual, &mut random);
        bottom.append_shuffled(&mut actual, &mut random);
        assert!(
            actual
                .iter()
                .map(|target| &target.element)
                .eq(first.iter().chain(&last))
        );
        assert_eq!(random.state(), control.state());
    }
}

#[test]
fn connector_order_changes_on_reuse_but_expansion_includes_incompatible_jigsaws() {
    let (source, blocks) = crate::village_plan_source_tests::synthetic_source_with_template(
        42,
        [5, 2, 2],
        RandomSpreadPlacement {
            spacing: 1,
            separation: 0,
            salt: 0,
            triangular: false,
        },
        Vec::new(),
        Vec::new(),
    );
    let mut closure = source.closure().clone();
    let pool = closure.pools.values_mut().next().unwrap();
    pool.max_size = 12;
    let marker = blocks.block(&static_id("minecraft:stone")).unwrap().default;
    let connector = |x, priority, front| TemplateJigsaw {
        pos: [x, 0, 0],
        state: marker,
        front,
        top: BlockFace::Up,
        name: static_id("test:door"),
        target: static_id("test:empty"),
        pool: pool.id.clone(),
        joint: Joint::Aligned,
        final_state: marker,
        selection_priority: priority,
        placement_priority: 0,
    };
    let template = closure.pieces.values_mut().next().unwrap();
    *template = template.clone().with_jigsaws(vec![
        connector(0, 0, BlockFace::North),
        connector(1, 2, BlockFace::North),
        connector(2, 3, BlockFace::South),
        connector(3, 2, BlockFace::North),
    ]);
    let pool = TargetPool::new(closure.pools.values().next().unwrap());
    let candidate = &pool.entries()[0];
    let zero = BlockPos { x: 0, y: 0, z: 0 };
    let mut random = LegacyRandom::new(15);
    let mut control = random.clone();
    let mut actual = Vec::new();
    for _ in 0..8 {
        for rotation in Rotation::get_shuffled(&mut LegacyRandom::new(21)) {
            let source = Jigsaw {
                pos: zero,
                front: rotation.rotate_face(BlockFace::South),
                top: BlockFace::Up,
                joint: Joint::Aligned,
                name: static_id("test:empty"),
                target: static_id("test:door"),
                pool: static_id("test:absent"),
                placement_priority: 0,
            };
            let expected = jigsaws_for(&candidate.element, &closure, zero, rotation, &mut control);
            let expansion =
                candidate.matching(rotation, &source, &closure, true, &mut random, &mut actual);
            assert_eq!(
                expansion,
                Some(12),
                "only the south connector points into the box"
            );
            assert_eq!(actual.len(), 3);
            assert!(
                actual
                    .iter()
                    .map(|(_, j)| j)
                    .eq(expected.iter().filter(|j| can_attach(&source, j)))
            );
            assert_eq!(random.state(), control.state());
        }
    }
}
