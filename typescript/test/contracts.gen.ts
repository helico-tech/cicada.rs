/* eslint-disable */
// Written by `cicada-ts gen` from the contracts of actor types. Do not edit it: run the command again.
import type { ActorRef } from "@helico-tech/cicada";

/** The actor of the type `counter` with this key. */
export function counter(key: string): ActorRef<counter.State, counter.Messages> {
  return { type: "counter", key };
}

export namespace counter {
  /** A counter. */
  export type State = {
    mode?: Mode;
    /** The sum so far. */
    total: number;
  };

  /** The payload of each message. */
  export type Messages = {
    /** Adds to the total. */
    Add: {
      /** How much. */
      amount: number;
      note?: string | null;
    };
    /** Back to zero. */
    Reset: { [key: string]: never };
  };

  /** Whether it counts. */
  export type Mode =
    /** It counts. */
    | "open"
    | "closed";
}

/** The actor of the type `delete` with this key. */
export function delete_(key: string): ActorRef<delete_.State, delete_.Messages> {
  return { type: "delete", key };
}

export namespace delete_ {
  /** Names and forms that need care: *\/ alert(1) */
  export type State = {
    "a-b"?: Pair_of_a_b;
    as?: as_;
    big?: 9223372036854775807n;
    parent?: State | null;
    string?: string_;
    tree: Tree;
    undescribed: unknown;
    [key: string]: unknown;
  };

  /** The payload of each message. */
  export type Messages = {
    Any: unknown;
    /**
     * Tagged, with the fields of another type.
     *
     * On two lines.
     */
    Shape:
      | {
          kind: "circle";
          r: number;
        }
      | Box & {
          kind: "box";
        }
      | Empty & {
          kind: "none";
        };
    "it's": {
      again?: Messages["it's"];
      tree: Tree2;
    };
  };

  export type Box = {
    side: unknown /* not */;
  };

  export type Empty = { [key: string]: unknown };

  export type Pair_of_a_b = [string, number | null];

  export type Same = intrinsic_;

  export type State2 = boolean;

  export type Tree = Tree[];

  export type Tree2 = string;

  export type as_ = {
    [key: string]:
      /** By name. */
      | "name"
      | "id";
  };

  export type intrinsic_ = {
    a?: string;
  };

  export type string_ = number | bigint;
}
