<div align="center">

# 🔋 PerBlueTage

**The battery level of your wireless devices, right on your Windows desktop.**

A tiny native widget inspired by the macOS batteries widget.<br>
No Electron, no webview: just Rust and the Windows API.

![Rust](https://img.shields.io/badge/Rust-1.88+-orange?logo=rust)
![Windows](https://img.shields.io/badge/Windows-11-0078D4)
![Size](https://img.shields.io/badge/exe-~0.5_MB-34C759)

<img src="docs/modern.png" alt="Modern theme, in dark and light mode" width="560">

</div>

## ✨ Features

- 🖥️ **Lives on the desktop**, behind your windows and out of the taskbar. It stays visible after <kbd>Win</kbd>+<kbd>D</kbd>.
- 🎧 **Bluetooth and USB dongles** in one place.
- 🎯 **Honest readings.** If a device only reports rough levels, you see "Medium", not a made-up percentage. If a battery can't be read, it says so.
- 😴 **Remembers sleeping devices.** Their last known level is shown dimmed.
- 🎨 **A colourful Modern theme**, plus plain light and dark ones, all with adjustable opacity.
- 📌 **Tray icon** with every level in its tooltip.
- 🪶 **Very light.** It sleeps until a device connects or the refresh timer fires.

## 🎨 Themes

Modern, the default, is shown at the top. It follows Windows' light or dark mode.

| Dark and Light | Every state |
|:---:|:---:|
| <img src="docs/classic.png" alt="Dark and Light themes" width="400"> | <img src="docs/states.png" alt="Percentages, coarse levels, charging, sleeping and unreadable devices" width="400"> |

Rings in four segments are coarse levels. A continuous ring is a real percentage.

## 🎮 Supported devices

| Device | How it is read | Shows |
|---|---|---|
| Bluetooth LE devices with a battery service | Standard GATT Battery Service (`0x180F`) | Percentage |
| Bluetooth devices whose battery Windows knows | Windows device property | Percentage |
| Nintendo Switch Joy-Con and Pro Controller | Nintendo HID protocol | Level and charging |
| Logitech Lightspeed receiver `046D:C547` | Logitech HID++ | Percentage or level, and charging |
| SteelSeries Arctis 7 (2019) `1038:12AD` | SteelSeries HID | Percentage |
| USB devices with standard HID battery fields | USB HID standard, listening only | Percentage |

Tested with a Switch Pro Controller, an Xbox Wireless Controller, a Logitech PRO X Wireless and an Arctis 7.
Joy-Cons, classic Bluetooth headsets and the standard HID fields are supported but untested. Switch 2 controllers are not supported yet.

## 🚀 Getting started

You need [Rust](https://rustup.rs) 1.88 or later and the Visual Studio C++ build tools.

```powershell
cargo build --release
.\target\release\PerBlueTage.exe
```

The `.exe` is self-contained, so you can copy just that file to another PC.

Drag the widget to place it. Right-click it or its tray icon for the menu, and left-click the tray icon to show or hide it.

<img src="docs/menu.png" alt="The menu" align="right">

- **Devices:** choose what to show. Hidden devices are not queried at all.
- **Theme and Opacity:** change how it looks.
- **Refresh every:** 1, 5, 15 or 30 minutes.
- **Start with Windows:** no admin rights needed.
- **Move to a safe folder:** moves the program to `%LOCALAPPDATA%\Programs\PerBlueTage`.

Settings are kept in `%APPDATA%\PerBlueTage\settings.txt`.

<br clear="right">

## 🔍 Device not showing up?

Run the console version. It lists every device and explains what each method found:

```powershell
.\target\release\PerBlueTage-console.exe
```

## 🪶 Performance

Measured on one Windows 11 PC:

| | |
|---|---|
| CPU over 25 s idle | 0.5 to 1.5 ms |
| CPU per refresh | about 6 to 20 ms |
| Memory | about 21 MB working set, 4 MB of it private |

## 🧩 How it is organised

| Path | Contents |
|---|---|
| `src/gatt.rs`, `winprop.rs`, `nintendo.rs`, `logitech.rs`, `arctis.rs`, `hidbattery.rs` | One module per way of reading a battery |
| `src/widget/` | The widget, tray icon, menu and settings |
| `src/console.rs` | The console version |

The program only sends battery, name and state requests from public documentation or established open-source projects. It never sends guessed commands.

## 🙏 Thanks

The protocols were understood thanks to these projects. No code was copied from them.

- [Nintendo Switch Reverse Engineering](https://github.com/dekuNukem/Nintendo_Switch_Reverse_Engineering)
- [Solaar](https://github.com/pwr-Solaar/Solaar) and [Logitech's HID++ documentation](https://github.com/Logitech/cpg-docs)
- [HeadsetControl](https://github.com/Sapd/HeadsetControl)
- The Linux kernel HID drivers

## 📄 License

[MIT](LICENSE)

---

<sub>Not affiliated with Apple, Logitech, Microsoft, Nintendo or SteelSeries. Product names belong to their owners.</sub>
