# MODEL-OPUS-13 — client control map

Control: `client:5261e3814f4e94b3378d7e54beda13b00075bf0d`. Restore: `client:52af6074729bfbda6ad7b41142e79fea6507789b`.

Both control flag cubes use the historical pre-image height 39 and UV `[0, 1]` from `43362918^`. This is the immediate source pre-image, not the audit image's older 25/19 geometry. Both corrected flags are 40 pixels high after the same change.

- `43362918`, `assets/solaris/models/entity/standing_banner.json @@ -1,24 +1,80 @@`: the 39→40 height and vertical UV 1→0 in its flag cube. Other standing placement and pole/bar changes are not the flag-height symptom; preserve the later crossbar correction `42f4c395`.
- `43362918`, `assets/solaris/models/entity/wall_banner.json @@ -1,18 +1,59 @@`: same height and UV hunk on the other mount. Do not reverse the bar and pivot placement. All non-banner changes of the integration commit are unrelated.

Only those two fields in each cube are carried to the current renamed assets, with the exact old values. The live scene now draws both mounts (independently framed) and requires both pinned rigs' full flag heights and UVs; both existing unit refs remain.

Proving ref: `harness:scene-shot:native-banner-height` → `banner_flag_full_height`.
