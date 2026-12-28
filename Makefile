SHELL := /bin/sh
.DEFAULT_GOAL := help

ifeq ($(shell uname -s),Linux)
INSTALL_DIR ?= $(HOME)/.local
export INSTALL_DIR

.PHONY: help deps run run-isolated build install bundle-linux check test clean doctor
help:
	@printf '%s\n' \
	  'RaKit — Linux' \
	  '  make deps          Unduh crate sesuai Cargo.lock' \
	  '  make run           Jalankan app dev dengan rebuild otomatis' \
	  '  make run-isolated  Jalankan dengan profil di target/dev-profile' \
	  '  make build         Build release di target/agent/release/rakit-app' \
	  '  make install       Pasang aplikasi dan pintasan di ~/.local' \
	  '  make bundle-linux  Buat paket .deb di target/agent/release/bundle' \
	  '  make check         Cek format dan Clippy' \
	  '  make test          Jalankan tes Rust dengan profil terpisah' \
	  '  make clean         Hapus hasil build, pertahankan profil dev' \
	  '  make doctor        Cek toolchain dan dependensi lokal' \
	  '' 'Ganti lokasi pasang: make install INSTALL_DIR="/path/absolut"'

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
	@set -eu; profile=$$(mktemp -d); trap 'rm -rf -- "$$profile"' EXIT; \
	RAKIT_DATA_DIR="$$profile" ZDOTDIR="$$profile" scripts/cargo-agent test --workspace --locked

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
	  '  make deps          Unduh crate sesuai Cargo.lock' \
	  '  make run           Jalankan app dev (rebuild otomatis, profil normal)' \
	  '  make run-isolated  Jalankan app dev dengan profil di target/dev-profile' \
	  '  make build         Build release "RaKit.app"' \
	  '  make install       Build lalu pasang ke /Applications' \
	  '  make bundle-macos  Build disk image (.dmg)' \
	  '  make check         Cek format dan Clippy' \
	  '  make test          Jalankan test Rust' \
	  '  make clean         Hapus hasil build (termasuk build agent; profil dev tetap ada)' \
	  '  make doctor        Cek toolchain lokal' \
	  '' \
	  'Ganti lokasi pasang: make install INSTALL_DIR="$$HOME/Applications"'

macos:
	@test "$$(uname -s)" = Darwin || { echo 'RaKit butuh macOS.' >&2; exit 1; }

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
	case "$$INSTALL_DIR" in /*) ;; *) echo 'INSTALL_DIR harus path absolut.' >&2; exit 1 ;; esac; \
	destination="$$INSTALL_DIR/RaKit.app"; \
	test ! -L "$$destination" || { echo 'Menolak menimpa symlink.' >&2; exit 1; }; \
	if [ -e "$$destination" ] && [ "$$(/usr/bin/defaults read "$$destination/Contents/Info" CFBundleIdentifier 2>/dev/null)" != dev.rakit.native.dev ]; then \
	  echo "Menolak menimpa $$destination: itu aplikasi lain (mis. RaKit lama)." >&2; exit 1; \
	fi; \
	if ps -axo comm= | /usr/bin/grep -Fxq "$$destination/Contents/MacOS/rakit-app"; then \
	  echo 'Keluar dulu dari RaKit yang terpasang.' >&2; exit 1; \
	fi; \
	mkdir -p "$$INSTALL_DIR"; \
	/usr/bin/rsync -aE --delete "$$APP_BUNDLE/" "$$destination/"; \
	compressed=$$(mktemp "$$destination/Contents/MacOS/.rakit-app.XXXXXX"); \
	trap 'rm -f -- "$$compressed"' EXIT; \
	/usr/bin/ditto --hfsCompression "$$APP_BUNDLE/Contents/MacOS/rakit-app" "$$compressed"; \
	mv -f "$$compressed" "$$destination/Contents/MacOS/rakit-app"; \
	/usr/bin/codesign --verify --deep --strict "$$destination"; \
	printf 'Terpasang: %s\n' "$$destination"

check: macos
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets --locked -- -D warnings

test: macos
	cargo test --workspace --locked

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
