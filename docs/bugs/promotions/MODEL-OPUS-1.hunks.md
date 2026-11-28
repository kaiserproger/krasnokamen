# MODEL-OPUS-1 hunk map

The real fix is `client:433629185a18bc5d58695dc1f9a9aa9c6f0de3a9` ("Integrate
Solaris client rc4 candidate", 2026-11-03). Its rig hunks were written before
the Solaris→Krasnokamen rename, so they sit under
`assets/solaris/models/entity/`; the same bytes live at
`assets/krasnokamen/models/entity/` today. The row's earlier premise ("no commit
closed these rigs") searched only the post-rename path and is superseded here.

The fix changes six lines, two per rig, each the same pair of edits:

| rig | hunk 1 (`@@ -31,7 +31,7 @@`) | hunk 2 (`@@ -43,7 +43,7 @@`) |
| --- | --- | --- |
| `giant.json`  | left arm `uv [32,48]` → `uv [40,16], mirror` | left leg `uv [16,48]` → `uv [0,16], mirror` |
| `husk.json`   | left arm `uv [32,48]` → `uv [40,16], mirror` | left leg `uv [16,48]` → `uv [0,16], mirror` |
| `zombie.json` | left arm `uv [32,48]` → `uv [40,16], mirror` | left leg `uv [16,48]` → `uv [0,16], mirror` |

Every hunk is a one-line replacement with a HEAD equivalent, so nothing is
omitted: no (a), (b) or (c) class applies.

## The a/-side on the current tip

The pre-image lines on the rename-era path are byte-identical to the original
a/-side, so no adaptation is needed:

```
        {"origin": [-1, -2, -2], "size": [4, 12, 4], "uv": [32, 48]}
        {"origin": [-2, 0, -2], "size": [4, 12, 4], "uv": [16, 48]}
```

## The reversal pair, published

- control/reversal `client:8dd9a1649301...` — "revert(client): restore the
  pre-fix zombie left-arm and left-leg UVs for the MODEL-OPUS-1 control",
  exactly two lines changed, byte-identical elsewhere (edited as bytes, because
  an editor reformats the whole file on write).
- re-land `client:8cd8c574...` — "fix(client): re-land the zombie left-arm and
  left-leg UVs after the control reversal", whose tree equals the published tip
  `267c3c6e`, so `diff(reversal, re-land)` equals the forward-ported fix.

Both are ancestors of published client `main` (`fc7868a4`), merged without
squash or rebase, so `fix_commit` stays resolvable.

The row's earlier `patch:1da85e33…` was a first attempt that could not be
controlled on a real client; this pair replaces it.
