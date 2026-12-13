APP       := Pounce
VERSION   := 2.0.0
BUILD     := build
BUNDLE    := $(BUILD)/$(APP).app
CONTENTS  := $(BUNDLE)/Contents
BINARY    := $(CONTENTS)/MacOS/$(APP)
DMG       := $(BUILD)/$(APP).dmg
ICON      := resources/$(APP).icns
PREFIX    ?= /Applications

MIN_MACOS := 26.0
export MACOSX_DEPLOYMENT_TARGET := $(MIN_MACOS)

# Code signing identity: "-" (ad hoc) for local builds. Releases are signed with the project's own certificate
# (SHA-1 below), so every version has the same designated requirement: macOS keeps Pounce's login item across
# updates, and Homebrew sees the same signer when it upgrades the cask.
RELEASE_ID    := FA3A2946AEFA935A257B843235DD55576AAD9870
SIGN_ID       ?= -
SIGN_KEYCHAIN ?=
SIGN          := codesign --force --sign "$(SIGN_ID)" $(if $(SIGN_KEYCHAIN),--keychain "$(SIGN_KEYCHAIN)") --timestamp=none

# Cargo works out what changed; its output is copied into the bundle only when it relinks.
CARGO_APP := target/release/pounce-app
BUNDLED   := $(BINARY) $(CONTENTS)/Info.plist $(CONTENTS)/Resources/$(APP).icns

.PHONY: all app dmg release run test harness install uninstall icon clean FORCE

all: app

app: $(BUILD)/.signed

$(CARGO_APP): FORCE
	@cargo build --release --locked --bin pounce-app

# Sign whenever something in the bundle changed.
$(BUILD)/.signed: $(BUNDLED)
	@$(SIGN) $(BUNDLE)
	@touch $@
	@echo "Built $(BUNDLE) ($$(du -sh $(BUNDLE) | cut -f1))"

$(BINARY): $(CARGO_APP)
	@mkdir -p $(@D)
	@cp $< $@

$(CONTENTS)/Info.plist: resources/Info.plist Makefile
	@mkdir -p $(@D)
	@sed -e 's/__VERSION__/$(VERSION)/g' -e 's/__IDENTIFIER__/app.pounce.Pounce/g' -e 's/__NAME__/$(APP)/g' $< > $@

$(CONTENTS)/Resources/$(APP).icns: $(ICON)
	@mkdir -p $(@D)
	@cp $< $@

# A disk image to drag Pounce into Applications from.
dmg: app
	@rm -rf $(BUILD)/dmg $(DMG)
	@mkdir -p $(BUILD)/dmg
	@ditto $(BUNDLE) $(BUILD)/dmg/$(APP).app
	@ln -s /Applications $(BUILD)/dmg/Applications
	@hdiutil create -quiet -volname $(APP) -srcfolder $(BUILD)/dmg -fs HFS+ -format ULMO -ov $(DMG)
	@rm -rf $(BUILD)/dmg
	@echo "Built $(DMG) ($$(du -sh $(DMG) | cut -f1))"

# Certificate-signed app and disk image for GitHub releases (see .github/workflows/release.yml).
release:
	@rm -rf $(BUILD)
	@$(MAKE) dmg SIGN_ID="$(RELEASE_ID)" SIGN_KEYCHAIN="$(SIGN_KEYCHAIN)" VERSION="$(VERSION)"
	@codesign --verify --deep --strict $(BUNDLE)
	@codesign -d -r- $(BUNDLE) 2>&1 | grep -q 'certificate leaf' || (echo "release is not certificate-signed" && false)
	@test "$$(lipo -archs $(BINARY))" = arm64 || (echo "release is not arm64 only" && false)
	@vtool -show-build $(BINARY) | grep -q "minos $(MIN_MACOS)" || (echo "release has the wrong minimum macOS" && false)

# Unit tests for the core: the calculator, matching, ranking, line editing and reading Notes.
test:
	@cargo test --locked

# A copy for automated testing, with its own bundle id and settings. It takes commands from a pipe and its window
# never takes the keyboard, so it can't catch what someone types elsewhere. See src/app/harness.rs. It is built
# apart in target/harness, so it never replaces the release build.
HARNESS := $(BUILD)/PounceTest.app
harness: resources/Info.plist
	@CARGO_PROFILE_RELEASE_STRIP=none cargo build --release --locked --features harness --target-dir target/harness --bin pounce-app
	@mkdir -p $(HARNESS)/Contents/MacOS $(HARNESS)/Contents/Resources
	@cp target/harness/release/pounce-app $(HARNESS)/Contents/MacOS/$(APP)
	@sed -e 's/__VERSION__/$(VERSION)/g' -e 's/__IDENTIFIER__/app.pounce.PounceTest/g' -e 's/__NAME__/PounceTest/g' resources/Info.plist \
		> $(HARNESS)/Contents/Info.plist
	@if [ -f $(ICON) ]; then cp $(ICON) $(HARNESS)/Contents/Resources/; fi
	@codesign --force --sign - --entitlements resources/debug.entitlements $(HARNESS)
	@echo "Built $(HARNESS)"

run: app
	@pkill -f "$(abspath $(BUNDLE))/Contents/MacOS/$(APP)" || true
	@open $(BUNDLE)

install: app
	@pkill -f "$(PREFIX)/$(APP).app/Contents/MacOS/$(APP)" || true
	@rm -rf "$(PREFIX)/$(APP).app"
	@ditto $(BUNDLE) "$(PREFIX)/$(APP).app"
	@open "$(PREFIX)/$(APP).app"
	@echo "Installed $(PREFIX)/$(APP).app"

uninstall:
	@pkill -f "$(PREFIX)/$(APP).app/Contents/MacOS/$(APP)" || true
	@rm -rf "$(PREFIX)/$(APP).app"

# Redraws the app icon (resources/Pounce.icns) and its picture in the README (docs/icon.png) with tools/icon.rs.
icon: tools/icon.rs
	@cargo run --release --locked --example icon -- $(ICON) docs/icon.png
	@echo "Wrote $(ICON) ($$(du -h $(ICON) | cut -f1))"

clean:
	rm -rf $(BUILD) target
