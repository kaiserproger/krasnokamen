# MODEL-OPUS-16 — client control map

Control: `client:b92b27414d5a4c18e14da00b6a4623b5b2e6338e`. Restore: `client:6add33b0f4a70f0fc3b6084625c9ba3afc4aac8a`.

The original audit asset SHA-256 `54f97dd03dae43d25c96b8fac1b0c4830d7e0176f92b49f59080741bcc247852` matches `e8fe40c2^:assets/solaris/models/entity/happy_ghast_baby.json` exactly. The former control at `ee258651^` had already inherited the corrected texture layout and could not reproduce pink.

- `e8fe40c2`, `assets/solaris/models/entity/happy_ghast_baby.json @@ -4,57 +4,64 @@`: whole asset pre-image through the rename; this is where the body stops sampling the pink texture interior.
- `ee258651`, `assets/krasnokamen/models/entity/happy_ghast_baby.json @@ -4,64 +4,71 @@`: subsequent silhouette/rig work retained in the restore. The camel, vindicator and other model/test hunks do not affect the ghastling colour and stay intact in both arms.

Only that asset changes. The existing live scenario and `ghastling_not_pink` predicate are unmodified and the restore still has to pass `ghastling_body_white` and the other registered checks.

Proving ref: `harness:scene-shot:native-entity-visuals` → `ghastling_not_pink`.
