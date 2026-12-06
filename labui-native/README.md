# LabUI native (Tauri 2 + Rust + React)

Fresh native scaffold for the LabUI desktop app. It is a minimal, verified starting point:
the React frontend calls one Rust command (`app_info`) over Tauri IPC.

## Verified here
- `npm run build` (TypeScript and Vite) passes.
- `cargo check` in `src-tauri/` passes on Linux.

## Run on macOS (Apple Silicon)
```bash
xcode-select --install          # once: Xcode command-line tools
curl https://sh.rustup.rs -sSf | sh   # once: Rust toolchain
brew install node                # once: Node 18+ (or use nvm)

cd labui-native
npm install
npm run tauri dev                # opens the native window with hot reload
npm run tauri build              # produces LabUI.app and a .dmg under src-tauri/target/release/bundle
```

## Layout
- `src/` React frontend (Vite, port 1420).
- `src-tauri/src/lib.rs` Rust backend; register commands in `generate_handler!`.
- `src-tauri/capabilities/default.json` permissions granted to the window.
- `src-tauri/icons/` placeholder icons generated from a plain square; replace with real art
  by running `npm run tauri icon path/to/logo-1024.png`.

## Next steps
Port features from the Python app (`main` branch, `submission_strategy/` and `Local_Rag/`),
starting with PDF ingest and the library database.

## Milestone 1 (this branch): PDF library
- Drag PDFs onto the window. Each file is parsed page by page with `lopdf`, and the result is stored in
  SQLite at the app data directory (`~/Library/Application Support/com.labui.native/labui.db` on macOS).
- Status per paper: `ok` (text extracted), `no_text` (pages but no text layer, usually scanned),
  or `error` (the real parser message is stored and shown).
- Parser panics are caught and reported as errors instead of crashing.
- Test on your own PDFs: `LABUI_TEST_PDFS="/path/a.pdf:/path/b.pdf" cargo test -- --nocapture` in `src-tauri/`.
