#!/usr/bin/env zsh
# Compatibility entry point for the old watcher.
set -eu
exec make -C "${0:A:h:h}" run-isolated
