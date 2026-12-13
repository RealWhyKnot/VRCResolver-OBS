# VRCResolver OBS Plugin

Stream directly from OBS Studio into VRChat through [VRCResolver](https://vrcresolver.com). Supports live video + audio, audio-only, and looping video or poster streams with live audio.

Runs on **64-bit Windows 10 and 11** with **OBS Studio 30+** (tested on 32.2.2).

## Install

1. Download `vrcresolver-obs.dll` from [Releases](https://github.com/RealWhyKnot/VRCResolver-OBS/releases/latest).
2. Copy it to:
   ```
   C:\ProgramData\obs-studio\plugins\vrcresolver-obs\bin\64bit\vrcresolver-obs.dll
   ```
3. Restart OBS Studio.
4. Open **Tools -> VRCResolver Live...** in the top menu bar.

## Usage

1. Pick a stream mode (**Video + Audio**, **Looping Video + Live Audio**, or **Audio Only**).
2. Click **Check Server Room** to see current bandwidth headroom.
3. Click **Start VRCResolver Stream**. Your `.m3u8` link is copied to your clipboard automatically so you can paste it straight into a VRChat video player.

For **Looping Video + Live Audio**, pick an MP4, WebM, GIF, or PNG/JPG poster, click **Upload Visual**, and OBS will only stream live audio while the server loops your visual.

## Build from source

```powershell
cargo build --release
```

The built DLL is at `target\release\vrcresolver_obs.dll`. Rename it to `vrcresolver-obs.dll` and place it in the plugin folder above.

## Fair use and support

This plugin runs through VRCResolver, which is built for VRChat. Using it outside of VRChat is a gray area, so please reach out at `contact@whyknot.dev` first. When server bandwidth gets tight, heavy usage or non-VRChat abuse is the first thing we revoke (only on affected services).

If you back the project on [Patreon](https://www.patreon.com/RealWhyKnot) and message me, I'm much more willing to grant exceptions for specific use cases since you're helping keep the servers running.

## License

[GPL-3.0-or-later](LICENSE)
