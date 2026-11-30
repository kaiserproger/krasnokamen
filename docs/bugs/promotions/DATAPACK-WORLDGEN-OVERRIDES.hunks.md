# Unsupported worldgen refusal control

Fix: `1d8e57dd8943e8d41797c0edd04cf6f674b27950`; its parent
`4b97c22f605aa3eb303072845ba08fbe3de6006b` is an ancestor of the
candidate `2d504192e9be5b12b6280d3a63731bb0b42c5d52`.
The stored patch's SHA-256 is `754c55360371b45a0a5e5072fe581a522cfe921c3305dcc9cad433d2b61a6f61`.

| Historical production hunk | Candidate hunk |
| --- | --- |
| `crates/mc-core/src/datapacks.rs` `@@ -719,11 +732,21` and `@@ -736,6 +759,16`: collect unsupported paths, then refuse with a bounded list | `@@ -809,11 +809,21` and `@@ -828,6 +838,16`: restore the parent's `validate_resource(...)?` and remove aggregation. Unrelated intervening resource handling is retained. |
| `crates/mc-core/src/datapacks_worldgen.rs` `@@ -223,7 +223,25`, `@@ -250,7 +268,7`, `@@ -261,7 +279,9`: structured resource errors | `@@ -197,7 +197,25`, `@@ -224,7 +242,7`, `@@ -235,7 +253,9`: restore the original `String` error type and verbatim messages. Retained tests only use `is_err()`, so the original return type still compiles. |
| Remaining production hunks: startup, export and reload admission; dropping missing disabled selections | Different behavior (a); left intact. No test hunks were reversed and no preimage lines were adapted. |

The Cargo assertion at `crates/mc-core/src/datapacks_worldgen_tests.rs:465`
requires the refusal to contain every entry. The graphical assertion
`unsupported_worldgen_refusal_names_every_entry` checks the actual client
chat once the server has refused `/datapack enable file/unsupportedwg` and
preserved the selection. The reversed server named only `mod/dimension/a.json`;
the restored server named the dimension, biome and unsupported structure type
in one refusal. The promotion JSON points to both retained runs.
