Verdict: not yet

## Blocking

1. **Taking the value by move breaks the deep-value scenario and the fallback** (design decisions 3 and 5; spec "A very deep value").
   - **Overflow.** serde_json 1.0.154 has no `impl Drop` for `Value`, so dropping one walks it recursively. That is why the existing `check_json` test leaks its value. When `storable_value` refuses a value of 100,000 levels that it owns, it drops it inside the call, and the 256 KiB thread overflows. The test cannot leak a value it has handed over. Decision 3 and the spec scenario cannot both hold.
   - **No fallback.** Decision 5 tells the caller to keep `value.to_string()` on `TooDeep`, but the value was moved into the call and is gone.
   - **Fix.** Take `&Value` and build a new cleaned `Value`: `storable_value(value: &Value, max_depth) -> Result<Value, NotStorable>`. A refusal then leaves the caller's value whole, so no half-cleaned value is ever seen and the fallback works. The deep test keeps and leaks its own value, as `check_json`'s test does. The cost is one copy of the strings. Update decision 3 ("Not taken: by move: a refusal drops the value inside the call, and the caller loses it for its fallback") and the scenario.

## Notes

1. `proposal.md` still says "`cicada::message`", "depth checked (or cut)", and "if it moves" for `text.rs`. The design settles all three, so align the What Changes line with it.
2. Spec "A value at its room": say how the 63-level value is built (for example, the innermost level is `[]`, as in the existing limit test), so "63 deep" has one reading.
3. Decision 6: say which key's position the clash reports when both keys are present. The error carries only the cleaned key, which is fine; this is just to make it testable.
4. Key order depends on serde_json's `preserve_order`, which the workspace turns on for every crate. The test for kept key order covers it.

## Questions for the owner

None.

## Not checked

- Whether `NotStorable` should also be exported from the crate root.
- The flow's own `check_depth`. Decision 9 leaves it alone.
- The task count. No `tasks.md` exists yet. From the design I estimate 4 to 5 tasks.
