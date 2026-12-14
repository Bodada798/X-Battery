<div align="center">

<img src="../assets/app-icon-1024.png" width="88" alt="X-Battery" />

<h1>X-Battery</h1>

<p><strong>Every wireless peripheral's battery, at a glance.</strong></p>

<p>
  Lightweight multi-brand peripheral battery monitor and quick settings utility for Windows<br />
  Single native executable · No admin rights · No background service · Offline with zero telemetry
</p>

<p>
  <a href="https://github.com/youmikk/X-Battery/releases/latest">
    <img src="https://img.shields.io/github/v/release/youmikk/X-Battery?style=for-the-badge&color=4F772D&label=Release" alt="Release" />
  </a>
  <a href="https://apps.microsoft.com/detail/9nrc8hcd4bz7?hl=en-US">
    <img src="https://img.shields.io/badge/Microsoft%20Store-Get%20App-0078D4?style=for-the-badge&logo=microsoft&logoColor=white" alt="Microsoft Store" />
  </a>
  <a href="#requirements">
    <img src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-1E293B?style=for-the-badge" alt="Windows 10 / 11 x64" />
  </a>
  <a href="../LICENSE">
    <img src="https://img.shields.io/badge/License-GPL--3.0-3B82F6?style=for-the-badge" alt="GPL-3.0" />
  </a>
</p>

<p>
  <a href="https://github.com/youmikk/X-Battery/releases/latest"><strong>Download Portable</strong></a>
  &nbsp;·&nbsp;
  <a href="https://apps.microsoft.com/detail/9nrc8hcd4bz7?hl=en-US"><strong>Microsoft Store</strong></a>
  &nbsp;·&nbsp;
  <a href="COMPATIBILITY.en.md">Compatibility</a>
  &nbsp;·&nbsp;
  <a href="../CHANGELOG.md">Changelog</a>
  &nbsp;·&nbsp;
  <a href="../README.md">简体中文</a>
</p>

<br />

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="images/home-dark.png" />
  <source media="(prefers-color-scheme: light)" srcset="images/home-light.png" />
  <img src="images/home-light.png" alt="X-Battery multi-device overview" width="90%" />
</picture>

<p><sub>Monitor mice, keyboards, headsets and controllers across brands, with Light, Dark and System themes</sub></p>

</div>

---

## Why X-Battery

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>Ditch Heavy Vendor Suites</h3>
      Check battery levels across mice, keyboards, headsets and controllers from different brands in one lightweight native app — no juggling four vendor suites or permanent background services.
    </td>
    <td width="50%" valign="top">
      <h3>Always Visible on Your Taskbar</h3>
      Compact taskbar battery strip (dockable on Left or Right, with hover highlight and per-device visibility toggles) displays device icons, percentages and charging status. Automatically hides in full-screen apps; click anytime to open quick view.
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>Quick Controls Built In</h3>
      Switch DPI stages, 1–4 software DPI presets, polling rates and Windows audio / microphone mute right from the tray panel or device page; supported models also expose debounce, sleep, lighting and configuration backup.
    </td>
    <td width="50%" valign="top">
      <h3>48-Hour Charts &amp; Strict Privacy</h3>
      Tracks an independent 48-hour battery history for every supported device and estimates remaining runtime or time to full charge. Routine monitoring and controls work completely offline with zero telemetry.
    </td>
  </tr>
</table>

---

## Screenshots

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="images/detail-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="images/detail-light.png" />
        <img src="images/detail-light.png" alt="Device details and 48-hour battery curve" width="100%" />
      </picture>
      <br />
      <strong>Device Details &amp; 48-Hour Battery Curve</strong><br />
      <sub>Separate charge/discharge segments with real-time drain rate and runtime estimates</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="images/performance-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="images/performance-light.png" />
        <img src="images/performance-light.png" alt="DPI stages and performance settings" width="100%" />
      </picture>
      <br />
      <strong>DPI Stages, Polling Rate &amp; Performance</strong><br />
      <sub>Adjust DPI stages, polling rate, debounce and lighting where supported</sub>
    </td>
  </tr>
</table>

---

## Brands and Device Coverage

> [!IMPORTANT]
> Coverage below lists implemented integrations by category. **Support applies to selected models and connection modes rather than entire product lines, and some newer integrations await hardware verification.** See [Multi-brand compatibility](COMPATIBILITY.en.md) for exact models and capabilities.

