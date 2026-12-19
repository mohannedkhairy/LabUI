# Desktop release and server cutover

This is a runbook, not authorization to publish or stop the hosted app.
The rewrite still has parity gaps listed in `DESKTOP_HANDOFF.md`.

## Signed updater

The native Settings page supports **check**, then a separate, explicit
**download and install** action. The Tauri updater verifies Minisign signatures
and the signed version before installation. There is no arbitrary-URL install
command, unsigned fallback, automatic install, or downgrade override.

Development builds deliberately have an empty public key and no feed URLs.
They report “Signed updates are not configured for this build” without making
an update request. Do not substitute a test key in a production release.

Before a release:

1. Obtain owner approval to create/store the signing key and publish artifacts.
   Generate the key with the installed Tauri CLI's `signer generate` command;
   keep the private key/password **outside this repository**, in the CI secret
   store or an offline signing environment. Never include them in chat or logs.
2. Supply a Tauri config overlay containing the actual **public** key and feed:

   ```json
   {
     "bundle": { "createUpdaterArtifacts": true },
     "plugins": {
       "updater": {
         "pubkey": "<public key>",
         "endpoints": [
           "https://github.com/mohannedkhairy/LabUI/releases/latest/download/latest.json"
         ],
         "requireSignedVersion": true
       }
     }
   }
   ```

3. Build using `pnpm tauri build --config <overlay>` with the Tauri signing
   secrets supplied through the build environment. Use a CLI version that
   includes the version in the signature's trusted comment. Bump the engine,
   frontend, shell, and Tauri config versions together.
4. Produce installers and updater artifacts for Linux x86_64, Windows x86_64,
   macOS arm64 and x86_64. Verify the sidecar and SPA are bundled, the app can
   find the sidecar, and parent-death cleanup releases the data lock. The shell
   requires the matching engine: `--token-stdin --watch-stdin --port 0` and the
   `LABUI_PORT=` startup line. Stage from source; never commit the local binary.
   Linux self-updates target the AppImage; package-managed installs should be
   upgraded with their package manager instead.
5. Create `latest.json` using the Tauri release tooling's platform keys,
   artifact URLs, signatures, version and release notes. Upload **only after**
   authorization. Test both a valid update and tampered bytes/signature/version
   against a staging feed. A compiled updater is not a verified release pipeline.
6. macOS code signing/notarization and Windows platform signing are separate
   from the updater signature and require their own owner-provided credentials.

Nothing in the current CI publishes releases or configures signing secrets.

## Unsigned cross-platform CI builds (18–19 December 2026)

`.github/workflows/desktop.yml` tests the Rust engine on Ubuntu 22.04, macOS
15 arm64, macOS 15 Intel and Windows, tests/builds the frontend, and builds
Tauri bundles on those four native targets. It runs on pushes to
`release/desktop-*` or `desktop` (path-filtered), pull requests and manual
dispatch; it does not create a GitHub release, deploy, or use signing keys.

Run `50422432939` on commit `a2bef4a` (branch `release/desktop-0.1.0`) passed
all five test jobs and all four bundle jobs. Artifacts are **unsigned and
unnotarized**; Gatekeeper/SmartScreen warnings are expected. No signing or
updater keys were created or configured, and no release was published.

ONNX Runtime is loaded dynamically (`ort` `load-dynamic`) instead of linked at
build time, avoiding the missing macOS x86_64 prebuilt, Ubuntu glibc mismatch
and Windows CRT mismatch that blocked static builds.
`desktop/scripts/stage-onnxruntime.sh` downloads official ONNX Runtime 1.23.0
assets with SHA256 verification and stages the platform library
(`libonnxruntime.so`, `libonnxruntime.dylib` or `onnxruntime.dll`) into
`desktop/binaries/onnxruntime/`; `.gitignore` excludes staged libraries.
`desktop/src/main.rs` sets `ORT_DYLIB_PATH` for the sidecar to the bundled
`resource_dir()/onnxruntime` library when unset, and
`engine/crates/core/src/ort_env.rs` also searches `ORT_DYLIB_PATH`, next to the
executable, `onnxruntime/`, macOS `../Resources/onnxruntime` and
`desktop/binaries/onnxruntime`. The release engine has no direct ONNX Runtime
link dependency. `desktop/scripts/stage-sidecar.sh` logs its target/triple and
fails loudly before building the release sidecar. Tauri bundles the SPA,
writing standards, sidecar and ONNX Runtime library.

