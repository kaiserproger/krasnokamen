# Explicit datapack activation refusal

Pre-image: `3fea054f4f4cc1cdadb720a7e9934c19e6889229:crates/mc-core/src/datapacks.rs`.
The one production hunk at `run_job`, `Job::Activation`, adds the action and
pack ID to generator preparation errors. Its reversal leaves the recipe,
generator-identity, selection and reload logic unchanged and restores the
original diagnostic. The Rust and native scenario assertions are kept in
both runs.

The Cargo ref asserts that both activation refusals name `file/wg` and the
respective action. The registered native scene checks the same fresh reply
for the immutable-generator reason, retained selection, and target. Old
server control `20261205T020359-native-datapack-reload-t_4bkmoe` reaches
`worldgen_activation_refused` and fails `worldgen_activation_refusal_names_target`;
its new-pack reload and startup skips remain green. The earlier independent
probe `8_vqttnq` reproduced the unnamed refusal on a supported biome tag.
