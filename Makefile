# VoXide -- a tiny Minecraft-like voxel sandbox for PlayStation 1, built on the
# PSoXide Rust SDK (imported into .psoxide/ from components.lock.json).

ROOT     := $(CURDIR)
GAME     := $(ROOT)/game
# The locked PSoXide components are imported into .psoxide by
# psoxide-components (the SDK's tools/psoxide-link). The crate paths in
# game/Cargo.toml point there, so this builds from a clean clone with no
# sibling checkout: Cargo resolves path dependencies relative to the manifest
# and no variable could move them.
PSOXIDE  ?= $(ROOT)/.psoxide
MKISOPSX := $(PSOXIDE)/tools/mkisopsx
TARGET   := mipsel-sony-psx
DIST     := $(ROOT)/dist
CAPTURE_DIR ?= $(ROOT)/captures

GAMES_DIR ?= $(HOME)/Downloads/ps1 games
GAME_NAME ?= VoXide Deluxe
EXE      := $(GAME)/target/$(TARGET)/release/voxide.exe
FRONTEND ?= frontend
PSOXIDE_LAUNCH = "$(FRONTEND)" launch
PSOXIDE_SMOKE_STEPS ?= 70000000
PSOXIDE_PROFILE_STEPS ?= 900000000
PSOXIDE_START_PULSE ?= 0x0008@700+60

.DEFAULT_GOAL := build
.PHONY: tutorial-world help psoxide build compile pack music music-check layout-check disc gate-disc gate-symbols demo-audit demo-bless install release run smoke profile \
	pgo-collect pgo-stamp pgo-order pgo-choose clean host-tests music-check layout-check pc pc-test pc-demo-audit pc-net-audit pc-run pc-map-editor

help:
	@echo "VoXide targets:"
	@echo "  make psoxide    - import the components.lock.json revisions into .psoxide"
	@echo "  make            - build + install into the PSoXide game library"
	@echo "  make compile    - build PSX-EXE only -> $(EXE) (PGO_VARIANT=off for no PGO)"
	@echo "  make music      - cook assets/music/tracks.txt (MUSIC_SRC=dir PSX_AUDIO_COOK=path)"
	@echo "  make layout-check - verify assets/layouts/LAYOUT*.DAT match their .txt sources"
	@echo "  make pc         - build the native PC port -> pc/target/release/voxide-pc"
	@echo "  make pc-test    - run the PC port unit + CLI tests"
	@echo "  make pc-demo-audit - play the demos in the PC port against the PS1 tapes"
	@echo "  make pc-net-audit  - two copies of a two-player game have to stay the same"
	@echo "  make pc-run     - build and launch the PC port"
	@echo "  make pc-map-editor - build the PC GUI map editor -> pc/target/release/voxide-map-editor"
	@echo "  make tutorial-world - rebuild assets/worlds/TUTORIAL.VXS from its builder"
	@echo "  make disc       - compile + pack dist/voxide.cue/.bin"
	@echo "  make gate-disc  - compile + pack build/gate/voxide.cue/.bin and exact journey symbols"
	@echo "  make demo-audit - replay the disc demos headlessly and diff their state tapes"
	@echo "  make demo-bless - rewrite assets/demos/tapes from a known-good replay"
	@echo "  make install    - install into $(GAMES_DIR)"
	@echo "  make smoke      - boot the disc headlessly through PSoXide and capture PPM"
	@echo "  make profile    - telemetry build + per-frame stage-cycle CSV report"
	@echo "  make pgo-collect FRONTEND=x - regenerate the committed PGO profile"
	@echo "  make pgo-choose FRONTEND=x  - build and gate every PGO variant"
	@echo "  make clean      - remove build output"

