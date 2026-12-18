# Server-driven dialogs

Vanilla and native clients need no mod. The tick owns dialog state and actions;
the edge translates packets. IDs below are for 26.3 (777); older sessions use
adjacent translation steps.

| Direction | Packet | Core value |
|---|---|---|
| server → client | Play `show_dialog` (0x8F, inline holder id 0 + network NBT) | `PlayerChange::ShowDialog { dialog: Tag }` |
| server → client | Play `clear_dialog` (0x8E, empty) | `PlayerChange::ClearDialog` |
| client → server | Play `custom_click_action` (0x44, identifier + length-prefixed optional NBT) | `PlayerInput::DialogClick { connection, id, payload }` |

IDs come from the content cache's `reports/packets.json`; layouts from vanilla's
`ClientboundShowDialogPacket`, `ClientboundClearDialogPacket`, `ServerboundCustomClickActionPacket`
and `net.minecraft.server.dialog.*` ([decision C2](../DECISIONS.md#content-and-protocol)). Registry
dialog references (holder id > 0) are never sent and are rejected on decode.

## Core API (`mc_core::dialog`)

```rust
let dialog = Dialog::multi_action("Found settlement", vec![
        Button::custom("Found", "krasnokamen:settlement/found").with("site", Tag::Int(7)),
    ])
    .text("Pick a name and radius")
    .input(Input::text("name", "Name").max_length(16))
    .input(Input::number_range("radius", "Radius", 1.0, 32.0).initial_number(8.0).step(1.0))
    .input(Input::boolean("walls", "Walls"))
    .exit(Button::plain("Close"));
dialog::open(state, connection, dialog)?;   // queues PlayerChange::ShowDialog
dialog::clear(state, connection);           // queues PlayerChange::ClearDialog
```

Use `Dialog::notice`, `confirmation` or `multi_action` with `text`, `number_range`,
`boolean` or `single_option`. `into_tag()` checks names, IDs, ranges and duplicates:
malformed dialogs disconnect vanilla clients. Defaults: Escape closes, `pause = false`,
`after_action = close`. `AfterAction::None` keeps the dialog; `WaitForResponse`
shows "Waiting for Server" until `open` or `clear`.

A `dynamic/custom` button sends its `.with(..)` entries plus each input in one
compound. Text and single options are String, booleans Byte, ranges Float.
Read with `ClickPayload(payload).string/bool/float(key)`.

`.text(..)` accepts components. Vanilla `plain_message` uses `FocusableTextWidget`
(26.1.2 `DialogBodyHandlers.PlainMessageHandler`) for `show_text` hovers and clicks.
A `custom` click sends `custom_click_action` with its `id` and optional payload
unchanged. The native client centers lines, shows `hover_event` tooltips and
runs `custom` or `run_command` before `after_action`.

The settlement map (`settlements/ui_map.rs`) uses coloured `█` runs (8×8 glyph,
9 px advance and line height). Cells have hovers and typed clicks; the viewport
keeps center and scale. A paged chooser lists all overlapping buildings, sites
and streets even if the tooltip summarizes them. Refuse a missing stable target;
never substitute another. Keep the 13-row grid above navigation and site details
in hovers, the separate legend and project cards.

## Where a click arrives

`tick::apply_inputs` handles `PlayerInput::DialogClick` behind the session lock.
Add one `dialog::route_click` arm per owner of `krasnokamen:<owner>/<action>`.
Unknown IDs are ignored. **Never trust the client:** recheck permission, range and
state on every click, even if no dialog was open.

- `dialog_probe` is a test hook. `settlement` (`settlements::ui`, `/settlement`,
  `/settlement menu [page]`) resolves `s` anew and checks current local permissions before
  mutation. Wasm clicks would require a `krasnokamen:plugin` API change.
- `ClientInformation.language` becomes `PlayerInput::SetLocale` before Join
  and on every Play update; chat uses `PlayerInput::SetChatVisibility`.
  Settlement text is Russian for `ru*`, English otherwise.
- The hub opens the dashboard, then buildings, projects, residents, resources
  or production. Dialogs and icon menus (`settlements/ui_menus.rs`) share native
  authority. Separate certificate review from construction: submit the reviewed
  target level and queue intent, not the changing simulation revision. Recheck
  state and permissions, use fenced storage commits and show missing inspection
  data as unavailable, never zero or success.

**Layout:** allow ~240 GUI px of height for buttons in small scale-3 windows.
At 1280×720 scale 3, rows including gaps must fit 427 GUI px. Size `multi_action`
slots by label (`settlements::ui::map::label_width`): vanilla reserves 2 px per
side and scrolls overflow; fixed width clipped «Строительство» at scale 2.

**Certification:** one building type and **Check here** at the current position;
no marks, corners or height fields. At width 408 show each localized requirement,
found/required count, ✔/✘ and repair text for failures. Offer **Certify** only on
pass. Recheck the world at discovery and certification. Use at most two 150 px
buttons per row, even on success and the three-button follow-up.

`settlement-map-qa` drives the graphical window. Java checks vanilla font pixel
masks; native checks renderer text and visible bounds without a Java font JAR.
Wait for independently observed above-ground blueprint blocks by the scenario
deadline, not a fixed client-tick count.

## Test hook and proof

`KRASNOKAMEN_DIALOG_PROBE=1` shows every joining player a multi_action dialog (text, slider,
checkbox) and logs/echoes the click payload (`krasnokamen:dialog_probe/*`); inert otherwise.
`python3 -m tools.harness run dialogs --client native --windowed` drives it through the native
client (`KRASNOKAMEN_SERVER_BINARY` required). Unit/integration coverage with a fake connection lives in
`mc-protocol` (`dialog_tests.rs`), `mc-core` (`dialog_tests.rs`) and `mc-edge` (`dialog_tests.rs`).
