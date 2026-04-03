.PHONY: dev build build-linux build-macos build-windows clean install-deps

# Default target
build: install-deps
	npx tauri build

# Development mode
dev: install-deps
	npx tauri dev

# Install npm dependencies
install-deps:
	npm install

# --- Platform-specific builds ---

# Linux: .deb, .rpm, .AppImage
build-linux: install-deps
	npx tauri build --bundles deb,rpm,appimage

# macOS: .app, .dmg
build-macos: install-deps
	npx tauri build --bundles app,dmg

# Windows: .msi, .exe (NSIS installer)
build-windows: install-deps
	npx tauri build --bundles msi,nsis

# --- Utilities ---

# Remove build artifacts
clean:
	cd src-tauri && cargo clean
	rm -rf node_modules

# Show where built artifacts end up
artifacts:
	@echo "Build artifacts are located in:"
	@echo "  src-tauri/target/release/bundle/"
	@ls -d src-tauri/target/release/bundle/*/ 2>/dev/null || echo "  (no artifacts found — run make build first)"
