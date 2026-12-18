# Releases and tags

Only Main may push `main` under the [owner rules](../RULES.md#commits-reviews-and-publication).
Tags, releases and other publication require explicit owner authorization,
not advisor approval. Every tag needs [two independent reviews](review-committee-and-breaker.md#release-reviewers-owner-2026-11-07)
even with green gates. Tags and announcements require a [breaker pass](../QA_AGENT_PROTOCOL.md).

Repositories: `kaiserproger/krasnokamen`, `krasnokamen-client`,
`krasnokamen-loader`, `krasnokamen-default-plugins`.
`run …` below means `python3 -m tools.harness run …` under the
[owner-host runner](heavy-commands-and-memory.md).

## Core release cut

| Stage | Required proof / action |
|---|---|
| Final tree | `run correctness` once after the last code change. After a fix rerun the failing scope; keep final integrated proof. Also `run harness-check`, `installer`, `build --release`, `java` (Loader Gradle tests). |
| Clients | `core-client` proves chat only. For plugins/economy/Loader, run `standard-pack` (also `--real-client`), purchase/refund QA, `loader-live` on every advertised platform against the frozen server and no-Loader refusal. Repeat blocked owner cases with the exact profile, actor and refusal. |
| Clean checkout | Detached commit, no `data/vanilla`, private target: `cargo check --locked --workspace --all-targets`. Then `tools/extract-vanilla-data.sh` on local jars and `run test`. Production/bench use `vanilla_data_dir`; `CoreRegistry::load(None)` is test-only. Never `include_str!` vanilla data. |
| macOS core | Without a Mac, obtain authorization to push `rc-check/<tag>` for `.github/workflows/rc-check-macos.yml`: `macos-15`, 26.3 cache, nextest `ci` with fixed slow exclusions, lib tests for `mc-core`, `mc-world`, `mc-world-conversion`, `mc-world-tools`. Save green log naming candidate SHA under `.analysis/releases/<tag>/`, then `git push origin --delete rc-check/<tag>`. Not client/package proof. |
| Siblings | Rebuild shipped `plugin.wasm` against current WIT. Commit/push plugins and Loader before core. Update `KRASNOKAMEN_PLUGINS_REVISION` and `KRASNOKAMEN_LOADER_REVISION` in `.github/workflows/ci.yml`. Each RC brings every local sibling `main` to the shipped line and runs read-only `tools/dev/wt-gc`. |
| Receipt | `.analysis/releases/<tag>/receipt.yaml`: gate receipts, scope, `not_run`. Save reviews alongside. |

**Upgrade traps: diff previous tag → candidate and document each applicable step.**

| Change | Operator action / limitation |
|---|---|
| `REQUIRED_FILES` / `REQUIRED_REGISTRY_PAYLOAD_DIR`, `crates/mc-edge/src/content_cache.rs` | Old cache may fail “no vanilla content cache found”: re-import and republish/re-pin singleplayer content (below) |
| `WORLDGEN_REVISION`, `crates/mc-worldgen/src/lib.rs` | “identity mismatch: world was generated with worldgen revision N”: stop server, `krasnokamen world upgrade-worldgen --config <cfg>`. Existing chunks retain generation. Singleplayer also needs upgrade |
| Rename `b24f0ce3` changed store tag/persisted IDs | First post-RC5 release refuses direct open of RC5 server and singleplayer worlds. Rehearse the [RC5 export/import procedure](../MIGRATION.md#a-world-from-solaris-100-rc5-or-older). An export with legacy simulation clocks can pass while import still refuses. Anvil loses plugin state, settlements and the block log; RC5 export is unavailable on Windows (`WINDOWS-BACKUP-CONVERSION`). |

**Release text:** `docs/releases/<tag>.md` becomes archive `CHANGELOG.md`
and GitHub body. Cover upgrades, first-start `content import ... --download`
and validation limits. Before review, map each claim to its actual receipt
and run count in `.analysis/releases/<tag>/claims.md`. Say “3 of 3”, not
“always”; mark unmeasured causes “likely” and unrun platforms “not run”.
Other versions need the same scenario ([pitfalls](../PITFALLS.md#claims-commits-and-pipelines)).

**Authorized publication after review:** exclude `.analysis/`, `data/vanilla/`,
`versions/`, `libraries/`, `perf.data` and stray targets. One Conventional
Commit with owner identity (`kaiserproger <kaisergrobe@gmail.com>`).
Run `git merge-base --is-ancestor origin/main HEAD`, then `git tag -a <tag>`.
Push main and tag separately, checking both exits. CI prereleases `v0.*`
and tags containing `-` (including `-rc.N`). Watch asynchronously with
`gh run watch <run-id> --exit-status`, timeout ≥3600 s.

## A pushed tag whose CI failed

1. Save `gh run view <run> --json jobs` and failures in `.analysis/releases/<tag>/`.
   Check `gh release view <tag>`; a skipped publication may be absent.
2. Fix only the CI blocker atop the tag. A changed core SHA also requires
   repinning client `KRASNOKAMEN_REVISION` in `release.yml`.
3. Draft R1 core-main push, R2 retag, R3 client-main push, R4 client tag.
   Give commands, from/to, fast-forward proof and current
   `git ls-remote origin refs/tags/<tag>` object. Prefer a **new tag**.
   Never roll back public refs without authorization.
4. For an authorized retag, cancel broken CI before upload (`gh run cancel`).
   Use `git tag -f -a <tag> <sha> -m '<same message>'`, then
   `git push --force-with-lease=refs/tags/<tag>:<old object> origin refs/tags/<tag>`.
   Never force without lease.
5. Watch can exit 1 mid-build; check `gh run view --json status`. Require a
   successful publish job and assets in `gh release view <tag>`. Client release
   CI runs on tags/PRs/dispatch, not branch pushes; verify via `ls-remote`.
6. Before each next step append exits, run IDs, conclusions and URLs to the
   draft. Deployment needs separate approval.

## Client release and the singleplayer content bundle

First Play downloads the pinned bundle into `<data root>/servers/content/<ver>`
for local `vanilla_data_dir`. Pins and `version.json` can pass while required
files such as `assets/minecraft/lang/en_us.json` are missing.

1. Before either tag, diff `REQUIRED_FILES`. Download the pin and run
   `<new krasnokamen> content verify --cache <extracted>/content`
   (`--config` requires full config).
2. Build from a fresh complete import. The publish script verifies all
   required top-level content and prints pins. Seed from the **live manifest**
   to retain facts and older bundles. At [static host](test-server-ops.md)
   `/srv/static/`, copy bundle and list, back up the manifest as
   `krasnokamen-content.json.pre-r<N>`,
   write `.tmp`, `chmod a+r`, atomic `mv`, download and verify again.
3. Update `CONTENT_NAME`/`CONTENT_SHA256` in `launcher/src/pins.rs`, version
   in both Cargo manifests and both lock entries. Pin `KRASNOKAMEN_REVISION`
   and `KRASNOKAMEN_PLUGINS_REVISION` to pushed commits in the workflow.
4. **Prove packaged UI twice:** local package before tag, then downloaded
   release (`gh release download ...`, `sha256sum -c`). Include client,
   launcher, server and released `plugins/`. Set `XDG_DATA_HOME` with empty
   `servers/content`. Title → Singleplayer → Create New World twice (does
   not auto-start) → Play Selected World → overworld `minecraft_wait_for_play`
   → screenshot → disconnect to Title. Check installed language file and
   `installed.json` name/SHA.
5. Live chest/inventory smoke before tag. No client release or demo with
   known bugs. Failed minimum gate: keep draft. QA crash: cancel run and
   delete **unpublished** tag only. Core notes name matching client tag.

## Loader release

`../solaris-loader`, Java 25/Gradle, isolated `<work>/wt/`:

1. Version everywhere: `build.gradle.kts` allprojects, `fabric.mod.json`,
   Forge `mods.toml`, NeoForge `neoforge.mods.toml`, runtime `LOADER_VERSION`,
   README downloads and its plugin API version.
2. Through runner:
   `./gradlew --no-daemon --no-configuration-cache clean :loader-core:test :loader-fabric:test :loader-neoforge:test :loader-forge:test`
   plus three platform `:jar` tasks. XML results report passed/skipped separately.
3. Core `run scenario loader-v2-settlements-smoke --platform fabric|neoforge|forge
   --server-bin <release krasnokamen> --plugins-dir <empty dir>`, each platform;
   `KRASNOKAMEN_LOADER_ROOT=<worktree>`, `KRASNOKAMEN_CLIENT_JAR=<version jar>`
   (required to compile Java agent). Plain profile rejects `--server-bin`.
   Forge asset-download timeout may get **one network retry**; inspect screenshot.
4. Check every mixin `@Inject` target with `javap -p` against the new client jar;
   `InvalidInjectionException` appears in `client.log`. NeoForge serverbound
   payloads require `minecraft:register` declaration or
   `Payload krasnokamen:loader/hello may not be sent to the server!`.
5. Authorized publish: fast-forward main, annotated `v<ver>`, stage three jars,
   `sha256sum ... > SHA256SUMS`;
   `gh release create v<ver> -R kaiserproger/krasnokamen-loader --verify-tag --prerelease --notes-file NOTES.md <jars> SHA256SUMS`;
   download again, `sha256sum -c`. Notes name platform baselines/minimum server
   per adapter, Loader required only when server marks bundle required, and
   actual gate scope (Gradle adapters, not every launcher).
