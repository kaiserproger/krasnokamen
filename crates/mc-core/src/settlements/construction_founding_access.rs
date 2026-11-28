//! The authored outpost's own loaded walking graph, rooted at its future plaza.
//! This is a work corridor, not an extension of the parent's civil territory.
use super::*;
use crate::settlements::layout::{self, Column};

const WIDTH: usize = CLAIM_SIZE[0] as usize;
const COLUMNS: usize = WIDTH * CLAIM_SIZE[2] as usize;

#[derive(Clone, Copy)]
struct Node {
    parent: u16,
    floor: i16,
    depth: u16,
}

pub(in crate::settlements) fn route(
    state: &TickState,
    record: &SettlementRecord,
    expedition: &FoundingExpedition,
    project: &Project,
) -> Option<Vec<[i32; 3]>> {
    if !expedition
        .sites()
        .into_iter()
        .any(|(name, at)| is_site(project, name, at))
    {
        return None;
    }
    let bounds = expedition.bounds();
    let index = |x: i32, z: i32| {
        ((bounds.min[0]..=bounds.max[0]).contains(&x)
            && (bounds.min[2]..=bounds.max[2]).contains(&z))
        .then(|| (x - bounds.min[0]) as usize + (z - bounds.min[2]) as usize * WIDTH)
    };
    let position = |at: usize| {
        [
            bounds.min[0] + (at % WIDTH) as i32,
            bounds.min[2] + (at / WIDTH) as i32,
        ]
    };
    let blueprint = blueprints::get(&state.registry, &project.blueprint)?;
    let [ex, _, ez] = blueprint.level(1)?.entrance.map(i32::from);
    let target = index(project.origin[0] + ex, project.origin[2] + ez)?;
    // The storage apron faces the houses. Starting inside the future plaza
    // would reserve that building's footprint in every house's clear corridor,
    // preventing the plaza from being admitted beside those active projects.
    let (_, plaza) = expedition.sites()[SITES.len() - 1];
    let mut nodes = [None; COLUMNS];
    let mut queue = [0_u16; COLUMNS];
    let (mut head, mut tail) = (0, 0);
    // Any supported west-apron column can supply access. A single player
    // obstruction must not strand every unstarted outpost building.
    for z in plaza[2]..plaza[2] + 7 {
        let x = plaza[0] - 1;
        let start = index(x, z)?;
        let Column::Ground { y, .. } = layout::sample_founding(state, record, bounds, x, z, None)
        else {
            continue;
        };
        nodes[start] = Some(Node {
            parent: start as u16,
            floor: y as i16,
            depth: 1,
        });
        queue[tail] = start as u16;
        tail += 1;
    }
    while head < tail {
        let at = usize::from(queue[head]);
        let node = nodes[at].expect("queued column");
        if at == target {
            let mut path = Vec::with_capacity(usize::from(node.depth));
            let mut cursor = at;
            loop {
                let node = nodes[cursor].expect("reached column");
                let [x, z] = position(cursor);
                path.push([x, i32::from(node.floor), z]);
                if usize::from(node.parent) == cursor {
                    break;
                }
                cursor = usize::from(node.parent);
            }
            path.reverse();
            return Some(path);
        }
        let [x, z] = position(at);
        for [dx, dz] in [[1, 0], [0, 1], [-1, 0], [0, -1]] {
            let Some(next) = index(x + dx, z + dz) else {
                continue;
            };
            if nodes[next].is_some() {
                continue;
            }
            let from = i32::from(node.floor);
            let Column::Ground { y, .. } =
                layout::sample_founding(state, record, bounds, x + dx, z + dz, Some(from))
            else {
                continue;
            };
            if y - from > layout::STEP_UP || from - y > layout::STEP_DOWN {
                continue;
            }
            nodes[next] = Some(Node {
                parent: at as u16,
                floor: y as i16,
                depth: node.depth + 1,
            });
            queue[tail] = next as u16;
            tail += 1;
        }
        head += 1;
    }
    None
}
