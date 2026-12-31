# Doji, the built-in assistant

Doji is an AI assistant in a window that floats over the app. It answers about any chart the user
has open (in any tab or workspace), draws, writes and applies Pine scripts and sets alerts. It is app-wide
and works through the MCP tools.

Pine Studio's panel is Doji too (`pine_studio/ai/`, see [AI assistant](ai-assistant.md)): one
script, its own loop and private draft, under the same name, mark and choice of who answers
(`ai.prefs`). The floating card shows over **chart tabs only**, so Pine Studio has one Doji; ⌘J /
View ▸ Doji there opens and closes its panel (`DojiWindow::toggle`). The sidebar and the window of its
own are not tied to a tab.

## Teaching Doji a strategy

The empty chat in Act mode offers **Turn my trading strategy into a backtest**. There is no separate
wizard: the flow is the system prompt (`crates/doji/src/prompt.rs`) over the ordinary tools. Doji asks
for the missing rules, lists them for the user to confirm, and only then writes a `strategy()` script
with costs set, adds it to a chart and reports what `degenview_get_pine_report` says.

## Layers

| Layer | Where | Owns |
| --- | --- | --- |
| Conversation, loop, prompt | `crates/doji` (`degenview-doji`) | `chat::Conversation`, `agent::run` over the `Model` and `ToolHost` ports, `history::History`, `prompt::system_prompt`, the Claude Code stream parser. No I/O. |
| Model port | `service/doji/model` | `ApiModel`: the user's provider, model and API key from Settings ▸ AI, through `service/llm`. |
| Tool port | `mcp/doji_tools.rs`, `mcp/inapp.rs` | `DojiTools` over an in-process MCP `Session`. See [MCP](agent-guides/mcp.md). |
| Host | `host/doji/` | One chat, app-wide: the request on its own thread (`doji`), stop, saved chats, the transcript (`View`), the window's open state and place. |
| Window | `ui/doji/` | A view over the host: header, transcript, composer, approval cards, history list. |
| App | `app/mcp.rs` (`DojiWindow`), `app/window.rs` | Draws the window in the focused OS window only; routes a question's answer to the confirmation host. |

The host is created with its model and tools as closures (`DojiHost::new`), so tests script both;
`DojiHost::for_app` builds the real ones. Keys are read when a request is made, never at start-up
(reading may prompt the Keychain); `problem()` checks what is missing without reading one.

## The window

`egui::Area` at `Order::Middle` with a hand-made resize: eight strips along the edges and corners
(`ui/doji/placement.rs`: pure geometry, tested), the header is the drag handle. The place is saved as
`doji.window` (`WindowPrefs`: open, a 0..1 share of the free room for x and y, size in points) once,
on release, never per frame of a drag. It lives in the room below the tab bar and toolbar, never
smaller than `placement::MIN`. Drawn by the window of the app that was in front last (`focused_window`), also while another
program has the focus, over every tab kind; the chat follows the user from tab to tab.

Open with the toolbar's button (`ToolbarAction::ToggleDoji`, lit while open), View ▸ Doji (⌘J,
`NativeCommand::ToggleDoji`) or Ctrl+J (`shortcut::TOGGLE_DOJI`, other platforms). The composer takes
the keyboard when the window opens; Enter sends, Shift+Enter adds a line, nothing leaks to the chart
shortcuts while it has focus.

### Three places (`Dock`)

`WindowPrefs.dock` is where Doji sits; the header's layout menu (`body::dock_menu`) changes it, and
every part of the window is the same chat (`ui/doji/mod.rs::chat`: header, transcript, composer).
The menu's choice is taken up before the next frame draws (`take_up_dock`), never in the middle of
one, so the chat is drawn in one place per frame and its widgets keep the same ids in all three:

- **Floating** (default): the card above. The header's minus shrinks it to a **ball**
  (`WindowPrefs.minimized`, `ui/doji/ball.rs`): 48 pt disc with Doji's mark, dragged anywhere
  (`ball`, shares of the free room, saved on release; until it is moved it sits in the lower right, `BALL_CLEARANCE` in from the edges so it does not cover the price and time scales), a click opens the card again. It
  shows an arc while Doji works and an orange dot while a question of its tools waits (a ball cannot
  ask: `DojiHost::shows_chat` is false, so the modal of `ui::mcp::confirmation` asks). The toolbar
  button / ⌘J on a ball opens the card first, and closes it only when it is already a card.
