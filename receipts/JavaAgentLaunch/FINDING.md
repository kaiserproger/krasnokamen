# Java system-chat scene: stale MCP agent selection

**Resolved.** `20261129T125757-java-matrix-system-chat-71pqfxwc` opened MCP on `127.0.0.1:48947` and passed the unchanged `java-matrix-system-chat` scene with Java 26.1.2. No product code, scene, or shared Minecraft jar changed. No rebuild was needed: the compatible agent already existed outside the default lookup directory.

## Failed launch and cause

- `wt/MainBatchPromote/.analysis/validation/20261129T124548-java-matrix-system-chat-hhlmuukh/result.json` reports a 180 s MCP timeout on port `47563`. The fixture specifies `java_plain: true`; this path does **not** use Gradle or Fabric. `tools/harness/backends/scene_shot_client.py:324–332` records a provisional `:fabric-agent:runClientMcp` command and replaces it with the real argv only after `start_client` returns. It never returned on this run, so the listed Gradle command is not a process trace.
- The launcher sources are identical between the failed tree `0dccf7aba5f9` and this harness tree `e2db5579872e`. The plain branch constructs direct Java argv with `-javaagent:` before `net.minecraft.client.main.Main`. Using the supplied 26.1.2 jar and the matching metadata (`loader-gradle-home/caches/fabric-loom/26.1.2/mojang_minecraft_info.json`), it resolves Java 25, `--version 26.1.2`, `--assetIndex 26.1.2-30`, and `--username SceneShot`. The metadata's client SHA-1 matches `4e618f09a0c649dde3fdf829df443ce0b8831e65`. A 26.3 metadata/client mismatch would fail before `Popen`, not render textures. The full reconstructed argv, including all 62 classpath entries and the retained game directory, is in the owner-host `receipts/JavaAgentLaunch/original-java-argv.reconstructed.json`. The failed run did not retain actual Java argv, its parent environment, or the agent digest, so the reconstruction cannot certify the historical override or exact jar identity.
- Without `KRASNOKAMEN_JAVA_AGENT_JAR`, `tools/harness/runtime.py:942–953` selects `solaris-loader/java-agent/build/libs/java-agent-0.1.0.jar`, the only default candidate (SHA-256 `cec37a650fe1a246c8d86fa60750a5c4a82fcf58d45ed808d80a40aecd39feaa`). It exists and has a `Premain-Class`, but its `ClientMcpConfig` bytecode reads `SOLARIS_CLIENT_MCP_TOKEN` and `SOLARIS_CLIENT_MCP_PORT`, not the `KRASNOKAMEN_CLIENT_MCP_*` names the harness exports. No agent arguments or MCP system properties are supplied by this path. With no token in the names it reads, the stale jar disables MCP and lets vanilla start, accounting for the silent timeout. Its manifest does not identify a Minecraft compile target; it is incompatible with the current launch contract regardless of that target.
- The compatible manifest names `dev.krasnokamen.agent.javaagent.KrasnokamenClientAgent`. The JVM runs its `premain` before Mojang's main; the transformer hooks `net.minecraft.client.multiplayer.ClientPacketListener.handleSystemChat`, not a Fabric main class. The passing run logs `Reloading ResourceManager: vanilla` too: that line is expected and does not imply the agent was absent. The X11 cursor warning `65547` is not the cause.

## Verified invocation

From `wt/JavaAgentLaunch` (source its `.wt-env` before the following block), where `W` is the owner-host workspace:

```sh
set -o pipefail
W=/run/media/kaiserroman/games/solaris-work
export GRADLE_USER_HOME="$W/loader-gradle-home"
export KRASNOKAMEN_JAVA_VERSION=26.1.2
export KRASNOKAMEN_JAVA_VERSION_METADATA="$GRADLE_USER_HOME/caches/fabric-loom/26.1.2/mojang_minecraft_info.json"
export KRASNOKAMEN_CLIENT_JAR="$GRADLE_USER_HOME/caches/fabric-loom/26.1.2/minecraft-client.jar"
export KRASNOKAMEN_JAVA_AGENT_JAR="$W/targets/loader-builds/loader-d508697/java-agent/build/libs/java-agent-1.0.0-rc.2.jar"
export KRASNOKAMEN_SERVER_BINARY="$W/pins/0dccf7aba5f9-server-x86_64-unknown-linux-gnu-incr/krasnokamen"
"$W/solaris/tools/dev/scene-slot.sh" "$W/solaris/tools/dev/mem-run.sh" -m 12G \
  /usr/bin/python3 -m tools.harness run scenario java-matrix-system-chat --client java --windowed
```

- The selected agent matches the earlier `LedgerHarnessEv/TEST-JAVA-CAPABILITIES/EVIDENCE.md` build from Loader `d508697926173402fb8b52ca4a2d90492127c675`, SHA-256 `2178bd292c62f2d379bf1f218a17778dddf80a88d63b68e5f30ef170cb685487`. It accepts the current env names, and this run proves compatibility with the actual 26.1.2 client and packet hook, not that the agent was compiled against 26.1.2. Both shared client jars were read only; the 26.3 jar's observed SHA-1 was `e877b6a07acd633fb3bb475002175cec036e7b87`.
- Artifacts: `wt/JavaAgentLaunch/.analysis/validation/20261129T125757-java-matrix-system-chat-71pqfxwc/`. `result.json` retains the actual Java argv in `commands[1]`, clean harness HEAD `e2db5579872ef6b293f7e88036a17c248352c6ff`, and server SHA-256 `52e232cc014a9d873687c7d99ab3f4f4cde1c00b6365f7c26e018b522fc73034`. Harness exit `0`; client `143` was teardown after success. This is a scene test on the requested pin, not a same-tree ledger promotion.
- `client.log:2` reports `Krasnokamen Minecraft MCP listening on http://127.0.0.1:48947/mcp`. All three assertions (`in_play`, `system_chat_packet_received`, `system_chat_producer_reaches_matrix_events`) are `true`. `system-chat-snapshot.json` contains `[SceneShot] matrix-system-chat-d05cc75a5ac275a1` in both `raw.received_system_chat` and normalized `events`, with `raw.dropped_system_chat=0`.
