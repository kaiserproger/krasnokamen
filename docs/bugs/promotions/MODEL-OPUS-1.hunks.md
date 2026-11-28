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

The pre-image bytes survive on the rename-era path unchanged. Restoring them
gives the exact original blobs, so no adaptation is needed:

```
zombie.json  pre-image blob 2186f100   (HEAD blob ca563345)
giant.json   pre-image blob bc547c80   (HEAD blob dd3fe655)
husk.json    HEAD blob f8ba4e6e        (fix b-side; see the reference note)
```

```
        {"origin": [-1, -2, -2], "size": [4, 12, 4], "uv": [32, 48]}
        {"origin": [-2, 0, -2], "size": [4, 12, 4], "uv": [16, 48]}
```

## The reversal pair, published

The first pair (zombie only) is in client `main`:

- control/reversal `client:8dd9a1649301...` — "revert(client): restore the
  pre-fix zombie left-arm and left-leg UVs for the MODEL-OPUS-1 control",
  exactly two lines changed.
- re-land `client:8cd8c574...` — "fix(client): re-land the zombie left-arm and
  left-leg UVs after the control reversal", whose tree equals the published tip
  `267c3c6e`.

That pair proves the zombie rig only. The row names three rigs, so this change
carries a second, three-rig pair on tip `fc7868a4`:

- control `client:d85417013f8aad9140889469421f0c377b4e550b` — "revert(client):
  restore the pre-fix zombie and giant left-arm and left-leg UVs for the
  MODEL-OPUS-1 control", four lines in `zombie.json` and `giant.json`, bytes
  only (the pre-image blobs above).
- re-land `client:b820caaa78c6e453b348603227918705d61d698b` — "fix(client):
  re-land the zombie and giant left-arm and left-leg UVs after the control
  reversal", whose tree equals the published tip `fc7868a4`.

`git diff d8541701 b820caaa` is the four fix lines of `zombie.json` and
`giant.json`, verbatim; the pair adds no line that is not in the fix's own diff,
so the pair-only-line class is empty.

### Why the husk is not in the pair

The husk is the scene's same-pin reference: its two fix lines stay on both arms,
so `husk_reference_uv_digest` must be identical on the control and the restore.
The zombie and giant lines moving the digest on the order of a whole rig, with
the husk byte-identical across arms, is what separates a real UV change from a
rendering/fixture difference. The husk's fixed bytes are still witnessed by the
restore arm: its digest is the one only the fixed husk rig produces, and the
control shows the same digest from the same bytes.

## Every omitted hunk on this path

None. The fix's rig hunks are all one-line replacements with HEAD equivalents.
Its other files in `43362918` are other rows' paths and are mapped by their own
promotion receipts.