# Which PSoXide this is built against. components.lock.json pins the SDK,
# editor/engine and emulator-library revisions separately, the same lock the
# rest of the game fleet uses, and psoxide-components imports them
# into .psoxide so the crate paths and the linker script resolve. An unchanged
# lock is verified against its receipt and not fetched again.
#
# PSOXIDE_FROM=/path/to/tree overrides the lock with a working tree, which is
# how the demo disc puts every program it presses on one SDK.
# psoxide-components is installed once per SDK revision, from the revision the
# lock pins, under target/.
SDK_REV    := $(shell sed -n '/"sdk": *{/,/"revision"/s/.*"revision": *"\([0-9a-f]*\)".*/\1/p' "$(ROOT)/components.lock.json")
SDK_REPO   := $(shell sed -n '/"sdk": *{/,/"repository"/s/.*"repository": *"\([^"]*\)".*/\1/p' "$(ROOT)/components.lock.json")
COMPONENTS := $(ROOT)/target/psoxide-components/$(SDK_REV)
# A sibling PSoXide working tree (the local optimization fork) overrides the
# pinned revision. It is re-hydrated only when its files are newer than the
# hydrated copy, so ordinary builds don't copy the SDK every time.
LOCAL_PSOXIDE := $(patsubst %/Cargo.toml,%,$(firstword $(wildcard $(ROOT)/../PSoXide-voxide/Cargo.toml)))
PSOXIDE_FROM ?= $(LOCAL_PSOXIDE)
psoxide:
	@if [ -n "$(PSOXIDE_FROM)" ] && [ -f "$(PSOXIDE)/.psoxide-source" ] && \
		[ "$$(cat "$(PSOXIDE)/.psoxide-source")" = "local:$$(cd "$(PSOXIDE_FROM)" && pwd)" ] && \
		[ -z "$$(find "$(PSOXIDE_FROM)" \( -name .git -o -name target -o -name build -o -name captures -o -name dist -o -name data \) -prune -o -type f -newer "$(PSOXIDE)/.psoxide-source" -print -quit)" ]; then \
		echo "psoxide-link: local fork already hydrated at $(PSOXIDE)"; \
	elif [ -n "$(PSOXIDE_FROM)" ]; then \
		cargo run -q --manifest-path "$(PSOXIDE_FROM)/tools/psoxide-link/Cargo.toml" --bin psoxide-link -- \
			--from "$(PSOXIDE_FROM)" --into "$(PSOXIDE)"; \
	else \
		[ -x "$(COMPONENTS)/bin/psoxide-components" ] || cargo install -q --locked \
			--git https://github.com/$(SDK_REPO) --rev $(SDK_REV) --root "$(COMPONENTS)" psoxide-link; \
		"$(COMPONENTS)/bin/psoxide-components" --root "$(PSOXIDE)" --lock "$(ROOT)/components.lock.json"; \
	fi

# Profile-guided optimisation through the SDK's shared driver
# ($(PSOXIDE)/tools/psoxide-pgo/README.md). pgo/voxide.prof is committed and
# portable (its names carry no checkout-path or feature hashes), so every build
# applies it with no emulator: `make compile`, `make disc`, the demo disc.
# PGO_VARIANT is the winner of `make pgo-choose`; PGO_VARIANT=off builds the
# plain image. Either way the driver runs the hazard patcher and scanner and
# stops on a failure, and the exe lands at $(EXE) as before.
#
# The host tools (psoxide-pgo, mkisopsx) build in .psoxide's Cargo workspace
# against the Cargo.lock imported from the editor pin. --locked keeps a host
# build from rewriting that imported file, which the next `make psoxide` would
# refuse as an edit.
FEATURES    ?=
GAME_CARGO   = build --release$(if $(strip $(FEATURES)), --features "$(FEATURES)")
PGO          = cargo run -q --release --locked --manifest-path "$(PSOXIDE)/tools/psoxide-pgo/Cargo.toml" --
# The SDK's size tool and dev tool, built in the same workspace.
PSOXIDE_SIZE = cargo run -q --release --locked --manifest-path "$(PSOXIDE)/tools/psoxide-size/Cargo.toml" --
PSOXIDE_DEV  = cargo run -q --release --locked --manifest-path "$(PSOXIDE)/tools/psoxide-dev/Cargo.toml" --
PGO_PROFILE  = $(ROOT)/pgo/voxide.prof
# No +order: the layout profile binds to one state of the code and refuses the next, and a fresh
# one made the small build no faster.
PGO_VARIANT ?= hot=500
# Layout profile for `+order` variants (make pgo-order); only they read it.
PGO_LAYOUT   = $(ROOT)/pgo/voxide.layout

# Guest code names no 64-bit integer and no float; the 27 u64 sites of the mesher's 64-row bit
# sets carry reviewed markers (see world.rs).
.PHONY: no64
no64: psoxide
	cd "$(ROOT)" && $(PSOXIDE_DEV) no64-scan game/src

