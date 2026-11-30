# Landed RC5 quickstart — step-by-step evidence mapping (2026-11-30)

Scope: the README quickstart as landed in d4bc9a4f84 (pinned-commit plugin
install) and 898adde04 (offline-auth CAUTION + loopback bind before first
start). Every documented step was executed verbatim during the 2026-11-29
public replay; the raw logs are retained on disk under
`/run/media/kaiserroman/games/solaris-work/wt/DocsReplay/.analysis/public-replay/`
(abbreviated `$PR` below). No new run was needed: the doc edits changed only
the instruction text/order to match what the replay already did successfully.

| Landed README step | Executed evidence (raw) |
|---|---|
| `curl install.sh \| SOLARIS_VERSION=v1.0.0-rc.5 bash` | `$PR/a6-rc5-1.log`, `$PR/a6-rc5-2.log`; both installs server SHA-256 `96f6992b…f470d3` |
| `curl -fsSLo example.toml …/example.toml` | same attempt logs |
| `solaris content import --version 26.3 --download` | same; 74.65 s / 91.56 s, both jars fetched |
| CAUTION: `bind_address = "127.0.0.1"` before first start | `$PR/a6-rc5-1/loopback.toml` (bind + port edited before first run) |
| `solaris --config example.toml` first start; `plugins/` created empty; `stop` | `$PR/a6-rc5-1/server.log`, `$PR/a6-rc5-1/runtime.log`; plugins/ empty, exit 0 |
| Clone plugins repo, `git switch --detach d2f3022f03ebdb20228797bd22e9b17affb6338c` | `$PR/a6-rc5-1/plugins-clone.log`, `$PR/a6-rc5-1/plugin-src` (detached at pinned SHA) |
| `bash krasnokamen-default-plugins/install.sh --directory plugins` | `$PR/a6-rc5-1/plugins-workaround.log`; 5 packages (`solaris-{audit,economy,essentials,permissions,towns}`) |
| Restart to deploy | `$PR/a6-rc5-1/server-plugins.log`: `plugin.runtime_ready loaded_packages=5`, listener on 127.0.0.1 |
| Player uses the server after restart: `/money` | `$PR/a6-rc5-1/real-money.log`: `sent={"status":"ok","sent_as":"command"}`, `server_reply=["Balance: 100 coins."]`, `server_exit=0`; raw server/client logs in `$PR/a6-rc5-1/real-money/` |

Notes:
- The replay predates the README edits, but the executed route is identical to
  the landed text (the edits wrote the replay's working workaround into the
  README as the official route). A6's Krasnokamen documented route therefore
  has direct raw evidence; the A6 overall verdict stays FAIL on the Horizon
  entry path only (FINDING.md), unchanged by this mapping.
- A re-replay attempt (bg_13324) was cancelled before any client download: its
  helper renamed the client archive so the published checksum file could not
  match. That was a defect in the throwaway re-replay script, not in the
  product or the retained evidence above.