Artifacts were downloaded for inspection outside Git to
`~/.cache/labui-p0-checks/desktop-ci-50422432939/`:

| Target | Outputs (bytes) | SHA-256 |
|---|---|---|
| macOS arm64 | `LabUI_0.1.0_aarch64.dmg` (43,125,786); `LabUI.app.tar.gz` (43,036,546) | `0dc52ebf648ae136f5521c2b0b9a8b984f227f710e3b1d5e765238742c895f9c`; `20143a8a85b41db84d60da8e852640b8837e2dcadc4edb774809118f0907a6c9` |
| macOS x86_64 | `LabUI_0.1.0_x64.dmg` (45,791,062); `LabUI.app.tar.gz` (45,759,772) | `80e92ecbb753bcfe0a570db63116fc95d3caa67671dd464a783a656a090d6b08`; `8463efecc199c57bba895ffa5ff1e10dc026460a19d74714580a0bc1bd9684ee` |
| Windows x86_64 | `LabUI_0.1.0_x64_en-US.msi` (40,772,751); `LabUI_0.1.0_x64-setup.exe` (31,286,927) | `433fd89494466fd5d93102c1105083aa26fd47a60314db91df727d214b312d35`; `8b586b35197466f4ede3e2c0b6deccc7e19f12ac40fc65735bf8a3330c587d50` |
| Linux x86_64 | AppImage (119,675,384); `.deb` (44,999,418); `.rpm` (44,871,736); pacman `.tar.gz` (44,987,397) | `2f09e75dab60f26ad4b23c98cbb4e48a5a06d1b74887872521a3173aa290894c`; `aa5a7f62e884b63e25dcd75e12c64fd85bcaea8fe1440de519c5c06d16bd5b73`; `c0efb72c3a2a19f8eecd6c0d486379553427a9b5f25f3035f00b6a26312eefc7`; `00e752be46fc0ac268ff50e96da0a1793b29aa32ac76e97c9082f2368932e690` |

Verification of downloaded artifacts:

- macOS arm64 and x86_64 apps are Mach-O executables with
  `Contents/MacOS/labui-desktop`, `Contents/MacOS/labui-engine`,
  `Contents/Resources/onnxruntime/libonnxruntime.dylib` (34–35 MB),
  382 SPA files across `assets`, `font-licenses`, `licenses` and `pdfjs`,
  and 13 writing-standards files; `Info.plist` reports bundle
  `com.labui.desktop`, version `0.1.0`. The `.app.tar.gz` archives contain the
  same 417 entries (including directories).
- Windows outputs are an x64 Windows Installer MSI (WiX) and NSIS PE installer.
  The MSI file table includes `labui-desktop.exe`, `labui-engine.exe`,
  `onnxruntime.dll` (file version `1.23.25.9251033`), the SPA (`index.html`,
  hashed JS/CSS/font/PDF.js assets) and `writing-standards` including
  `nanobubble-paper-writer/SKILL.md` and `references`.
- Linux packages include the sidecar, SPA, writing standards and
  `usr/lib/LabUI/onnxruntime/libonnxruntime.so`; the engine has no ONNX link
  dependency.
- The zero-byte `desktop/binaries/onnxruntime/.gitkeep` placeholder is also
  copied into packages as a harmless cosmetic artifact.
- Arch/PE/MSI inspection was performed on the Linux host; the macOS DMGs/apps
  and Windows MSI/NSIS installers were **not** installed or launched on those
  operating systems. Native install, first-run sidecar resolution,
  Gatekeeper/SmartScreen behavior and tray tests remain required before a
  signed release.

The final local QC before/after the dynamic ONNX switch passed: Rust workspace
190 passed / 1 ignored, desktop 3 passed / 1 ignored, frontend 107 tests
(31 files), Node 35 tests, parity snapshots (lab 66/66, scout 23/23, library
reader 27/27, review 26/26), quick desktop smoke, Specter2 parity
(`dim: 768`, max abs ~1.19e-7) and a Linux AppImage build. During CI, a Windows
test failure traced to a shadowed `rusqlite::Connection` in
`engine/crates/api/src/dashboard.rs` (fixed in `708a71d`), and the macOS bundle
hook failure traced to missing executable permission/logging in
`desktop/scripts/stage-sidecar.sh` (fixed in `a2bef4a`). Earlier failed CI runs
`50417297216` and `50419984076` were superseded by successful run `50422432939`.

