# Duplicate login profile lifecycle control

`server::duplicate_login_tests::refused_duplicate_login_drop_preserves_the_incumbent_roster_properties` opens a real loopback listener, drives Velocity HMAC forwarding and Configuration through the edge, and reads Play `PlayerInfoUpdate` packets from two independent clients. The first observer fills the last slot. The duplicate sends the incumbent's UUID with a different `textures` value, receives `LoginSuccess` with that UUID and value, and then receives `The server is full!`. The test awaits the refused connection's server task, which returns only after its lifecycle guard drops. It frees the observer's slot and reads the incumbent's tab-list entry on a brand-new connection, not from a buffered pre-refusal update.

The lifecycle assertion compares before and after. `roster_player_info_forwards_the_admitted_login_properties` separately requires forwarding; the lifecycle assertion does not confuse forwarding being off with the session having lost its profile.

| Arm | Incumbent entry before refusal | After the duplicate's server task returned | Result |
| --- | --- | --- | --- |
| Exact isolation pre-image (`8df1d51e5^`): UUID key, pre-refusal store write, UUID-keyed `Drop`; wire forwarding intact | `textures=aW5jdW1iZW50` (P1) | `[]` | **Red**, exit 101 at `refusing and dropping the duplicate must not replace or erase the incumbent's properties` |
| Only `plan_roster` forwarding disabled (`properties: Vec::new()`); connection isolation intact | `[]` | `[]` | Green, exit 0 |
| Candidate (connection key, registration after refusal, connection-keyed `Drop`) | `textures=aW5jdW1iZW50` (P1) | `textures=aW5jdW1iZW50` (P1) | **Green**, exit 0 |

P2 was `textures=ZHVwbGljYXRl` and was checked on `LoginSuccess` for the same UUID. The red arm restored every file changed by `8df1d51e5` to its exact parent bytes, including the original types of the existing tests' inputs. The new listener test was byte-identical in all three arms (`c9aaf9034aecc389908c4d55eb9bd6d0cd9e356bfa6358767b7ce80d32b83707`).

Commands ran via Main's `tools/dev/mem-run.sh -m 12G`. The first two arms used `cargo test -p mc-edge --lib refused_duplicate_login_drop_preserves_the_incumbent_roster_properties -- --nocapture`. Candidate scoped filters: `duplicate_login_tests` (4 pass), `profile_store` (1 pass), `server::lifecycle_tests` (13 pass), and `roster_player_info` (1 pass). The initial `server_lifecycle_tests` filter matched zero tests and is not evidence.

Raw logs in `.analysis/capehead-duplicate-login/`: `lifecycle-reversed.log`, `forwarding-disabled.log`, `candidate.log`, `lifecycle-candidate.log`.

## Placed-head promotion handoff

The ownership move in `server/connection.rs` invalidates the old scene fix patch's `outcome.properties.clone()` context. The placed-head row now names `966df15d400164571c636b0b9d15d0d2c4b82555896c71e68959d263272b5370`, the updated non-test diff against `87aa84478`. The pre-image is unchanged. Use `.analysis/capehead-duplicate-login/placed-head-fix.patch` (`git apply --reverse --check` passed), or regenerate from the branch root:

```sh
git diff 87aa84478 HEAD -- crates/mc-edge ':!**/*tests.rs'
```

This wire test complements the existing graphical proving ref `native-placed-head-listed` / `head_listed_published_skin`; it is not a replacement. The placed-head row stays open for Main's promotion. Set `KRASNOKAMEN_LEDGER_ROOT` to this worktree and unset `KRASNOKAMEN_SERVER_BINARY` when running the promote so its control selects the registered reversed-tree pin.
