# Test server tools

Test only. Never commit credentials. Follow [owner operations](../../../docs/development/test-server-ops.md).
**Do not run `deploy-reset.sh`**: it deletes the world. Explicit approval
for that exact reset is necessary but [not sufficient](../../../docs/development/test-server-ops.md#fresh-world-reset).

- `collect-metrics.py` aggregates closed dashboard minutes.
  `KRASNOKAMEN_DASHBOARD_URL` defaults to `http://localhost:25580`;
  `KRASNOKAMEN_METRICS_DIR` to `/opt/solaris/metrics`.
- `solaris.service` is a sample. Override `KRASNOKAMEN_SERVER_DIR`
  (`/opt/solaris`) in `/etc/default/solaris`, `User`/`Group` via systemd drop-in.
- `soak.py <bots-binary> <clients> <report-path>` needs owner approval for
  live bots, `KRASNOKAMEN_TEST_HOST`, `KRASNOKAMEN_SOAK_SCHEDULE` (JSON path)
  and `KRASNOKAMEN_SOAK_AUTH`. `KRASNOKAMEN_TEST_PORT` defaults to `25565`.
  Use isolated test credentials on a restricted host: bot arguments can
  expose the password to local users.
