# Battle telemetry overlay and N-shot edit

Require Python 3 (standard library), ffmpeg with libx264, drawtext, xfade and
AAC, and `/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf`.

Join the [battle runner's E1 export](../README.md#take-mode-the-recorded-shot)
`telemetry.jsonl` to C3 `shot.frames.jsonl` by `last_applied_tick` (last shutter
sample with motion blur), not wall time. Render one PNG per frame at 60 fps.
Missing ticks fail. Use new output paths; interrupted runs may leave partials.

The panel and graph use process RSS (`process_rss_bytes`). Show cgroup total
including page cache (`cgroup_memory_current_bytes`) separately. Missing samples
show `N/A`; neither value is a limit.

```sh
# N shots of a shots.txt (NAME.mp4 + NAME.frames.jsonl per shot from bv-render), tick map, overlay and encode in one go:
python3 tools/battle/video/compose.py build --shots-file /work/shots.txt --first-tick 2279 --frames-dir /work/shots --shots-dir /work/shots --telemetry /work/telemetry.jsonl --work /work/montage --title-file /work/title.txt --crossfade-frames 12 --resolution 1080p --output /work/final.mp4
# Only the output-frame tick map (edit.frames.jsonl); without --frames-dir the ticks are predicted from shots.txt:
python3 tools/battle/video/compose.py map --shots-file /work/shots.txt --first-tick 2279 --frames-dir /work/shots --out /work/edit.frames.jsonl
# Overlay PNGs for any frames map:
python3 tools/battle/video/overlay.py --telemetry /work/telemetry.jsonl --frames /work/edit.frames.jsonl --out /work/overlay
# Stand-in shots (preview stills held per shot, tick burned in) for a dry run:
python3 tools/battle/video/standins.py --shots-file /work/shots.txt --first-tick 2279 --previews /work/previews --out /work/standins
```

## Spec

- **Build:** follow `shots.txt` order. Each MP4 must match its
  `NAME.frames.jsonl` count. First tick = `first_tick + round(START*20)`
  (±1). Reject wrong takes, missing telemetry, existing `--work` or output.
- **Cuts:** `--crossfade-frames K` defaults to 0 (hard cut). Every shot must
  exceed 2K frames. During the K-frame overlap both times are visible; the
  panel follows one edit-map tick: outgoing for the first K//2 frames,
  incoming thereafter.
- **Output:** literal UTF-8 title for 3 s; picture fades in 0.5 s and out 1 s,
  panel unchanged. Scale shots to target (`--resolution 4k` = 3840×2160;
  render at target for detail). H.264 High, 2 B frames, closed 30-frame GOP,
  CRF 16, BT.709 limited range, faststart. Optional `--music`: licensed,
  looped, loudness-normalized AAC 384k/48 kHz. Otherwise no audio track.

**`--no-backtrack`** needs `--frames-dir`. Sort by START. Trim rendered MP4
heads (`trim`, frame tick map) to start after the previous kept last tick.
Drop shots shorter than `--min-shot-seconds` (2). Allow backtracking across
sharp cuts per `tools/battle_shots.py check`: compare adjacent end/start
camera keys for a horizontal turn of `--sharp-yaw` (60°) or camera/target
separation beyond `--sharp-distance` (40 blocks). Entity-attached cameras use heading only.
Live cuts count as sharp. `build` prints and saves `cut-table.md` and
`cut-table.json` in `--work`: in/out ticks, previous and original deltas,
trimmed frames, exception and status.

**Live clips** (`live` camera in `shots.txt`): supply `NAME.mp4` in `--shots-dir`,
`NAME.ffmpeg.log` and `NAME.anchors.json` in `--frames-dir`, and `--telemetry`.
`compose.py` resamples all input to 60 fps before trimming.

1. Map laptop x11grab frames via showinfo (`-use_wallclock_as_timestamps 1 -copyts`)
   and host-minus-laptop offsets (`live.py clock` before and after the take).
   Interpolate linearly; never extrapolate.
2. `live.py predict` locates the expected frame; `live.py anchors` writes
   `NAME.anchors.json`. Require ≥1 visible marker (event, server tick, captured
   frame) within 6 ticks of the clock map; two markers must agree within 2 ticks.
   Apply the median shift. START/END select take seconds by tick.
3. Missing/disagreeing markers or missing telemetry leave the clip unanchored:
   use the whole clip, START/END for ordering only, `NO TELEMETRY / UNANCHORED LIVE`
   without a graph. For a recorder outlasting the take, leave uncovered frames
   unticked; reject only excerpts containing them.
4. Give excerpts unique aliases (symlink or copy the three files). Compute
   frame count and tick grid once per recording.

`build --panel-label "LIVE SERVER TELEMETRY"` replaces `REPLAY TELEMETRY`
after the tick. `--units-label "SOLDIERS + HORSES"` clarifies `units` includes
horses and moves sides to line two (+20 px). `--caption-file FILE` adds one
stacked bottom-left box per line; identify live clients vs replay and soldier count.

`cd tools/battle/video && python3 test_overlay.py && python3 test_compose.py && python3 test_live.py`.
`synthetic.py` supplies test data, not battle or performance evidence.
