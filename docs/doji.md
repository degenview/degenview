# Doji, the built-in assistant

Doji is an AI assistant in a window that floats over the app. It answers about any chart the user
has open (in any tab or workspace), draws, writes and applies Pine scripts and sets alerts. It is not
Pine Studio's assistant (`pine_studio/ai/`, one script, its own loop): Doji is app-wide and works
through the MCP tools.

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
smaller than `placement::MIN`. Drawn by the focused window only (like `McpQuestions::show`), over
every tab kind; the chat follows the user from tab to tab.

Open with the toolbar's button (`ToolbarAction::ToggleDoji`, lit while open), View ▸ Doji (⌘J,
`NativeCommand::ToggleDoji`) or Ctrl+J (`shortcut::TOGGLE_DOJI`, other platforms). The composer takes
the keyboard when the window opens; Enter sends, Shift+Enter adds a line, nothing leaks to the chart
shortcuts while it has focus.

## Ask and Act

The switch under the chat is `Mode::{Ask, Act}`, saved as `doji.prefs`. The mode is enforced where
the tools run (`McpShared`'s in-app session), not by hiding buttons: in Ask the session's grants are
cut to the read-only set. Every high-impact call asks the user. While the window is open the
question is a card in the chat (`PendingView::in_app`); with it closed the modal of
`ui/mcp/confirmation` asks instead. Deny comes first and Return alone answers nothing.

## What is stored

All local, never synced (`sync::record::policy`): `doji.prefs` (mode, whether the user has read what
a question sends), `doji.window`, `doji.history` (30 chats, 200 KB each, trimmed by `history`).
A chat that was stopped or crashed mid-call is repaired (`Conversation::repaired`) before the next
message, so no tool call is left without its answer.

## Not built yet

Claude Code (the user's own installed `claude`) as a second backend, Codex, a plan card, suggestions,
a context meter, "ask about this region" and watches. The first is next: `crates/doji/src/claude`
already parses its stream.

## Testing

`host/doji/tests.rs` scripts a model and tools through whole requests (answer, tools, failure, stop,
history across restarts, mode). `ui/doji/tests.rs` drives the window with the `Clicker` harness:
drag, resize, send, approval, history, pseudo-locale fit. Pictures:
`DEGENVIEW_GALLERY_DIR=<dir> cargo test -p degenview --lib doji_window_gallery -- --ignored`.
