# MousePointer 3.0.0

[Online cursor library](https://asunny.top/MousePointer/resources/) · [Download for Windows x64](https://github.com/yuanyue1234/MousePointer/releases/latest) · [简体中文](README.md)

MousePointer manages Windows cursor schemes. Search the online library by keyword, creator or source, then drag a downloaded archive or folder into the app. Preview animated cursors before applying them to Windows.

Built with Rust and GPUI, MousePointer lets you customize 17 cursor roles, drag a crosshair to set the click point and switch schemes by time, weekday or input mode. The desktop interface is in Chinese.

![Scheme editor](docs/screenshots/v3-scheme.png)

## Using MousePointer

Keep the portable executable in a fixed location before enabling file associations or startup. Import a folder, archive or INF file. Hover to preview, select a role to try it, and click ⊕ to adjust the hotspot. Apply the scheme to save changes to Windows. Live size changes affect Windows immediately.

Enable CUR and ANI associations in Settings. In the preview window, Ctrl+C copies the path and Esc closes the window. Animations play by default in the manager. You can disable them for the session in Settings. Inactive windows may pause playback.

Back up %APPDATA%\MouseCursorThemeBuilder and any custom library before upgrading. Run one version at a time.

## Building

Use PowerShell 7 on Windows x64 with Rustup, MSVC build tools and Windows SDK installed. Run from the repository root.

~~~powershell
cargo test --locked --release --manifest-path rust/Cargo.toml --features desktop
./scripts/build_rust_portable.ps1
~~~

The portable executable and SHA-256 files appear in release-assets.
