use super::*;
use serde_json::json;

fn gradient(from: f32, to: f32) -> Value {
    json!({
        "type":"minecraft:y_clamped_gradient", "from_y":-16, "to_y":16,
        "from_value":from, "to_value":to
    })
}

fn preset(depth: Value, humidity: Value, rows: &[(&str, Value)]) -> VanillaClimate {
    let root = tempfile::tempdir().unwrap();
    let put = |path: &str, value: Value| {
        let file = root.path().join("minecraft/worldgen").join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, value.to_string()).unwrap();
    };
    put("density_function/overworld/sloped_cheese.json", json!(0));
    put(
        "noise_settings/overworld.json",
        json!({
            "noise":{"min_y":-16,"height":48,"size_horizontal":1,"size_vertical":1},
            "sea_level":0, "noise_router":{
                "temperature":0,"vegetation":humidity,"continents":0,
                "erosion":0,"depth":depth,"ridges":0
            }
        }),
    );
    let biomes: Vec<_> = rows
        .iter()
        .map(|(name, range)| {
            json!({"biome":name, "parameters":{
                "temperature":0,"humidity":[-1,1],"continentalness":0,"erosion":0,
                "depth":range,"weirdness":0,"offset":0
            }})
        })
        .collect();
    put(
        "multi_noise_biome_source_parameter_list/overworld_expanded.json",
        json!({"biomes":biomes}),
    );
    VanillaClimate::new(24, root.path()).unwrap()
}

fn check_quarts(climate: &VanillaClimate) {
    let mut column = climate.column_sampler();
    let mut names = Vec::new();
    let mut humidity = [0.0; 12];
    for x in [-4, 0, -4] {
        let start = names.len();
        column.fill_quarts(x, -16, -8, &mut names, &mut humidity);
        assert_eq!(names.len(), start + humidity.len());
        for (q, value) in humidity.iter().enumerate() {
            let raw = climate.sample(x, -16 + q as i32 * 4, -8);
            assert_eq!(names[start + q], raw.biome, "q={q}");
            // Each source row owns its string, even for identical names.
            assert!(
                std::ptr::eq(names[start + q], raw.biome),
                "wrong leaf at {q}"
            );
            assert_eq!(value.to_bits(), raw.climate[1].to_bits(), "q={q}");
        }
    }
}

#[test]
fn tied_quarts_follow_dfs_not_the_previous_leaf_or_json_order() {
    let rows = [("same", json!(1)), ("same", json!(0)), ("other", json!(-1))];
    for adjustment in [-0.00011, 0.0, 0.00011] {
        let depth = json!({
            "type":"minecraft:add", "argument1":adjustment,
            "argument2":gradient(1.0, -1.0)
        });
        let climate = preset(depth, json!(-0.0), &rows);
        check_quarts(&climate);
        if adjustment == 0.0 {
            let mut warm = climate.sampler();
            warm.sample(-4, -16, -8);
            let retained = warm.sample(-4, -8, -8);
            let first = climate.sample(-4, -8, -8);
            assert!(std::ptr::eq(retained.biome, climate.biomes[0].as_str()));
            assert!(std::ptr::eq(first.biome, climate.biomes[1].as_str()));
        }
    }
}

#[test]
fn equal_endpoint_winners_can_hide_an_interior_biome() {
    let nested = [("inner", json!([-0.125, 0.125])), ("outer", json!([-1, 1]))];
    check_quarts(&preset(gradient(-1.0, 1.0), json!(0), &nested));

    // Only a nested spline coordinate observes Y. The ends both select
    // high, but the middle visits low.
    let spline = json!({
        "coordinate":gradient(-1.0, 1.0), "points":[
            {"location":-1,"value":1,"derivative":0},
            {"location":0,"value":0,"derivative":0},
            {"location":1,"value":1,"derivative":0}
        ]
    });
    let depth = json!({
        "type":"minecraft:add", "argument1":gradient(0.0, 0.0),
        "argument2":{"type":"minecraft:spline","spline":{
            "coordinate":0,"points":[{"location":0,"value":spline,"derivative":0}]
        }}
    });
    let rows = [("low", json!(0)), ("high", json!(1))];
    check_quarts(&preset(depth, json!(0), &rows));
    check_quarts(&preset(json!(1), gradient(-0.33333, 0.33333), &rows));
    check_quarts(&preset(gradient(0.0, 50_001.0), json!(0), &rows));
}

#[test]
#[ignore = "requires the imported vanilla content cache"]
fn column_sampler_matches_stateless_climate() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/vanilla");
    for seed in [0, 81, 497625] {
        let climate = VanillaClimate::new(seed, &root).unwrap();
        let mut sampler = climate.column_sampler();
        for (x, z) in [(-17, -1), (-16, -32), (0, 0), (31, 48), (-17, -1)] {
            for y in (-64..320).step_by(4).chain([-1, 0, 1, -64]) {
                let expected = climate.sample(x, y, z);
                let actual = sampler.sample(x, y, z);
                assert_eq!(
                    actual.climate.map(f32::to_bits),
                    expected.climate.map(f32::to_bits),
                    "seed={seed}, position=({x},{y},{z})"
                );
                assert_eq!(actual.quantized, expected.quantized);
                assert_eq!(actual.biome, expected.biome);
            }
        }
        // The previous leaf only bounds the next search: any query order picks
        // the stateless biome.
        let cells: Vec<(i32, i32, i32)> = (-1500..1500)
            .step_by(97)
            .flat_map(|x| (-1500..1500).step_by(89).map(move |z| (x, z)))
            .flat_map(|(x, z)| [-60, 0, 64, 160].map(|y| (x, y, z)))
            .collect();
        let (mut forward, mut backward) = (climate.column_sampler(), climate.column_sampler());
        let expected: Vec<_> = cells
            .iter()
            .map(|&(x, y, z)| climate.sample(x, y, z).biome)
            .collect();
        for (&(x, y, z), expected) in cells.iter().zip(&expected) {
            assert_eq!(
                forward.sample(x, y, z).biome,
                *expected,
                "seed={seed} ({x},{y},{z})"
            );
        }
        for (&(x, y, z), expected) in cells.iter().zip(&expected).rev() {
            assert_eq!(
                backward.sample(x, y, z).biome,
                *expected,
                "seed={seed} ({x},{y},{z})"
            );
        }
    }
}
