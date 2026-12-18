# noVNC QA driver

Install a compatible Playwright Firefox and run `npm install --prefix tools/dev/winqa`
once (`playwright-core` in ignored `node_modules/`). Start
`node tools/dev/winqa/cs-daemon.js` as a persistent process.

| Variable | Default |
|---|---|
| `KRASNOKAMEN_WINGUI_FIREFOX` | `$HOME/.cache/ms-playwright/firefox-1555/firefox/firefox` |
| `KRASNOKAMEN_WINGUI_URL` | `http://localhost:8006/` |
| `KRASNOKAMEN_WINGUI_SHOTS` | `.analysis/winqa-shots` relative to cwd |

After `READY`, send one `{"id":"<unique>","cmd":"<command>"}` per stdin line.
JSON replies include `id` even on error. Use `waitconn` before input and
after VM restart. `shot` takes `tag` (1440×1000); `click` takes page pixels
`x`,`y`; `key` takes a Playwright `key`; `type` takes `text` and optional
`delay`; `quit` closes Firefox.

## Shift warning

This VNC path dropped Shift. Use lowercase, avoid `:`, `"` and `_`, and
prefer current-drive paths like `\sc` (SMB ignores case). In Run, inspect a
screenshot before Enter. On the observed security prompt `ArrowLeft` then
`Space` worked better than clicks. `cmd /k` keeps the console open for a
shot; `cmd /c` closes it.
