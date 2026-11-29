# RC6 public newcomer replay — 2026-11-29

Quality: **draft evidence**, not release authorization. Candidate and anonymous GitHub `main` agreed at `4ff4c0f894d7604c0ac1af843e5548383bb47989`. The operator download route still advertises **RC5**, commit `7edb728fd368fa94ed5a4ec178a7f35d5fdb49cb`; it is not an RC6 candidate package. Do not transpose observations between the two.

Linux x86-64, Ryzen 7 7700 (8 physical/16 logical), JDK 25.0.4, starting load 11.00 and 311 GiB free. Timings are wall seconds for commands, not a quiet-host benchmark or reading/typing time. Test runs used private HOMEs, targets and content directories, public clones over HTTPS with Git's system config disabled, and local loopback only. The measured Cargo/harness invocations were under the required 12 GiB host supervisor; a newcomer calls the inner command directly. No owner server, binary pin, data cache, credentials, or scene slot was used. The local issue drafts were read only for the A12 cross-check, not used as setup inputs. Raw logs and inventories are retained under the replay worktree's ignored `.analysis/public-replay/`; do not publish that tree (it contains Mojang bytes). No external PR or issue was posted.

## A6 — Zero to a running server with plugins

### Krasnokamen: documented RC5 download, two clean attempts

Both attempts began with separate empty `HOME`, `TMPDIR`, `XDG_DATA_HOME`, installation and world directories. Use Bash with `set -o pipefail` and `$HOME/.local/bin` on `PATH`. `README.md:228–261` is the starting point. Both installs reported the same server SHA-256 `96f6992b36ad4aba55c7a6910b1b4be985af60f03cc3c16cce983e1281f470d3`.

| Step in order (exit unless noted: 0) | Attempt 1 wall | Attempt 2 wall | Downloads per attempt |
|---|---:|---:|---|
| `curl -fsSL https://raw.githubusercontent.com/kaiserproger/krasnokamen/v1.0.0-rc.5/install.sh \| SOLARIS_VERSION=v1.0.0-rc.5 bash` (both pipeline exits 0) | 5.681 s | 4.867 s | install script 3,680 B; Linux x86-64 archive 28,279,327 B; checksum body 106 B; checked before install |
| `curl -fsSLo example.toml https://raw.githubusercontent.com/kaiserproger/krasnokamen/v1.0.0-rc.5/example.toml` | 0.393 s | 0.327 s | 6,985 B |
| `solaris content import --version 26.3 --download` | 74.650 s | 91.563 s | 26.3 server jar 62,294,556 B + 26.1.2 server jar 60,417,480 B; version manifest and per-version JSON for both; two jar transfers, both 100% |
| `solaris --config loopback.toml`: start, connect to printed listener, `stop` on stdin, check `plugins/` | 3.496 s to listener; 3.604 s including stop | 3.241 s to listener; 3.370 s including stop | none; `plugins/` existed and was empty in both |
| Get the advertised `v1.0.0-rc.5` default plugins | 1.11 s shared tag probe, exit 128 | same missing public tag | tagged README and ref both HTTP 404; no matching tagged package downloaded |

`loopback.toml` was the published example with `[network].bind_address` changed to `127.0.0.1` before the first run and TCP ports 25661 / 25662 (the copy substitution also changed the disabled Query port). This avoided exposing the documented offline server to the network. The shell's stdin `stop` gave server exit 0 in both cases. The TCP probe alone deliberately closed without a game handshake, hence the harmless logged EOF. Install/import-to-listener sums: **84.220 s** / **99.998 s**, with **zero** packages. No existing content was needed. Mojang metadata response lengths measured separately: public manifest 280,334 B, 26.3 JSON 45,476 B, 26.1.2 JSON 43,117 B (metadata can change).

