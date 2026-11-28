# The 132 `fixed` rows without a fix commit: the frozen baseline

Corrected 2026-11-28. An earlier version of this file called these rows a rule
violation. They are not: `tools/harness/ledger_base_fixed.py` defines
`BASE_FIXED`, the rows already `fixed` at base `ffd52010`, and states that they
predate `ledger promote` and need no promotion receipt; `regressions.py:113-116`
enforces the exemption. The set is frozen and must never be added to.

Counted against that set: 132 rows are `fixed` with no `fix_commit`, and all
**132 are in `BASE_FIXED`**, none outside it.

```
python3 - <<'PY'
import sys; sys.path.insert(0, 'tools')
from harness.ledger_base_fixed import BASE_FIXED
import tomllib, glob
ids = {d['id'] for f in glob.glob('docs/bugs/rows/*.toml')
       for d in tomllib.load(open(f, 'rb')).get('bug', [])
       if d.get('status') == 'fixed' and not (d.get('fix_commit') or '')}
print(len(ids), len(ids & set(BASE_FIXED)), len(ids - set(BASE_FIXED)))
PY
```

## The rest of the ledger, for the record

| fix_commit kind | fixed | open |
| --- | --- | --- |
| `patch:` | 265 | 54 |
| `client:` | 70 | 31 |
| bare sha | 86 | 18 |
| `client-test:` | 3 | 1 |
| `loader:` | 2 | 3 |
| none (baseline for `fixed`) | 132 | 96 |

So 426 fixed rows carry a fix commit, 132 are the frozen baseline, and 559 rows
were `fixed` when this was written. Any row that is reopened must be removed
from `BASE_FIXED` in the same edit, which is the one maintenance duty the set
carries.
