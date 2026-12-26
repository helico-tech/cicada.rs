// The wire types of a node's HTTP API, those of `docs/openapi.json`. The document has the routes of flow runs and of
// container jobs too, which a node serves only when its app adds them with `App::routes`.
import type { operations } from "./wire.gen.ts";

export type * from "./wire.gen.ts";

// The parameters of the routes. The document has them in each operation and names no type for them.
type Parameters = { [Id in keyof operations]: operations[Id]["parameters"] };
type Query<Id extends keyof operations> = NonNullable<Parameters[Id]["query"]>;

export type ActorPath = Parameters["getActor"]["path"];
export type MessagePath = Parameters["getMessage"]["path"];
export type NodePath = Parameters["getNode"]["path"];
export type ProjectionPath = Parameters["listProjectionRows"]["path"];
export type TypePath = Parameters["getType"]["path"];
export type ActorListQuery = Query<"listActors">;
export type ChangesQuery = Query<"streamActorChanges">;
export type ListQuery = Query<"listMessages">;
export type OutcomesQuery = Query<"listOutcomes">;
export type PageQuery = Query<"listMailbox">;
export type ProjectionRowsQuery = Query<"listProjectionRows">;
export type FlowRunsQuery = Query<"listFlowRuns">;
export type ContainersQuery = Query<"listContainers">;
export type FlowStatsQuery = Query<"getFlowStats">;
export type StatsQuery = Query<"getStats">;
export type TurnsQuery = Query<"listTurns">;
export type WatchesQuery = Query<"listWatches">;
export type WatchQuery = Query<"removeWatch">;
