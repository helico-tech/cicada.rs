# A34 — The work loop spares the shared Docker VM

Source: the work loop, 2026-12-24.

## Problem

Docker on the owner's machine is one Colima VM with 4 CPUs and 8 GB, shared with other projects. On 2026-12-24 the
builder of A24 loaded a million rows into the test PostgreSQL while a gate built the sample's image with a cold cache
(821 s instead of 76 s). The VM ran out of memory. The kernel killed the checkpointer of our PostgreSQL at 21:10, and
between 21:12 and 21:16 the FusionAuth of one project several times and the Redpanda of another one, which did not come
back by itself.

## Change

1. `.claude/agents/builder.md` and `reviewer.md`: how to spare the VM. The shared PostgreSQL gets tests, not loads: at most
   some ten thousand rows. A measurement with more runs in a container of its own with a memory limit, only when
   `docker stats` and the VM's free memory leave room, never beside a gate's Docker tests, and is removed after.
   Containers of other projects are never touched.
2. The gate checks before its Docker tests that the VM has enough memory available, and waits or stops with a message
   that says so, instead of pushing other containers out. How it reads that without `colima ssh` is the builder's choice,
   for example a small container that prints `/proc/meminfo`.
3. The image build of the sample (`sample-service/Dockerfile`, `cargo build --release` in the VM): measure its peak
   memory with a cold cache, with a memory limit in place so that the measurement does no harm, and bound the number of
   jobs when the peak is over 2 GB. Say what the bound costs in time, cold and warm.
4. Find out why the build cache was cold that time. The disk of the build cache is 21 GB: if Docker's garbage collection
   threw the target folder out, say what keeps it.

## Done when

- [ ] Both agent files say it, in at most six lines each.
- [ ] A test in `scripts/` for the check of point 2, with a faked answer: enough, too little.
- [ ] The brief has the numbers of points 3 and 4.

## Check

```sh
python3 -m unittest discover -s scripts -p 'test_*.py'
```

## Out of scope

A larger VM: that is the owner's to decide, as it restarts the containers of the other projects.
