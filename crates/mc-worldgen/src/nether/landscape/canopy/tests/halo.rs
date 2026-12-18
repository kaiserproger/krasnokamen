use super::*;

// Do not infer the root Y from a height map: a plot can have several floors.
// Look for a continuous bell along X, not two nearby tips from touching trees.
fn bell(g: &NetherGenerator) -> (ChunkPos, u8, i32, i32) {
    let stem = Some(g.palette.stems[0]);
    let wart = Some(g.palette.wart[0]);
    // At these alignments the centre of a nine-wide plot is the fourth
    // column in the east chunk. Only its western extremity lies across X.
    for n in 0..12 {
        let cx = -5 - n * 9;
        for cz in -128..0 {
            if g.biome_index(cx * 16 + 3, cz * 16 + 8) != 1 {
                continue;
            }
            let east = ChunkPos { x: cx, z: cz };
            let chunk = g.generate(east);
            for z in 0..16 {
                for y in 39..123 {
                    if chunk.get_block(3, y, z) != stem
                        || !(0..=7).all(|x| x == 3 || chunk.get_block(x, y, z) == wart)
                    {
                        continue;
                    }
                    let mut root = y;
                    while chunk.get_block(3, root - 1, z) == stem {
                        root -= 1;
                    }
                    if chunk.get_block(3, root - 1, z) != Some(g.palette.nylium[0]) {
                        continue;
                    }
                    let west = g.generate(ChunkPos { x: cx - 1, z: cz });
                    if west.get_block(15, y, z) == wart {
                        return (east, z, y, root);
                    }
                }
            }
        }
    }
    panic!("no intact nine-block crimson bell crossing a negative chunk edge");
}

#[test]
fn a_reserved_tip_eight_blocks_away_cancels_the_opposite_edge() {
    let g = generator(1234);
    let (east, z, y, root) = bell(&g);
    let west = ChunkPos {
        x: east.x - 1,
        z: east.z,
    };
    let far = east.x * 16 + 7;
    let row = east.z * 16 + i32::from(z);
    // The first column alone is inside the west halo. Reserve air, not a wall.
    let sites = [([far, row], [far + 3, row + 1])];
    for order in [[west, east], [east, west]] {
        for pos in order {
            let mut chunk = bare(&g, pos);
            g.fill_landscape(&mut chunk);
            g.decorate_reserved(&mut chunk, &sites);
            let span = if pos == west { 15..=15 } else { 0..=7 };
            for x in span {
                assert_eq!(chunk.get_block(x, y, z), Some(g.air), "{pos:?} x={x}");
            }
            if pos == east {
                assert_ne!(chunk.get_block(3, root, z), Some(g.palette.stems[0]));
            }
        }
    }
}
