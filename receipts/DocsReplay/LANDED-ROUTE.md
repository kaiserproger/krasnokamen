# Landed RC5 quickstart — step-by-step evidence mapping (2026-11-30)

Scope: the README quickstart as landed in d4bc9a4f84 (pinned-commit plugin
install) and 898adde04 (offline-auth CAUTION + loopback bind before first
start). The 2026-11-29 public replay exercised the loopback install and
plugin deployment procedure before these edits. The raw logs are retained
under `/run/media/kaiserroman/games/solaris-work/wt/DocsReplay/.analysis/public-replay/`
(abbreviated `$PR` below). This maps the retained evidence; it is not a new
run of the landed README.

| Landed README step | Executed evidence (raw) |
|---|---|
| `curl install.sh \| SOLARIS_VERSION=v1.0.0-rc.5 bash` | `$PR/a6-rc5-1.log`, `$PR/a6-rc5-2.log`; both installs server SHA-256 `96f6992b…f470d3` |
| `curl -fsSLo example.toml …/example.toml` | same attempt logs |
| `solaris content import --version 26.3 --download` | same; 74.65 s / 91.56 s, both jars fetched |
| CAUTION: `bind_address = "127.0.0.1"` before first start | `$PR/a6-rc5-1/loopback.toml` (bind + port edited before first run) |
| First start; `plugins/` created empty; `stop` | `$PR/a6-rc5-1/server.log`, `$PR/a6-rc5-1/runtime.log`; `solaris --config loopback.toml` on port 25661, plugins/ empty, exit 0 |
| Connect a Minecraft Java 26.3 client before installing plugins | Not exercised; the first start used a TCP probe without a game handshake (`FINDING.md:21`). |
| Clone plugins repo, `git switch --detach d2f3022f03ebdb20228797bd22e9b17affb6338c` | `$PR/a6-rc5-1/plugins-clone.log`, `$PR/a6-rc5-1/plugin-src` (detached at pinned SHA) |
| `bash krasnokamen-default-plugins/install.sh --directory plugins` | `$PR/a6-rc5-1/plugins-workaround.log`; 5 packages (`solaris-{audit,economy,essentials,permissions,towns}`) |
| Restart to deploy | `$PR/a6-rc5-1/server-plugins.log`: `plugin.runtime_ready loaded_packages=5`, listener on 127.0.0.1 |
| Native RC5 headless client after restart: `/money` (one run) | `$PR/a6-rc5-1/real-money.log`: `sent={"status":"ok","sent_as":"command"}`, `server_reply=["Balance: 100 coins."]`, `server_exit=0`; raw server/client logs in `$PR/a6-rc5-1/real-money/` |

Notes:
- The landed README now describes the pinned-commit workaround that loaded
  five packages. This did not install `solaris-auth` or exercise
  `/register` or `/login`. The A6 Horizon entry-path failure in `FINDING.md`
  is unchanged.
- A re-replay attempt (bg_13324) was cancelled before any client download: its
  helper renamed the client archive so the published checksum file could not
  match. That was a defect in the throwaway re-replay script, not in the
  product or the retained evidence above.
