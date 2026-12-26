/**
 * Typed references of the actors that come with Cicada: `Permits("builds")` is the permit pool with that key, and
 * `Permits.State` and `Permits.Messages` are its types. Each has the name of its reference in Rust.
 */
export {
  cicadaBatcher as Batcher,
  cicadaContainer as Container,
  cicadaDeadLetters as DeadLetters,
  cicadaDebouncer as Debouncer,
  cicadaEvent as Event,
  cicadaHeartbeatWatch as HeartbeatWatch,
  cicadaJobGraph as JobGraph,
  cicadaNodeDown as NodeDownMonitor,
  cicadaPermits as Permits,
  cicadaPlacement as Placement,
  cicadaRateLimiter as RateLimiter,
  cicadaScheduler as Scheduler,
  cicadaSupervisor as Supervisor,
  cicadaToolInbox as ToolInbox,
  cicadaTopic as Topic,
} from "./actors.gen.ts";
