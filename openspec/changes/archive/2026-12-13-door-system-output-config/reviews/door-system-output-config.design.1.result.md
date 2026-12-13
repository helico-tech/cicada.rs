Verdict: not yet

## Blocking

1. **Decision 2 lets the builder widen the door without a reviewed rule.** design.md decision 2, "One of the same kind ... is fixed in this change": each allowance is a security rule, here passed with no decision or scenario; a block-key refusal, as fatal, goes elsewhere. Fix: make the replay the first task. On any refusal besides decision 1's, the builder stops and reports. The loop adds the rule to decision 1 and the spec (short round 2); the build goes on.
2. **The spec contradicts the rule.** The unchanged "A message with another key" still refuses any key other than `role` and `content`. Decision 3 says "A request as Claude Code sends it" gains `output_config`, but the delta leaves it unchanged. Fix: "other than `role`, `content` and a `system` message's `output_config`". Update the second or drop that sentence.

## Notes

1. The rule is right and safe. Effort changes how many tokens a turn uses, not the price per token, and the door counts usage and caps each request at `max_tokens`. Say so in decision 1. An unchecked level fits `run-effort`.
2. Say that the 403 names `output_config` (the design says "the key", the spec "the message key"). Also say whether `{}` passes. My pick: pass, and test it.
3. "Is found now" says too much. The first recording had a fake upstream, so blocks only real answers carry are missing; `sandbox-real-run` checks those. Recording gone: build without it.
4. The top-level `output_config` is unchecked (`FIELDS`), against decision 1's own reason. Add a line to a later door proposal.
5. Handoff: `docs/guide/agents.md` (~line 757) does list message keys. Name that line instead of "if".

## Questions for the owner

None.

## Not checked

The raw recording (counts taken as given). I ran no tests.
