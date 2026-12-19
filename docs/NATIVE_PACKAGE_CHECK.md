# LabUI 0.1.0 package check

**Hold the Windows release.** Both installers opened a blank client window after **Start fresh**. A second launch from the same directory displayed the dashboard.

This check used the original installers from [Desktop CI, a2bef4a](https://github.com/mohannedkhairy/LabUI/actions/runs/50422432939). The runner checked each installer against its SHA-256 checksum before installation. The application code on this branch is unchanged.

| Package | Result |
|---|---|
| Windows x64 MSI and NSIS | Both installed and served the interface twice with a preconfigured library. Both failed the first-run UI check. |
| Apple silicon and Intel macOS 15 DMGs | Both mounted, copied to `~/Applications`, started twice with a preconfigured library, and rendered the dashboard. |

All four packages included the engine, interface, writing standards, and a loadable ONNX Runtime library. The engine stopped when its parent was terminated. These checks do not cover signatures, Gatekeeper, SmartScreen, updates, real model inference, or the macOS setup wizard.

## Reproduce on Windows

1. Install either package on a fresh profile without `HOME` or `XDG_CONFIG_HOME` set. Launch LabUI in a writable directory.
2. Click **Start fresh**. The engine starts, but the white main window has no dashboard controls.
3. End the shell process and reopen it from the same directory. The dashboard appears. An engine console can also appear over the window.
4. Inspect `.config/labui-desktop/config.json` in the launch directory. Both installers saved settings here. Changing the launch directory can cause another setup prompt. A protected working directory can prevent the save.

![Windows screenshots: relaunch on the left and Start fresh on the right, MSI above NSIS](windows-first-run.png)

## Where to investigate

- `desktop/src/main.rs`: synchronous `setup_new` and `setup_adopt` call `finish_setup` → `open_main`. [Tauri's window builder](https://docs.rs/tauri/2.13.0/tauri/webview/struct.WebviewWindowBuilder.html#method.new) documents a Windows deadlock in synchronous commands. Move setup off the UI thread and retest both paths. The exact cause has yet to be verified with a new build.
- `config_path()` falls back to `.` when `HOME` and `XDG_CONFIG_HOME` are absent. Use a stable per-user Windows application configuration location. Test persistence from a different working directory and a standard user account.
- Check `spawn_engine()` for a Windows console window. Retain the stdin watchdog and startup handshake when suppressing the console.

On macOS the app failed to find its interface when launched through the runner's symlinked `/var` temporary path. Tauri rejects symlinked executable paths on macOS. Normal application paths worked on both architectures.

The [native test](../tools/verify_rc.py) and [workflow](../.github/workflows/verify-rc.yml) are isolated on this QA branch. The comparison images came from [run 50431290693](https://github.com/mohannedkhairy/LabUI/actions/runs/50431290693); that run also hit a Windows console encoding error when printing the relaunched window's labels after taking the screenshots.
