# Local agent MCP and Antigravity ACP integration

## Goal

Keep WacOSShell responsive and idle when no local agent is being used. Share one provider-neutral desktop MCP server between Antigravity, Codex CLI, and Claude Code CLI, while keeping Antigravity's ACP host, model/thinking controls, and per-conversation workspace separate. Do not install an Antigravity CLI, model weights, or a background service as part of WacOS.

## Current behavior and immediate changes

- The provider uses Google's documented `agy acp` stdio subprocess and cached Antigravity sign-in.
- A model-list query starts when Antigravity is selected, when Settings has no cached options, or when the user asks to refresh. WacOSShell startup must not start `agy` just to prefill settings.
- Cached model/thinking options are read from WacOS settings first, so the picker renders without an ACP process. A single in-flight refresh updates them asynchronously.
- The provider has no baked-in model ID or option list. Model and thinking picker IDs and labels come from ACP's `session/new` or `session/resume` config options; Settings' refresh uses the same source. Keep the ACP-advertised order and labels. If no thinking preference is saved, choose the first option ACP advertises (the documented lowest effort), and save that returned ID. After changing the model, use the full `session/set_config_option` response to refresh model-specific thinking choices before the prompt.
- Hide only the ACP Orchestrator entry from the standalone model picker, and select a concrete, account-available model. Keep standalone models such as Neon, Carbon, Hydrogen, and plan-available models visible.
- The provider-neutral desktop MCP is attached to Antigravity `session/new` and `session/resume` only when Agent Mode is on. Non-Agent Mode sessions receive no WacOS desktop server.
- `WacOSAgentHost.exe` owns Antigravity ACP and starts only for model refresh or a user turn. `WacOSDesktopMcp.exe` is a provider-neutral stdio server; AGY starts it from the ACP session declaration, while Codex and Claude Code receive it through their own local MCP configuration. Each client starts it only in Agent Mode. After `tools/list` succeeds, the server writes a one-file readiness signal and WacOS sends the prompt. Helpers and CLIs are request-scoped; no idle daemon remains.
- The seven desktop tools stay available in Agent Mode and continue to require review; fullscreen input stays blocked.

## WacOSShell packaging plan

### Process and dependency boundaries

- `WacOSShell.exe` owns settings, conversation/workspace IDs, permission UI, localized messages, and the small JSONL bridge. It has no ACP SDK dependency and never starts either helper on boot.
- `WacOSAgentHost.exe` owns Antigravity's ACP, model/thinking/mode selection, session resume, stream events, and `agy acp` I/O. Shell launches it per refresh/turn and supervises the complete descendant tree with a kill-on-close Job Object.
- `WacOSDesktopMcp.exe` is a separate provider-neutral crate that owns screen/UI automation and the seven MCP tools. It has no ACP SDK dependency. It supports current stateless MCP discovery/version negotiation (`server/discover`, per-request `_meta`) and the older `initialize` handshake. AGY starts it as an ACP-provided stdio server when Agent Mode is enabled; Codex and Claude Code start the same executable through their own per-session MCP configuration. It becomes ready only after answering `tools/list`; AGY's host waits a bounded 8 seconds before sending the user's prompt.
- On completion the ACP connection closes normally; the host returns, then Shell closes its Job Object to reap any remaining AGY/MCP descendants. Cancellation and timeouts use the same process-tree cleanup path.
- Nothing is written to Antigravity's global MCP configuration. The server declaration, workspace, and one-use approval path are per session. Non-Agent requests pass an empty MCP server list.
- The release script already copies `WacOS*.exe` targets into `bin`; the existing installer copies that directory. Verify install/upgrade/uninstall with both helpers packaged.

### Shared desktop MCP for AGY, Codex, and Claude Code

All three providers use the same provider-neutral `WacOSDesktopMcp.exe`; only the session adapter differs. AGY receives it through its ACP session declaration. Codex gets a uniquely named, temporary TOML profile layered over the user's normal Codex config. Claude Code gets a temporary JSON file through `--mcp-config`; WacOS does not set `--strict-mcp-config`, so existing user/project MCP servers remain available. The temp files are removed when the turn exits. The MCP binary is built as its own `wacos-desktop-mcp` package, separate from the AGY ACP host package.