compile: psoxide no64
	PSOXIDE="$(PSOXIDE)" $(PGO) apply --crate "$(GAME)" --profile "$(PGO_PROFILE)" \
		--variant "$(PGO_VARIANT)" $(if $(findstring +order,$(PGO_VARIANT)),--layout "$(PGO_LAYOUT)") -- $(GAME_CARGO)
	@echo "EXE -> $(EXE)"

# The ordering file the shipping link follows: the searched layout (pgo/voxide.layout) placed on the
# unordered profiled link (hot=500), which is what the layout was searched on. The harness checks
# the ship map against it (psoxide-test.toml `order`).
ORDER_OUT ?= $(ROOT)/build/order
PGO_MAPS  := $(GAME)/target/$(TARGET)/psoxide-pgo-maps
.PHONY: ship-order
ship-order: psoxide
	@mkdir -p "$(ORDER_OUT)"
	touch "$(GAME)/src/main.rs"
	$(MAKE) --no-print-directory compile PGO_VARIANT=hot=500
	cp "$(EXE)" "$(ORDER_OUT)/first.exe"
	cp "$$(/bin/ls -t "$(PGO_MAPS)"/*.map | head -1)" "$(ORDER_OUT)/first.map"
# An unordered link (psoxide-test layout's first link sets PGO_VARIANT without +order) writes
# no ordering file: there is no layout to place.
ifneq (,$(findstring +order,$(PGO_VARIANT)))
	PSOXIDE="$(PSOXIDE)" $(PGO) place "$(PGO_LAYOUT)" "$(ORDER_OUT)/first.map" "$(ORDER_OUT)/first.exe" \
		"$(PSOXIDE)/sdk/psoxide.ld" "$(ORDER_OUT)/voxide.order"
endif

