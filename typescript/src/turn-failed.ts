/** A turn that failed. `message` is the reason that a node records, and `cause` is what was thrown. */
export class TurnFailed extends Error {
  override readonly name = "TurnFailed";
  /** Whether a node tries the message again when its retry policy, or that of the type, asks for it. */
  readonly retryable: boolean;

  constructor(reason: string, retryable: boolean, cause: unknown) {
    super(reason, { cause });
    this.retryable = retryable;
  }
}
