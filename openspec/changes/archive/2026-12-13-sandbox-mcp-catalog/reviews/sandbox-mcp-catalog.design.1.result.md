Verdict: not yet

## Blocking

B1. Error paths without a scenario (`specs/agent-spec/spec.md`; decisions 2 and 4). No scenario covers `tool.name` or `tool.invalid`. "A bad server" leaves out a bad secret name and a bad tool name, which the Tests list. `tool.invalid` is the run's rule, so it goes in an `agent-run` delta ("before its door starts"), as `egress.invalid` does. Also say whether it refuses the reserved names: "each name" reads both ways. This is the same gap as `sandbox-server-tools` B3.

## Notes

1. Simpler: make `marks` required. The safety is the same, and the host sees the error at load. With the default, authors get a `trifecta` refusal they cannot fix.
2. Reserving `cicada` and `door` assumes each server becomes a Claude Code server. But ADR 0097 part 6 and `sandbox-mcp-run` register one server, `door`. The name rule allows `.` and up to 228 characters, which the API's tool names do not. Add the door's naming of `<server>/<tool>` to `sandbox-door-mcp`'s To decide.
3. "`sandbox-door-command` lifts both": its proposal names only `egress.harness`. Add a line there.
4. Say that `url` is checked but not trimmed (GitHub's ends in `/mcp/`). The `https` rule means `sandbox-mcp-run`'s fake server needs TLS the door trusts; note this in its proposal.
5. State the order: `tool.name`, then `tool.harness`. In the requirement, "SHALL give the run the servers" reads as the agent getting them. Write "the resolved run SHALL hold".

## Questions for the owner

Q1. A release before `sandbox-mcp-run` accepts tools and gives none. Hold the release, or accept it with a CHANGELOG line? My pick: accept, as was done with profiles before `sandbox-egress-run`.

## Not checked

The MCP name rule and the API's cap are from memory. Claude Code's handling of MCP names is unchecked. No build was run. `sandbox-real-run` and `agent-inputs` were not read.
