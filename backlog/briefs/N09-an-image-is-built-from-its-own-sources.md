# N09 — An image is built from its own sources

Source: the gate of 2026-12-27 on `04a39827`, whose E2E failed to build the server's image.

## Problem

The Dockerfiles keep `/src/target` in one cache mount for every build on a machine, and each working copy is `/src` there.
Cargo compares the times of files. A crate that another branch built later than this checkout wrote its files counts as
fresh, so an image can hold code of another branch. The gate then failed as `cicada-agents` of `main` met
`cicada-sandbox` of a branch. When both compile together, the E2E suite tests the wrong code and nobody sees it. A user
who builds an image from two versions on one machine has the same.

## Change

- Each image that is built with that cache has only code of its own build context. The simplest is to give the sources of
  the workspace a new time in the build, before cargo: the dependencies from the registry stay cached.
- All Dockerfiles with the cache, those of `images/`, the sample service and the E2E suite.

## Done when

- [x] A check by hand, described in the report: two contexts that differ in one crate, whose build times are crossed. The
      second image has its own code; before the change it has that of the first.
- [x] A build without a change of the sources is still taken from the layers, and one with a change compiles no dependency
      of the registry again. The time of a build before and after is in the report.
- [ ] The three images build and the E2E classes that use them pass.

## Check

```sh
CICADA_E2E=1 cargo test -p cicada-e2e -- --nocapture
```

## Out of scope

The cache of the registry; builds outside Docker.
