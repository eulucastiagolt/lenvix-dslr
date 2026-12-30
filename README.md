# Lenvix

<p align="center">
  <strong>DSLR & Mirrorless Live View and Camera Controls for Linux and Windows</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Language-Rust-orange.svg" alt="Rust" />
  <img src="https://img.shields.io/badge/GUI-GTK4-blue.svg" alt="GTK4" />
  <img src="https://img.shields.io/badge/Backend-libgphoto2-green.svg" alt="libgphoto2" />
  <img src="https://img.shields.io/badge/Webcam-v4l2loopback-purple.svg" alt="v4l2loopback" />
  <img src="https://img.shields.io/badge/Platform-Linux-lightgrey.svg" alt="Linux" />
  <img src="https://img.shields.io/badge/Platform-Windows%20x64%20preview-blue.svg" alt="Windows x64 preview" />
  <img src="https://img.shields.io/badge/License-GPL--3.0-blue.svg" alt="License" />
</p>

---

**Lenvix** connects DSLR and mirrorless cameras to Linux and Windows for live view, camera controls, and tethered capture. Virtual webcam output uses v4l2loopback on Linux and the included Lenvix DirectShow component on Windows.

Drawing inspiration from both **Entangle** (precise camera controls, tethering, and shutter life preservation) and **webcamize** (clean in-kernel `v4l2loopback` streaming), Lenvix delivers an all-in-one studio utility for streamers, creators, photographers, and video calls.

---

## Features

### 🎥 Studio-Grade Virtual Webcam (Linux)
- **Ultra-low latency streaming:** Pure Rust in-memory MJPEG decoding (`zune-jpeg`) and fast SIMD color conversion to `YUYV` written directly to `/dev/videoN`.
- **Wide software compatibility:** Configured with `exclusive_caps=1` so your virtual camera is immediately detected by OBS Studio, Google Meet, Zoom, Discord, Chromium, Firefox, etc.
- **Standby & Disconnect Slate:** Outputs a clean, 16:9 standby frame when the camera is disconnected or idle, ensuring your stream never crashes or shows a broken feed.
- **Aspect Ratio & Framing Control:** Real-time 16:9 native/cropped rendering, digital Zoom (1.0x–4.0x), Pan X/Y adjustments, and horizontal mirroring.

### 🛡️ Smart Collision Avoidance & Dynamic Devices (Linux)
- **Automatic Kernel Conflict Resolution:** If another application (such as OBS Studio) locks `/dev/video9` at a lower or mismatched resolution (e.g., 1080×1080), Lenvix automatically provisions a new clean virtual device (e.g., `/dev/video10`), applies full 1920×1080, and migrates the stream on-the-fly without downtime.
- **Custom `/dev/videoN` Selection:** Type any custom device number or path directly into the device selector.
- **Instant Device Provisioning:** Click the `+` button to create a dedicated virtual output device at any time.
- **Device Status Indicators:** Clearly shows which virtual outputs are active, in-use, or available.

### 📷 DSLR & Mirrorless Camera Management
- **Entangle-Style Shutter Protection:** Connect and tweak camera settings without keeping the camera sensor exposed. The mechanical shutter/mirror only engages when you explicitly turn on **Live View**.
- **Automatic USB Hotplug Detection:** Automatically discovers connected cameras in the background as soon as they are plugged in via USB.
- **Full Settings Tree:** Adjust ISO, aperture (f-number), shutter speed, exposure compensation, white balance, autofocus drive, metering mode, and color profiles directly from your desktop.
- **Tethered Capture & Session Gallery:** Trigger full-resolution RAW/JPEG photo captures stored to your camera card and local session directory with instant thumbnail previews.

### 🖥️ Native Linux Integration
- **Modern GTK4 UI:** Clean, dark-mode friendly desktop user interface.
- **System Tray (SNI):** Minimizes to the system tray (KDE Plasma, GNOME, etc.) to keep streaming in the background without cluttering your workspace.
- **Zero Heavy Dependencies:** Does not depend on heavy CLI wrapper scripts or external FFmpeg processes; uses direct C bindings to `libgphoto2` and Linux V4L2 ioctls.

---

## Installation

### Windows x64 (preview)

Run `bun run build` on the target system. On Windows, `bun run build:windows` creates a portable ZIP and `dist/Lenvix-v1.0.23-windows-x86_64-setup.exe`. Close Lenvix and video apps before installing or removing. Setup needs administrator approval and installs Lenvix under Program Files. It registers the 64-bit DirectShow camera for all users, including elevated OBS. Run Lenvix normally. Uninstall an older per-user edition first to avoid duplicate shortcuts. On Linux x86-64, `bun run build:linux` creates an AppImage. Use `bun run dist` on Linux for all Linux formats with their packaging tools installed.

Extract `Lenvix-v1.0.23-windows-x86_64.zip` and open `bin\lenvix.exe`. Keep the extracted folders together. From PowerShell in the extracted folder, run `.\bin\lenvix.exe --status` to check the Canon EDSDK and libgphoto2 camera lists.

