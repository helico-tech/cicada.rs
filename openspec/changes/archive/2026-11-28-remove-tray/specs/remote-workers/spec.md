## REMOVED Requirements

### Requirement: A worker over HTTP hands its host Stop Now

**Reason**: Made for the tray's Stop Now; the owner removed the tray (2026-11-28) before 0.26.0.

**Migration**: None for published versions: `StopNow` never shipped; drop `on_worker_ready` (0.25.0).

### Requirement: A stop's grace period can end early

**Reason**: Made for the tray's Stop Now; the owner removed the tray (2026-11-28) before 0.26.0.

**Migration**: None for published versions: `Worker::end_grace` never shipped.