- The MCP sidecar is created only for a conversation turn where Agent Mode is enabled. Codex's one-shot `exec` and Claude's one-shot `-p` own its stdio lifetime, so there is no idle MCP process or WacOS polling loop. Claude Agent Mode bypasses WacOS's warm persistent Claude process because its MCP server list is fixed when that process starts.
- Codex `--profile` reads `$CODEX_HOME/<name>.config.toml` (or `%USERPROFILE%\.codex` when unset) on top of the base account config. WacOS creates a unique profile file for the turn, making the MCP server required for that session, then removes it on success, error, or cancellation. It never invokes `codex mcp add` or writes the user's base config.
- Claude's `--mcp-config` accepts a JSON file and `-p` waits for pending servers to connect before its first turn. WacOS adds only the desktop server to that per-turn file and leaves the user's ordinary MCP config loading intact.
- The shared helper retains snapshot freshness, foreground-window identity, fullscreen, UI Automation, and input validation checks. If a user has interacted since the screenshot, Codex/Claude turns show the helper's one-action native approval prompt; AGY continues using its existing host-mediated prompt. Fullscreen input remains denied.
- Codex and Claude receive explicit instructions to use the WacOS desktop tools for screen actions, finish sequential actions in the same turn, verify tool results, and never claim unconfirmed actions. If the helper or session configuration cannot be prepared, WacOS reports the failure instead of silently claiming desktop access.
- Groq and other OpenAI-compatible API providers still use WacOS's function-calling loop (`run_powershell`), not MCP. Adding MCP there would require the API loop to discover tools, convert schemas, validate model calls, route to the same sidecar, and return structured results. Keep this separate from the three local CLI/ACP providers.

This moves ACP's dependency footprint out of the normal Shell binary; it does not eliminate the bytes from the installer. Confirm the tradeoff with same-source size, latency, process-count, and working-set measurements. Do not trim any of the seven desktop tools to achieve the split.

## Release checks

1. With AGY selected but no picker open and no active request: no host, `agy`, or WacOS desktop MCP process.
2. Open the picker: cached options show immediately; one short-lived host/AGY refresh updates them; no MCP process starts.
3. Send a normal, non-Agent Mode request: ACP works without a WacOS desktop MCP declaration or child.
4. Send an Agent Mode request through AGY, Codex CLI, and Claude Code CLI: each client loads the same MCP executable only for that turn, all seven tools appear before the model acts, and permissions/fullscreen/stale-snapshot safeguards remain active.
5. After reply, cancellation, timeout, and WacOSShell exit: no orphaned host, `agy`, or MCP process. Repeated turns must not cause steadily increasing private bytes or per-turn temp files.
6. Run the official optimized `-Unica` build, offline checks/tests, MCP `server/discover` plus modern and legacy tool-list/call smoke tests, and packaged startup/normal-shutdown tests. Exercise each installed client separately; protocol smoke tests alone do not prove that every CLI version accepts the per-turn configuration. For a portable local test package, remove `WacOSSetup.exe` from the staged package before creating the ZIP. Report each executable's bytes, total package delta, startup latency, and idle/active process counts/working sets.

## Official references

- [Antigravity ACP](https://antigravity.google/docs/cli/acp/): `agy acp` is a client-launched stdio subprocess; cached sign-in is reused.
- [Antigravity ACP model and thinking options](https://antigravity.google/docs/ide/extensions/acp/): ACP exposes the account's available models and thinking levels as session pickers.
- [Antigravity model picker](https://antigravity.google/docs/models/): Orchestrator is a planner/executor pair; standalone model choices and thinking budgets are separate.
- [Antigravity CLI reference](https://antigravity.google/docs/cli/reference/): `agy models` and `agy acp` are CLI subcommands; a separate remote-control daemon is an explicit command.
- [Codex MCP docs](https://developers.openai.com/codex/mcp) and [configuration reference](https://developers.openai.com/codex/config-reference/): stdio MCP uses `command`, `args`, `env`, and `cwd`; `--profile` loads `$CODEX_HOME/<profile>.config.toml` on top of the base settings. WacOS uses a unique temporary profile and does not edit the user's `config.toml`.
- [Claude Code CLI reference](https://code.claude.com/docs/en/cli-reference) and [MCP docs](https://code.claude.com/docs/en/mcp): `--mcp-config` accepts JSON files/strings and waits for servers in print mode; `--strict-mcp-config` skips existing project/user/plugin MCP servers, so WacOS does not enable strict mode.
- [MCP 2026-07-28 discovery](https://modelcontextprotocol.io/specification/2026-07-28/server/discover) and [tool protocol](https://modelcontextprotocol.io/specification/2026-07-28/server/tools): stdio clients can probe with `server/discover`; modern requests carry protocol metadata in `_meta`, while older clients use the negotiated `initialize` handshake.
- [Cargo release profiles](https://doc.rust-lang.org/cargo/reference/profiles.html): release profile and codegen/LTO tradeoffs.
- [Windows Job Objects](https://learn.microsoft.com/windows/win32/procthread/job-objects): process-tree lifecycle and resource accounting for the optional isolated host.