| Category | Integrated Brands &amp; Protocols |
| :--- | :--- |
| **Mice** | Logitech, Razer, BenQ ZOWIE, Rapoo, ASUS / ROG, Corsair, SteelSeries, HyperX, Keychron, Glorious, WLmouse, G-Wolves, LAMZU, Ninjutso, Hitscan, Endgame Gear, Finalmouse, NZXT, MSI, VAXEE, Cooler Master, CHERRY, HP, Xiaomi, Redragon, Zebronics, i-Rocks, Darmoshark, Waizowl, CHAOS, RAWM, CROCIRIS, INCOTT, WOB, Valkyrie, Machenike, Lenovo Legion, VGN, VXE, ATK, MCHOSE, AULA, AJAZZ, Dareu, EWEADN, DELUX, Lingbao, HECATE, Pulsar, Scyrox, ThundeRobot, Inphic, NDIY |
| **Keyboards** | Logitech HID++, Corsair, SteelSeries, Alienware, Keychron, Akko / MonsGeek, VGN / VXE, MCHOSE, AULA, AJAZZ, ASUS / ROG, EWEADN, XINMENG, Veekos, CHERRY, Lofree, GANSS, LANGTU, NuPhy, WOBKEY, and generic VIA / QMK wireless keyboards supporting battery queries |
| **Headsets** | Logitech / Astro, Razer, Corsair, HyperX, SteelSeries Arctis / Nova / GameBuds, Sony INZONE / PULSE 3D, ASUS ROG Pelta / Strix Go 2.4 / TUF H3, Audeze, JBL, Jabra, EPOS, Lenovo, AKG, EDIFIER, MOONDROP, ATK, MCHOSE, AULA, XIBERIA, FIFINE, Jieli 2.4 GHz headsets |
| **Controllers** | Sony DualSense / DualSense Edge / DualShock 4, Nintendo Switch Pro / Joy-Con, Valve Steam Controller 2025, NVIDIA SHIELD, Amazon Luna, SInput controllers, Beitong KP40D, 8BitDo, Flydigi, GameSir, MOJHON, ASUS / ROG, and Windows XInput controllers exposing battery status |
| **Standard HID** | Devices exposing standard HID Battery Strength descriptors (battery only) |
| **Bluetooth (Generic)** | Classic, dual-mode and pure BLE / GATT devices whose battery Windows exposes (verifies live connection state via OS APIs without polling device commands) |

> **Full references**: [Multi-brand compatibility](COMPATIBILITY.en.md) · [Protocol research](PROTOCOLS.en.md) · [Rapoo nRF54L catalogue (Chinese)](RAPOO_MODELS.md) · [ASUS / ROG catalogue](ROG_MODELS.en.md)

---

## Download &amp; Getting Started

### Choose Your Edition

