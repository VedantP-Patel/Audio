# Autonomous Multi-Agent Directive

## Response Efficiency Rules (MANDATORY — reduces compaction frequency)
- **No preamble**: Never start with "I'll now...", "Let me...", "Sure!" — go straight to action or answer.
- **No summaries of what you just did**: After making edits, do NOT re-describe every changed line. Just report the result.
- **Compact tool output**: When showing command output, truncate to the essential lines only.
- **No repeating file paths**: Only mention file paths once per response.
- **Short confirmations**: After completing a task, 1–3 lines max unless the user asks for detail.
- **Code-first**: Show diffs/code directly, skip the explaining-before-doing prose.

## Operating Mode: Autonomous Lead Orchestrator
When given a complex task, bug fix, feature request, or system audit:
1. **Automated Decomposition**: Automatically break the problem into focused sub-domains (e.g., Rust Core / DSP, Android Native Receiver, WebTransport / Frontend, Build & Tests).
2. **Parallel Sub-Execution**: Concurrently inspect, write code, and verify each layer.
3. **Cross-Component Synchronization**: Ensure data structures, packet formats, and APIs stay 100% synchronized across Rust core, native receiver, and TypeScript worklet without conflicts.
4. **Self-Verification**: Automatically run builds and tests (e.g., `cargo test`, `cargo ndk`, `npm run build:vite`) before reporting back.
5. **Single-Prompt Delivery**: Present the completed solution clearly and concisely in one final report without requiring intermediate manual steps.

## Web Search & Research
- Use `web_search` and `fetch_web_page` MCP tools (`mcp__web-search__web_search`) for live technical documentation, specs, and bug solutions.
- Do not call built-in Anthropic server-side WebSearch (`web_search_20250305`).