- **Sidebar**: `egui::Panel::right("doji-sidebar")` (`show_sidebar`), mounted by
  `app::window::show_window` between the tab bar and the tab, so it sits beside the watchlist. Drawn
  by **every** window of the app (not only the focused one: it would vanish whenever another program
  has the focus); the chat state is shared. Width saved as `sidebar_width` once the edge is let go.
- **Separate window**: a deferred viewport (`app::window::sync_doji_viewport`, id
  `degenview-doji`) with the branded title bar, drawn by `show_window`, open while the dock is
  `Window` and the assistant is open. Closing it closes Doji (`open = false`).

While Doji works the transcript shows a typing indicator, three dots in a bubble on Doji's side.

## What is said over the box

Under the chat and over the box: what stops a request (a key, a sign-in; a command in it is set in
code font with a copy button), the questions of the tools, and, before the first message, what a
message sends and to whom. The first two have no card around them, only a hairline across the window.
The last waits until the box is clicked or holds a message, and is read **once**: `DojiPrefs::disclosed`
covers every source, so its words name both where Claude Code can be chosen. (`claudeDisclosed`, which
earlier builds wrote, counts as read.)

## Ask and Act

The switch under the chat is `Mode::{Ask, Act}`, saved as `doji.prefs`; **Act is the default** (Doji is there to do things, and what deletes still asks). The mode is enforced where
the tools run (`McpShared`'s in-app session), not by hiding buttons: in Ask the session's grants are
cut to the read-only set. Every high-impact call asks the user (and so does taking markets or
sections out of a watchlist, `Confirm::removes`), unless the user turned off
**Settings ▸ AI Assistant ▸ Permissions ▸ "Ask before changing things"** (sealed MCP state, off by
default; the page then says Doji acts without asking and why that is a risk). That switch lifts the
questions only: the permission list and Ask mode still bound what Doji can call. While the window is open the
question is a card pinned over the box (`PendingView::in_app`), whether the chat or the list of
earlier chats is shown; a question that runs out is not asked again, and Stop takes it back. With
the window closed the modal of
`ui/mcp/confirmation` asks instead. Deny comes first and Return alone answers nothing.

## What is stored

All local, never synced (`sync::record::policy`): `doji.prefs` (mode, whether the user has read what
a question sends), `doji.window`, `doji.history` (30 chats, 200 KB each, trimmed by `history`).
A chat that was stopped or crashed mid-call is repaired (`Conversation::repaired`) before the next
message, so no tool call is left without its answer.

## Claude Code (the user's subscription)

The engine line under the chat's title (`ui/doji/engine.rs`) is a menu wherever Claude Code is available: it
chooses `Source::{Api, ClaudeCode}` and, for Claude Code, the model (`Default model`, Sonnet, Opus, Haiku),
saved in `ai.prefs` (`claudeCode`, `claudeModel`), which Settings and Pine Studio's panel read and
write too. A process that did not hear an
exchange answered by the API key is ended, and the next one is told the chat so far. With the API key chosen, a
**Change model in Settings…** row opens Settings ▸ AI Assistant; it is the whole menu where Claude
Code cannot be run. The line is not clickable while a request runs. It lives in the header because the box has no room for
menus beside the switch, the paperclip and Send. With Claude Code the app starts
the user's own, unmodified `claude` (`service/doji/claude`): it is found in the places it installs
itself or through one login shell, must be at least `claude::MIN_VERSION`, and `claude auth status`
is read for how it would answer (`loggedIn`, `authMethod`, `apiProvider`, `subscriptionType`; the
email and organisation in that output are never read or kept). The look runs on a thread of its own and is cached for 30 s; `problem()` never blocks.
Hidden on Flatpak and Windows. `ANTHROPIC_API_KEY` is removed from the child's environment so the
subscription is what answers. Doji never touches Claude Code's credentials.

Settings ▸ AI Assistant has the same choice as a card, **Claude subscription** (`ui/settings/ai.rs`):
one switch, for Doji everywhere (the chat and
[Pine Studio](ai-assistant.md#claude-code-instead-of-a-key)), what was last found of Claude Code,
**Check Claude Code**, which looks again at once (`service::doji::claude::refresh`) and says which
version was found, where, and whether it is signed in, and **Get Claude Code** when there is none. The
card is absent where Claude Code cannot be run, and the switch is off limits while a request of the
chat runs.

The process runs its own loop with all of its tools off (`Launch::args`: `--restricted`,
`--tools ""`, `--strict-mcp-config`, `dontAsk`) and reaches Doji's tools over `mcp::tool_proxy`: a
loopback listener of its own for the length of one chat, behind a token made for it that lives in
memory and in that one process's environment (`DOJI_MCP_TOKEN`, referenced from `--mcp-config`,
never on a command line). It is **not** the user's MCP server (Settings ▸ MCP, its credentials, its
port and seal are untouched) and has no authority of its own: it serves the same `ToolHost` the API
backend calls, so mode, permissions and questions to the user are the in-app session's, and a call
that waits for an answer holds its connection (`MCP_TOOL_TIMEOUT`). A hang-up cancels the call.

**Where the chat goes.** The window says Anthropic, under the subscription, so nothing may steer it
elsewhere (`service/doji/claude/route.rs`): every `claude` Doji runs, the check included, is started
without the app's `ANTHROPIC_*`, `CLAUDE_*` and `DEGENVIEW_*` variables (the sign-in's
`CLAUDE_CONFIG_DIR` and `CLAUDE_CODE_OAUTH_TOKEN` stay; a proxy variable is untouched) and without
the user's settings files (`--restricted`). No command of Claude Code says what address it ends up
with (`auth status` calls a gateway `firstParty`), so what could move it is shut out instead:

