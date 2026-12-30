SHELL := /bin/sh
.DEFAULT_GOAL := help

ifeq ($(shell uname -s),Linux)
INSTALL_DIR ?= $(HOME)/.local
export INSTALL_DIR

.PHONY: help deps run run-isolated build install bundle-linux check test clean doctor
help:
	@printf '%s\n' \
	  'RaKit — Linux' \
	  '  make deps          Fetch the crates pinned in Cargo.lock' \
	  '  make run           Run with automatic rebuilds using the normal profile' \
	  '  make run-isolated  Run with the profile in target/dev-profile' \
	  '  scripts/dev-agent {claude|codex}  Test external tracking in the isolated profile' \
	  '  make build         Build the release binary at target/agent/release/rakit-app' \
	  '  make install       Install the app and desktop entry under ~/.local' \
	  '  make bundle-linux  Create a .deb package in target/agent/release/bundle' \
	  '  make check         Check formatting and run Clippy' \
	  '  make test          Test installation and cleanup, then run Rust tests with an isolated profile' \
	  '  make clean         Remove build outputs and keep the development profile' \
	  '  make doctor        Check the local toolchain and dependencies' \
	  '' 'Custom install location: make install INSTALL_DIR="/absolute/path"'

deps:
	scripts/cargo-agent fetch --locked

run-isolated: export RAKIT_DATA_DIR := $(CURDIR)/target/dev-profile
run run-isolated:
	@scripts/dev-watch-linux

build:
	scripts/cargo-agent build --locked --release -p rakit-app

install bundle-linux: build
	@scripts/install-linux $@

check:
	scripts/cargo-agent fmt --all -- --check
	scripts/cargo-agent clippy --workspace --all-targets --locked -- -D warnings

test:
	@scripts/test-linux
	# Ubuntu compinit can prompt for directory permissions before the first test prompt.
	@set -eu; profile=$$(mktemp -d); trap 'rm -rf -- "$$profile"' EXIT; \
	skip_global_compinit=1 RAKIT_DATA_DIR="$$profile" ZDOTDIR="$$profile" scripts/cargo-agent test --workspace --locked

clean:
	@scripts/clean

doctor:
	@scripts/doctor-linux
else
INSTALL_DIR ?= /Applications
BUNDLE_DIR := $(CURDIR)/target/release/bundle
APP_BUNDLE := $(BUNDLE_DIR)/RaKit.app
DMG := $(BUNDLE_DIR)/RaKit.dmg
export INSTALL_DIR APP_BUNDLE DMG

.PHONY: help deps run run-isolated build install bundle-macos check test clean doctor macos

help:
	@printf '%s\n' \
	  'RaKit — macOS desktop' \
	  '' \
	  '  make deps          Fetch the crates pinned in Cargo.lock' \
	  '  make run           Run with automatic rebuilds using the normal profile' \
	  '  make run-isolated  Run with the profile in target/dev-profile' \
	  '  scripts/dev-agent {claude|codex}  Test external tracking in the isolated profile' \
	  '  make build         Build RaKit.app in release mode' \
	  '  make install       Build and install RaKit.app in /Applications' \
	  '  make bundle-macos  Create a disk image (.dmg)' \
	  '  make check         Check formatting and run Clippy' \
	  '  make test          Run Rust workspace tests with an isolated profile' \
	  '  make clean         Remove build outputs, including agent builds, and keep the development profile' \
	  '  make doctor        Check the local toolchain' \
	  '' \
	  'Custom install location: make install INSTALL_DIR="$$HOME/Applications"'

macos:
	@test "$$(uname -s)" = Darwin || { echo 'This target requires macOS.' >&2; exit 1; }

deps: macos
	cargo fetch --locked

run: macos
	scripts/dev-watch

run-isolated: macos
	RAKIT_ISOLATED=1 scripts/dev-watch

build: macos
	cargo build --release --locked -p rakit-app
	@rm -rf -- "$$APP_BUNDLE"
	@mkdir -p "$(BUNDLE_DIR)"
	scripts/bundle-native target/release/rakit-app "$$APP_BUNDLE"
	/usr/bin/codesign --verify --deep --strict "$$APP_BUNDLE"

# ULMO images with APFS fail to mount on the development Mac.
bundle-macos: build
	/usr/bin/hdiutil create -quiet -fs HFS+ -volname 'RaKit' -srcfolder "$$APP_BUNDLE" -ov -format ULMO "$$DMG"
	@printf 'Disk image: %s\n' "$$DMG"

install: build
	@set -eu; \
	case "$$INSTALL_DIR" in /*) ;; *) echo 'INSTALL_DIR must be an absolute path.' >&2; exit 1 ;; esac; \
	destination="$$INSTALL_DIR/RaKit.app"; \
	test ! -L "$$destination" || { echo 'Refusing to overwrite a symbolic link.' >&2; exit 1; }; \
	if [ -e "$$destination" ] && [ "$$(/usr/bin/defaults read "$$destination/Contents/Info" CFBundleIdentifier 2>/dev/null)" != dev.rakit.native.dev ]; then \
	  echo "Refusing to overwrite $$destination because it contains a different app or an older RaKit installation." >&2; exit 1; \
	fi; \
	if ps -axo comm= | /usr/bin/grep -Fxq "$$destination/Contents/MacOS/rakit-app"; then \
	  echo 'Quit the installed copy of RaKit first.' >&2; exit 1; \
	fi; \
	mkdir -p "$$INSTALL_DIR"; \
	/usr/bin/rsync -aE --delete "$$APP_BUNDLE/" "$$destination/"; \
	compressed=$$(mktemp "$$destination/Contents/MacOS/.rakit-app.XXXXXX"); \
	trap 'rm -f -- "$$compressed"' EXIT; \
	/usr/bin/ditto --hfsCompression "$$APP_BUNDLE/Contents/MacOS/rakit-app" "$$compressed"; \
	mv -f "$$compressed" "$$destination/Contents/MacOS/rakit-app"; \
	/usr/bin/codesign --verify --deep --strict "$$destination"; \
	printf 'Installed: %s\n' "$$destination"

check: macos
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets --locked -- -D warnings

test: macos
	@set -eu; profile=$$(mktemp -d); trap 'rm -rf -- "$$profile"' EXIT; \
	RAKIT_DATA_DIR="$$profile" ZDOTDIR="$$profile" scripts/cargo-agent test --workspace --locked

clean: macos
	@scripts/clean

doctor: macos
	@status=0; \
	probe() { \
	  label="$$1"; shift; \
	  if detail=$$("$$@" 2>&1); then \
	    printf '[OK] %s: %s\n' "$$label" "$$detail"; \
	  else \
	    printf '[FAIL] %s: %s\n' "$$label" "$$detail"; status=1; \
	  fi; \
	}; \
	probe Rust rustc --version; \
	probe Cargo cargo --version; \
	probe rustfmt cargo fmt --version; \
	probe Clippy cargo clippy --version; \
	probe Git git --version; \
	probe 'Xcode developer directory' xcode-select -p; \
	probe 'macOS SDK' xcrun --sdk macosx --show-sdk-path; \
	exit "$$status"
endif
