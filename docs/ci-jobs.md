# Which CI jobs run, and when

`.github/workflows/validate.yml` runs on pull requests, merges, every night, and by hand. The jobs
that need a Mac are slow and GitHub is often short of Macs, so a pull request runs only the jobs
its changes can affect, and a merge doesn't repeat them.

| What changed in the pull request | Rust on Linux | CLI and dormant crates | Apple app | Rust on the Mac |
| --- | --- | --- | --- | --- |
| Documentation, specs, or the dormant watch app | No | No | No | No |
| The app (`apple/`) | No | No | Yes | No |
| The sample recipes (`apple/SampleData/`, read by the projection golden test) | No | No | Yes | Yes |
| How the app's framework is built (`apple/build-xcframework.sh`, `apple/scripts/`) | Yes | No | Yes | Yes |
| The CLI or the dormant crates (`crates/fond`, `fond-web`, `fond-voice`) | Yes | Yes | No | No |
| Anything else: active crates, `data/`, `Cargo.lock`, workflows, new folders | Yes | Yes | Yes | Yes |

| Other runs | Rust on Linux | CLI and dormant crates | Apple app | Rust on the Mac |
| --- | --- | --- | --- | --- |
| Merge to `main` | Yes | Yes | No | No |
| Every night, if `main` changed | Yes | Yes | Yes | Yes |
| By hand | Yes | Yes | Yes | Yes |

Markdown is always linted, and the brand files always checked against `brand/SHA256SUMS`. "Rust
on the Mac" is a step of the Apple job: clippy and tests of the active crates with SQLCipher, as
the app ships them. The Linux job tests them with plain SQLite.

[`.github/scripts/plan-ci.sh`](../.github/scripts/plan-ci.sh) makes this choice. A path it doesn't
know runs everything. `CI`, the required check, passes only if each job succeeded or was skipped
by that choice.

## Run everything on a branch

```sh
gh workflow run validate.yml --ref <branch>
```

## Before a release

A full run must have passed on the exact commit being released. Start it by hand on that commit's
branch or tag, or find the run that already covered it:

```sh
gh run list --workflow validate.yml --commit <sha> --status success
```

It has to be a `schedule` or `workflow_dispatch` run. A `push` run leaves out the Apple app.

## When the nightly run fails

It opens an issue named *Nightly CI failed on main*, adds a comment for each night that still
fails, and closes the issue when a run passes.

When GitHub has no Mac free, a job is cancelled after about 15 minutes. `ci-retry.yml` reruns such
jobs, up to twice, on pull requests as well; it never reruns a real failure.

## What makes the Apple job faster

- **`Fond.xcframework` is reused** when its sources, build script, Rust, and Xcode haven't changed.
  Building it takes 6 to 8 minutes. The nightly run stores one for `main`; a pull request also
  keeps its own.
- **The simulator boots while Rust builds.** It used to take over 6 minutes inside the test step.
- **Only runs on `main` save the Rust build caches**, and pull requests read them. GitHub keeps
  10 GB per repository, which the copies saved by each pull request used to fill.

## Why merging doesn't run the Apple job again

The branch rules require a pull request to be up to date with `main` before it merges, so a merge
leaves `main` with exactly the files that were tested. If that rule is ever dropped (*Require
branches to be up to date*, in `kafkade/github-infra`), turn the job back on for pushes in
`plan-ci.sh`.