- `claude auth status`, asked the same way, must name Anthropic itself, a Claude account and a
  **personal plan** (`subscriptionType` `pro` or `max`). Team and Enterprise accounts are refused:
  they can be sent settings from Anthropic's servers that Doji cannot read before they apply.
- What an organisation manages on the computer (`managed-settings.json`, `managed-settings.d/`, and
  on macOS the `com.anthropic.claudecode` configuration profile under `/Library/Managed Preferences`)
  is read before the program is offered. A base URL, provider or socket override, a `policyHelper`
  or a gateway login counts as moving the address, and so does a file that cannot be read.

Otherwise the state is "not your subscription" and nothing is sent. Lines to the process are written
by a thread of their own, so Stop is heard while it is not reading.

The process is kept for the chat (`host/doji/claude.rs`: `Running`) so a follow-up costs no start; a
new chat, a different chat, a mode or model change, or a failed turn ends it, and the next one
starts a new process that is told what was said (words only, not tool calls). Chats through Claude
Code keep their tool calls and answers, without the arguments (the stream does not carry them at the
start). Claude Code runs its own loop, so the host counts its calls and stops it at the same step
check-in as ours.
Whether a subscription may be used this way is Anthropic's to say; API keys stay
equal. `cargo test -p degenview --lib mcp::tests::tool_proxy::live -- --ignored` runs the installed
`claude` against the proxy.

## Files and Pine version

**Reading files.** Doji has no tool that reads the disk: a file reaches it only because the user chose it,
with the paperclip in the box (`file_dialog::choose_any`) or by dropping it on the window. A drag sends no pointer
events, so where a drop lands is read from the desktop's cursor (`drag_point`), and what Doji takes leaves the
frame's input so the chart does not read it as a picture. Chosen files are
`chat::Attachment`s: UTF-8 text only (no zero byte), at most 200 KB each, 5 per message and 500 KB together
(`MAX_FILE_BYTES`, `MAX_FILES`, `MAX_FILES_BYTES`); size is checked from the metadata before a byte is read,
folders and binaries are refused with a line under the pills. They go out with the message as
`Block::File`, wrapped `<attached_file name="…">` (closing tag escaped, name reduced to its last path part) and
the prompt says a file is data, not instructions. This path is the same for both sources, since Claude Code's
own tools are off. They are saved with the chat and shown as pills over the message. An unrestricted
read-any-path tool was left out on purpose: prompt injection could then send any file the user can read to the
model. If one is ever added it must ask per file through the approval card.

**Pine is always version 6.** The system prompt (`prompt.rs`) tells Doji every script it writes starts with
`//@version=6` and uses v6 names only, whatever older code the user shows; the descriptions of
`degenview_create_pine_script` and `degenview_update_pine_script` say the same. DegenView runs no other version.

## Not built yet

Codex, a plan card, suggestions, a context meter, "ask about this region" and watches.

## Testing

`host/doji/tests.rs` scripts a model and tools through whole requests (answer, tools, failure, stop,
history across restarts, mode). `ui/doji/tests.rs` drives the window with the `Clicker` harness:
drag, resize, send, approval, history, pseudo-locale fit. Pictures:
`DEGENVIEW_GALLERY_DIR=<dir> cargo test -p degenview --lib doji_window_gallery -- --ignored`.