**Windows virtual camera** — Use the installer for elevated OBS. Portable and development builds reuse the system registration if available, otherwise they register the camera for the current user. Restart your 64-bit DirectShow app. Start Live View, turn on Virtual webcam and select **Lenvix** in your meeting app. See the resolution controls below. Use Windows Settings to remove the system installation. `Remove-Camera.cmd` only removes portable per-user registration. Development builds via `bun dev` also prepare the camera.

**Resolution controls on Windows and Linux** — Camera input reports the Live View frame size. Processing controls the crop and size used for effects and preview. Virtual output sets the device size at activation. Automatic uses the processing size, using the last known camera size for Native even before the camera connects (1920×1080 until first detected). While streaming, processing changes take effect immediately inside the active output, with padding to preserve the aspect ratio. Switch the virtual camera off and on to apply a pending device size. A client that retains the previous format may need to reopen the device.

The Windows preview includes live view, camera controls, tethered photo capture, and video recording without microphone audio. Closing the window keeps Lenvix in the Windows notification area by default. Click the icon to restore the window or right-click to toggle the virtual webcam or quit. Disable “Keep running in background when closed” in Settings to exit on close. Settings and logs are stored in `%APPDATA%\lenvix`, and photos go to the `Lenvix` folder in Pictures.

#### Canon EOS cameras