**Public workaround, completed twice; not a clean quickstart pass.** The public [RC5 GitHub release](https://github.com/kaiserproger/krasnokamen/releases/tag/v1.0.0-rc.5) body line 43 gives `d2f3022f`; the tagged CI at `.github/workflows/ci.yml:14` gives the full plugin SHA. For each independent RC5 directory, clone `https://github.com/kaiserproger/krasnokamen-default-plugins.git`, `git switch --detach d2f3022f03ebdb20228797bd22e9b17affb6338c`, and `bash <clone>/install.sh --directory <server-dir>/plugins`. Do not copy every tree directory: there are historical manifests without `plugin.wasm`. The installer selected permissions, essentials, economy, towns and audit. Keep the existing `[plugins].directory = "plugins"` and start the same server again. Do not follow the installer's instruction to run `--check`: tested once, `solaris --check --config loopback.toml` exits 2 immediately with `unexpected argument '--check'`. The already tested normal start needs neither that flag nor the installer's `plugins.expected` list.

| Workaround step | Attempt 1 wall | Attempt 2 wall | Result |
|---|---:|---:|---|
| Clone public plugin repo | 4.34 s | 4.39 s | 13,523,796 B on disk for each Git pack directory (pack + indexes) |
| Check out tested public SHA | 0.13 s | 0.17 s | detached at `d2f3022f` |
| Run its installer | 0.04 s | 0.03 s | five packages copied, no further download |
| Start/reach TCP listener/stop | 5.319 s to ready, 5.494 s incl. stop | 5.114 s to ready, 5.262 s incl. stop | `plugin.runtime_ready ... loaded_packages=5`, then `Solaris is listening (edge v2)` and TCP connection; exits 0 |

Successful-stage sums to loaded/listening, including the first shutdown but excluding the failed tag probe and human investigation: **94.157 s** / **109.831 s**. The second repetition used independent files, not a second human reviewer. Both logs name `solaris-{audit,economy,essentials,permissions,towns}`; the five Wasm files were respectively 4,084,200 / 4,159,122 / 4,498,461 / 4,179,632 / 4,523,243 B. A later headless join to attempt 1 sent `/money` and saw `Balance: 100 coins.` in actual client chat **4.315 s** after server launch (5.72 s overall, server exit 0 after `stop`). The client was disconnected then terminated intentionally. Its download/setup is measured separately in A7. Logs: `a6-rc5-{1,2}.log`, `a6-rc5-{1,2}/{runtime,plugins-workaround,server-plugins}.log`, `a6-rc5-1/real-money.log`, and `a6-plugins-rc5-clone.log`.

**Defects:** `README.md:258–261` points at a non-existent plugin tag; the actual matching public commit is in the linked release, not the instructions. The older plugin installer footer recommends a nonexistent `--check` (and the prior `strict`/`expected` setup); use the real startup outcome. `README.md:248–256` starts the all-interface offline config before the warning, sends the client to loopback without actually restricting the listener, and never tells a first-time operator `stop` before copying the packages. The RC5 example `example.toml:150–152` mentions `solaris-v2`, not the shipped `solaris`. `README.md:47–50,251` describes the 775–777 current-source window beside RC5's binary workflow; the RC5 import actually builds just the canonical cache, not the current endpoint/step set. Release and source instructions need separate version claims. `docs/releases/v1.0.0-rc.5.md:44–45` uses the new `krasnokamen` name for that old binary (the public GitHub release body uses the correct `solaris`).

### Krasnokamen: current source, public deployment alternative

From the public clean source clone and import measured in A12, follow `README.md:273–293`, then the default-plugins public `README.md:125–161`. Anonymous clone of the companion repo's `main`, `635a05dc93552df3e0e69c96970cf3402c94caf7`, took **3.98 s**, exit 0 (13,489,968 B Git `.pack`, 13,523,796 B with indexes); `bash <clone>/install.sh --directory <instance>/plugins` took **0.05 s**, exit 0. The installer used five checked-in Wasm components totalling **4,378,042 B**, with no build or further download. With the imported canonical cache selected by absolute `KRASNOKAMEN_CONTENT_CACHE`, the same source-built debug server started in an isolated fresh world, loaded `krasnokamen-{audit,economy,essentials,permissions,towns}`, listened on loopback at **40.009 s**, and exited 0 after `stop` (**40.21 s** observer wall). Cold source clone/build/import plus installation to listener: **424.54 s**. No ABI override or rebuild was needed for these exact SHAs. This is one source replay, not two independent current-candidate reviewers, and the prebuilt RC5 quickstart remains broken. The source README warns about matching SDK/WIT revisions, but gives no compatibility pairing to select before installation.

Logs: `a6-plugins-source-{clone,install}.log`, `a6-source-server/{runtime,server}.log`, and the A12 setup logs.

### Horizon: public host route fails before installation

Start at [Horizon hosting §1](https://github.com/arismoko/horizon/blob/de8b4e2526df9d7f611515b78123a26a3914176f/docs/hosting.md#1-install). `docs/hosting.md:46` gives `curl -fsSL https://raw.githubusercontent.com/horizon-rust/horizon/main/packaging/server/install.sh | sh`; 0.348 s, curl exit 22 / shell exit 0, HTTP 404, zero script bytes delivered by `curl -f`. Without checking the pipeline this falsely appears successful. Its referenced upstream GitHub repo returned anonymous HTTP 404. The public fork's copy of the same installer downloaded (11,722 B) and ran in 1.744 s, exit 1: `horizon install: no release on GitHub`; the fork copy still hard-codes upstream `REPO` (`packaging/server/install.sh:18,66–70`). Independently, both API lookups `/releases/tags/nightly` and `/releases/latest` returned HTTP 404 (5.90 s, 1.25 s). No upstream server executable, world or mod was installed. The documented next steps (`docs/hosting.md:77–133`) are official launcher 26.3 played once, locate its version JSON's `downloads.server.url`, `horizon-prepare --prepare --server-jar …`, `horizon-server init`, then `horizon-server run`; not reached by the documented path. Do not accept the EULA by copying the example's `--eula` on behalf of a fresh user.

**Public fork diagnostic, not upstream installation:** the fork's [public snapshot](https://github.com/arismoko/horizon/releases/tag/snapshot-2026-11-15-db7638b) served `horizon-server-linux-x86_64.tar.gz` (**70,716,346 B**, **3.06 s**, exit 0); it matched the GitHub release digest `fb4bb1c1fd7c52300fa84de6eb5e6c17aa830f80b06fb4c084ae49a9236bbdcd` and unpacked in **0.71 s**. `horizon-server --version` and `horizon-prepare --help` exited 0. Fetched the official 26.3 server jar using Mojang's public JSON (**62,294,556 B**, **4.42 s**, SHA-1 verified). With a fresh HOME, `horizon-prepare --prepare --server-jar <jar>` failed in **0.06 s**, exit 1: `Missing …/.minecraft/versions/26.3/26.3.json. Horizon does not download the game: play 26.3 once in the launcher …`. No official-launcher profile/account or cached inputs were borrowed, no EULA accepted, and no install signature check bypass was claimed as a verified upstream install. Logs: `a6-horizon.log`, `a6-horizon-endpoints.log`, `a6-horizon-fork.log`. Separately fetched fork release list (HTTP 200, 262,579 B, 1.36 s) and hosting page (55,890 B, 0.45 s).

**A6: FAIL on the public entry path overall.** Public workaround runs RC5 with plugins, and current source with the current first-party pack was measured once; the advertised RC5 tag is missing and Horizon cannot install from its published command. No claim about a clean Horizon setup, relative setup speed to a working Horizon server, or a packaged RC6 run.

## A7 — Zero to first working plugin

Count physical lines in the generated/template package files; count authored changes separately. Do not count staged docs/SDK, build outputs, deployment config or observer code as plugin LOC. A built/encoded artifact or a loaded-manifest log without actual player behavior is not a working-plugin pass.

### Krasnokamen `/hello`

Follow `docs/plugins/QUICKSTART.md:7–85`. The separate anonymous SDK clone of the same public SHA took **8.25 s**, exit 0, 82,703,228 B Git `.pack`. There is no `first-plugin` or this Quickstart in the tagged RC5 source. Use the matching source-built binary and content imported above (205.49 + 166.65 s), not the released RC5 **server**. This run reused only the matching server and content produced from public inputs during this replay, as the tutorial requires, not someone else's cache.

With an empty private rustup directory, `rustup target add wasm32-unknown-unknown` returned 0 in **21.74 s**. Rustup auto-installed 1.99.1 (warned that auto-install in most commands is deprecated) then installed target `rust-std`. Published `.tar.xz` sizes (HTTP headers, not measured transfer totals): Cargo 10,954,816 B, Clippy 5,254,436 B, host std 31,563,228 B, rustc 84,098,960 B, rustfmt 2,488,800 B, target std 23,180,912 B; channel manifest 943,486 B when fetched separately. The rustup executable was preinstalled.

Set `KRASNOKAMEN` to the public clone, `SERVER` to the matching compiled binary, `CONTENT` to the freshly derived canonical cache, `TUTORIAL` to a new directory and `CARGO_TARGET_DIR=$TUTORIAL/target`. Create `plugins/hello` and copy the template's `plugin.toml`. Edit exactly one Rust line (`src/lib.rs:17`, 1 added / 1 removed) to return `DocsReplay says hello.`. The template was **25 Rust lines (22 nonblank)**, **12 Cargo TOML (10 nonblank)**, **6 plugin TOML (6 nonblank)**, 43 total, before and after.

Commands from the public guide:

```sh
cargo build --manifest-path \"$KRASNOKAMEN/sdk/rust/Cargo.toml\" \
  -p first-plugin --target wasm32-unknown-unknown --release
cargo run --manifest-path \"$KRASNOKAMEN/crates/mc-plugin-host/Cargo.toml\" \
  --example plugin_component -- \
  \"$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/first_plugin.wasm\" \
  \"$TUTORIAL/plugins/hello/plugin.wasm\"
\"$SERVER\" --config \"$TUTORIAL/server.toml\"
```

The mandatory **host** guard refused the first exact guest `--release` invocation in 0.03 s, exit 75, before running Cargo. The one explicitly authorized, inline `KRASNOKAMEN_RELEASE_BUILD_ALLOW=1` invocation was scoped to the Wasm guest command only. No server release build or blanket override. This is a contributor-entry collision for managed/owner-host execution (`QUICKSTART.md:43–55`, `tools/dev/release-build-policy.sh:30–59,75–90`), not a requirement for directly running Cargo off-host.

**Non-graphical player observation setup.** The tutorial offers an unspecified compatible player; for a zero-graphics, no-account session follow `docs/development/real-client-gates.md:62–75,593–611` with the published RC5 Linux client (not its bundled server). The current docs use the new binary names, so pick the actual `solaris-*` release artifacts, check `play --help`, and run `solaris-launcher --headless-bootstrap --data-dir <fresh-data>`. Archive 47,985,912 B in **2.68 s** plus SHA-256 text 113 B in **1.15 s**; check passed; unpack **0.58 s**, headless bootstrap **130.20 s**, all exit 0. Bootstrap inventory: facts archive 1,395,222 B, version JSON 45,476 B, Mojang client jar 41,483,720 B, asset index 597,235 B and 5,149 asset objects totalling 487,866,336 B, plus public metadata/manifest requests whose sizes were not captured by launcher stdout. Raw `a7-kk-client.log`, `a7-kk-client-files.txt`. Use `solaris-client play --headless --profile offline-test --server 127.0.0.1:<port> --username DocsReplay --automation --mcp-http 127.0.0.1:0 --artifact-dir <dir> --runtime-dir <dir> --data-dir <fresh-data>`; MCP discovery, `minecraft_wait_for_play`, send `/hello` with `minecraft_send_chat`, verify that the previously absent reply appears in actual `recent_chat`. No console stand-in and no graphical claim.

| Execution stage | Wall | Exit / evidence |
|---|---:|---|
| Compile guest for `wasm32-unknown-unknown --release` | 33.19 s | 0, core Wasm module 403,015 B |
| Run `plugin_component` encoder | 109.56 s | 0, deployed component 464,510 B, SHA-256 `ff4b79a880806ec3bcd1d10dd93ff0f186f3de681c814b0989525c1575af8a66` |
| Start fresh tutorial world, join, send `/hello`, observe chat | 41.443 s to exact reply; 42.33 s overall | observer exit 0; client reported `sent_as: command`, then `recent_chat` was `["DocsReplay says hello."]`; client disconnected and terminated intentionally; server `stop` exit 0 |

The guest and encoder fetched **184** `.crate` archives, **19,850,527 B** total (`a7-kk-cargo-downloads.txt`). Plugin clone + target setup + builds + actual reply: **214.183 s** of measured stages with a matching server/content and a prepared compatible client as stated prerequisites. Add **134.61 s** for measured cold client acquisition/bootstrap and **380.50 s** for the separate clean source-server clone/build/import if starting with neither, **729.293 s** total measured stages; not one continuous stopwatch and not counting the failed release-guard probe. No cached content workaround; actual loopback player reply on current candidate. Logs: `a7-kk-{clone,rustup,guest-policy,guest,encoder,play}.log`, `a7-kk-live/{server,client}.log`.

**Docs defects:** `QUICKSTART.md:9–13,19–32` describes a matching *prebuilt* server and two placeholder absolute paths without leading a source-builder to `target/debug/krasnokamen` (or their own Cargo target) and a matching derived cache (draft 09). The reader must cross between release and current source docs; their WIT cannot be mixed. `:37–49,104–105` gives no independent plugin-repo path (draft 14), and `:82–86` gives no linked headless/download path or startup command-root diagnostic (draft 12). `:89–105` does not point to callback backpressure (draft 20). The old public client binary names differ from the current automation guide, but the release asset/help supplied working names and flags.

### Horizon WebAssembly greeter

[Upstream Make a mod §Install the tool](https://playhorizon.dev/docs/make-a-mod#install-the-tool) gives `cargo install --locked --git https://github.com/horizon-rust/horizon cargo-horizon-mod`. In a fresh Cargo home with Rust 1.99.1 this exited **101 in 2.00 s**: Cargo could not authenticate/fetch that Git URL anonymously, consistent with HTTP 404. No upstream tools or packages installed.

The public [fork book](https://arismoko.github.io/horizon/start/first-content-mod.html#1-install-the-mod-tool), source `docs/modding/src/start/first-content-mod.md:11`, gives `cargo install --locked --git https://github.com/arismoko/horizon cargo-horizon-mod`. That installed the published fork tool at `de8b4e2526df9d7f611515b78123a26a3914176f` in **297.46 s**, exit 0. Git pack **591,782,377 B** and **154** `.crate` downloads totalling **16,453,172 B**; `a7-horizon-cargo-downloads.txt` gives names/sizes. Next `cargo horizon-mod new greeter --template wasm` (fork book `first-wasm-mod.md:18`) exited **1 in 43.39 s**: `Nightly nightly has no SDK` (`…/releases/download/nightly/sdk.json`, HTTP 404). The `new` error itself suggests `--horizon <full sha>`. Logs: `a7-horizon-{upstream,fork-install,fork-new}.log`.

**Public SDK-pin workaround.** Use the fork book's [pin reference](https://arismoko.github.io/horizon/reference/sdk/03-in-a-project.html#the-pin) and the public snapshot's SDK: `cargo horizon-mod new greeter --template wasm --horizon db7638b30c531c7f8004fdc5b6946de468db7aac`, in a new empty directory, then `cd greeter`. `new` exited 0 in **46.83 s**. Release payload sizes: `sdk.json` **16,275 B**, `surface.json` **6,574,105 B**, `api-source.tar.xz` **1,417,908 B**, signatures/checksum files published beside them (89 B / 1,574 B); no unverified override or local SDK mirror. The SDK manifest diagnostic fetch separately took **0.93 s** (HTTP 200 and matching published digest); a diagnostic probe initially used a nonexistent destination subdirectory and returned curl 23, unrelated to the tool failure.

Scaffold counts: **19 Rust lines (17 nonblank)**, **14 Cargo TOML (12 nonblank)**, **10 mod TOML (10 nonblank)**, 43 total. No Rust authored, per the tutorial; the generated `player_logged_in` hook formats `greeter says hello, <name>!`. The wasm template misleadingly starts with a Rust comment calling it a native launcher mod (`greeter/src/lib.rs:1–4`) and Cargo comments refer to native-lock (`greeter/Cargo.toml:7–9`).

First `cargo horizon-mod build --wasm` ran **17.81 s**, exit 1. It installed a separate exact Rust 1.99.1 toolchain with `rust-src`, then Cargo rejected the scratch project: `current package believes it's in a workspace when it's not` (it was created under this worker's mandated workspace). A newcomer should create the mod **outside** any Cargo checkout; in this constrained replay added the tool-suggested empty `[workspace]` to the generated `Cargo.toml` (one nonblank line, 45 physical package lines after the edit). `docs/modding/src/start/first-wasm-mod.md:17–19,30–32` does not warn against a nested workspace. None of this edited the tool, SDK, Rust mod code or a test assertion.

With the isolated manifest, `cargo horizon-mod build --wasm` exited **0 in 85.43 s** and produced `target/horizon-mod/greeter.hmod`, **2,123,925 B**, SHA-256 `1fb0cb7813b6c388d170de61880b099d2c09e0560b825a604a24667465c5dea8`. The archive contained the manifest and a **9,981,040 B** `mod.wasm` whose SHA-512 matched `[wasm].sha512`. The explicit toolchain install adds five archives: Cargo, native std, rustc, Wasm std (sizes above), and `rust-src` **5,863,216 B** per published header; it is not the original host toolchain. Cargo then fetched **13** more crates (**2,260,271 B**), for 167 / 18,713,443 B in this lane. Source resolution and compiler setup are included in the measured tool calls. Sum of all measured CLI/scaffold/build attempts through artifact: **492.92 s**, excluding public endpoint lookups and human edits; not time to a working mod. Logs: `a7-horizon-fork-{new-pinned,build,build-standalone}.log`, `a7-horizon-cargo-downloads-final.txt`.

The fork guide's next step (`first-wasm-mod.md:47–49`) is copy the `.hmod` to the prepared game's `horizon-mods/`, set `mod.greeter:true` in `horizon-mods.txt` and join a world. Not reached: the public upstream install is absent and the fork's public release prep refuses a HOME without the played licensed 26.3 instance (A6). No fake greeting, no graphical launch, no owner profile. The zip check is package evidence, not a player reply.

**A7: FAIL overall.** Krasnokamen ran a genuine `/hello` after documented source setup plus the worker-only Wasm guard exception; its public instructions don't yet connect those prerequisites for a newcomer. Horizon's documented upstream CLI failed; the fork built after two explicit workarounds, but no Horizon player saw the greeting. No claim that either package-build time is a cross-project time-to-working-plugin win.

## A12 — Clean contributor path

Start at `README.md:311–319` → `CONTRIBUTING.md` → outside-agent link. Use a clean checkout of the public repo, not the worker checkout's auto-linked data. Existing system tools: Git/curl, Clang/mold, JDK 25, Python 3, rustup with Rust 1.99.1, and `cargo-nextest 0.9.143` (the CI version). System tool install is excluded. No existing Cargo registry/index, compiler target or vanilla cache was used. The fresh HOME did not select the host compiler cache. Commands below are the public inner argv.

| Step | Wall | Outcome / downloads |
|---|---:|---|
| `git clone https://github.com/kaiserproger/krasnokamen.git` | 8.36 s | exit 0, public SHA as above, 82,703,228 B `.pack` (85,598,336 B pack dir), clean clone |
| `cargo build -p mc-edge --bin krasnokamen` | 205.49 s | exit 0; linker printed mimalloc diagnostics as warnings; debug SHA-256 `9be5a9201383517984c19a0bb568a2edc20a1c70b683f19d79e8a737e6276d8f` |
| `cargo run -p mc-edge --bin krasnokamen -- content import --version 26.3 --download --cache data/vanilla` | 166.65 s | exit 0; all four checkout directories present; no path workaround |
| `python3 -m tools.harness list` | 0.08 s | exit 0 |
| L0 `python3 -m tools.harness run test -p mc-protocol --lib varint` | 26.44 s | exit 0, 28 passed, 455 outside filter; `20261129T162837-test-opla6yvo/result.json` |
| L1 add `python3 -m tools.harness run fmt` | 10.36 s | exit 0; `20261129T162903-fmt-j98wgk50/result.json` |
| L1 add `python3 -m tools.harness run code-health` | 9.89 s | exit 0; `20261129T162914-code-health-t808fl9u/result.json` |
| `python3 tools/doclinks.py` | 0.10 s | exit 0, 0 broken, **445 unreachable / 553 checked**; external 404s are not checked |
| Safe variant of `CONTRIBUTING.md:65` run | 40.501 s to listen; 40.71 s overall | debug binary above + absolute `KRASNOKAMEN_CONTENT_CACHE`, copy of `example.toml` with loopback/25663, 775/776 enabled, loopback socket accepted, `stop` exit 0 |
| L2 documented sibling: `git clone https://github.com/kaiserproger/krasnokamen-loader.git ../solaris-loader` | 2.73 s | exit 0, public `main` `d508697926173402fb8b52ca4a2d90492127c675`, Git pack 1,241,138 B; public CI pin also present |
| L2 `python3 -m tools.harness run correctness` | 133.38 s | exit 1; fmt passed (11.0 s), strict Clippy exited 101 (122.0 s); later stages did not run |

For L2, used the documented sibling name, the fresh public plugin checkout via `KRASNOKAMEN_DEFAULT_PLUGINS_ROOT` from `docs/AGENT_TOOLING.md:83–87`, and the installed Wasm target. Removed only the measuring shell's inherited `LD_PRELOAD` so its allocator diagnostics were not mistaken for source lints. No graphical flag. Clippy fails on the unchanged public candidate: `crates/mc-core/src/villager/smelting.rs:674`, `insert`, `clippy::too_many_arguments` (8/7), promoted by `-D warnings`. No assertions edited, no lint suppressed and no rerun. No additional crate archives downloaded. `a12-l2.log` and `20261129T164414-correctness-blzds62f/{result.json,clippy.log}` record gate exit and source error. This is a candidate failure, not a missing owner-only fixture; the later L2 dependencies were not exercised.

The A12 clean clone/build/import/L0/L1 command sum is **427.27 s** including `harness list` (no run or doclinks). `git diff --check` exited 0. Cargo download inventory `a12-cargo-downloads.txt`: **374** `.crate` archives, **43,237,521 B**; sparse index **37,679,103 B** on disk (not a network byte count). `a12-import.log` shows these public Mojang jar transfer bodies, in order: 26.3 **62,294,556 B**, 26.1.2 **60,417,480 B**, the identical 26.1.2 SHA-1 again **60,417,480 B**, then 26.2 **60,894,273 B**: **244,023,789 B** aggregate plus metadata. This reproduces draft 13 on current source. Per-version JSON lengths measured independently: 26.3 45,476 B; 26.1.2 43,117 B; 26.2 52,407 B, not live TLS byte counts. See `a12-{clone,build,import,list,l0,fmt,code-health,doclinks}.log`; harness paths are relative to the clean clone's `.analysis/validation/`.

**PR rehearsal (local only).** `git switch -c docs/contributor-loopback-smoke` exited 0 in <0.01 s in the public clone. Fresh `gh auth status --hostname github.com` exited 1 (0.09 s): no GitHub login. The no-push brief forbids a real remote fork/PR and GitHub's `gh pr create --dry-run` explicitly may push. Local sample, not a submitted draft:

> **Draft: `docs(contributing): start the first-run smoke on loopback`**  
> On first run, bind only `127.0.0.1` before starting offline mode; document console `stop`. Existing first-entry draft 07 (unpublished, no public issue URL). Confirmed scope: clean debug build and content import, 28 focused protocol tests, fmt/code-health receipts above; clean loopback listen and stop. `doclinks`: 0 broken. Did not run a graphical profile. No data files, jars, logs or credentials in the diff. No new code assertion: this is an instructions-only proposal.

**Licence and Mojang bytes.** `CONTRIBUTING.md:57–60,184–187,202–206`, README `:308–309,327–333`, both licence files, and `Cargo.toml:9` agree on MIT OR Apache-2.0 for project code and keeping Mojang bytes out of Git. `.analysis/server.jar`, `data/vanilla/server.jar`, and `data/vanilla-*` are ignored; arbitrary `server.jar`, `decompiled/Example.java` and `worlds/example/servers.dat` are **not** protected by those patterns. Keep downloads/extracted resources/raw output in ignored paths and review the staged diff. No licence contradiction; the `--from` examples still download the unprovided 26.2 bundle (`CONTRIBUTING.md:45–47`, `docs/OPERATING.md:55–64`).

**Doc defects across the A12 entry path:**

- `CONTRIBUTING.md:14–30`: no concrete clone/fork example. `:22` installs whichever nextest is current, whereas CI and `docs/AGENT_TOOLING.md:77–81` use 0.9.143. This run used the CI version already installed; not proof latest nextest keeps building with the project's pin.
- `CONTRIBUTING.md:62–71`: unsafe first-run defaults and no shutdown instruction (draft 07). `README.md:273–293` also omits the exact binary and cache finish point when handing off to A7 (draft 09).
- `CONTRIBUTING.md:82–91`: lists code-health before strict Clippy; `tools/harness/profiles.py:467–479` executes fmt → Clippy → code-health → full nextest → regressions. Names sibling Loader but not its compatible revision or `rustup target add wasm32-unknown-unknown` used by full guest-fixture tests (`crates/mc-plugin-host/tests/fixture/mod.rs:68–97`); CI pins both sibling revisions and installs the Wasm target (`.github/workflows/ci.yml:13–14,165–181`).
- `README.md:314–319` links a redirect instead of the canonical outside-agent section, then shows bare L2 with no prerequisite pointer at the command. `CONTRIBUTING.md:192–200` correctly exempts owner tooling, but requires reading an undifferentiated owner ruleset; `docs/RULES.md:25,62–63,72–80` gives owner fleet/ledger and shared-host duties to filter. `CONTRIBUTING.md:128–131` says “Main on the owner host” rather than giving a public issue/PR route. `docs/development/README.md:39–48` says pages mark host-only steps; `docs/development/protocol-changes.md:203–209` gives only owner runner argv (draft 18). The measured L1 did not need an owner cache.
- `CONTRIBUTING.md:176–190`: useful review requirements but no sample branch/body, actual PR template, private-receipt excerpt procedure or first-issue selector. “Pushing … owner actions” at `:178–179` needs to distinguish one's own fork from upstream. `:188–189` expects local receipt paths reviewers cannot fetch via GitHub. Drafts 08/18 cover parts of this.


### Review of the existing first-entry set

The maintained local set is `ContribReady/issues/01…24` from its `INDEX.md`; do not count `.orig`, `replaced/`, `reserve/` or candidates. Read all 24. All 24 have `good first issue` plus an area label, size, context, files, acceptance and an executable-style verification block. Current anonymous [`issues?labels=good%20first%20issue`](https://api.github.com/repos/kaiserproger/krasnokamen/issues?labels=good%20first%20issue&state=all&per_page=100) returned HTTP 200, zero matches (0.81 s / 5 B). The all-state unfiltered endpoint returned 4 records (three PRs and one unlabelled issue; 1.05 s / 36,857 B), and labels endpoint returned nine labels including `good first issue` but no `area:*` (0.79 s / 2,987 B). Local drafts exist and were intentionally not published; publication is not authorized here (`docs/DEFINITION_OF_DONE.md:40`). A contributor cannot find the set publicly, separately from its stale content.

| Draft | Cross-check at this candidate (file-reference audit, not a gameplay rerun) |
|---|---|
| 01 execute predicate | Row is already `fixed` with an execute regression; `command_context.rs:474` implements `predicate`; obsolete `docs/bugs/ledger.toml` pointer. |
| 02 merge zero health | Row is `fixed` with `data_merge_health_zero_kills_a_living_mob_like_vanilla`; do not offer the old merge failure as open. |
| 03 execute dimension/loaded | `docs/COMPATIBILITY.md` removed; `CONTRIBUTING` ledger step is now 11, not 4; refresh files and evidence. |
| 04 Core drop writer | Row is `fixed` with `plain_drop_joins_a_journal_writer_holding_the_world_directory`; original file lines precede that change. |
| 05 execute store bossbar | Source still refuses non-score (`command_store.rs:54`); compatibility page removed and ledger step stale. |
| 06 NBT text | Refusal still exists (`command_text.rs:69`); NBT path file was extracted to `mc-command-nbt-path`; ledger step stale. |
| 07 CONTRIBUTING loopback | Reproduced unsafe copy/paste default; clean stop still missing (`CONTRIBUTING.md:62–71`, `example.toml:25–28,49–52`). |
| 08 PR template | Still no template or reproducible branch/body example; see `CONTRIBUTING.md:176–190`. |
| 09 source build paths | Still requires guessing matching server binary location (`README.md:273–293`, `docs/plugins/QUICKSTART.md:19–30`); operating guide now documents the cache default. |
| 10 Bukkit data migration | Existing separate migration draft, not a blocker for these three routes; reference lines need refresh. |
| 11 first-plugin host test | Dedicated suggested test file is not present; this is an existing coverage draft, not proof of a working plugin. |
| 12 log command roots | `core.rs:1189` still logs the package list, not its registered roots. |
| 13 duplicate content download | Keep separate from the RC5 route, which ran just two downloads; compare against the current source import below. |
| 14 own plugin repository | Tutorial still edits its server workspace example and supplies no standalone dependency/encode path (`QUICKSTART.md:37–49,104–105`; `CONTRACT.md:49–63`). |
| 15 coming from Paper | Proposed `FROM-PAPER.md` not present; companion guidance, not needed by the measured newcomer path. |
| 16 doclinks unreachable | Old count/list must be refreshed; `docs/pin-reuse-proof.md` gone and `tools/doclinks.py:63–69` still reports unreachable without failing on it. |
| 17 compatibility snapshot | Superseded: `docs/COMPATIBILITY.md` was removed in `ae10ea5ea` in favor of `docs/STATUS.md`. |
| 18 owner-host pointers | Still relevant, e.g. public protocol cookbook `docs/development/protocol-changes.md:195–209` gives only `mem-run.sh`; canonical outside guide moved to `CONTRIBUTING.md:192–200`. Do not reuse its old count or redirect as the destination. |
| 19 capability/config/storage | Three SDK examples still listed; second-plugin draft, not A7 acceptance. |
| 20 backpressure | Still no link from `QUICKSTART.md:89–105` to the slow callback limits in `PLUGINS.md:32–45`. |
| 21 SDK/WIT sync | Proposed `tools/sdkdoc.py` is absent; `doclinks.py` does not verify API names. |
| 22 particle options | Source still refuses options (`command_particle.rs:186`); remove stale compatibility-page pointers. |
| 23 loot mine/fish | Source still refuses these contexts (`command_loot.rs:100`); remove stale compatibility-page pointers. |
| 24 execute if data | Both the compatibility page and old command-NBT source path are stale; refresh ledger-step pointer and overlap with 01/03/05. |

At least 01/02/04/17 cannot be offered as written. The index still points at old pre-freeze line references; file existence was checked for all 24, not represented as a same-pin runtime recheck of all 24 or an independent breaker signoff. No new issue was invented, modified or published.

**A12: FAIL overall.** Build/content import and focused L0/L1 passed in a fresh public clone, and the licence/Mojang-byte guidance was usable. Public-candidate L2 stopped at strict Clippy, the draft PR was a local rehearsal only (no authorized push/PR), and the 24 existing unpublished drafts need current-source references and disposition before a newcomer can use them. No successful build or local L1 receipt stands in for those missing checks.
