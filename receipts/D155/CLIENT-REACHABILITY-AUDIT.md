# Client restore reachability audit, 2026-11-28

Owner D155: a row is not `fixed` unless its restore is in published history. This
audit checks every promoted client row against `origin/main` of
`solaris-client`, not against a local branch.

Command (read-only, core tree):

```
python3 - <<'PY'
import tomllib, glob, subprocess
for f in glob.glob('docs/bugs/rows/*.toml'):
    for d in tomllib.load(open(f,'rb')).get('bug', []):
        fc = d.get('fix_commit') or ''
        if d.get('status') == 'fixed' and fc.startswith('client:'):
            sha = fc.split(':', 1)[1]
            subprocess.run(['git','-C','/run/media/kaiserroman/games/solaris-work/solaris-client',
                            'merge-base','--is-ancestor', sha, 'origin/main'], check=True)
PY
```

## First pass: 70 fixed client rows, 4 unpublished

| row | fix commit | branch it lived on |
| --- | --- | --- |
| MODEL-ITEM-POSE | `2668619b` | `wt/D123PP3ItemPose` |
| SP-START-TIMEOUT-SLOW-MACHINE | `c80d1feffa9a` | `wt/LedgerClientNetC` |
| MODEL-OPUS-9 | `bb33b3f1` | `wt/D123PP3Opus9` |
| CLIENT-WITHER-SKULL-MATERIAL-SELECTION | `b9094755` | `wt/D123PP3Wither` |

All four are re-land members of reversal pairs whose fix was correct and whose
branch simply never reached `main`. They were merged into client `main`
(`7f12f6df`) with `--no-ff`, so each SHA stays resolvable. `git diff --exit-code
fc7868a4 7f12f6df` is empty: the merges changed ancestry, not the committed
client tree. The `cargo check | tail` pipeline did not record Cargo's exit code.

## Second pass: 70 fixed client rows, 0 unpublished

`git merge-base --is-ancestor <fix_commit> origin/main` is true for all 70.

This is the same defect the owner raised on `MODEL-OPUS-N3`: a promotion was
stamped from a local branch. The ledger's own promotion check looks for the
commit, not for reachability, so it cannot catch this by itself; the audit is a
standing check and belongs in the release checklist beside the counts.
