# pask development tasks. Run `just` to list the recipes.
# Recipes run from the repository root; GUI recipes step into gui/.

# List available recipes
default:
    @just --list

# Format all Rust sources
fmt:
    cargo fmt --all

# Check formatting without changing files
fmt-check:
    cargo fmt --all -- --check

# Lint the whole workspace
lint:
    cargo clippy --workspace --all-targets

# Run the workspace Rust tests
test:
    cargo test --workspace

# Run every check CI runs: lint, Rust tests and GUI tests (formatting separately: just fmt-check)
check: lint test gui-test

# Build the pask CLI (release)
build:
    cargo build --release --bin pask

# Install the pask CLI into ~/.cargo/bin
install:
    cargo install --path .

# Run the desktop GUI with hot reload
gui-dev:
    cd gui && nsh dev

# Check the GUI (cargo check of its crates)
gui-check:
    cd gui && nsh check

# Run the headless GUI tests with mock answers
gui-test:
    cd gui && PASK_GUI_MOCK=1 nsh test

# Run the desktop GUI with mock answers (no network or logins needed)
gui-mock:
    cd gui && PASK_GUI_MOCK=1 nsh dev

# Run the GUI in the mobile layout with mock answers
gui-mock-mobile:
    cd gui && PASK_GUI_MOCK=1 PASK_GUI_LAYOUT=mobile nsh dev

# Package the desktop GUI for this platform
gui-package:
    cd gui && nsh package

# Build the Android APK (arm64-v8a)
android:
    cd gui && nsh package --target android --abi arm64-v8a

# Build the static web site into gui/.nsh/out/Pask
web-build:
    cd gui && nsh package --target web

# Build the web site and serve it with pask-web, e.g. `just web --port 8787`
web *args: web-build
    cargo run -p pask-gui --bin pask-web -- --dir gui/.nsh/out/Pask {{ args }}

# Remove build output (target/, gui/.nsh/, dist/)
clean:
    cargo clean
    rm -rf gui/.nsh dist