## Headless mode / Tailscale

The engine serves the same SPA and API as desktop mode. Keep it bound to
loopback behind the existing private Tailscale Serve setup. Binding to a
non-loopback address requires a token; `--no-lock --allow-writes` is rejected.
Browser cross-origin API requests are rejected. The Rust engine now enforces
Python's `LABUI_ACCESS_POLICY` owner check in headless mode: a configured
policy JSON's `owner_login` must match `Tailscale-User-Login`
(case-insensitively), unforwarded direct loopback requests stay allowed for
local probes, and other requests get 403 with Python's detail message;
missing/invalid policies deny access. This relies on Tailscale Serve stripping
client-supplied identity headers, so keep the app on loopback and never expose
it through Funnel or to a broader tailnet audience; preserve equivalent
owner-only ACL/proxy restrictions. If no `LABUI_ACCESS_POLICY` is configured,
there is no owner-identity check. Standalone desktop mode uses its per-launch
bearer token and ignores this headless policy. If the private proxy forwards
its original Host header, add that exact hostname to `LABUI_TRUSTED_HOSTS`
(comma-separated, no scheme/path/port) in the environment file. Unknown Host
names are rejected to prevent DNS rebinding.

Pre-cutover:

- Preserve the passing 50-PDF parsing baseline; complete remaining original
  screen/workflow fidelity, API/security and release/installer parity gates.
  Library organiser/reader and split review are isolated-workflow-tested.
  See `DESKTOP_REVIEW.md` for the outstanding release risks, including real
  provider reliability, packaging and remaining workflow parity.
- Back up every SQLite DB using SQLite's online backup API, plus paper,
  manuscript and attachment trees. A bare copy of an active WAL database is
  not a valid backup.
- Smoke the Rust engine read-only on a separate loopback port. Confirm
  equipment, writing projects, findings, scout reports and publication PDFs.
- Plan rollback and obtain explicit approval for the service switch.

Only after approval: stop the Python app **and all Python writers**, start the
Rust service on the original loopback port with `--allow-writes`, and verify
phone/iPad access through the unchanged private proxy. The example unit is
`desktop/systemd/labui-engine.service.example`; it is not installed/enabled.

Rollback: stop Rust first, then restart Python; never run both as writers.
The Rust lock only coordinates Rust processes — Python does not honor it.

## Cloud-generation credentials

Cloud providers are optional; retrieval embeddings/reranking remain independently
configured. Start in Settings → **Generation provider & Cloud APIs**. Enter an
API key, endpoint and exact model ID; enable research-context consent only after
reviewing the provider's billing/data policies. Findings-extraction consent is
separate. An explicit “Test model” sends only a fixed short prompt and can incur
an API charge; model discovery alone does not prove inference support.

Keys default to session-only. “Remember” stores them **unencrypted** under
`<library>/.credentials/generation.json` (0700 directory / 0600 file on Unix).
Do not publish/include that directory in diagnostic archives; protect library
backups. OS-keychain storage is not implemented. Keys are never included in
settings responses. Clearing a key disconnects that provider without fallback.
No real cloud-account validation has been performed without owner credentials.
Do not silently substitute a paid provider when local generation is unavailable.

Alibaba Token/Coding Plans explicitly exclude custom application backends;
use regular DashScope API billing, with region/workspace-matched credentials.
See [Alibaba's integration restrictions](https://www.alibabacloud.com/help/en/model-studio/more-tools).
ChatGPT/Claude chat subscriptions are separate from their API accounts.

## Local checks

```bash
cd engine && cargo test --workspace && cargo build
cd ../frontend && pnpm test && pnpm build
cd ../desktop && cargo build
```

`cargo build` in desktop stages the already-built SPA. Frontend changes must
be built before rebuilding/relaunching the desktop shell.

For the Python WebUI, Jinja templates are read from disk while Python modules
stay in memory. After updating WebUI code or templates, restart
`labui.service` (watching readiness) rather than leaving old modules paired
with new templates. Back up active SQLite databases first.
