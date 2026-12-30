# Contributing to RaKit

For security issues, use [private reporting](SECURITY.md). For a bug, describe the smallest reproducible workflow, platform and RaKit revision. For a feature, explain the workflow it improves. Keep unrelated changes in separate pull requests.

## Set up a checkout

Follow [Build and install](README.md#build-and-install) for the pinned Rust toolchain and platform dependencies. Run `make doctor` and `make deps`. Stop an existing watcher or app before launching `make run-isolated`. It rebuilds automatically. Press Ctrl+C to stop it. The isolated profile lives under `target/dev-profile`. On macOS the watcher may copy missing settings and shortcuts from the normal profile.

## Make a change

- Use the [architecture map](docs/architecture.md) to find the owning crate. Only rakit-app uses GPUI. Reuse [shared controls](docs/design.md) for visible changes.
- Check [decisions](docs/decisions.md) and [feature status](docs/features.md) before changing behavior. Keep disk formats readable and test migrations on temporary profiles.
- Keep blocking work off the UI thread. Give each process and task a cancellation path. Use disposable test fixtures and keep credentials, command output and agent prompts out of reports.
- Keep existing copyright notices and identify the source and license of reused material in [Code provenance](docs/reuse.md). Contributions to RaKit use [AGPL-3.0-only](LICENSE).

## Verify and submit

Run a focused test first. For example, from the repository root on macOS or Linux, use a disposable shell and data directory.

```sh
(
  set -eu
  profile=$(mktemp -d)
  trap 'rm -rf -- "$profile"' EXIT
  RAKIT_DATA_DIR="$profile" ZDOTDIR="$profile" scripts/cargo-agent test --locked -p rakit-core history::
)
```

Run `make check` and `make test` before submitting. The test target creates a temporary profile. Linux also tests installation and cleanup. See [AGENTS.md](AGENTS.md) for the shared-machine Cargo queue. Never run integration tests against a personal database or production host.

Describe what changed, how you verified it and which platforms or integrations remain untested. Update the relevant guides and command help. Mark a workflow verified in [Features](docs/features.md) only after testing its normal entry point.
