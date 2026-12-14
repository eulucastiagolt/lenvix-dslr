# Lenvix v1.0.14 — Release Notes

Lenvix 1.0.14 adds a per-user Windows installer with virtual camera registration and a Start menu shortcut. Run Lenvix-v1.0.14-windows-x86_64-setup.exe or choose the portable ZIP.

Lenvix 1.0.13 supports private Windows ZIP and Linux AppImage builds with the Canon runtime. Use `--status` to verify its location. Public builds keep libgphoto2 and optional external SDK detection.

Lenvix 1.0.12 detects the official Canon EDSDK 13.21.10 package in the Linux Documents directory on x86-64. The SDK remains optional. Linux camera operation is pending hardware testing.

Lenvix 1.0.10 separates camera input, processing size and virtual output on Windows and Linux. Adjust processing during streaming. Device size changes apply at the next activation. Native processing now persists across restarts.

- Run `bun dev` in PowerShell to build and launch using the MSYS2 UCRT64 toolchain.
- Lenvix verifies USB access before enabling capture and Live View. If the USB interface is unavailable, the app displays the connection error.
- Run `lenvix --device 9 --fps 30` to stream without a desktop interface using a prepared `v4l2loopback` device. Use `lenvix --status` to check the kernel module and device.

## 📦 Downloads & Installation

### Windows x64 (preview)

Extract `Lenvix-v1.0.14-windows-x86_64.zip` and open `bin\lenvix.exe`. Run Install-Camera.cmd once to register the included camera for your user.

### 🐧 AppImage (Universal Linux)
Portable binary that runs on almost any modern Linux distribution:
```bash
chmod +x Lenvix-1.0.14-x86_64.AppImage
./Lenvix-1.0.14-x86_64.AppImage
```

### 📦 Debian / Ubuntu / Linux Mint (`.deb`)
```bash
sudo apt install ./lenvix_1.0.14_amd64.deb
```

### 🎩 Fedora / RHEL / openSUSE (`.rpm`)
```bash
sudo dnf install ./lenvix-1.0.14-1.x86_64.rpm
```

### 📁 Tarball (`.tar.gz`)
Standalone archive with installer script:
```bash
tar -xzf lenvix-v1.0.14-linux-x86_64.tar.gz
cd lenvix-v1.0.14-linux-x86_64
sudo ./install.sh
```

---

## 📋 Prerequisites

On Linux, to enable virtual webcam output in conferencing applications (Google Meet, Zoom, Discord, OBS), install `v4l2loopback`:

- **Ubuntu / Debian / Mint:**
  ```bash
  sudo apt install v4l2loopback-dkms
  ```
- **Fedora:**
  ```bash
  sudo dnf install v4l2loopback
  ```
- **Arch / Manjaro:**
  ```bash
  sudo pacman -S v4l2loopback-dkms
  ```

---

## 🤝 Contributing & Feedback
Issues, bug reports, and pull requests are welcome on GitHub:
👉 [https://github.com/eulucastiagolt/lenvix-dslr](https://github.com/eulucastiagolt/lenvix-dslr)