# `make pack PACK_EXE=x PACK_OUT=y.bin` wraps any exe in the game's disc image.
PACK_EXE ?= $(EXE)
PACK_OUT ?= $(DIST)/voxide.bin
# Optional local PS1 system-area source (first 16 sectors: PS logo + license
# screen), e.g. your own PS1 disc image or an extracted 16-sector file. It is
# read at pack time and never committed; empty builds the unlicensed disc.
SYSTEM_AREA ?=
# `--diag` for the gate disc: its executable carries the result receipts (a diagnostic build).
PACK_FLAGS ?=
# Which directory's DEMO<n>.VXD files go on the disc: the shipped takes by
# default, a staging/library directory for an audit disc. Root names must stay
# DEMO<n>.VXD.
PACK_DEMOS_DIR ?= $(ROOT)/assets/demos
# 0 leaves the soundtrack and boot intro audio off the disc: an audit disc only
# needs the takes, the layout tables and the game code, and skipping ~92 MB of
# XA makes packing it a few seconds instead of a minute.
PACK_MUSIC ?= 1
# The splitscreen game (`make compile FEATURES=duo`, an absolute path), pressed beside the one-player
# one: the title's SPLITSCREEN starts it. Without it the disc holds the one-player game alone.
PACK_DUO ?=
pack:
	@if [ -z "$(findstring --diag,$(PACK_FLAGS))" ] && grep -aq 'AUDIT POOL' "$(PACK_EXE)"; then \
		echo "pack: $(PACK_EXE) is a demo-audit build (emulator-only telemetry);"; \
		echo "pack: run 'make compile' again before packing a disc for a console"; \
		exit 1; \
	fi
	@mkdir -p "$$(dirname "$(PACK_OUT)")"
	$(if $(PACK_DUO),@{ cat "$(ROOT)/scenes.manifest"; \
		echo "program DUO.EXE $(PACK_DUO)"; echo "scene SPLIT DUO.EXE start"; } > "$(PACK_OUT).scenes")
	cd "$(MKISOPSX)" && cargo run -q --release --locked -- \
		--exe "$(PACK_EXE)" \
		--out "$(PACK_OUT)" \
		--volume "VOXIDE DELUXE" \
		--scenes "$(if $(PACK_DUO),$(PACK_OUT).scenes,$(ROOT)/scenes.manifest)" \
		--core-image "$(PSOXIDE)/sdk/crates/psx-core/prebuilt/psx-core.bin" \
		$(if $(strip $(SYSTEM_AREA)),--system-area "$(strip $(SYSTEM_AREA))") \
		$(PACK_FLAGS) \
		--world-pack-extra-dir "$(ROOT)/assets/sfx/pak" \
		$(foreach demo,$(sort $(wildcard $(PACK_DEMOS_DIR)/DEMO*.VXD)),--file "$(demo)") \
		$(foreach lay,$(sort $(wildcard $(ROOT)/assets/layouts/LAYOUT*.DAT)),--file "$(lay)") \
		--file "$(ROOT)/assets/worlds/TUTORIAL.VXS" \
		$(if $(filter 1,$(PACK_MUSIC)),$(foreach xa,$(sort $(wildcard $(ROOT)/assets/music/MUSIC*.XA) $(wildcard $(ROOT)/assets/intro/*.XA)),--xa-file "$(xa)"))

# The songs: assets/music/tracks.txt lists them (file, pools, loops, credit).
# This cooks them into assets/music/MUSIC<n>.XA and game/src/musicdata.rs, which
# are committed; the WAV masters are not in the repo. MUSIC_SRC is the directory
# holding them, PSX_AUDIO_COOK a built psx-audio-cook (the SDK's host tool,
# crates/psx-audio-cook in the PSoXide editor workspace).
MUSIC_SRC ?=
PSX_AUDIO_COOK ?=
music:
	cd tools/voxide-tools && cargo run -q --release --locked --bin convert-music -- \
		--src "$(MUSIC_SRC)" --cook "$(PSX_AUDIO_COOK)"

# Maintainer check: cook again and fail if the committed files change, i.e.
# prove assets/music and game/src/musicdata.rs are what the pieces cook to.
music-check: music
	@git diff --exit-code -- assets/music game/src/musicdata.rs && echo "music-check: the cook is byte-identical to the committed music"

# Frozen UI layout revisions (`LAYOUT<n>.DAT`) are packed from `LAYOUT<n>.txt`
# by tools/voxide-tools convert-layout; check every committed pair.
layout-check:
	@for src in "$(ROOT)"/assets/layouts/LAYOUT*.txt; do \
		out="$${src%.txt}.DAT"; \
		(cd "$(ROOT)/tools/voxide-tools" && cargo run -q --release --locked --bin convert-layout -- --src "$$src" --out "$$out" --check) || exit 1; \
	done

# The tutorial world is built by tools/voxide-tools/src/tutorial.rs and goes on
# the disc as a file (`pack`).
tutorial-world:
	@cd tools/voxide-tools && cargo run -q --release --locked --bin make-tutorial

# The release journey locates its small state block in the exact PS-X EXE
# packed below. This route never installs into the user's game library.
GATE_EXE ?= $(if $(CARGO_TARGET_DIR),$(CARGO_TARGET_DIR)/$(TARGET)/release/voxide.exe,$(EXE))
# The block-lab journeys (tests/blocklab*.toml) boot a lab disc beside it:
#   make gate-disc FEATURES=block-lab GATE_DIR=$PWD/build/gate-blocks GATE_SYMBOLS=$PWD/build/gate-blocks-symbols.txt
GATE_DIR ?= $(ROOT)/build/gate
GATE_SYMBOLS ?= $(ROOT)/build/gate-symbols.txt
# The diagnostic receipts code adds enough text to overflow the image with the
# shipping hot=500 profile; a lower inlining threshold leaves ample RAM and
# changes no simulation behavior the journeys check.
GATE_PGO_VARIANT ?= hot=250
gate-symbols: psoxide
	@mkdir -p "$(ROOT)/build"
	$(PSOXIDE_SIZE) block "$(GATE_EXE)" VOXG:3:92:VOXIDE_GATE_STATE VSET:3:84:VOXIDE_SETTINGS_STATE \
		VMUS:1:64:VOXIDE_MUSIC_STATE > "$(GATE_SYMBOLS)"

gate-disc:
	@$(MAKE) --no-print-directory compile PGO_VARIANT="$(GATE_PGO_VARIANT)" FEATURES="$(strip $(FEATURES) receipts)"
	@$(MAKE) --no-print-directory gate-symbols
	@$(MAKE) --no-print-directory pack PACK_FLAGS=--diag PACK_EXE="$(GATE_EXE)" PACK_OUT="$(GATE_DIR)/voxide.bin"

# Demo desync audit (`game/src/demo_audit.rs`, never shipped): build the
# audit-only guest, pack a disc with the takes and no music, replay every take
# headlessly, and diff the per-second state fingerprints against the blessed
# tapes in assets/demos/tapes. `demo-bless` rewrites those tapes from this run
# (use it when a take is new, or after a deliberate rule change).
#   make demo-audit FRONTEND=/path/to/frontend
#   make demo-audit AUDIT_DEMOS=$PWD/assets/demos/library AUDIT_TAPES=$PWD/assets/demos/library/tapes
# The audit guest replaces the shipping EXE in game/target. It is built with the
# shipping PGO variant minus the function ordering: the order file is collected
# on the shipping code, and the audit feature plus any gameplay edit drops it
# under the 98% it must bind, which would stop the audit exactly when it is
# needed. Where a function sits cannot change what the simulation does.
# pack refuses to wrap it without --diag. Rebuild a normal disc (`make compile`)
# before packing one for a console.
#
# The audit disc keeps the soundtrack: a take that recorded a jukebox command
# (DEMO7) must be able to start it, because failed playback aborts the demo with
# DEMO STOPPED: REINSERT GAME DISC and the take would never reach its last frame.
# PACK_MUSIC=0 is still available for a set of takes that recorded no music.
AUDIT_DIR   ?= $(ROOT)/build/demo-audit
AUDIT_DEMOS ?= $(ROOT)/assets/demos
AUDIT_TAPES ?= $(ROOT)/assets/demos/tapes
AUDIT_STEPS ?= 500000000000
# Idle timeout: how long the guest may go without printing an AUDIT line.
AUDIT_TIMEOUT ?= 1800
AUDIT_PGO_VARIANT ?= hot=500
AUDIT_TOOL = cd "$(ROOT)/tools/voxide-tools" && cargo run -q --release --locked --bin demo-audit --
# Every take gets a disc of its own and they replay side by side (AUDIT_JOBS at
# once, 0 for one per core): see tools/demo-audit.sh.
AUDIT_JOBS ?= 0
demo-audit:
	@$(MAKE) --no-print-directory compile FEATURES=demo-audit PGO_VARIANT=$(AUDIT_PGO_VARIANT)
	@cd "$(ROOT)/tools/voxide-tools" && cargo build -q --release --locked --bin demo-audit
	@ROOT="$(ROOT)" EXE="$(EXE)" OUT="$(AUDIT_DIR)" DEMOS="$(AUDIT_DEMOS)" TAPES="$(AUDIT_TAPES)" \
		FRONTEND="$(FRONTEND)" STEPS=$(AUDIT_STEPS) TIMEOUT=$(AUDIT_TIMEOUT) JOBS=$(AUDIT_JOBS) \
		"$(ROOT)/tools/demo-audit.sh"

demo-bless:
	@$(MAKE) --no-print-directory compile FEATURES=demo-audit PGO_VARIANT=$(AUDIT_PGO_VARIANT)
	@$(MAKE) --no-print-directory pack PACK_FLAGS=--diag \
		PACK_DEMOS_DIR="$(AUDIT_DEMOS)" PACK_EXE="$(EXE)" PACK_OUT="$(AUDIT_DIR)/voxide.bin"
	@$(AUDIT_TOOL) --disc "$(AUDIT_DIR)/voxide.bin" --tapes "$(AUDIT_TAPES)" \
		--frontend "$(FRONTEND)" --steps $(AUDIT_STEPS) --timeout-secs $(AUDIT_TIMEOUT) --bless

# The three lab discs the other journeys boot: tests/blocklab*.toml (block-lab),
# tests/music-lab.toml (music-lab) and tests/settings-menu-quit-removed.toml
# (save-pull). They are built without the profile (PGO_VARIANT=off: the lab code
# overflows .bss with the profile-ordered layout), are never shipped, and the last
# build leaves the save-pull exe in game/target, so run `make gate-disc` again
# before packing a shipping disc.
gate-labs:
	@$(MAKE) --no-print-directory gate-disc FEATURES=block-lab GATE_PGO_VARIANT=off \
		GATE_DIR="$(ROOT)/build/gate-blocks" GATE_SYMBOLS="$(ROOT)/build/gate-blocks-symbols.txt"
	@$(MAKE) --no-print-directory gate-disc FEATURES=music-lab GATE_PGO_VARIANT=off \
		GATE_DIR="$(ROOT)/build/gate-lab" GATE_SYMBOLS="$(ROOT)/build/gate-lab-symbols.txt"
	@$(MAKE) --no-print-directory gate-disc FEATURES=save-pull GATE_PGO_VARIANT=off \
		GATE_DIR="$(ROOT)/build/gate-pull" GATE_SYMBOLS="$(ROOT)/build/gate-pull-symbols.txt"

# The splitscreen program for the disc. It has no function order of its own (the
# layout is the one-player game's). Both builds share game/target, so it is
# copied out, and `disc` builds the one-player game after it.
# A fifth of the profile is the far view's, which this program does not have; that
# the rest of it is current is checked by the one-player build.
DUO_EXE ?= $(DIST)/voxide-duo.exe
duo-exe:
	@PSOXIDE_PGO_ALLOW_UNBOUND=1 PSOXIDE_PGO_ALLOW_STALE=1 $(MAKE) --no-print-directory compile FEATURES=duo PGO_VARIANT=hot=500
	@mkdir -p "$(dir $(DUO_EXE))"
	@cp "$(EXE)" "$(DUO_EXE)"

# disc always installs into the game library too, so EVERY build (disc, smoke,
# install, default) lands in $(GAMES_DIR) and the latest is always testable there.
disc: duo-exe
	@$(MAKE) --no-print-directory compile
	@$(MAKE) --no-print-directory pack PACK_EXE="$(EXE)" PACK_DUO="$(DUO_EXE)" PACK_OUT="$(DIST)/voxide.bin"
	@echo "DISC -> $(DIST)/voxide.cue"
	@mkdir -p "$(GAMES_DIR)/$(GAME_NAME)"
	@cp "$(DIST)/voxide.bin" "$(GAMES_DIR)/$(GAME_NAME)/$(GAME_NAME).bin"
	@printf 'FILE "%s.bin" BINARY\n  TRACK 01 MODE2/2352\n    INDEX 01 00:00:00\n' \
		"$(GAME_NAME)" > "$(GAMES_DIR)/$(GAME_NAME)/$(GAME_NAME).cue"
	@echo "INSTALLED -> $(GAMES_DIR)/$(GAME_NAME)/"

install: disc

run: install

# Build with PSoXide guest telemetry and write per-frame profile CSVs.
#
# NOTE the --pad-pulses: telemetry::frame_begin only runs in the GAMEPLAY loop,
# so without pressing START the game sits on the title screen and the profiler
# records ZERO frames (silently -- you get a CSV with only a header). 0x0008 is
# START; the tick is after world gen finishes.
profile:
	@$(MAKE) --no-print-directory compile FEATURES=emulator-telemetry
	@$(MAKE) --no-print-directory pack PACK_EXE="$(EXE)" PACK_OUT="$(DIST)/voxide.bin"
	@mkdir -p "$(CAPTURE_DIR)"
	$(PSOXIDE_LAUNCH) \
		--path "$(DIST)/voxide.cue" \
		--embedded-playtest \
		--steps $(PSOXIDE_PROFILE_STEPS) \
		--pad-pulses '$(PSOXIDE_START_PULSE)' \
		--profile-log "$(CAPTURE_DIR)/voxide-profile.csv" \
		--counter-log "$(CAPTURE_DIR)/voxide-counter.csv" \
		--dump-guest-profile \
		--dump-hw "$(CAPTURE_DIR)/voxide-profile.ppm"
	@echo "PROFILE -> $(CAPTURE_DIR)/voxide-profile.csv (per-frame stage cycles)"
	@cargo run -q --locked --manifest-path tools/voxide-tools/Cargo.toml --bin profile-report -- "$(CAPTURE_DIR)/voxide-profile.csv"

# Host tests. tools/host-tests compiles slices of the game source with rustc (the
# clip adapter against its frozen oracle, the unit conversions, the near-face grid
# steps) and needs the imported SDK. tools/voxide-tools tests the asset converters,
# the benchmark tape generator and the profile report.
host-tests:
	cd tools/host-tests && cargo test
	cd tools/voxide-tools && cargo test

# Regenerating the profile and picking the variant need the emulator:
#   make pgo-collect FRONTEND=/path/to/frontend   (after gameplay code changes or an SDK repin)
#   make pgo-choose  FRONTEND=/path/to/frontend   (then commit the winner as PGO_VARIANT)
# PGO_LAUNCH_ARGS adds frontend arguments (--launch-arg X per word). Both tapes
# press PLAY at the same point; polls 252..1200 are gameplay on both (the
# world load ends near poll 154 and the first ~100 polls stream in chunks).
# The profile trains on the shipping build and the recorded tape alone, so the
# unseen tape (a different walk, on the sticks) stays a holdout for the gate.
TRAIN_TAPE   = $(ROOT)/pgo/train.pxtape
TRAIN_POLLS  = 252..1200
UNSEEN_TAPE  = $(ROOT)/pgo/unseen.pxtape
UNSEEN_POLLS = 252..1200
PGO_LAUNCH_ARGS ?=
PGO_PACK = '$(MAKE) --no-print-directory -C "$(ROOT)" pack PACK_EXE="$$PSOXIDE_PGO_EXE" PACK_OUT="$$PSOXIDE_PGO_DISC"'
pgo-collect: psoxide
	PSOXIDE="$(PSOXIDE)" $(PGO) collect --crate "$(GAME)" --frontend "$(FRONTEND)" \
		--tape "$(TRAIN_TAPE)" --polls $(TRAIN_POLLS) \
		--pack $(PGO_PACK) --launch-arg --embedded-playtest $(PGO_LAUNCH_ARGS) \
		--out "$(PGO_PROFILE)" -- $(GAME_CARGO)
	@$(MAKE) --no-print-directory compile

# The layout profile an `+order` variant places functions from, collected on
# PGO_BASE_VARIANT with the training tape. Rerun after code, SDK, profile or
# variant changes: apply refuses a stale layout rather than guess. Not in
# PGO_VARIANTS: choose builds with --features lockstep, which a layout taken
# on the shipping build does not bind to, and on the shipping build
# hot=500+order measured the same as hot=500 (2026-09-24, 16/8 trajectory
# samples of unseen/train), while any code change would fail the build until
# the layout was retaken. pgo/voxide.layout is not committed for that reason.
PGO_BASE_VARIANT ?= hot=500
pgo-order: psoxide
	PSOXIDE="$(PSOXIDE)" $(PGO) order --crate "$(GAME)" --frontend "$(FRONTEND)" \
		--tape "$(TRAIN_TAPE)" --polls $(TRAIN_POLLS) \
		--pack $(PGO_PACK) --launch-arg --embedded-playtest $(PGO_LAUNCH_ARGS) \
		--profile "$(PGO_PROFILE)" --variant "$(PGO_BASE_VARIANT)" --out "$(PGO_LAYOUT)" -- $(GAME_CARGO)

# Record the source of a committed profile that has none (once; the README of
# psoxide-pgo, "Edits move the profile"). pgo-collect stamps what it collects.
pgo-stamp: psoxide
	PSOXIDE="$(PSOXIDE)" $(PGO) stamp --crate "$(GAME)" --profile "$(PGO_PROFILE)" -- $(GAME_CARGO)

# Every variant is built with --features lockstep (one sim step per pad poll),
# so all of them reach the same state at every poll: a display hash that
# differs from the `off` row is a miscompile, and ticks over the gameplay
# window compare state for state. The vram hash can differ by which of the two
# framebuffers holds the frame (loading screens flip on wall time). The last
# build is a lockstep exe, so this rebuilds the shipping one at the end.
PGO_VARIANTS = off default hot=500 hot=500+profi accurate+hot=500
PGO_MEASURE  = "$$PSOXIDE_PGO" measure --frontend "$(FRONTEND)" --image "$$PSOXIDE_PGO_IMAGE" \
	--launch-arg --embedded-playtest $(PGO_LAUNCH_ARGS)
# The floor is the free RAM of the shipping variant linked with the arguments below
# (hot=500, --features lockstep: 42,616 B, which is the current 1.3 tree's
# 46,440 B less the 3,824 B of margin this guard has always kept): a variant
# that links under it is refused, not gated. Retake it from the committed build
# (`psoxide-pgo ram MAP`) when the shipped variant or the SDK pin changes.
#
# The number has fallen three times on the 1.3 tree, each spend recorded in
# `docs/RAM.md`: 48,232 B when the 128-tall world, the title/menu pass, the
# frame-cost ports, the cave wanderer and the whole-card demo scratch landed
# (the 1.2.0 tree measured 49,096 B); then 52,056 B free after DEMO7's 13,440 B
# pre-v25 demo path was retired, less 5,040 B for the crater log and the edit
# replay; then 46,440 B free after the mine demo's playback/join work spent
# another 5,616 B. `ARENA_PER_SLOT` 1150 -> 1000 is the next lever (9,000 B, see
# `docs/RAM.md`). The 1.4 tree is 29,784 B free (repeaters, buttons, sticky
# pistons, plates, the tutorial world), hence 25,960 B.
PGO_RAM_FLOOR ?= 25960
pgo-choose: psoxide
	PSOXIDE="$(PSOXIDE)" $(PGO) choose --crate "$(GAME)" --profile "$(PGO_PROFILE)" \
		$(foreach v,$(PGO_VARIANTS),--variant $(v)) --ram-floor $(PGO_RAM_FLOOR) --pack $(PGO_PACK) \
		--gate '$(PGO_MEASURE) --tape "$(TRAIN_TAPE)" --polls $(TRAIN_POLLS) --name train \
			&& $(PGO_MEASURE) --tape "$(UNSEEN_TAPE)" --polls $(UNSEEN_POLLS) --name unseen' \
		-- build --release --features lockstep
	@$(MAKE) --no-print-directory compile

smoke: disc
	@mkdir -p "$(CAPTURE_DIR)"
	$(PSOXIDE_LAUNCH) \
		--path "$(DIST)/voxide.cue" \
		--embedded-playtest \
		--steps $(PSOXIDE_SMOKE_STEPS) \
		--dump-hw "$(CAPTURE_DIR)/voxide-hw.ppm" \
		--dump-display "$(CAPTURE_DIR)/voxide-display.ppm" \
		--dump-hash
	@echo "SMOKE -> $(CAPTURE_DIR)/voxide-display.ppm"

# clean leaves $(CAPTURE_DIR) alone: captures/ is local run history, not build output.
model-viewer:
	python3 tools/model-viewer/viewer.py

# Experimental native PC port (pc/). Kept separate from the PS1 build.
PC_DIR := $(ROOT)/pc
PC_BIN := $(PC_DIR)/target/release/voxide-pc

pc: psoxide
	cd "$(PC_DIR)" && cargo build --release
	# The splitscreen game. The title's SPLITSCREEN loads it, as voxide-split.so, into the
	# window of the one running; voxide-pc-split is for starting it by itself.
	cd "$(PC_DIR)" && cargo build --release --features split --bin voxide-pc --bin voxide-server --target-dir target/split
	cd "$(PC_DIR)" && cargo build --release -p voxide-program
	cd "$(PC_DIR)" && cargo build --release -p voxide-program --features duo --target-dir target/split
	cp "$(PC_DIR)/target/release/libvoxide_program.so" "$(dir $(PC_BIN))voxide-one.so"
	cp "$(PC_DIR)/target/split/release/libvoxide_program.so" "$(dir $(PC_BIN))voxide-split.so"
	cp "$(PC_DIR)/target/split/release/voxide-pc" "$(PC_BIN)-split"
	cp "$(PC_DIR)/target/split/release/voxide-server" "$(dir $(PC_BIN))voxide-server"
	@echo "PC BIN -> $(PC_BIN)"

pc-test: psoxide
	cd "$(PC_DIR)" && cargo test --workspace

# The PS1's demos played by the PC port against the PS1's own tapes: the same
# fingerprints, second by second, in seconds instead of minutes.
pc-demo-audit: psoxide
	cd "$(PC_DIR)" && cargo build --release -p voxide-native --features demo-audit --target-dir target/audit
	"$(CURDIR)/tools/pc-demo-audit.sh"

# Two copies of a two-player game with the same input have to stay the same.
pc-net-audit: psoxide
	cd "$(PC_DIR)" && cargo build --release --features split,net-audit --bin voxide-pc --target-dir target/net
	"$(CURDIR)/tools/pc-net-audit.sh"

pc-run: pc
	"$(PC_BIN)" $(if $(strip $(CARD)),--card "$(CARD)",)

PC_EDITOR_BIN := $(PC_DIR)/target/release/voxide-map-editor
pc-map-editor: psoxide
	cd "$(PC_DIR)" && cargo build --release --bin voxide-map-editor
	@echo "MAP EDITOR -> $(PC_EDITOR_BIN)"

clean:
	rm -rf "$(DIST)" "$(GAME)/target"

# Stage the release payload for the GitHub Release workflow, versioned from
# the VERSION file.
# The title screen says the version; every other build says its commit.
release: export VOXIDE_RELEASE = 1
release: disc
	@mkdir -p "$(ROOT)/release"
	cp "$(DIST)/voxide.bin" "$(DIST)/voxide.cue" "$(ROOT)/release/"
	@echo "RELEASE -> $(ROOT)/release (packaged by .github/workflows/release.yml)"