| Edition | Download | Highlights |
| :--- | :--- | :--- |
| **Microsoft Store (Recommended)** | [Install from Microsoft Store](https://apps.microsoft.com/detail/9nrc8hcd4bz7?hl=en-US) | Silent daily update check, one-click update with live progress bar, Windows low/full battery notifications and clean uninstall |
| **Portable Build** | [Download from GitHub Releases](https://github.com/youmikk/X-Battery/releases/latest) | Single standalone executable with GitHub Releases update checks, SHA-256 verified one-click self-update, and Windows notifications |

### Three Steps to Start

1. **Connect &amp; launch**: Connect peripherals using a supported mode from the [compatibility guide](COMPATIBILITY.en.md); X-Battery discovers devices and populates battery and settings automatically.
2. **Quick view &amp; controls**: Click the taskbar battery strip or tray icon to open quick view, or double-click for the main window. Left-click any device to expand its inline controls/drawer, or right-click to jump straight to Device Details.
3. **Customize**: Rename devices, override icons, toggle taskbar visibility and set per-device low-battery thresholds in device details; adjust taskbar side (Left / Right), global low-battery threshold, full-charge alerts, theme, language (Follow system / 简体中文 / English), refresh interval and startup behavior in **Settings**.

### Show two devices in one tray icon

Open **Settings → Battery & tray → Tray icon style** and select **Stacked** or **Rings**. Changing the tray style keeps your taskbar settings. To use only the tray icon, turn off the taskbar battery strip on the same page.

- Both styles share the same devices. The top battery maps to the outer ring and the bottom battery to the inner ring. Selecting the device in the other position swaps them. Disconnected devices keep their position in gray.
- A pinned device turns red when low or green while charging. A red dot on the right of the batteries or in the center of the rings indicates another device is low. Each device uses its own low-battery threshold when set.
- Hover to check names and levels, or click to see all devices. Expand a device in quick view to change its tray position, or right-click to open Device Details.

<details>
<summary>View both tray styles and pinning controls (Chinese UI)</summary>

![Stacked batteries and rings for a mouse and keyboard, with a red dot when the headset is low](images/tray-dual.png)

![Choose pinned devices in Settings or change their positions in quick view](images/tray-settings.png)

</details>

### Latest Release `v1.5.21`

- Add battery reads for the exact EVO80 2.4 GHz receiver, with VIA queries and PMO session fallback.
- Add an experimental Semico battery query for the `1A2C:7FFF` receivers reported for AULA S99 and LANGTU GK65.
- New paths include query limits, failure backoff and sample expiry. Charging remains unknown and device-owner validation is pending. See the [full changelog](../CHANGELOG.md).

<a id="requirements"></a>

> [!NOTE]
> **Requirements**: Windows 10 1809 (build 17763) or later (x64). The Windows Dynamic Lighting shortcut requires a supported Windows 11 version and compatible hardware.

---

## FAQ &amp; Details

<details>
<summary>Device battery isn't showing up?</summary>

1. Verify the exact model and supported connection mode (2.4 GHz / wired / Bluetooth) in [compatibility notes](COMPATIBILITY.en.md), wake sleeping devices and click Refresh.
2. Vendor control suites may hold an exclusive handle on HID control interfaces — try closing them and retrying.
3. Models within the same brand or sharing generic receivers do not always share protocols. Submit device details and optional diagnostics via **Settings → About → Device feedback**.

</details>

<details>
<summary>Feature notes: DPI presets, runtime estimates &amp; taskbar behavior</summary>

- **DPI &amp; polling limits**: Hardware DPI stages and software presets (1–4 sorted ascending) are displayed separately; presets never enable writes on read-only devices. Supported Logitech onboard profiles preserve all actual stages including stage 5.
- **Runtime estimates**: Cached or unchanged polls do not fabricate new points; disconnections, long gaps and charge-state transitions start a fresh segment. Coarse levels keep `≈` and display rounded hour/day estimates.
- **Taskbar &amp; minimize**: Limited taskbar width displays only complete items while all devices remain accessible in quick view. Minimizing on close stays in the background whenever either the tray icon or taskbar strip is active.
- **Store updates**: Update notices appear only on Home (never interrupting other pages or hidden windows) and can be checked manually under **Settings → About → Check for updates**. See [Store update notes (Chinese)](store-updates.md).

</details>

<details>
<summary>Privacy, built-in feedback &amp; local data paths</summary>

- **Offline first**: Routine battery monitoring, history curves and device settings run strictly locally with no background telemetry or crash uploads.
- **Account-free feedback**: Official releases include in-app feedback (**Settings → About → Device feedback**) supporting up to 3 screenshots, [device traffic capture](guided-capture.md) and maintainer replies. Optional diagnostics exclude serial numbers, file paths and personal preferences; local feedback history and reply credentials are encrypted with Windows DPAPI. See [PRIVACY.md](../PRIVACY.md) and [feedback service docs](../services/feedback-relay/README.md).

| Local Data | Default Location |
| :--- | :--- |
| Settings | `%APPDATA%/rog-mouse-ctl/settings.ini` |
| Battery history | `%LOCALAPPDATA%/rog-battery/history.tsv` |
| Snapshot cache | `%LOCALAPPDATA%/rog-mouse-ctl/snapshot.cache` |
| Store update record | `%LOCALAPPDATA%/rog-mouse-ctl/store-updates.json` |
| Configuration backups | `%USERPROFILE%/Documents/rog-mouse-ctl/backups/` |

> Directory names preserve legacy paths for upgrade compatibility; settings and history locations can be customized in-app.

</details>

---

## Development

<details>
<summary>Building from source &amp; release workflow</summary>

Install the Rust GNU toolchain and MinGW-w64 GCC (`gcc` on `PATH`):

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu
cargo +stable-x86_64-pc-windows-gnu build --release --locked
```

Run single-threaded regression tests, release build and version checks locally:

```powershell
powershell -File tools/build-release.ps1
```

- Outputs `target/release/x-battery.exe` and `target/release/x-battery-startup.exe` (used only by MSIX `--autostart`).
- Regenerate icon/version resources after edits with `windres -O coff -I assets -i assets/app.rc -o assets/app.o`.
- `Cargo.toml`, `msix/package.props.psd1`, the Git tag and binary self-reported version must match. Pushing a `v*` tag triggers the portable GitHub Release; MSIX packaging and Store submission run via manual workflow dispatch reusing the verified Release binaries.

</details>

<details>
<summary>Interface localization (i18n)</summary>

- `language` in `settings.ini` accepts `system`, `zh-CN` and `en` (`system` queries Windows display language via `GetUserDefaultUILanguage`).
- Bilingual strings live in `src/i18n/catalog.rs` using `tr!` for static text and `trf!` for parameterized sentences (format arguments verified at compile time). Always keep both translations in sync.
- `translate` applies only to known protocol labels and cache notes, never device names, file paths or user input.

</details>

---

## Community &amp; Acknowledgements

Special thanks to the [LINUX DO](https://linux.do/) community and everyone who contributed hardware testing, feedback, and suggestions!

- **[LINUX DO](https://linux.do/)**: Share your experience, report issues and suggestions.
- **[GitHub Issues](https://github.com/youmikk/X-Battery/issues)**: Report bugs, request peripheral support, and follow ongoing updates.

---

## License

- **Source code**: Licensed under the [GNU General Public License v3.0 (GPL-3.0-only)](../LICENSE). Any modified or redistributed versions must be released under GPL-3.0 with corresponding source code.
- **Brand assets**: The `X-Battery` name and visual/icon assets under `assets/` remain all rights reserved by the author. Derivative distributions should replace them with distinct branding.
