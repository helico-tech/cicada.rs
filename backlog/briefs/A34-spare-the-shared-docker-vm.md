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

- [x] Both agent files say it, in at most six lines each.
- [x] A test in `scripts/` for the check of point 2, with a faked answer: enough, too little.
- [x] The brief has the numbers of points 3 and 4.

## Check

```sh
python3 -m unittest discover -s scripts -p 'test_*.py'
```

## Out of scope

A larger VM: that is the owner's to decide, as it restarts the containers of the other projects.

## Measured

### The peak of the image build (point 3)

The build of the Dockerfile in a container of `rust:1.94-slim-bookworm` with `--memory 3g`, no swap, and a sampler
every 0.3 s that would have stopped it with less than 900 MB left in the VM. The crates were downloaded before. "Cold"
is an empty target folder, 319 crates; "warm" is every source file of the workspace changed, 8 crates. The peak is the
working set (what the kernel cannot drop: the container's memory without inactive file pages). No process was killed.

| Jobs | Cold, peak | Cold, time | Warm, peak | Warm, time |
| --- | --- | --- | --- | --- |
| 4 (cargo's default here) | 2,170 MB, 2,170 MB | 314 s, 178 s | 2,390 MB, 2,200 MB | 128 s, 72 s |
| 2 (`--jobs 2`) | 1,639 MB, 1,543 MB | 279 s, 333 s | 1,638 MB, 1,586 MB | 154 s, 149 s |

Two rounds, in a VM that other projects used meanwhile, so the times are rough: the first cold build with 4 jobs ran at
a load of 14. Next to the quietest build with 4 jobs, two jobs cost up to about two and a half minutes cold and a
little over one minute warm. The peak was over 2 GB also when warm, so the Dockerfile has `--jobs 2`. The image built
with it, with the warm cache of the gate, in 144 s.

The gate asks for 3,000 MB: 1.6 GB for the build and the rest for the growth of the other containers. The memory of the
E2E stack itself is not measured.

### The slow build of 2026-12-24 (point 4)

**The cache was not cold.** `docker buildx history logs` of that build (`gate/sample-service`, 21:03:06 to 21:16:46)
shows 8 crates compiled, all of this workspace, as in the builds of 75 s before it. A cold one compiles 319. The cache
record of the target folder is also still the one created at 13:10 that day.

It was slow because the VM was overloaded. A cold release build of another project's image ran from 20:38:26 until it
was cancelled at 21:16:13, next to A24's million rows. Our last crate, which takes 28 s in a quiet build, took 578 s:
it ended 33 s after the other build stopped. So two Rust release builds and the load shared 4 CPUs and 8 GB. The memory
check looks once, before the suite, and does not see a build that starts later.

Docker's garbage collection can still make the cache cold (`docker buildx inspect`). Its first rule throws out cache
folders that nobody used for 48 hours, while they, the build contexts and the Git checkouts together are over 1.29 GB;
ours are 3.8 GB. The other rules start over 73.6 GB of cache or with less than 18.6 GB of disk free; 40 GB are free.
What keeps the folder is a build within every 48 hours. To keep it longer, the Docker daemon needs a `builder.gc`
policy of its own, in the `docker:` section of Colima's profile. That restarts the VM, so it is the owner's to decide.
A cold build costs about five minutes, so it is not worth a restart by itself.