Use the standard Windows camera driver and close EOS Utility before connecting. Obtain the [Canon EDSDK for Windows](https://developercommunity.usa.canon.com/s/downloads/camera-downloads) separately. Lenvix looks in `Documents\EDSDK_v13.21.10_Windows\EDSDK_64\Dll`. For another location, set the absolute path to the folder containing Canon's x64 DLLs before starting Lenvix.

```powershell
$env:LENVIX_EDSDK_DIR = 'C:\CanonSDK\EDSDK_64\Dll'
.\bin\lenvix.exe --status
.\bin\lenvix.exe
```

Select the entry marked `Canon EDSDK` in Settings. ISO, aperture and shutter speed depend on the shooting mode and lens. Photos are transferred to Pictures\Lenvix. From the MSYS2 development environment, `cargo smoke edsdk` runs three Live View cycles with a single connected Canon camera.

#### Other USB cameras

The libgphoto2 backend requires a driver that libusb can access, such as WinUSB. Windows may list a camera through its PTP/MTP driver (`wpdmtp.inf`) even when libgphoto2 cannot open its USB interface. Changing the driver can affect File Explorer and vendor software. See the [libusb Windows documentation](https://github.com/libusb/libusb/wiki/Windows).

To build from source, open the [MSYS2 UCRT64 shell](https://www.msys2.org/docs/environments/) in the repository and run:

```bash
pacman -S --needed mingw-w64-ucrt-x86_64-{rust,clang,gcc,pkgconf,gtk4,libgphoto2,adwaita-icon-theme,nsis}
export LIBCLANG_PATH="$(cygpath -am /ucrt64/bin)"
cargo run --locked
```

Run `bash packaging/windows/build-portable.sh` to generate the ZIP in `dist/`.

After installing those packages, run `bun dev` from PowerShell to select MSYS2 UCRT64 automatically. This command uses Node.js and looks for the project-local toolchain or the standard `C:\msys64` installation. Set `LENVIX_MSYS2_ROOT` to the MSYS2 root for a custom installation.

### Private packages with Canon support

Public builds omit the Canon runtime. For local use, run the matching command from the repository root with the extracted official 13.21.10 SDK. Use UCRT64 on Windows. The Linux script expects an existing x86-64 release binary in target/release.

```bash
bash packaging/windows/build-portable.sh --canon-local "$(cygpath -u "$USERPROFILE")/Documents/EDSDK_v13.21.10_Windows"
bash packaging/appimage/build-appimage.sh --canon-local "$HOME/Documents/EDSDK_v13.21.10_Linux"
```

The scripts verify SHA-256 hashes and place private artifacts in `target/private/`. Keep these out of public releases pending license review. The application checks an explicit `LENVIX_EDSDK_DIR` first (empty disables Canon), then `lib/lenvix/edsdk` next to the bin directory, then Documents. Run the packaged executable with `--status` to verify the loaded path.

### Canon EDSDK on Linux x86-64 (experimental)

Extract the official [Canon Linux SDK](https://developercommunity.usa.canon.com/s/downloads/camera-downloads?tabset-69bdd=9d512) into your Linux Documents directory. Lenvix checks for `EDSDK_v13.21.10_Linux/EDSDK/Library/x86_64/libEDSDK.so` there. The SDK is optional and is distributed separately. The shared library needs libusb 1.0 and the C++ runtime.

For a different location, set `LENVIX_EDSDK_DIR` to the absolute path of the trusted extracted package, its `EDSDK` folder or its x86-64 library directory. Set it to an empty string to disable Canon discovery. Use `lenvix --status` to check enumeration and select the Canon EDSDK entry in Settings. libgphoto2 remains available. Linux camera operation still needs a hardware test.

### Linux prerequisites

You need standard build tools, Rust (edition 2024 / MSRV 1.85+), GTK4, libgphoto2, and the `v4l2loopback` kernel module.

#### Arch Linux / Manjaro / EndeavourOS
```bash
sudo pacman -S base-devel rust cargo git gtk4 libgphoto2 v4l2loopback-dkms
```

#### Ubuntu (24.04+) / Debian (Bookworm+)
```bash
sudo apt update
sudo apt install build-essential cargo git libgtk-4-dev libgphoto2-dev v4l2loopback-dkms
```

#### Fedora (40+)
```bash
sudo dnf install @development-tools cargo git gtk4-devel libgphoto2-devel v4l2loopback
```

---

### Loading `v4l2loopback`

Lenvix manages devices dynamically. When administrator permission is needed, it opens an authentication dialog in the app using the host Polkit service and its agent library. You can also preload the kernel module:

```bash
sudo modprobe v4l2loopback devices=1 exclusive_caps=1 max_openers=30 video_nr=9 card_label="Lenvix Virtual Camera"
```

To load it automatically at boot, create `/etc/modules-load.d/v4l2loopback.conf`:
```text
v4l2loopback
```
And `/etc/modprobe.d/v4l2loopback.conf`:
```text
options v4l2loopback devices=1 exclusive_caps=1 max_openers=30 video_nr=9 card_label="Lenvix Virtual Camera"
```

---

## Streaming without the desktop interface

Prepare a `v4l2loopback` device as shown above, then run:

```bash
lenvix --device 9 --fps 30
```

The stream uses `/dev/video9` and picks up the first supported USB camera. It shows the standby image while waiting for a camera. Press Ctrl+C to stop. Command-line settings apply to this run. Use `lenvix --status` to check whether the module and device are available.

## Building from Source

```bash
# Clone the repository
git clone https://github.com/your-username/lenvix.git
cd lenvix

# Build release binary
cargo build --release

# Run Lenvix
./target/release/lenvix
```

Optional: install system-wide to `/usr/local/bin`:
```bash
sudo cp target/release/lenvix /usr/local/bin/
```

---

## Usage Guide

1. **Connect your camera via USB:**
   - Turn your camera on and set it to **Manual (M)** or **Movie** mode.
   - If your desktop automounts the camera as a storage volume (GIO/GVFS), unmount it so `libgphoto2` can take exclusive control.
2. **Launch Lenvix:**
   - Your camera will appear automatically in the camera selector.
   - Click **Conectar câmera** (Connect Camera) to initialize communication.
   - Adjust ISO, aperture, shutter speed, and white balance from the configuration panel on the left.
3. **Start Streaming:**
   - Click **Live View** to open the shutter and start the real-time preview.
   - Toggle **Webcam Virtual** on.
   - Open OBS Studio, Discord, or your browser, select `/dev/video9` (or the active Lenvix device), and enjoy high-quality video!

---

## OBS Studio Setup Tips

To avoid V4L2 kernel buffer locks when switching resolutions in OBS:
1. In OBS, add a **Video Capture Device (V4L2)** source.
2. Select `/dev/video9` (or `/dev/video10`).
3. Check the box **"Deactivate when not showing"** (*Desativar quando não estiver visível*).
4. Leave the resolution set to **Device Default** (Automático) so OBS adapts seamlessly to any resolution configured in Lenvix.

---

## Architecture Overview

```
                      +-------------------+
                      |   Camera (USB)    |
                      +---------+---------+
                                | (libgphoto2)
                                v
+---------------------------------------------------------------+
|                        Core Engine                            |
|                                                               |
|  +---------------------+           +------------------------+ |
|  | Background Hotplug  |           |     Camera Control     | |
|  | Detection (1.5s)    |           |  Tree (ISO/Aperture)   | |
|  +---------------------+           +------------------------+ |
|                                                               |
|  +----------------------------------------------------------+ |
|  | Image Pipeline: MJPEG -> RGB -> Transform (Zoom/Pan/Flip) | |
|  +-----------------------------+----------------------------+ |
|                                |                              |
|           +--------------------+-------------------+          |
|           v                                        v          |
|  +-------------------+                    +-----------------+ |
|  | GTK4 GUI Preview  |                    | SIMD RGB->YUYV  | |
|  | (MemoryTexture)   |                    +--------+--------+ |
|  +-------------------+                             |          |
+----------------------------------------------------|----------+
                                                     v
                                            +-----------------+
                                            |  v4l2loopback   |
                                            |  (/dev/videoN)  |
                                            +--------+--------+
                                                     |
                                                     v
                                            +-----------------+
                                            | OBS/Zoom/Chrome |
                                            +-----------------+
```

---

## Contributing

Contributions, bug reports, and feature requests are very welcome!
Feel free to open an issue or submit a pull request.

1. Fork the Project
2. Create your Feature Branch (`git checkout -b feature/AmazingFeature`)
3. Commit your Changes (`git commit -m 'Add some AmazingFeature'`)
4. Push to the Branch (`git push origin feature/AmazingFeature`)
5. Open a Pull Request

---

## License

Distributed under the **GPL-3.0 License**. See `LICENSE` for more information.
