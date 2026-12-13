# Multi-brand protocol research

[简体中文](PROTOCOLS.md) · [Implemented compatibility](COMPATIBILITY.en.md)

## XINMENG M75

Sources: M75 keyboard Driver Beta 1.0.0.0 `DeviceDriver.exe` (SHA-256 `ff19aa79cde50dd9121875f044752ee53bfe0eba3a4adbe687d2caabbb62d85b`, battery `0x435EB0`, discovery `0x450360`) and hardware on 2026-12-13. Its `config.xml` lists `0C45:8006` wired and `05AC:024F` wireless. The actual receiver is `0C45:FEFE / 2.4G Dongle / bcdDevice 0138 / MI_03` without a Col suffix, `FF60:0061 / 33/33/0`, one unnumbered 32-byte array each way. Only this combination selects the M75 protocol. No new commands target FF59, keyboard inputs, the wired body or other catalog receivers.

Under the receiver lock, send `00 20 01` followed by `00 02` only after a valid level. Zero-pad and set Windows byte32 to `21` and `02` respectively. Strip the zero report ID, require 32 bytes, matching first three bytes and byte31 additive checksum, and reject exact echoes. Battery is byte3 (1–100) of `20 01 00`; require identity bytes 7–10 `45 0C 06 80` for paired `0C45:8006`. Observed 100% and 99%. Tests replay the full 99% reply and reconstruct identity from its observed prefix. Zero can equal an echo; charging, sleep and other firmware remain unverified.

## Flydigi Vader 5 Pro

Sources: [Flydigi Space Station](https://space_station.flydigi.com/) `index-CxBzM9Iw.js` (SHA-256 `14addd46cd44c393cb0ed18dd49fb57835a9c919ebaf6fd5cafc44aea3d3c627`), GPA6 core (SHA-256 `b0f085958776b470ef2db611fe5cfb570f1da6171ee519c42f5fcb9ad4774cae`) and hardware on 2026-12-13. Require `37D7:2401 / Flydigi Vader 5 Pro / MI_02 / FFA0:0001 / 33/33/0` with one unnumbered byte array each way. Send only GET_INFO `00 5A A5 01 02 03`, padded to 33 bytes. Require a 33-byte Windows reply starting `00 5A A5 01 01 00 82 01`, with byte32 equal to the low byte of the sum of bytes 3–31. Byte12 high nibble 0/1 indicates not charging/charging, low nibble 0–10 gives approximate tenths. Observed `0A`; synthetic tests omit the address and recalculate the checksum. Charging transitions, sleep and other modes remain unverified.

The optional system XInput 1.4 `XInputGetCapabilitiesEx` (ordinal 108) supplies only the current slot's VID/PID, observed as `37D7:2401`. Suppress the empty row only for one such connected slot and one matching connected HID with a verified unexpired reading. Missing extension, ambiguity or expired measurements retain the generic display. No slot-order inference, settings migration or history merge. Diagnostics list both sources.

## MCHOSE A7 Pro

[M HUB](https://www.mchose.com.cn/assets/main-BJ5gWLeC.js) (SHA-256 `3338ecadb4c8b976876b224df313b3209dafcb0d42c99f7a6c1e7ce2d3fbbbc3`) lists mouse PID 16 and receivers 4129/4128. The new path is restricted to `5253:1021 / MCHOSE A7 Pro / MI_02 Col02 / FF01:0001 / 65/65/65` with 21-byte Feature 11. It excludes FF0B firmware and uses the inverted `readCommandEntrance` format. Verify link `03` before and after two matching `06` replies, each independently requested with a 120 ms wait. Require downstream `5253:0010`; no settings queries or writes. Only the proven interface uses the dedicated backend; other variants retain the generic 1.5.25 read-only path.

On 2026-12-13, hardware reply `11 F9 AC AD EF FF FA FB F8 FB F6 BD FF BD FF FF FF FF FF FF FF` decoded to firmware 5.4.7.4, flags `09`, 66%, not charging. `mchose_mouse.rs` replays the observations and synthetic mismatches. Other firmware, charging transitions and sleep/wake remain untested.

<a id="ndiy-n1"></a>

## NDIY N1 (`3151:5045` 2.4 GHz receiver)

Based on the user's receiver inventory and the official [QMK v4 driver](https://qmk.top/v4/) ([entry JS](https://qmk.top/v4/js/index.0406f2f2.js) SHA-256 `262BF00883F949215B04502EF1371CD98CF515F6575264DAD5813DA8613056D2`; [device catalog](https://qmk.top/v4/supported-devices.json) SHA-256 `20E2810B53C7F918BBD2C006F88CED4EEC1B608A01FDDD2BB324CE34961557D3`). The catalog lists NDIY-N1 ID 3565 (six-stage firmware) and 3644 (eight-stage firmware); both device entries resolve to NDIY-N1. The 2.4 GHz `3151:5045` receiver is a separate dongle HID interface. The adapter does not infer the connected mouse model from VID/PID or product string alone.

The discovery gate requires `3151:5045`, product string `2.4G Wireless Mouse`, `MI_02 / FFFF:0002 / 0/0/65`, and a descriptor-proven sole zero-ID Feature report. A shared physical-collection lock serializes transactions. Read-only Feature `00 F7` status replies contain a zero Report ID followed by a 64-byte payload: payload[0] is receiver read readiness, payload[2] mouse battery, payload[4] uses 0 for online, payload[5] is downstream send readiness, payload[6] identifies the active downstream type, and payload[8] marks RF boot. Only type 2 (mouse) or 3 (keyboard and mouse), valid 0–100 levels and valid flag bits are accepted. This official status parser does not establish the charging meaning, so charging stays unknown.

When the mouse is online and ready to send, select its route with `00 F6 05` and request identity with `00 8F 00 00 00 00 00 00 70 00`. Reports are zero-padded to 65 bytes; payload byte 7 is the ones’ complement of the low byte of the sum of the first seven payload bytes. Wait for read readiness before retrieving the reply with `00 FC`. Each readiness check is bounded to five polls. Only a little-endian 32-bit ID of 3565 or 3644 in an `8F` reply allows the next online `F7` to supply a level. Boot mode, offline states, echoes, short replies and invalid levels are rejected.

With a receiver present, sleep, busy or failed reads allow a retry on the next refresh, with an automatic interval capped at 10 seconds. Only a valid different model ID triggers a 300-second delay. Successful rounds are spaced at least 60 seconds apart from their start. Intermediate updates preserve the original sample timestamp, with expiry after 120 seconds. State is isolated by path and serial and cleared on removal.

2026-12-13: One N1 was tested on Windows over 2.4 GHz. CLI reads returned 73% and later 72%. After the fix the GUI recorded 72% in its startup second, matching the CLI. Sleep recovery, failed transfers and both model IDs use synthetic frames in tests. Separate hardware verification of both variants, true zero, charging changes, sleep/wake and coexistence with the vendor driver remain pending.

## 1.5.23: AirPods BLE battery, Rapoo `24AE:1205` and HJS S1-V2 config read

- **AirPods / Beats passive BLE battery (#72):** Protocol facts follow [BatteryHub `28657dda1e152dc5f9390a00f3b9c127ed9c604c`](https://github.com/ferloom/Wireless-Device-Battery-Monitor/tree/28657dda1e152dc5f9390a00f3b9c127ed9c604c) (`src/drivers/airpods.rs`, `src/ble.rs`, GPL-3.0-or-later) and AirPodsDesktop `AppleCP.h` (MIT), independently implemented in X-Battery's lifecycle. A passive WinRT `BluetoothLEAdvertisementWatcher` starts only when an independently connected Apple audio device is present (`VID&0001004C` with `PID 0x20xx`, Apple AAP service `74EC2172-0BAD-4D01-8F77-997B2BE0722A`, or AirPods/Beats name; non-audio CoD and non-`0x20xx` Apple peripherals are excluded) and stops immediately when none remain or scan fails. Nothing is transmitted and no kernel driver is installed.
  - Parses Continuity TLV `0x07` (`07 19 01`, little-endian `0x20xx` model) inside Apple manufacturer data `0x004C`. Single-battery models (AirPods Max, Beats headphones) report a single level; dual-bud models use `byte5 bit5` for the broadcasting side and merge left/right/case within 60 s, RSSI ≥ -90 dBm and within 15 dBm of the strongest recent broadcast, bounded to 64 addresses / 10 min.
  - Ten-step levels are marked approximate (`≈`). Main UI shows the weaker active side with its real observation timestamp, expiring after 300 s without online-confirmation renewal and falling back to Windows battery or keeping audio controls. Side/case details appear in anonymous `airpods_ble` diagnostics. Simultaneous connected pairs sharing a PID (or with an unknown PID) refuse ambiguous attribution (`ambiguous_pair`).
- **Rapoo VT9 Pro 4K (#50):** Following BatteryHub `28657dda1e152dc5f9390a00f3b9c127ed9c604c` (`src/drivers/rapoo.rs`) and #50's Windows HID inventory, extends the passive read-only `FF00:0002 / 7/7/0` Input `BB` (`BB B0`) listener to `24AE:1205`. Zero commands are sent; sibling collections such as `10/10/0` are untouched.
- **HJS S1-V2 read-only DPI and polling rate (#78):** Following `getMouseConfigInfo()` in official web driver script `page-26c13b99c2ecfe8e.js`, sends `F0 0E 01 00 2E` (padded to 64 bytes) inside the same 60-second rate-limited read after battery succeeds. After descriptor-proven input report ID checks, validates payload prefix `0E`, stage count 1–6 (byte10), active stage 1–count (byte11), little-endian u16 stages (50–30000, byte12+), and polling rate 1/2/3/4 → 125/250/500/1000 Hz (byte9). Read-only; battery is preserved if config query gets no reply.

## 1.5.22: Liberty 4 NC Bluetooth battery

Pinned sources: [OpenSCQ30 `282fc22521a97f78f12f15e9a403dc27e09214c0`](https://github.com/Oppzippy/OpenSCQ30/tree/282fc22521a97f78f12f15e9a403dc27e09214c0), `a3947.rs`, `a3947/packets/state_update.rs` and shared battery structures; [BatteryHub `e429c70fbb457fae3e95b46f07aaf370cd1e4f97`](https://github.com/ferloom/Wireless-Device-Battery-Monitor/tree/e429c70fbb457fae3e95b46f07aaf370cd1e4f97), `soundcore.rs` / `bt_link.rs`. Both are GPL-3.0 family sources. The implementation uses X-Battery's Rust lifecycle and shared nonblocking Sony Winsock transport without importing upstream runtimes or configuration writes.

Only independently connected Liberty 4 NC / soundcore Liberty 4 NC / A3947 names are admitted. Physical-address PnP vendor services `0CF12D31-FAC3-4553-BD80-D6832E7xxxxx` are tried before standard SPP. Sessions have a ten-second total deadline, two workers and sixteen slots. Queries are spaced 300 seconds apart; failure backoff caps at 1800 seconds. Disconnect removes the slot and invalidates old worker results.

The sole request is `08 EE 00 00 00 01 01 0A 00 02`. Inbound frames require prefix `09 FF 00 00 01 01 01`, the little-endian whole-frame length and additive checksum. Limits are 1024 bytes per frame and 8192 per stream. The state body must contain at least 159 bytes, with a sixteen-character serial at offset16 beginning `3947`. Body0/1 identifies the host bud and TWS connection; body2/3 contains left/right levels and body4/5 charging. Levels 0–5 become approximate 0–100%, FF is absent; charging accepts 0/1, with FF unknown. A disconnected TWS pair reports only the host bud. The main card uses the lower valid side.

The published 159-byte layout places the case at body139; longer layouts omit the case instead of guessing offsets. Per-ear charging and case data appear in anonymous feedback diagnostics. Samples retain their measurement timestamp, expire after 660 seconds and fall back to Windows battery information. Online confirmation cannot refresh protocol samples. The fixture `src/backends/soundcore/a3947-state.bin` comes from upstream's `test_with_known_good_packet` (left2/5, right4/5, case2/5). No feedback-device hardware acceptance has been performed. Font customization and service mode remain separate requests.

## 1.5.22: Bluetooth and exact issue-device paths

An inactive HFP service's Windows connection flag cannot negate independently confirmed Classic / WinRT headset connection. Retain its valid level as a fallback only after device connection confirmation; active sources have priority, conflicts remain unknown, and connected headsets without a battery clear old levels while retaining audio controls.

Protocol sources: BatteryHub [`e429c70fbb457fae3e95b46f07aaf370cd1e4f97`](https://github.com/ferloom/Wireless-Device-Battery-Monitor/tree/e429c70fbb457fae3e95b46f07aaf370cd1e4f97), `rapoo.rs`, `atkhub.rs`, `asusmouse.rs` (GPL-3.0-or-later). Independently implemented transport and validation:

- Rapoo VT9Pro: only `24AE:185A / FF00:0002 / 7/7/0`, descriptor-proven input BB. Passive `BB B0`, byte5=1/2 and byte6=0–100. Never sends a command; excludes `1205`.
- ATK A87 Pro: only `373B:111F / FF60:0061 / 33/33/0`, sole bidirectional Report 0. Query `00 02 96 24`; reply payload prefix `02 96 24`, byte3=1–100, byte4 nonzero=charging.
- SpeedNova: only `0B05:1AD0 / MI_02 / col03 / FF01:0001 / 64/64/0`, sole bidirectional Report 3. Query `03 12 07`; payload prefix `12 07`, byte4=0–100 and byte9=charging; zero without charging is unavailable. Ordinary ROG wired discovery excludes this shared receiver PID, so no Report 0/1 or settings are sent there.

HJS S1-V2 uses its [official web driver](https://hjsdzhi.yjx2012.com/?productName=S1-V2), build `d661af4`, `page-afe418441ed61552.js` SHA-256 `1c5e8b57409b96d3aa16100e8a22e51d42214ff98c2047a758beed0c05eba2e2`. Exact `A8A5:2255 / FF01:0010 / 64/64/0`. Query `F0 30 01 00 2E` padded to 64 bytes: the official transport passes F0 as the output report ID. Prove unique input/output IDs with output F0, obtain input ID from the descriptor, then parse full reply payload byte0=30 and byte7=1–100. Charge flag byte8 has no verified interpretation and stays unknown. This is separate from other brands' 65-byte Report 0 protocol.

The Windows transport strips only the Report 0 slot of unnumbered inputs. Numbered input IDs remain in the complete frame. SpeedNova and HJS validate that ID against the descriptor before removing it and checking the payload length; the HJS input ID need not equal output F0. Regression tests use the actual transport normalization function and cover Report 0, numbered inputs, wrong IDs and short frames.

Active paths revalidate the unique collection, path, product and serial under the channel lock. Success interval is 60 seconds; failure backoff is 300 seconds; unplugging resets the cache. No cached samples are returned. Synthetic protocol and lifecycle tests do not constitute hardware verification.

KZZI K75 receiver identification follows FerrisPulse [`457be39fddfc0f5061bd52c46db587572b35e5e5`](https://github.com/Ferris-echo/FerrisPulse/tree/457be39fddfc0f5061bd52c46db587572b35e5e5), `KzziDeviceHelper.cs`: query `13 05 01 00 02`, exact reply prefix `13 05 01 00 0A 02 00 00 00 00 37 00 01` and sum of the first 19 bytes. Receiver identity never establishes keyboard connection or battery, and no 4A query follows a confirmed K75 fingerprint. Anonymous XInput diagnostics include API return codes, battery type and level only, with no inputs or HID association.

PR #62 additionally revalidates the unique interface and M220 before writes and verifies active index, count and every x/y afterwards. The allowed DPI list matches the backend write range (100–26000 in steps of 50), rather than only current stage X values. The fixed table reports `max_stages=0` to disable adding and removing stages while `stage_editable` still permits X/Y edits. Device acceptance and whole-table readback are still required to confirm writes. PR #68 keeps USB and receiver endpoints separate without pairing evidence.

## AULA SC580SE (M057)

Battery queries were verified on the `248D:5B5F` receiver and the `248D:5B5E` wired mouse. Protocol fields were checked against the official SC580SE driver, installer SHA-256 `300D07D8E2A271AE5D1798A66228F4C9D5545C5994DE788890DD343E6FCCE1F9`. [AULA driver download](https://www.aulacn.com/index/index/search.html?keyword=SC580SE)

- **Battery and charging.** Send `0C 01 20 00 <sequence>` on collection `FF00:0001`, pad to 33 bytes, wait 10 ms and read the same feature report. The reply must match the sequence, `01 10 00` and model `M057`. Counting the report ID as byte 0, byte 21 is 1 when the device is online. Byte 18 gives the battery percentage. Byte 19 indicates discharging (0), charging (1) or full (2). The receiver can return a stale percentage while offline, and a charging mouse can report 100. Use byte 18 only when the mouse is online and discharging.
- **DPI stages.** For an online mouse with sensor ID `0x25` in byte 15, listen for 33-byte input reports on collection `0001:0000` in the same interface group. Stage notifications start with `05 06 01`. Byte 4 is the one-based stage number and byte 5 encodes the DPI value. The six stages on the tested receiver reported 800, 1600, 2400, 3200, 6400 and 10000 DPI. The vendor driver uses the same decoder over USB. Wired stage changes await hardware verification.

## 1.5.21: EVO80 and experimental Semico keyboards

EVO80 protocol facts reference [BatteryHub `e59c846989314d32b8e09a71fcb04bbd7fea5adf`](https://github.com/ferloom/Wireless-Device-Battery-Monitor/blob/e59c846989314d32b8e09a71fcb04bbd7fea5adf/src/drivers/via_dongle.rs), GPL-3.0-or-later. Admission requires `36B0:3002 / MI_01 / FF60:0061 / 33/33/0`, product `EVO80 2.4G` or `EVO80`, a unique management collection, and sole bidirectional Report 0. Other shared-receiver products remain excluded.

Try VIA `08 00 07` twice at most; replies must contain the same prefix and 1–100 percent. Fall back to PMO `AA 10/30/11 00 00 18` for session start, battery read and exit; replies must echo the command and carry `55` at payload byte7, with battery at byte8. START is retried once. EXIT is sent even after a failed START/read; an unconfirmed EXIT gets one further send and suppresses publication. Only a confirmed protocol is reused, and failure clears that hint. Charging remains unknown.

Experimental Semico facts reference [Octans `14f31a9f9bbd1cf9f6e7e41e569e6aa9142a7b65`](https://github.com/s0ng1v/Octans/blob/14f31a9f9bbd1cf9f6e7e41e569e6aa9142a7b65/engine/family_request.c), GPL-3.0-only. Issues #59 (AULA S99) and #56 (LANGTU GK65) report `1A2C:7FFF / FF01:0001 / 65/65/0`. A unique collection and sole bidirectional Report 0 are required before sending padded `00 AA 55 CC 33 0E`. The stripped response must match that prefix, contain 1–100 at byte5 and 1–3 at byte6. Echoes, offline, short and invalid replies are rejected. Charging and exact keyboard model are not inferred.

BatteryHub explicitly lists `1A2C:7FFF` as unconfirmed; Octans's table and parser do not establish hardware support for S99 or GK65. Synthetic protocol tests are not hardware acceptance. Correct levels, charging, sleep and vendor-software/input coexistence await device-owner testing.

Reads revalidate the current interface, product and serial under the channel lock. Successful queries are at least 60 seconds apart; failures back off 300 seconds. Cache state is isolated by interface instance and cleared on unplug. No cached reading is republished; samples expire after 120 seconds. Queries and exits use the existing anonymous diagnostics and communication capture.

## 1.5.20: issue #48 Magic Trackpad 2 Bluetooth battery

Pinned reference: [MagicTrackpad2ForWindows v2.3 / `3392291af4814efb33d0d2b8b99948eca33a77a1`](https://github.com/vitoplantamura/MagicTrackpad2ForWindows/tree/3392291af4814efb33d0d2b8b99948eca33a77a1), `AmtPtpHidFilter/Battery.c` and `Device.c`. The driver reads Input `90` over Bluetooth and publishes validated percentages as `DEVPKEY_Bluetooth_Battery` and `System.Devices.BatteryLife` on the physical device node. The original imbushuo driver does not implement this Bluetooth publication path; issue #49's USB `05AC:0265 / FF00:0014` reader does not replace it.

X-Battery uses its generic Bluetooth reader, falling back to `System.Devices.BatteryLife` only when the primary property is absent. An invalid primary value is not masked by a secondary cached value. Addressless HID battery nodes can resolve through their real HID ancestry to the first Bluetooth node, with a 16-level bound and rejection of cycles, missing nodes and other transports such as USB / PCI / ROOT. Ancestry takes priority over the existing unique nonzero container fallback. Anonymous diagnostics add an `ancestor_linked` count. Existing connection checks, disconnected-node filtering, value validation, sample times and per-device isolation remain in effect.

A compatible driver that publishes Bluetooth battery data is required (v2.3 was reviewed). X-Battery does not install drivers, consume touch input or open the driver's administrator control device. Tests use synthetic device trees and properties for association, two devices, disconnection, absent/invalid values and traversal bounds; issue #48's hardware has not been validated.

## 1.5.18: Sony MDR Bluetooth battery

Pinned protocol references: BatteryHub [`829aaf2f84895d19dd862cbfea503090c57c4fd7`](https://github.com/ferloom/Wireless-Device-Battery-Monitor/tree/829aaf2f84895d19dd862cbfea503090c57c4fd7), `sony_mdr.rs` / `bt_link.rs`; MIT [SonyHeadphonesClient / libmdr `6d6296ad48e02d58a9d1eb65a6f546a3a8069824`](https://github.com/mos9527/SonyHeadphonesClient/tree/6d6296ad48e02d58a9d1eb65a6f546a3a8069824), `ProtocolV2T1.hpp` / `HeadphonesV2.cpp`. Rust transport, parsing, lifecycle and tests are independently implemented.

RFCOMM services: legacy `96CC203E-5068-46AD-B32D-E316F5E069BA`, newer `956C7B26-D49A-4BA8-B03F-B17D393CB6E2`. Frames use `3E/3C` delimiters, type, alternating sequence, four-byte big-endian payload length, payload and an eight-bit sum. Reserved `3C..3E` bytes escape as `3D` plus the byte with bit4 cleared. Type `0C` carries data and `01` acknowledges with the next sequence. Only protocol-info `00 00`, battery queries and ACKs are sent.

| Protocol | Query / reply | Battery payload |
| --- | --- | --- |
| Legacy | `10 00 / 11 00` single; `10 01 / 11 01` sides; `10 0A / 11 0A` case | Percent and charge per component |
| Newer | `22 00 / 23 00` single; `22 01 / 23 01` sides; `22 02 / 23 02` case | Same fields; threshold types `08/09/0A` add 1/2/1 threshold bytes |

Charge codes 0/1/2/3/FF map to not charging/charging/unknown/full/unknown; full never overwrites percentage. Single-device 0% is valid. Following upstream, zero on sides/case means unavailable, and FF is a missing side. The weaker valid ear supplies the main level; case never replaces it. Side/case details currently appear only in anonymous diagnostics, with one headset card in the UI. Length, checksum, binary sequence, ranges and threshold ranges are validated; notifications and malformed frames cannot satisfy queries.

Admission requires a live system connection plus an exact MDR service or Sony VID054C audio-service/class evidence. Names alone never admit devices, and known controller classes are excluded. Addresses isolate devices while existing Bluetooth keys persist. Names select query order: WF/LinkBuds try sides first; headbands query only single-device battery, avoiding upstream #1160's erroneous earbud interpretation. New services are preferred; advertised services restrict the attempted set. Valid MDR readings take priority, with Windows fallback on failure/expiry, and missing Windows battery does not prevent a query.

Queries start at most every five minutes per device, backing off to 30 minutes on repeated failures. Temporary workers are bounded to four and cache slots to 32. Nonblocking connect allows 2.5 seconds, sessions seven seconds and a device attempt fourteen seconds total. Partial writes, bounded streams, one outstanding request and ACK-gated sequencing are handled; sockets close after attempts. Disconnect evicts the slot and generation tokens discard late results. Samples retain their actual timestamp and expire after 660 seconds; PnP confirmation cannot extend them. Results appear on the next ordinary Bluetooth poll, usually within 30 seconds.

Evidence: BatteryHub [#868](https://github.com/ferloom/Wireless-Device-Battery-Monitor/pull/868) reports WH-1000XM5 on Windows 11 with a complete 15% frame replayed by our tests; commit `2b5ed56` reports WF-1000XM5 left94/right97/case93, reconstructed in our tests. libmdr also has a WH-1000XM3 capture directory, which is not this project's hardware acceptance. Windows loopback tests exercise socket IO/deadlines/closure, not real RFCOMM. XM3/XM4/XM6, other firmware, playback, multipoint, official-app contention and Store deployment remain subject to hardware validation.

## 1.5.18: issues #36 / #37

### AULA SC580

Protocol references: BatteryHub `7f78da506cb7bb12904d1a8e988191854e781ede`, `src/drivers/aula_sc580.rs`, and the original [noonomyen/aula-sc580-cli protocol document](https://github.com/noonomyen/aula-sc580-cli/blob/4820c99b38b1a1288784842b64fcd4a59f09db9d/PROTOCOL.md). The Rust adapter is independently implemented from protocol facts, without copying the original implementation.

- Receiver `089D:062F`, cable `088D:062E`; only `FF02:0000 / 33/33/0` with descriptor-proven sole bidirectional unnumbered Report 0 and an unambiguous management collection. Separate from EWEADN S9's `FF01:0010 / M156`. This M137 query is specific to the SC580. See the SC580SE section above for M057.
- Sends only `00 30 00 01 00 ...` device-info queries. After removing the Windows zero report slot, require exactly 32 bytes, header `30 00 01 0B`, identity `M137`, online byte14 = 1, and byte31 = the wrapping sum of bytes4..30. Byte13 is 0–100%; byte12 is 0 discharging, 1 charging or 2 full. Full does not overwrite the percentage.
- Name becomes SC580 only after identity validation. Every read rechecks the interface and descriptor; physical instances remain separate. Polling is capped at 60 seconds and samples expire after 120 seconds. Sleep, offline and invalid replies do not renew samples. No DPI, polling-rate or firmware writes.

The original project reports a wireless 72% trace and wired queries. Our tests reconstruct the documented prefix and checksum with zero padding; omitted source bytes are not represented as a complete capture. Matching-device hardware, sleep/wake and vendor-software coexistence remain unverified here.

### Bluetooth battery subnodes

Battery-bearing service/audio nodes without their own Bluetooth address can use a bounded real HID ancestor chain to the first Bluetooth node, or a valid nonzero Container ID that uniquely identifies one Bluetooth address. `System.Devices.BatteryLife` is read only when the primary Bluetooth property is absent. Missing, invalid and ambiguous containers do not borrow another device's battery; names are not association keys.

Explicitly disconnected nodes are excluded. Connected battery nodes take priority over nodes with unknown status; conflicts within the selected tier remain unknown. Final connection checks still require classic Bluetooth, WinRT or PnP evidence. Unchanged cached levels retain their original measurement time. Feedback appends the last background poll's anonymous report, capped at 4096 bytes, with node counts, container links, ignored/invalid values, levels and skip reasons. It contains no names, MACs, container GUIDs, instance paths or raw errors, and opening feedback starts no additional query.

Issue #36 contains a HID inventory only, so the exact WH-1000XM6 failure remains unconfirmed. The MDR path above supplements these generic fixes; neither synthetic regressions nor implementation establish XM6 hardware acceptance.

## 1.5.17: further BatteryHub protocol integration

### Issue #30 / #34 / #35 additions

- MAX102: BatteryHub's pinned `sonix.rs` lists `342D:E537`. Admit only `MAX102-2.4G`, a unique `FF60:0061 / 33/33/0` collection and descriptor-proven Report0 both ways. Send `00 20 01 00 ... 21`; require exactly32 payload bytes beginning `20 01 00`, byte3 level1–100. Zero means offline, not fresh0%; reject exact request echoes. Charging is unknown. Exclude this PID from generic VIA; leave `0001:0000` untouched. Polling cap60s, sample lifetime120s.
- Logitech: Solaar `e7304c4c451cc9bb4f206a914844525e67856a28`, `hidpp20.py / estimate_battery_level_percentage`, supplies the HID++ `1001` calibration curve. Use bounded linear interpolation, label `≈`, reject outside3000–4500mV, suppress estimates while charging. Exact `1004/1000` percentages retain priority. The G903 issue lacks raw voltage payloads, so hardware confirmation remains pending.
- K99 V3: BatteryHub `mchose_glw.rs` and FerrisPulse `457be39fddfc0f5061bd52c46db587572b35e5e5` (`MchoseDeviceHelper.cs`, `docs/HARDWARE_PROTOCOLS.md`) document command05. Send `00 55 05 00 38 38 00 00 00 ...`; require64 payload bytes, `AA 05 00`, size/offset `38 00 00 00`, and additive checksum of bytes4..63. Byte40 lower seven bits hold capacity; the high bit means external power, when K99 values can freeze. Suppress the percentage and leave actual charging unknown. Retire command03 byte8 as a battery field. Keep exact `MCHOSE K99 V3 2.4G / 3837:3033 / MI_01 / 0001:0000 / 65/65/0` admission; no additional models/transports. Polling cap10s, sample lifetime120s.

Fixtures are synthetic protocol regressions, not hardware acceptance. Reads recheck admission and preserve separate receiver instances; failures never renew battery age. Tests cover malformed/echoed frames, frozen powered values and recovery.

Protocol reference: Wireless-Device-Battery-Monitor revision `7f78da506cb7bb12904d1a8e988191854e781ede`, `src/drivers/nuphy.rs`, `rainy75v2.rs`, `endgame_we.rs`, `compx.rs`, `aula.rs` and `mchose_x9.rs`. Interface reports: issues #1126, #621 and #933; V9 Turbo contribution and upstream hardware report: #1055. The Rust implementations retain X-Battery's per-instance isolation rather than importing upstream model-wide state.

| Path | Admission and query | Reply rules |
| --- | --- | --- |
| NuPhy WH80 `19F5:A011` cable / `8F01` receiver; Kick75 IO `19F5:2620` receiver | `0001:0000`, capacities `65/65/0`, descriptor-proven Report 0 in both directions; `00 55 05 00 21 01 20 00 00` plus padding | Exactly 64 payload bytes after the zero slot; `AA 05 00`, `01 20 00 00`, payload additive checksum; byte8 lower seven bits 0–100 and high charging bit. Coarse ten-point levels display `≈` |
| Rainy75 V2 `36B0:3071` receiver / `3075` cable | `FF60:0061`, `257/257/0`, Report 0; `00 BE BB 04 ED` plus padding | At most 256 payload bytes; `BE BB`, complete embedded length 6/10/14 and terminating `ED`; trailing padding is optional. 1–100 percent, state 0 battery / 1 full / 2 charging. Full never overwrites the actual percentage |
| Endgame Gear WE `3367:1961` | Same interface group: `FF02:0002`, `0/0/17`, Feature 08 TX; `FF01:0000`, `17/0/0`, Input 09 RX. Both reports independently proven | Exactly 17 bytes, `09 04 00`, data length 2, frame sum `55`, percent 0–100, charge 0/1. Open and drain input before one query; at most 32 replies within 800 ms; never borrow another receiver's input |
| MCHOSE G98 V2 / Pro `41E4:2004` | `FF02:0002`, `20/20/0`, Report 13, exact generic MCHOSE receiver product names | Model tokens `0A0000000018` / `0A0000000003` must match before and after the battery read; existing BY parsing, no settings writes |
| MCHOSE V9 Turbo `3837:600D` | `FF90:0001`, `64/64/0`, bidirectional Report 55; `55 65 01` | 02 supplies percentage, 03 charging only, 1A offline. Unknown states and 04 do not fabricate full battery |

NuPhy, Rainy75 V2 and WE use separate instance keys even for equal serials or model names. Admission and descriptors are rechecked before reads; an inaccessible sibling blocks WE pairing. They participate in feedback diagnostics, a 60-second polling cap and 120-second sample lifetime. Silence cannot renew battery age. WE preserves the old same-path table adapter's key for preferences.

G98 Pro `258A:01BB` is deferred: upstream #977 supplies an 83% battery frame and a first-query loss observation, but no model identity reply. Its implementation labels the generic product `Gaming Keyboard` as G98 Pro by PID. This shared PID retains the existing Z75S identity gate in this change.

Validation limits: the NuPhy cable WH80 observation is an upstream report about the original project, not this project's hardware test. Its receiver and Kick75 IO remain unconfirmed. Rainy75 V2 issue #1126 contains both successful percentage reports and later refresh complaints; repeated-query tests do not establish hardware recovery. WE sources disagree about model naming, so only exact product names select XM2we/OP1we; otherwise the name remains WE Series. Fixtures use published fields and synthetic frames, not hardware acceptance. No OpenMouse AGPL implementation was imported or translated.

## 1.5.18: additional MCHOSE receivers

Protocol facts are pinned to [Wireless-Device-Battery-Monitor `7f78da5`](https://github.com/ferloom/Wireless-Device-Battery-Monitor/tree/7f78da506cb7bb12904d1a8e988191854e781ede), files `aula.rs`, `mchose.rs`, `mchose_a5.rs`, `mchose_g3.rs` and `mchose_modern.rs`, and the cited VigilWatt MCHOSE hardware notes. The adapters are independently implemented; upstream VID/PID-wide state, cable-implies-charging and long-lived cached readings are not imported.

- BY `41E4:2001` additionally accepts bidirectional 20-byte Report `13` on `FF02:0002`. Exact product strings, renewed model identification and an unambiguous collection remain required. The FF04 `0/0/8` feature mailbox receives no command. K99 V2P feedback lacks matching interface/model replies, so its retail name alone does not establish a fix.
- 4D adds `3837:101C/102C/102D` and cable `3837:4028`, retaining Report `4D/64` descriptor/reply checks. Existing A7/V7 descriptor exceptions are not extended. Cable PID does not imply charging.
- G3 V2 / Pro: `3837:4245/418C`, `FF01:0010`, sole unnumbered input/output reports with 65-byte Windows capacities. Output is `00 55 30 A5 0B 2E 01 01 01` plus zeros. After the zero report slot is removed, a 64-byte `AA 30` reply carries percentage 1–100 at byte8 and known charge values 0/1 at byte9. One second and 32 frames bound the query. Silence produces no new sample. Upstream G3 V2 validation is not project hardware acceptance.
- First-generation A5 Pro / Pro Max: receivers `2023:F013/F015/F018`, cables `F017/F019`, FFFF collection, independently proven Feature `0/65`. Only `00 00 00 02 02 00 83` plus zeros is sent. Reply markers `A1` and `00 83` precede charge and percentage. Zero, FF and values above100 are rejected rather than clamped; unknown charging remains unknown. AX5 `2023:F024` uses the separate exact admission described under issue #29 below.
- Realtek: `3837:1001/100A/1012` and A5 V2 `41E4:1101/1102`, FF01:0001 with Feature capacity65. Only independently proven reports `12/65` and `11/21` are queried, in that order. Command F9 uses inverted fields. Payload VID, model constraints and percentage are checked; A5 V2 additionally requires model `1101/1102/100C`.
- First A5 Ultra / G3 Mouse 8K: shared `0BDA:4762` requires exact product `A5 Ultra`, `MCHOSE A5 Ultra` or `g3 mouse 8k`, ignoring case/outer whitespace. `3837:100C` uses this path only for exact `A5 Ultra`, disjoint from the existing A5 V2 reader. Only proven `11/21` is used, requiring payload VID `0001/0BDA` and model `4762`. Tests include upstream #1135's published 15-byte reply; other fixtures are mainly synthetic. AX5 ProMax with unconfirmed identity fields is excluded.

The new Feature reader allows at most three status requests per report within a shared 1.8-second budget and rejects late successes. New G3/Feature backends default to a 60-second background interval and 120-second sample lifetime; failed reads do not refresh timestamps. HID instances stay separate, with collection/descriptor revalidation before I/O. Cable and receiver are not merged without reliable physical association. No DPI, polling-rate, pairing or configuration writes are added.

K99 V3 was subsequently corrected using model-specific evidence as described above; feedback-device confirmation is still pending. All new paths need matching-device Windows descriptor, sleep/wake, charging and vendor-driver coexistence acceptance.

### 1.5.18: issue #29 MCHOSE AX5

[#29](https://github.com/youmikk/X-Battery/issues/29) reports `2023:F024 / MCHOSE AX5 2.4G`; only the `FFFF:0000` collection among seven HID collections has `0/0/65` Feature capacities. Original BatteryHub [#229](https://github.com/krisgfx9/Wireless-Device-Battery-Monitor/issues/229) / [#1151](https://github.com/krisgfx9/Wireless-Device-Battery-Monitor/issues/1151) corroborate the identity and interface 2. These are enumeration records, not successful battery captures.

Pinned sources: [Klegus/mchose-macos `7fd17a6`](https://github.com/Klegus/mchose-macos/tree/7fd17a6664c59053de75facee3ee2fce7d631eea), `README.md` and `mchose_config.py`, document the Ver2066 driver table, AX5 F024, interface 2, 65-byte Feature0 transport and A1 success marker. [Mightling/vigil-watt `81660ff`](https://github.com/Mightling/vigil-watt/blob/81660ffd7dd6a1bce3d70732108b21c430ebd7c2/src/VigilWatt.Core/Plugins/Mchose/MchoseMouseCodec.cs), its A5/AX5 ID table, `BuildA5BatteryQuery` and `TryParseA5`, specify request `00 00 00 02 02 00 83`, full Windows-frame charge byte7 and percentage byte8. The former tested A5 Pro + 4K and lists AX5 testing as pending; the latter's codec tests do not establish AX5 hardware acceptance. Variant labels differ between sources, so the actual product name is retained without inferring Pro / Pro Max from PID.

Admission requires `2023:F024`, exact `MCHOSE AX5 2.4G` (ignoring case/outer whitespace), a unique hardware-path `MI_02` field, `FFFF:0000 / 0/0/65`, and descriptor-proven Report `0/65`. A second same-usage collection in the interface group blocks admission even if its name or capacity differs; separate receivers remain independent. Reads revalidate collections and report capability and reuse LegacyA5 query/reply checks: `A1`, `00 83`, percentage 1–100, charging 0/1 as false/true and all other charge states unknown. Upstream's full-state enum 2 never changes the percentage. At most three queries share a 1.8-second budget; late valid replies, request echoes, truncated frames, wrong commands and 0/FF/out-of-range values are rejected.

Battery only: no DPI, polling-rate or configuration writes, adjacent IDs, bootloaders, cable variants or `0BDA:4762` AX5 ProMax support is added. New tests cover reported collection selection, exact admission, receiver isolation, report proof, retries and late replies using synthetic data. Actual descriptor availability, battery changes, sleep/wake and vendor-driver coexistence still require issue #29's device retest.

## Adaptation evidence and validation

This section covers selected protocols; the full device scope is in [compatibility](COMPATIBILITY.en.md). Implementation, synthetic tests, upstream hardware observations and this project's hardware validation are separate evidence levels. VigilWatt sources are pinned to `c97adc389b60b0e945a62cddacbaaace39887723`; the model sections below retain specific sources and HyperX cross-checks. Unrecorded firmware versions do not establish compatibility across firmware. See [third-party notices](../THIRD_PARTY_NOTICES.md) for license terms.

| Device and mode | Upstream evidence | Project validation and remaining checks |
| --- | --- | --- |
| GANSS GS3104T-Pro receiver `05AC:024F` | Full 97% VigilWatt capture; exact receiver product string independently recorded in a Linux commit message | Implemented; capture replay, synthetic corruption/boundary cases and instance isolation. Local hardware, full descriptors, 1%, sleep, firmware variants and driver coexistence remain unverified. |
| HyperX Cloud Alpha Wireless receiver `03F0:098D` | Multiple Windows implementations establish interface, capacities and commands | Implemented; synthetic replies, echoes, existing-model and multi-device regressions. Local hardware, per-report descriptors, true zero, charging percentage freeze, power-off caching and driver coexistence remain unverified. |
| LANGTU T98 receiver `1A2C:8FFF` | One-unit Windows interface observations, 78/87/FF prefixes and sleep observations | Implemented; reconstructed prefixes and synthetic parser/lifecycle cases. Local hardware, descriptors, firmware variants, zero, identical receivers and driver coexistence remain unverified. |
| CHERRY PIXIU75 USB `046A:01E2` / receiver `046A:01E4` | Windows interface records and comparison with the official application | Implemented; reconstructed prefixes and synthetic parser, transport and MX Pro regressions. Local hardware, zero, long sleep, multiple instances, charging and cross-mode identity remain unverified. |
| THUNDEROBOT ML903 NearLink Se receiver `369B:0234` | Recorded 35% prefix, 27% readings, power-off silence and recovery observations | Implemented; prefix replay and synthetic cases. Actual descriptors, firmware variants, charging, identical receivers and official-software coexistence remain unverified. |
| AKG N9 Hybrid receiver `0ECB:20D9` | Complete 62-byte 50% frame and six natural polls at 100% | Implemented; recorded-frame replay and synthetic fragmentation, ACK, stale-tail and instance cases. Local hardware, sustained discharge, power-off and official-software concurrency remain unverified; no transaction ID distinguishes late results. |
| Betop Kunpeng 20 `20BC:5159/5158` | Wireless 39% and wired 78% prefixes | Deferred and disabled; isolated research tests are not a production module. Input-collection boundaries, cached broadcasts after power-off and reliable XInput slot-to-physical-instance association remain unresolved. |

### Guided capture

[Guided capture](guided-capture.md) observes existing communication for a discovered device and adds timed markers for normal use, charging, power-off and recovery. It does not probe unsupported devices. Nonempty recordings are attached by default when the user submits feedback; attachment can be disabled before submission, and public issues provide a download link. Capturing a frame does not establish its meaning.

### Admission criteria

1. Pin the upstream revision and specific source files. Record connection mode, interface fingerprint and verified fields; a VID/PID catalog alone is insufficient.
2. Identify the source of every recorded frame. Reconstructed padding, modified frames and fake transports remain synthetic evidence.
3. Validate malformed frames, unknown fields, silence and disconnection separately. Failure must never become 0%, and reusing an old sample must not renew its timestamp.
4. Validate identical devices, mixed brands, unplug/reconnect, sleep and official-software coexistence on hardware.
5. Before enabling Betop, obtain wireless collection descriptors, complete power-off/on captures and reliable XInput linkage. Do not infer slots from enumeration order, model or battery level, or suppress unrelated controllers.

## Inphic IN9

Sources are VigilWatt revision `c97adc389b60b0e945a62cddacbaaace39887723`, `docs/hardware/brands/inphic.md` section2, `InphicIn9Codec.cs`, `InphicIn9Plugin.cs`, `InphicIn9CodecTests.cs`, and the contributor's [public capture notes in issue40](https://github.com/evren-oct/vigil-watt/issues/40). The notes record `MI_01 Col04 / FF00:0001 / in=0 out=0 feat=33` and `SET_REPORT wValue=030C wIndex=1 wLength=33`. Complete pcapng files remain upstream-local; a complete raw descriptor is not public. Sole Feature ID `0C` is a runtime admission rule awaiting hardware verification here.

The fixed refresh is `0C 01 20 00 <sequence>`, zero-padded to33 bytes. Sequences cycle1–255. Repeated values can leave an empty register, so each round writes, settles30ms and reads; an invalid reply permits one new-sequence retry after500ms, followed only by80/160ms delayed reads. Failed writes never fall back to cached reads. Limits are two writes/four reads,400ms per transfer and a3.2-second round budget; late results are discarded. Handle opens, enumeration and kernel cancellation completion are not hard real-time guarantees. Successful rounds are spaced at least10 seconds apart; failures back off10/20/40/60 seconds.

The complete upstream discharging fixture `0C012000010110004D3930393401002514FF5100FF010000B7B76238FFC767096D` means81%. The charging fixture `0C012000030110004D3930393401002546FF6401FF01000032963238FFC767096D` contains `[18]=100,[19]=1,[21]=1`, with a placeholder percentage. Parsing requires33 bytes, header `0C012000` and `[8..13]=M9094`. `[19]=1` publishes charging only; `[19]=0/[21]=1` permits1–100% discharging samples. Other states clear old data. Neither `[21]=3` alone nor another wired device establishes charging. Unknown-state and non100 charging-percentage vectors are synthetic, not recorded firmware behavior.

Byte4 is a written register field, not a wireless transaction nonce. Upstream reports that the receiver can return cached readings after mouse power-off; this adapter cannot establish mouse power state or guarantee freshness of a well-formed reply. Sequences/backoff are per instance and cleaned after interface disappearance. During a successful round's cooldown, repeated publications preserve its original measurement time; an actual query failure stops cached publication. Current path/serial and descriptor checks gate transfers; the existing raw capture and communication trace paths are reused.

Only the two complete frames above are recorded fixtures. Malformed frames, empty registers, zero values, retries, deadlines, multiple devices and GUI state transitions are synthetic regressions. Hardware acceptance must cover cold starts, repeated starts/sequence collisions, dual receivers, charging/unplugging, sleep/wake, same-path reconnection, firmware differences and official-driver coexistence.

## MOJHON GALE2

Sources are VigilWatt revision `c97adc389b60b0e945a62cddacbaaace39887723`: [Mojhon hardware notes](https://github.com/evren-oct/vigil-watt/blob/c97adc389b60b0e945a62cddacbaaace39887723/docs/hardware/brands/mojhon.md), `MojhonCodec.cs`, `MojhonPlugin.cs` and `captures/mojhon-vendor-frames.jsonl`. Upstream supplies Windows interface/descriptor observations, USBPcap records and charging/discharging comparisons with the official assistant. Local transport and lifecycle integration are independently maintained.

Admission requires `E2B7:122C / MI_02 / FFAB:0001` and sole unnumbered 65-byte input/output reports. Read requests are `00 A5 04 <register> <checksum>`, padded to capacity. Only `E2` identity and `04` battery are queried. The checksum sums the protocol frame excluding its final byte, the Windows zero ID slot and trailing padding. `C4_SERVER` and `C4_DONGLE` are identity/catalog evidence; the generic product name `XBOX 360 For Windows` does not identify the model.

Recorded complete battery frames include `A5 06 04 12 00 C1` (18% discharging), `A5 06 04 24 00 D3` (36% discharging) and `A5 06 04 24 01 D4` (36% charging). The equal-percentage unplug comparison supports flags 0/1; unknown flags do not imply full charge. Tests add the documented Windows ID slot and padding. Boundary, corruption, topology and multi-device fixtures are synthetic.

Identity is checked before and after battery retrieval; a dongle-only identity clears the sample. The round budget is 3.2 seconds, with at most 1.2 seconds per exchange and 32 queued frames or candidate replies. An undrained queue blocks the query. Handle opening, system enumeration and driver cancellation are not hard real-time guarantees; expired results are rejected. Diagnostics distinguish silence, invalid data and a disconnected controller while retaining the existing raw capture path.

Model identity is not a unique serial number. This protocol has no transaction ID, so the surrounding checks cannot exclude delayed replies from other programs or earlier requests. Local hardware, same-path re-enumeration, true zero, official-assistant coexistence and wired/wireless switching remain unverified.

## Inphic ZHEN

Sources are VigilWatt revision `c97adc389b60b0e945a62cddacbaaace39887723`, `docs/hardware/brands/inphic.md` section1, `InphicCodec.cs` and `InphicPlugin.cs`. Upstream records `1D57:FA65`, product `Inphic KP 8K`, battery collection `FF00:0001`, 5-byte input and report03. The separate `FF01:0002` 64-byte output collection is unused. Complete raw descriptors and definitive MI/Col numbers are unavailable; runtime validation checks report ID, capacity and collection instead of inventing interface numbers.

Recorded payloads `76 41 01 55` and `76 41 03 54` mean 85% discharging and 84% charging. Tests prepend the documented report03 to represent Windows input. Parsing requires exactly 5 bytes and prefix `03 76 41`; byte4 is percentage0–100, and only byte3 values01/03 have established charging meanings. Boundary, corruption, concurrency and reconnect cases are synthetic. No special full-charge code has been captured.

Only a read-only input handle is opened, with a 5-second / 32-frame bound. Discovery checks descriptors, reads recheck them before and after receiving, and current path/serial must match. Ambiguous battery collections are rejected; identical receivers sharing serial strings remain independent. No cached report is republished. Silence and malformed frames have separate diagnostic outcomes; failures never renew sample timestamps. Samples expire after 90 seconds, publication is capped at 10 seconds, and existing workers, raw capture and feedback are reused. IN9 `248A:5B2F` refresh writes are excluded. Initial latency, hardware caches, true zero, rapid reconnect and vendor-software coexistence require local hardware validation.

## Pulsar X2 V2

Sources: VigilWatt `c97adc389b60b0e945a62cddacbaaace39887723`, `docs/hardware/brands/pulsar.md`, `PulsarCodec.cs`, `PulsarPlugin.cs` and `PulsarCodecTests.cs`. Interface, POWER fields and checksum were cross-checked against `andrewrabert/python-pulsar-mouse-tool` revision `587f3a996a32aaea0f40e671756808f2f37e7fe2`, `pulsar.py`; its settings implementation was not ported.

Admission requires `3554:F508 / MI_01/Col05 / FF02:0002` and sole report `08/17` in both directions. Interrupt OUT requests are STATUS `08 03 00…4A` and POWER `08 04 00…49`. The final byte equals the low byte of `55 - sum(bytes[0..16])`. STATUS byte6 accepts only 0/1. POWER byte6 accepts 0–100; byte7 maps only 0/1 to discharging/charging, otherwise unknown. Bytes8/9 encode big-endian millivolts; 0/FFFF voltage is omitted. Request echoes cannot become battery or disconnection evidence.

Complete upstream captures are offline STATUS `080300000001006506710000000000006D` and 20%, discharging, 3570 mV POWER `08040000000214000DF200000000000034`. Online, other levels, charging and concurrency vectors are modified synthetic cases. Each read follows STATUS→POWER→STATUS and discards battery on final disconnect. Protocol wait budget is 3.2 seconds, at most 1.2 seconds per exchange; handle opening, draining and cancellation are not hard real-time guarantees. Existing instance locks, enumeration cache and capture logging are reused without persistent adapter threads. No transaction ID excludes delayed cross-process replies. Actual descriptors, identical receivers, sleep caches, true zero and vendor-software coexistence require hardware validation.

## GANSS GS3104T-Pro

MIT-licensed VigilWatt `c97adc389b60b0e945a62cddacbaaace39887723`, `docs/hardware/brands/ganss.md` and `GanssCodec.cs`, supplies the protocol and luze258's PR #15 capture. Linux commit message `0eda44edbc17d4f821690d1dc7765f14a28e4550` independently identifies receiver product string `GS3104T-PRO 2.4G`. No Linux driver implementation was ported.

Admission requires that exact name, `05AC:024F / MI_03 / FF60:0061`, 33-byte input/output and sole report0 in both directions. Only the fixed battery request `00 20 01 00…21` is sent, with a 750ms / 32-frame limit. The 32-byte payload must have header `20 01 00`, percentage2–100 at byte3 and a valid low-byte sum at byte31. GANSS validation is separate from the original F108 response rules.

The published 97% payload is `2001006100000000000000000000000000000000000000000000000000000082`; other bounds, corruption and dual-instance vectors are synthetic. Missing or invalid replies never create samples; charging and voltage remain unknown. Product identity and capture come from separate upstream records. Local hardware, descriptors, 1%, sleep, firmware and driver coexistence still need validation. Other USB/Bluetooth modes and shared-ID models are not inferred compatible.

## HyperX Cloud Alpha Wireless

Cross-checked pinned sources:

- [HeadsetControl `32facec14215d3fb6c4b1db0d3b28e0b8d20aa5a`](https://github.com/Sapd/HeadsetControl/blob/32facec14215d3fb6c4b1db0d3b28e0b8d20aa5a/lib/devices/hyperx_cloud_alpha_wireless.hpp): `03F0:098D`, 31-byte interrupt requests, commands 03/0B/0C and byte 3. It skips percentage queries while charging and does not independently establish Windows collections or capacities.
- [HyperXBatteryMonitor `9d01847913f4947de77e56bb05347dffc19937cd`](https://github.com/davidsantanaalves/HyperXBatteryMonitor/blob/9d01847913f4947de77e56bb05347dffc19937cd/Devices/CloudAlphaWirelessDevice.cs): MI_03/Col01, Report21/markerBB, direct 0B/0C replies versus 25/26 notifications. Its `Hid/HidConnection.cs` and `Devices/HyperXBatteryDeviceBase.cs` establish Windows interrupt transport and independent battery/charging queries.
- [HaloBattery `15a73ac4d88435a771b0060b28171733a43dab06`](https://github.com/HeyOkay/HaloBattery/blob/15a73ac4d88435a771b0060b28171733a43dab06/providers/hyperx_alpha_wireless.py): FF43:0202/interface3, current-selector matching, and percentage queries during charging.
- [MyFinder `3d8958f734a67f8598ae39687517c2e9182830bf`](https://github.com/wushuai0802/myfinder-device-battery/blob/3d8958f734a67f8598ae39687517c2e9182830bf/scripts/HeadsetBattery.cs): exact Windows input/output capacities of 31, Feature0, collection scope and connection values 1/2. Its pinned `docs/compatibility.md` records upstream hardware checks.
- [HyperHeadset `3652a5de38c100842e4b2f882af0e04897804638`](https://github.com/LennardKittner/HyperHeadset/blob/3652a5de38c100842e4b2f882af0e04897804638/src/devices/cloud_alpha_wireless.rs): corroborates online value 2 and direct/notification distinctions; larger buffers are not treated as Windows report capacities.

Protocol facts are independently implemented using this project's transport, descriptor, locking and state layers; GPL/AGPL implementations were not copied. Per-report runtime validation is stricter than upstream collection-capacity checks and needs hardware verification. All local vectors for this path are synthetic, without a recorded Windows descriptor or traffic capture.

Only 1–100% is published: zero is indistinguishable from a request echo without an independent validity field. This safeguard is not an offline code. Charging replies identical to the request are ignored while waiting continues; a valid percentage does not resolve their ambiguity. This conservatively rejects legitimate not-charging replies with identical bytes too. Without a later valid response, charging remains unknown; Charging1 can produce a fresh percentage-free sample. Actual battery timestamps survive later queries, and connection is reconfirmed before publication. Failure, notifications, mismatched commands and repeated publication of old results cannot refresh old sample times.

Cloud III is deferred: the pinned HeadsetControl `hyperx_cloud_3.hpp` controls sidetone on wired 089D/03CC, not wireless battery. HyperHeadset separately describes 05B7/0C9D using protocol66, but per-PID Windows Feature fallback and descriptor evidence remain unestablished.

## LANGTU T98

Pinned VigilWatt `c97adc389b60b0e945a62cddacbaaace39887723`: [hardware records](https://github.com/evren-oct/vigil-watt/blob/c97adc389b60b0e945a62cddacbaaace39887723/docs/hardware/devices/langtu.md), [plugin](https://github.com/evren-oct/vigil-watt/blob/c97adc389b60b0e945a62cddacbaaace39887723/src/VigilWatt.Core/Plugins/Langtu/LangtuT98Plugin.cs), [codec](https://github.com/evren-oct/vigil-watt/blob/c97adc389b60b0e945a62cddacbaaace39887723/src/VigilWatt.Core/Plugins/Langtu/LangtuT98Codec.cs). Upstream contributors are YyingnLL / haloneko; MIT attribution is in THIRD_PARTY_NOTICES.md. This implementation independently encodes protocol facts without running upstream programs or hardware scripts.

The known `1A2C:8FFF / MI_00 / FF02:0002` receiver has 65-byte input/output capacities and passively emits input Report 0 about every 5.5 seconds. Recorded prefixes are `00 AA 55 CC 33 0E 4E 01` (78), `...57 01` (87) and `...FF 01` (invalid); documented tails are zero. Full local vectors reconstruct those prefixes and are not full captures. Runtime descriptor proof requires a sole input report; the generic product name does not establish other models. Notification/system-key collections on MI_03 are excluded.

Only passive reads are used, validating length, fixed header, command and zero tail. Unverified zero is excluded, narrowing acceptance to 1–100; FF and other out-of-range values produce no measurement. Byte 7 remains constant across charging changes, so charging stays unknown. The voltage-derived interpretation comes from upstream observations and is displayed as an estimate, not a precise fuel-gauge reading.

Each receiver shares a seven-second deadline and 32-frame cap; measurements retain actual read times, while silence cannot renew them. Sleep can remain silent for four minutes, so timeout is not power-off evidence. Samples independently expire after 120 seconds; enumeration detects receiver removal, and fresh frames restore readings. Firmware variants, real zero, identical instances and official-software coexistence require hardware validation.

## AKG N9 Hybrid

Pinned VigilWatt `c97adc389b60b0e945a62cddacbaaace39887723`: [AKG source](https://github.com/evren-oct/vigil-watt/tree/c97adc389b60b0e945a62cddacbaaace39887723/src/VigilWatt.Core/Plugins/Akg), [hardware evidence](https://github.com/evren-oct/vigil-watt/blob/c97adc389b60b0e945a62cddacbaaace39887723/docs/hardware/devices/akg.md), [full 50% fixture/tests](https://github.com/evren-oct/vigil-watt/blob/c97adc389b60b0e945a62cddacbaaace39887723/src/tests/VigilWatt.Core.Tests/AkgN9Tests.cs). Upstream credits endermiteDOTcn / PR44; MIT notice is retained in THIRD_PARTY_NOTICES.md. No upstream software or hardware scripts were executed.

Fixed 62-byte request: `06 07 80 05 5A 03 00 D6 0C 00`, zero padded. Control input: `07 <valid length 0–59> 80 <fragment> <stale tail>`. RACE messages: `05 <5B/5C/5D> <length LE16> <command LE16> <parameters>`, total size 6–1024. ACK: `05 5B 03 00 D6 0C 00`; result: `05 5D 05 00 D6 0C 00 00 <percent>`. Requires this phase's ACK, zero status and target role; ACKs and stale tails are never battery readings.

The shared control-read implementation accepts retained handles. AKG uses the same owned handle/event for idle detection, output and responses instead of reopening every 50ms; the existing `query_report` wrapper retains its original lifetime. Fragment and ACK state reset per query; only valid bytes participate in duplicate detection. Identical fragments and late results remain ambiguous without transaction identifiers. Device-specific observations do not make GET_INPUT_REPORT a universal message queue.

## THUNDEROBOT ML903 NearLink Se

Pinned VigilWatt `c97adc389b60b0e945a62cddacbaaace39887723`: [implementation and codec](https://github.com/evren-oct/vigil-watt/tree/c97adc389b60b0e945a62cddacbaaace39887723/src/VigilWatt.Core/Plugins/Thunderobot), [hardware record](https://github.com/evren-oct/vigil-watt/blob/c97adc389b60b0e945a62cddacbaaace39887723/docs/hardware/devices/ak870-ml903.md). Attribution/MIT terms are in THIRD_PARTY_NOTICES.md and embedded through the `licenses` command.

The only interrupt-output request is `A0 02`, padded to 64 bytes. The public 35% prefix is retained in the regression fixture. Known tags `0204/0211/0213/0225/0226` have payload lengths 2/4/6/1/1; `0225` is percent and `0226` is work mode, not charging. Parsing follows field boundaries and rejects unknown/duplicate tags, nonzero padding and invalid percent. It does not impose the sample's field order or search inside field contents.

Upstream specifies `FFA0:2`, 64/64 and output `A0`; recorded input starts with `A1`. MI01/Col04 and Feature0 only appear in a synthetic fixture, so they are not treated as hardware invariants. Runtime descriptor proof remains mandatory. There is no local hardware validation or transaction ID; bounded draining and in-process locking cannot guarantee attribution against another driver's late traffic. Tests distinguish recorded data from synthetic cases.

## CHERRY PIXIU75

Pinned VigilWatt `c97adc389b60b0e945a62cddacbaaace39887723`: [CHERRY hardware notes](https://github.com/evren-oct/vigil-watt/blob/c97adc389b60b0e945a62cddacbaaace39887723/docs/hardware/brands/cherry.md), [CherryCodec.cs](https://github.com/evren-oct/vigil-watt/blob/c97adc389b60b0e945a62cddacbaaace39887723/src/VigilWatt.Core/Plugins/Cherry/CherryCodec.cs), and [CherryPlugin.cs](https://github.com/evren-oct/vigil-watt/blob/c97adc389b60b0e945a62cddacbaaace39887723/src/VigilWatt.Core/Plugins/Cherry/CherryPlugin.cs). The repository is MIT. This addition uses protocol facts, public response prefixes, and local transport without importing upstream implementation code.

Both product IDs have documented `MI_01/Col04 / FF1C:0092` interfaces, numbered Report `04`, and 64-byte input/output capacities. The request uses token 0, block `1A`, length 4, and offset 0. Upstream verified interrupt OUT via WriteFile; control-endpoint SetOutputReport received no reply. Information block `1D` can keep returning zeros after session setup, so it is neither queried nor required for this addition.

The public prefix `04 00 00 1A 04 00 00 00 30 00 00 00` means 48% discharging; subsequent `31/32/33` with charging flag 1 mean 49/50/51%. Tests reconstruct 64-byte reports from these prefixes: trailing padding and the 100% case are synthetic. Unlike the upstream permissive parser, this implementation requires a full matching header, exact length, and a valid percentage range. Unverified high charging bits remain unknown. Zero is ambiguous with a request echo and is not published; neither zero nor timeout establishes disconnection. The existing MX Pro token `20`, length 6, and parsing path are retained; replies cannot cross between the two protocols.

## HyperX Cloud II Wireless

[HeadsetControl `32facec14215d3fb6c4b1db0d3b28e0b8d20aa5a`](https://github.com/Sapd/HeadsetControl/blob/32facec14215d3fb6c4b1db0d3b28e0b8d20aa5a/lib/devices/hyperx_cloud_2_wireless.hpp) supplies both HP product IDs, interface 0, `FF90:0303`, Report `06`, 52-byte requests, 20-byte replies, commands, and fields. Its buffer sizes are not a Windows descriptor capture for this project. Runtime per-report descriptor checks require 20-byte input and an independently proven 20-byte or 52-byte output capacity before sending queries.

[HyperHeadset `3652a5de38c100842e4b2f882af0e04897804638`](https://github.com/LennardKittner/HyperHeadset/blob/3652a5de38c100842e4b2f882af0e04897804638/src/devices/cloud_ii_wireless_dts.rs) corroborates queries `02/03` and explicitly records that connection query `01` resets mute and other state; that command is excluded. Charging values 0/1/2 come from [devices/mod.rs](https://github.com/LennardKittner/HyperHeadset/blob/3652a5de38c100842e4b2f882af0e04897804638/src/devices/mod.rs) at the same commit. Unknown values remain unknown; independently confirmed charging can be displayed when percentage retrieval fails.

The inspected sources are GPL-3.0 and MIT respectively. Protocol facts extend this project's existing HID transport, state, and diagnostics without importing upstream implementation code. Synthetic tests do not establish Windows hardware compatibility. Requiring non-placeholder voltage alongside zero percent protects against zero-filled ambiguity; it is not a verified offline code. The existing Alpha 2 path is retained, and the expanded provider display name keeps the persistent `HyperX Alpha 2` key prefix.

The 20-byte request variant is also documented in [HyperHeadset `45757661fdd7bfcd53601f4ca347c5cf7b505a9d`](https://github.com/LennardKittner/HyperHeadset/blob/45757661fdd7bfcd53601f4ca347c5cf7b505a9d/src/devices/cloud_ii_wireless_dts.rs). Output admission now accepts 20 or 52 bytes; packets and trace lengths use the actual proven capacity. VID/PID, interface and Report ID gates remain unchanged. Synthetic regression covers both capacities for both PIDs, zero padding and commands 02/03 only. This project has not completed hardware acceptance.

## Corsair Bragi receiver integration deferred

Rechecked the [IRONCLAW capture](https://github.com/OpenMouse-Project/mouse-protocol/blob/5a4f6433da3d70865d008874c7055016b336c197/captures/corsair-ironclaw-rgb-wireless/README.md) and [SCIMITAR capture](https://github.com/OpenMouse-Project/mouse-protocol/blob/5a4f6433da3d70865d008874c7055016b336c197/captures/corsair-scimitar-rgb-elite/README.md) at OpenMouse `5a4f6433da3d70865d008874c7055016b336c197`. The Windows capture for `1B1C:1BDC` contains DPI writes and acknowledgements while iCUE was running, without GET replies, HID report descriptors, or hardware-mode battery evidence. That source has no traffic from receiver `1B66`. Catalog entries do not establish a verified battery channel.

The descriptor-proven `1BE3` is a wired SCIMITAR: `FF42:0001`, unnumbered 128-byte protocol reports, requiring a 129-byte Windows buffer including the zero ID slot. Its battery property returns unsupported. Neither this interface nor its input-only notification collection establishes wireless-receiver compatibility.

[ckb-next `e22eaf2fba7f93764b4c6d4413bb83eeca75d10a`](https://github.com/ckb-next/ckb-next/blob/e22eaf2fba7f93764b4c6d4413bb83eeca75d10a/src/daemon/device_bragi.c) actively switches receivers into software mode during initialization. It does not establish battery access without changing mode. Bragi GET replies echo neither property nor transaction ID; local serialization cannot fully distinguish another application's GET on the same slot. No Bragi backend or probe commands are enabled. Receiver descriptors and battery, charging, offline, slot, and multiple-receiver captures without mode changes are still required. The inspected sources are AGPL-3.0 and GPL-2.0 respectively; no implementation code is imported.

## Razer receiver battery interfaces

Pinned OpenRazer `ea55c1b5bda0b4112fcef91dd38395675151af33`: [razermouse_driver.h](https://github.com/openrazer/openrazer/blob/ea55c1b5bda0b4112fcef91dd38395675151af33/driver/razermouse_driver.h), [razermouse_driver.c](https://github.com/openrazer/openrazer/blob/ea55c1b5bda0b4112fcef91dd38395675151af33/driver/razermouse_driver.c), and [razerchromacommon.c](https://github.com/openrazer/openrazer/blob/ea55c1b5bda0b4112fcef91dd38395675151af33/driver/razerchromacommon.c), GPL-2.0-or-later. Model and packet facts extend the existing local Feature transport and codec; upstream implementation code is not bundled.

Receivers `00B4/00B9/00C5/00CD` use transaction `1F`, battery command `07:80`, two data bytes and a 0–255 scale. `00C5/00CD` separately query `07:84`, accepting charging 0/1 only. The other two omit that query and leave charging unknown.

Protocol facts are separate from interface mode: only `Feature=0` mouse collections on `MI_00` use the new battery-only path. Existing `Feature=91` discovery and reading capabilities remain intact, with no additional write permissions. Tests cover protocol validation, busy/rejected/malformed replies, independent receivers and old-path compatibility. These are protocol regressions, not local Windows hardware captures.

## Arctis 7+ family

Pinned [HeadsetControl `bd56cf875b736ff91f69ebf17b519a79d0270564`](https://github.com/Sapd/HeadsetControl/blob/bd56cf875b736ff91f69ebf17b519a79d0270564/lib/devices/steelseries_arctis_7_plus.hpp) supplies the model/PID list, interface 3, `FFC0:0001` and five battery levels; its `protocols/steelseries_protocol.hpp` supplies the `00 B0` query. Reviewed sources are GPL-3.0. The addition reuses this project's existing communication and state implementation, without porting upstream code.

[Linux-Arctis-Manager `684f07c96bd93416d4f1dc22c67b089f2a08d2a0`](https://github.com/elegos/Linux-Arctis-Manager/blob/684f07c96bd93416d4f1dc22c67b089f2a08d2a0/src/linux_arctis_manager/devices/arctis_7_plus.yaml), GPL-3.0, independently documents body byte 1: offline=1, online=0/2/3; byte 2: battery level 0–4; byte 3: charging 0/1. Unknown charging remains unset. These are not Nova 7 charging semantics. Echo/all-zero ambiguity remains unknown.

[OpenChatMix `2413361931f2a4e28389b2a818af646df30c5487`](https://github.com/Swiftlyx/OpenChatMix/blob/2413361931f2a4e28389b2a818af646df30c5487/src/chatmix_device.cpp), MIT, cross-checks Windows' zero report-ID slot and separate input/output lengths. This implementation requires descriptor-proven unique `00/65` reports. Other sizes are not assumed compatible, and this project has no captures from these receivers.

## MCHOSE receivers

Reviewed MyFinder revision `a763adb5a0c44076f9331ab8fad63a899b5326c7`: [mchose.py](https://github.com/wushuai0802/myfinder-device-battery/blob/a763adb5a0c44076f9331ab8fad63a899b5326c7/engine/providers/mchose.py) and [test_mchose_v3.py](https://github.com/wushuai0802/myfinder-device-battery/blob/a763adb5a0c44076f9331ab8fad63a899b5326c7/engine/tests/test_mchose_v3.py), under AGPL-3.0. Protocol facts extend our existing implementation; no upstream implementation or runtime dependency is bundled.

V7 Pro `3837:101D` uses `FF01:0001`, numbered `4D` reports of 64 bytes including the report ID, and the existing `0900` status request. Replies validate the command, declared length and optional XOR; byte 20 carries percentage and byte 19 charging. V7 zero placeholders and busy replies do not publish measurements. Existing A7 zero-percent behavior remains unchanged. V7 vectors are synthetic, not captured hardware reports.

The `3837:1014 / MCHOSE A7 V3 Ultra+ / MI_02` descriptor variant has an upstream Windows success report dated 2026-11-22. Its public `ULTRA_42` prefix represents 42%, not charging; the test reconstructs trailing zero padding. The exception does not apply to other names sharing the PID. Unresolved V7 topology rejects access; failed rescans preserve existing A7 candidates.

The [Chinese research record](PROTOCOLS.md) contains the full source and protocol matrix.

## Reviewed sources

| Project | Pinned revision | Main evidence | License of reviewed sources |
| --- | --- | --- | --- |
| [mouse-protocol](https://github.com/OpenMouse-Project/mouse-protocol/tree/5a4f6433da3d70865d008874c7055016b336c197) | `5a4f643` | Registry; Logitech, VGN, ATK/VXE, Lamzu, WLMouse, Razer, Corsair Bragi and SteelSeries drivers; sensor catalogs; CompX/Lamzu/WLMouse/Razer codecs; Razer device metadata, tests and captured replies in `docs/razer-testing.md` | Root LICENSE: AGPL-3.0 |
| [OpenMouse](https://github.com/OpenMouse-Project/openmouse/tree/28f08ddf61ce0bc97a4eaa780b98bfe31a9f39fc) | `28f08dd` | Client selection, receiver roles and control-interface selection | Root LICENSE: AGPL-3.0 |
| [FerrisPulse](https://github.com/Ferris-echo/FerrisPulse/tree/335fb15ba98be94a85e13061dc0812a04b3aadf6) | `335fb15` | Full source checkout; built-in driver registry, command bus, transport, Logitech/VGN/Rapoo helpers and capability model | GPL-3.0 |
| [MyFinder](https://github.com/wushuai0802/myfinder-device-battery/tree/73d99e2087dd70ae8eef4199854e0c495a66f0bc) | `73d99e2` | Battery observations, identity, caching, connection evidence, protocol providers and normalization | AGPL-3.0 |
| [Solaar](https://github.com/pwr-Solaar/Solaar/tree/e7304c4c451cc9bb4f206a914844525e67856a28) | `e7304c4` | DPI/rate settings, request timeouts, notification routing | GPL-2.0-or-later |
| [libratbag](https://github.com/libratbag/libratbag/tree/8235b5bb6032dea15901ab58a8218956f4494d08) | `8235b5b` | `src/hidpp20.c`, feature discovery and onboard resolutions | MIT for the reviewed file |
| [OpenRazer](https://github.com/openrazer/openrazer/tree/dfe987c8b2053f1c111117ea20163cdb2a07f893) | `dfe987c` | Mouse driver and common DPI, stages, rate and battery commands | GPL-2.0-or-later |
| [Non-Synapse-Mouse](https://github.com/Damnedapa/Non-Synapse-Mouse/tree/267cf595507a9ca1617019885a99ee601b792d06) | `267cf59` | Windows feature reports, transaction IDs, bounded busy retries and DPI control | GPL-3.0-or-later source declaration |
| [orpheus](https://github.com/lindestad/orpheus/tree/693538c8dc885340eff0b4844ed82f37de48b76d) | `693538c` | Transport abstraction and explicit unsupported operations across five protocol families | MIT |
| [Voltide](https://github.com/sdparklab/Voltide/tree/c1872c4c93124d62c05bf5887fe89c32c6be8dd6) | `c1872c4` | DeviceManager, Models, HidNative; Vxe, ATKA9Airadd, Rapoo, Razer, Mchose, AsusHeadset, ATKN9V2Ultimate, MchoseV9Headset, DualSense and XInput providers | MIT, Copyright (c) 2026 Joko |
| [HeadsetControl](https://github.com/Sapd/HeadsetControl/tree/62e361b085d7716805a3bf524bc9cca3761e0e15) | `62e361b` | Nova 5, 7, 7P and 3P Wireless device files and the shared Nova status protocol: model IDs, offsets and battery generations | GPL-3.0 |
| [Linux hid-playstation](https://github.com/torvalds/linux/blob/4dd10fbbeb9c33709edc89916e19c03c780a0751/drivers/hid/hid-playstation.c) | `4dd10fb` | DualSense USB / Bluetooth input layouts, battery status, CRC seeds and calibration Feature Reports | GPL-2.0-or-later for the reviewed file |
| [sony-h5-tray](https://github.com/splitbrain/sony-h5-tray/tree/1d282db4ec641bfdefab1df14c3e6d05eb767706) | `1d282db` | H5 HCI frames, checksums and published captures in `src/proto.rs` / `src/hid.rs`, cross-checked with HeadsetControl's INZONE protocol and H5 / H9 II interface tables | MIT, Copyright (c) 2026 Andreas Gohr |
| [cherry-battery-state](https://github.com/zcmk123/cherry-battery-state/tree/af82d4d98cbad872a586302ba44e6a6b75ba65f4) | `af82d4d` | Fixed query and fields in `cherry_battery.py`, cross-checked with MyFinder's `cherry.py` and [issue #482](https://github.com/wushuai0802/myfinder-device-battery/issues/482) for Pro identities and descriptors | README declares MIT; no separate LICENSE in the reviewed tree. No code or assets imported |

The official `Logitech/Logitech-HIDPP` repository returned 404 during this review and is not counted as examined evidence. Protocol implementations are independently written; importing upstream code, generated catalogs or assets requires a separate license review.

## Findings

- OpenMouse has 51 distinct registry brand labels, with multiple protocol generations within several brands. The complete list is in the Chinese record. Registry inspection does not establish full support for each model.
- HID++ `0x2201` / `0x2202` provide current DPI and allowed values. Actual onboard stages belong to `0x8100`. Common shortcuts and sensor ranges must not be presented as saved stages. Extended `0x8061` report-rate limits depend on the connection type.
- VGN, VXE and ATK share parts of the EEPROM16 transport: report `0x08`, read/write commands `0x08/0x07`, stage count `0x02`, active stage `0x04`, older stage records `0x0C`, rate scalar `0x00`. CID/MID and sensor layout still matter. New PAW3955 layouts use different addresses and record sizes.
- Razer's common feature-report generation separates battery `07:80`, charging `07:84`, XY DPI `04:85/05`, and stage list `04:86/06`. Transaction ID, command, status, length and checksum must match; newer and older generations need separate handling.
- Some Lamzu/WLMouse devices share page-command codecs and use sibling interfaces for notifications. Beast X 4K is an explicit protocol exception. Corsair Bragi requires a serialized slot-aware queue; the reviewed driver deliberately remains read-only.
- The reviewed SteelSeries Aerox 3 Wireless driver can read battery but seeds several settings from cached defaults. Non-Synapse-Mouse can infer some profiles from application presets. These are not evidence of reading actual onboard settings.
- Silence does not establish disconnection. Identity, connection evidence and independently timed measurements must be preserved separately. Notifications and command replies must be routed rather than consumed interchangeably.

## Shared battery state and mouse controls

Polling now preserves interface-enumeration evidence, last valid battery observations and Live/Cached/Stale/Unknown quality. Failed polls do not immediately remove known devices; expired numbers are hidden. Cached observations cannot authorize DPI changes or trigger new low-battery notifications.

An enumerated interface that temporarily cannot be opened still counts as present. Standard HID caches now retain the original sample timestamp rather than publishing cached battery values with a new measurement time.

Logitech now prefers the long-report collection within a Windows HID interface group, distinguishes physical receiver instances, and uses different ping and command timeouts. The adapter adds `0x2202` DPI and Y-axis reads plus validated scalar writes, preserving lift-off settings and checking readback and rollback. Different active X/Y values remain read-only in the current scalar interface. Existing `0x2201`, supported `0x8100` formats 1–5 and ROG controls remain in place.

The CompX mouse adapter uses Report 8 / EEPROM16. Descriptor, runtime CID/MID and sensor layout select battery, current X/Y, real stage records and profile reads. Stage switching, stage editing and polling-rate changes are separate operations. F58A writes preserve the whole system row or neighboring DPI record, recheck original bytes and verify readback. The exact limits and receiver exceptions are listed in [compatibility notes](COMPATIBILITY.en.md).

An independent polling-rate capability is connected to the performance page. Logitech `0x8060` decodes the millisecond bitmap; `0x8061` uses a link selector when reading and only the rate code when setting. Unknown connections or unavailable modes do not authorize writes. Onboard mode is never changed automatically.

Logitech and CompX operations are serialized per physical control channel within this process. DPI drafts retain their device, profile and original axis values. Original-byte checks and readback detect some external changes but cannot provide atomic access against another application.

Razer operations share a feature-report codec with separate connection capability data. Writes require hashed serial identity, normal mode, configuration checks and readback; transaction IDs are confirmed per command. The common `StageContext` distinguishes real profile IDs from complete configuration fingerprints, allowing stale-edit protection without inventing a Razer profile. Captured one-based records, the active index and zero storage in replies are handled separately from zero-based write records.

The Lamzu / WLMouse page-command family now provides read-only battery, actual profile, complete X/Y stages, active stage and rate for reviewed layouts. Shared receivers query the paired model first. Unknown identities and different layouts stay battery-only; Beast X 4K and bootloaders are excluded. ATK N9 V2 Ultimate and MCHOSE V9 Turbo+ share one FF90 headset battery adapter.

Protocol regressions cover rates, draft/concurrency checks, CompX echoes, Razer writes/readback, complete page-command configurations and headset replies. These mouse and headset capabilities still await hardware verification; simulated exchanges do not establish hardware compatibility.

## Voltide comparison

Voltide is useful for Windows transport exceptions and captured community replies. DPI, stage and rate semantics still need cross-checking with OpenMouse, Solaar, libratbag and OpenRazer. Its 23 registered providers are not evidence of complete brand support.

- VXE `373B:10C9` and ATK `373B:1278` require control Output Reports. Query echoes can precede real replies. Bounded, cancellable SET_REPORT transfers and echo filtering are required; these connections remain read-only. The unrelated 20-byte sibling collection is excluded.
- Rapoo VT3S uses a retained read-only handle and preserves the original timestamp when reusing a sample. Our per-interface listener likewise separates receipt time, publication and expiry.
- DeviceManager shares HID enumeration across providers. We now share descriptor scans for 500 milliseconds while retaining independent backend I/O. Enumeration failure stays an error, and reuse does not renew the scan timestamp. Voltide's approximately 400ms scan comment describes its own environment, not a local benchmark.
- ATK N9 V2 and MCHOSE V9 Turbo+ share FF90/64-byte `55:65` headset commands via WriteFile. One adapter implements both with simulated protocol coverage. Upstream hardware/community comments remain separate from local hardware validation, which is pending.
- DualSense USB / Bluetooth layouts have been cross-checked against Linux. XInput is also integrated through a separate system endpoint after checking Microsoft's API documentation; it provides coarse grades, not exact percentages or a charging flag. Wired mode must not imply 100% charge.

The reviewed Razer percentage expression switches scale at raw 100: 100 becomes 100%, while 101 becomes about 40%. Our implementation uses the consistent 0–255 scale from OpenRazer/Non-Synapse and queries charging separately. It validates transaction ID, class, command, length, status and XOR, and does not permanently reject silent devices. PID-only de-duplication in some upstream providers can merge identical receivers; we retain Windows instance identity. No standalone tests were found in the reviewed Voltide checkout, so hardware comments remain upstream evidence.

Razer exposes battery, charging, current X/Y, complete stage records and separately decoded rate generations. Setters are enabled only by reviewed connection data and successful live checks, not merely by a working query. The stock 1K `00A6` receiver uses extended rate commands while `00B7/00B8` use legacy commands; wireless transport alone does not identify a generation. The `00C1` persistent setting needs selector 1 / transaction `1F` after live readback and identity checks. Persistence across power cycles remains unverified locally.

## Software presets and validation boundaries

Software presets save 1–4 DPI values per device, sorted after editing. Reducing the enabled count hides the highest values and retains them for restoration; the main window and tray share the list. Presets remain separate from actual device stages and require confirmed numerical write capability, supported values and readback. They cannot bypass stale identity, changed configuration, disconnection or missing write support. CompX presets bind the active stage at click time and verify the active stage and X/Y before and after writing. Per-model hardware behavior and power-cycle persistence remain unverified.

Battery support grants no settings-write capability. Actual stage layouts, profile identity, configuration preservation and readback require separate evidence. Keyboard queries must not inherit mouse settings commands. The official Rapoo nRF54L map uses profile-specific addresses and up to seven stages; fixed-address, six-stage reference implementations and the older VT9Pro protocol are not interchangeable with it.

## Rapoo nRF54L stages

The independent register implementation follows the current [Rapoo A HUB](https://hub.rapoo.cn/) address map: current profile at 0x010C, profile base 0x0600 + profile × 0x0400, X/Y offsets 648/712, enabled-count offset 662 (zero-based), active-stage offset 664. It preserves all seven slots, independent axes, duplicates, unused data and reserved bytes. Wireless uses A5 and wired uses FF; the older VT9Pro BA protocol is separate.

FF00:000E Output33 and FF00:000F Feature33 collections are paired by Windows instance and USB interface. Output uses write access and Feature uses zero access, both with bounded, cancellable I/O. The independent status listener remains active.

No address or transaction echo is confirmed in the public ACK layout. The reader checks profile before and after, repeats both tables in reverse order and compares active X/Y with telemetry. Writes bind the complete configuration fingerprint and change only one active-index byte. They are not resent or blindly rolled back; full readback and a newer status report must agree. Configuration failure retains independent battery data. Configuration reads have a two-second budget. Numerical DPI edits and Rapoo software-preset writes remain disabled.

Hardware validation is pending. Simulated transcripts do not establish race-free coexistence with other drivers or compatibility across every firmware. The official scripts are protocol references and are not distributed.

## Keyboard and headset battery families

The keyboard implementation combines Voltide's M HUB captures and Windows SET_REPORT transport with FerrisPulse's Z75S identity handshake. FA09 uses the captured control endpoint; Z75S uses the documented interrupt OUT path, without automatically retrying through another endpoint. A battery reply must start with `13 4A 01 00 02`, have a checksum equal to the sum of the first 19 bytes, and contain a percentage at byte 5. The high nibble of byte 6 is the charging state. Zero-payload query echoes are not measurements, and a shared product ID cannot establish a particular keyboard model.

Nova model IDs and status offsets are cross-checked against HeadsetControl. FerrisPulse provides Windows 65-byte transport evidence and Nova 5 sample vectors. After removing Windows report ID 0, the B0 Nova 5 / 3 Wireless layout stores connection, percentage and charging at offsets 1, 3 and 4. Nova 7 uses offsets 2 and 3 for battery and state. The PID selects discrete levels versus direct percentages; values at or below 4 cannot select the protocol. Original 0–4 levels are retained, with 0/25/50/75/100 used only as display estimates prefixed with ≈, separate from exact measurements. Unknown states are rejected or left unknown rather than treated as a valid connection.

These adapters implement read-only battery status with per-interface serialization, measurement timestamps, cache expiry and sanitized reports. No upstream implementation code or assets are distributed. Exact scope and outstanding hardware checks are in the compatibility notes.

Further gamepad review found that Voltide maps XInput wired connections to 100% charging and converts four levels into unmarked percentages. Wired mode does not establish full charge or charging; any level-derived percentage must be marked ≈ and kept separate from exact measurements.

## DualSense battery

Voltide's Windows transport was cross-checked with Linux `hid-playstation.c`. USB input is Report `01`, exactly 64 bytes, with battery status at offset 53. Bluetooth extended input is Report `31`, exactly 78 bytes, with status at offset 54 and a little-endian CRC32 in the last four bytes. CRC includes prefix `A1` followed by the first 74 bytes, with all-one initialization and final inversion. Bluetooth minimal Report `01` has no battery field, even when Windows pads it to the maximum length.

The low nibble's bands 0–9 use representative values 5–95, and 10 means 100. The upper nibble is 0 discharging, 1 charging or 2 full. A/B/F faults remain unknown instead of borrowing Linux's zero capacity as a measurement. Band values use the estimate field and display ≈; malformed reports never replace or renew an existing sample.

Input handles request read access only. A 41-byte calibration Feature `05` GET is issued only after observing Bluetooth minimal mode; its CRC uses the separate prefix `A3`. Subsequent input is validated independently and supplies the battery data. There are no Output / SetFeature, lighting, rumble or control-setting operations. Each receive loop has both a deadline and a report-count bound.

The polling wait is capped at two seconds and samples expire after eight seconds. Silence retains the original timestamp until expiry, while fresh reports restore the numeric display. Windows interface instances distinguish identical controllers; USB / Bluetooth cross-transport deduplication is not implemented. No input payloads are logged. Neither controller is present locally; hardware transport, sleep recovery and Steam / DS4Windows coexistence remain pending.

## XInput system battery

Microsoft's [XInputGetBatteryInformation](https://learn.microsoft.com/en-us/windows/win32/api/xinput/nf-xinput-xinputgetbatteryinformation) and [XINPUT_BATTERY_INFORMATION](https://learn.microsoft.com/en-us/windows/win32/api/xinput/ns-xinput-xinput_battery_information) documentation were checked against Voltide. Battery types 0/1/2/3/FF mean disconnected/wired/alkaline/NiMH/unknown. Levels 0–3 mean empty/low/medium/full and are valid only for known wireless battery types. No percentage boundaries or charging flag are specified.

The adapter loads XInput 1.4 only from System32 on supported Windows 10/11 installations. It neither installs a library nor loads game wrappers beside the executable. State reads establish connection and discard button/axis data; only gamepad battery is queried, without headset-slot or vibration commands. Each of four slots is sampled separately. Other API errors preserve uncertain presence instead of inventing a disconnect.

Endpoints now distinguish HID interfaces from XInput slots, preserving existing HID keys and protocol logic. XInput presence comes from API results rather than HID enumeration. Explicit no-battery evidence clears prior charge for wired and unknown types; a transient failure does not renew sample age. Display representatives 0/20/50/100 always carry ≈ and never enter exact-percentage notifications.

The XInput battery API exposes no persistent physical ID. Only [Vader 5 Pro](#flydigi-vader-5-pro) uses the optional model identifier extension for filtering empty rows. Preferences follow system slots; quick replacement and cross-protocol duplicate limitations are documented. Battery behavior has not undergone this project's hardware acceptance.

## Sony INZONE battery

HeadsetControl's `sony_inzone_protocol.hpp`, H5 / H9 II definitions and interface tests were cross-checked against sony-h5-tray's published H5 frames. H5 uses `FF04:0002`; H9 II uses `FF04:0001` / `MI_05`. FerrisPulse's H5 path falls back from usage 1 to any 64-byte output collection. This adapter does not use that broad fallback or access `FF13` update interfaces.

Report `02` contains Sony HCI in a 64-byte transport frame. Battery GET uses event `04`, type `01`, address `41`, and the sum of bytes 6–12. A battery reply has HCI length 14, source/destination `14`, event `04`, return type `10` or same-transaction `A0`, and the sum of bytes 5–14. Query IDs skip 0 and unsolicited-notification ID 1. The parameter-length field is informational upstream; the fixed outer length, source, transaction and checksum must all match.

Payload bytes are charger state and percentage. Values 0–100 retain reported percentages; `FF` is offline / no cached value; 101–254 are rejected. Only charger values 0/1 establish false/true. Other nonzero values and full charge do not imply charging. Timeouts do not renew sample age, explicit offline clears charge, and fresh replies restore it. Buds have multiple battery components and are deliberately excluded from this two-byte layout.

The independent implementation sends only status queries, using existing per-interface serialization and lifecycle rules. Protocol and state regressions do not establish hardware acceptance, which remains pending. Published frames and synthetic negative tests are not local hardware captures.

## HyperX Cloud Alpha 2 battery

HeadsetControl `62e361b`'s `hyperx_cloud_alpha_2_wireless.hpp` and tests were checked against MyFinder `73d99e2`'s `hyperx_alpha2.py` and tests. Their published frames agree on station `03F0:08BE`, collection `FF13:FF00`, 64-byte reports and `50 02` / `51 02`. Neither the `0ABE` audio function nor invariant `61 02` audio settings supplies battery.

MyFinder treats bit 7 of byte 6 as charging. HeadsetControl's separately captured charging sample identifies byte 3 as charger state and bytes 6/7 as little-endian voltage. The 51% / 67% captures carry `00 0F` / `86 0F`, meaning 3840 / 3974 mV; they cannot establish charging. The 91% charging capture explicitly sets byte 3 to 1. These published packet facts are regression inputs; unknown charging values remain unknown.

Connection `52 01` returns `53 01` plus 0/1. ACK `FF 01` and NACK `FF 02` echo the command at offsets 14/15. Only a matching NACK terminates the query; ACKs, `FB` notifications and other commands are filtered. Connection is queried before and after battery to avoid publishing station-cached charge during power-off. Without transaction IDs or checksums, same-command traffic cannot be attributed reliably; NGENUITY coexistence requires hardware validation.

NuPhy stock-firmware coverage is not expanded yet. FerrisPulse's `55` / `AA` path fills missing modes and settings from defaults or caches. Slone123c/nuphy-air75-v2-web-panel revision `02c54f3094afc655a84271159053a19abd83f1fb` explicitly describes custom firmware in its README and cannot establish the same battery commands on stock Air V2 firmware. Model, descriptor and valid-response evidence remains necessary.

## CHERRY MX 2.0S WL Pro

The original `af82d4d` implementation supplies fixed-command and field evidence. Pro USB / receiver identities, `MI_01` / `FF1C:0092` and bidirectional Report `04` come from MyFinder `73d99e2` and issue #482. The catalog is not widened to the full Cherry VID; original `01AC` and Bluetooth `0687:01DE` do not inherit Pro queries.

Descriptor handles request access=0 and inspect both button and value caps. Failure in either direction, mixed report IDs, wrong lengths or ambiguous candidate collections prevents a query. Uniqueness uses Windows USB interface groups, without full cross-interface physical-parent resolution; identical device instances retain separate identities.

Replies require 64 bytes, the fixed prefix, status 0, percentage 1–100 and charger 0/1. Zero and all-zero request echoes cannot be reliably distinguished and never renew a sample. Contributor evidence includes a temporary 3–4 percentage-point difference from the vendor UI after switching connections; the adapter does not alter reported charge to match a screenshot. Long-term hardware stability remains unverified.

No CHERRY hardware has been validated in this project; low battery, stopped charging, long sleep and vendor-software coexistence remain unverified.

## Lofree HYZEN

The official [Lofree HUB](https://hyzen.lofree.tech/) `assets/index-D0x9DTYM.js` was directly inspected on 2026-11-21; SHA256 `078b76071f7f4cdf7851611c3a2cd5fba90b6da18502b3a844845404a059dafa`. No open-source license was found for this script. Only protocol facts were independently implemented; vendor scripts, assets and obfuscated code are not distributed.

The device list has `388D:0024` wired, `0025` wireless and `0029` single-mode, collection `FF1C:0092`. Battery calls pass `AA` or `1A`, empty data and offset 0 to `Dx`, using Report `04`. Wireless payloads are 31 bytes, or 32 with the Windows report ID. START / END use payload offset 2 values 1/2; data uses command at offset 2, address at 4/5 and data from offset 7. MyFinder `73d99e2`'s `lofree.py` was cross-checked. Its test comment references issue #82, but that issue currently describes another device and is not counted as Lofree hardware evidence.

Only online and battery commands are allowed. Each phase is bounded, requires nonempty data with zero offset, attempts END after failures and requires END acknowledgement before publication. Online status is rechecked; charging remains unknown. The vendor UI's initial wired value of 100 is not reused as a measurement. Wired suppression currently uses model presence without proven pairing identity, potentially affecting another identical keyboard; this limit is documented.

No matching Lofree hardware has been validated in this project; Windows collections, response sizes and sleep recovery remain unverified.

## Shared VGN / VXE 320F:5088 keyboards

The saved official [VGN HUB](https://drive.vgnlab.com.cn/) bundle `assets/index-BfN6tzNB.js`, SHA256 `2dc306331d30f874eec8a006f975ef5cac3ed2f18d3bef58e5dd089dc8d5cd5f`, was inspected directly. The `weisheng` driver sends Report `04` with payload `00 00 1A 06 00 00 00`, and reads payload byte 7 when byte 2 is `1A`. MyFinder `73d99e2` supplies independent protocol and published-prefix evidence. Vendor code and assets are not distributed.

Queries require `320F:5088 / FF1C:0092`, 64-byte input/output with Report `04` only, and one management collection per USB interface group. This protocol does not use Cherry's `04 20` prefix. A published response took approximately 1.03 seconds; the backend allows 2.5 seconds and runs independently of V98 Pro V3. Sleep `FF`, echoes and invalid reports cannot renew the sample. Values expire after 120 seconds and the maximum background wait before another query is ten seconds.

Shared IDs/product strings cannot exclude Rainy75 or establish a VGN model. Product names and instance identities are retained; charging, cross-process attribution without transaction IDs and full sleep cycles need hardware verification. Upstream observations are not this project's hardware acceptance.

## VGN / VXE 20-byte keyboard receivers

Pinned VGN HUB resource `index-ZngoA_qG.js`, MyFinder `73d99e2087dd70ae8eef4199854e0c495a66f0bc` files `vgn_beiying.py` and `by_keyboard.py`, and issue #190 hardware evidence were cross-checked. The official catalog assigns five wireless identities to `FF02:0002`, Report `13`: `258A:024F/027F/027B` and `391D:2A01/2A02`. Wired `FF00:0001 / 09` and shared `3554:FA09` remain outside this reader; the unified MCHOSE keyboard backend retains exclusive ownership of FA09.

The complete request is `13 4A 01`, sixteen zero bytes and trailer `5E`; the trailer is the wrapping sum of the preceding 19 bytes. A reply must be exactly 20 bytes with header `13 4A 01 00`, must not equal the request or identity query, and must pass the same checksum. Full-frame byte 5 is a percentage from 0–100. Byte 4 is packet metadata and is not interpreted as a payload length. Only `258A:024F` has issue #190's controlled external-power comparison for byte 6 bit `0x10`; charging remains unknown on the other four IDs. MCHOSE high/low-nibble rules are not inherited.

The descriptor must prove one unique `FF02:0002` management collection per USB interface group and that both directions contain only a 20-byte Report `13`. Product strings and a model query are not used to establish eligibility. The exact VID/PID table supplies product names, but it is not treated as full hardware acceptance. Each query allows 2.5 seconds and failures do not renew a sample, which expires after 120 seconds; the ten-second background publication limit follows the existing tray state.

All five new identities still require matching wireless hardware. The existing wired `258A:024E` V98 Pro V3 path has separate hardware validation covering 100% and charging; this does not validate the wireless transports. Descriptors, 0%, charging transitions, sleep recovery and coexistence with VGN HUB require later hardware records.

## EWEADN S9 (M156)

Only the `089D:062F / FF01:0010` M156 query is independently implemented from packet facts published under MIT in HaloBattery PR #352 and MyFinder `73d99e2087dd70ae8eef4199854e0c495a66f0bc` files/tests `eweadn.py`. It accepts a 33-byte output and a 16–34 byte Windows input capacity and requires a descriptor proving one unnumbered Report 0 in each direction. Wired `088D:062E`, `FF00:0000`, M302 and other product names are excluded; passive `D1` notifications are not used.

The output request is `00 30` plus 31 zeroes. The first byte is Windows' Report ID slot; payload byte 0 is `30` and the remaining payload bytes are zero, so the checksum over payload bytes 5–31 is zero. Input uses the actual descriptor's complete capacity before removing the zero Report ID, rather than assuming a fixed 33-byte buffer.

A reply must be 15–33 bytes, begin `30 00`, declare enough data for bytes 4–14 without exceeding the frame, contain ASCII `M156` at bytes 4–7, place a 0–100 percentage at byte 13 and the observed connected value `01` at byte 14. No charging field is established, so charging remains unknown. `30 02`, other states, wrong identity, truncation and request echoes never become 0%. One send may ignore unrelated input for up to one second and accept the first valid M156 frame; no extra online or configuration command is sent.

No local S9 hardware validation exists. Real Windows caps, comparisons such as 70% / 69%, sleep, removal, cold start and vendor-driver coexistence remain pending.

## EWEADN S9 PRO 8K

The read-only `372E:1026` basics query is independently implemented from pinned EWEADN HUB `vendor-bytech`, MyFinder `73d99e2087dd70ae8eef4199854e0c495a66f0bc`'s `eweadn_s9pro.py`, and user hardware evidence in issue #315. Other S7/S9 catalog entries share the same VID/PID, so the current display name is not established by a runtime model query.

The vendor catalog splits control across `FF00:0001` and `FF06:0001`. Exactly one collection in an interface group must have a runtime descriptor proving Feature Report `03` is 64 bytes. A HidP collection maximum by itself is not report-ID proof, and another ID may own a larger report. A proven map may contain both `03:64` and `09:128`, while only `03` is transferred. Zero or multiple proven collections fail closed; the reader neither prefers FF00 nor retries the other page after a failure.

The complete Feature request is `03 20 50 00 00 4F 81` plus 57 zeroes. Checksum `20` is the wrapping sum of the zero-initialized 63-byte payload and excludes the Report ID. The reviewed controller performs SET_FEATURE, waits 100 ms, then GET_FEATURE `03`; no state-changing handshake prerequisite is established. Two reply shapes are accepted:

- The 16-byte user-verified form `03 50 00 0B 00 01 <battery> ...` requires presence byte `01` and a percentage from 1–100.
- The 64-byte descriptor-capacity form requires ID `03`, ACK `00`, encapsulation index `00` and declared length 7–58; percentages from 0–100 are accepted. Empty, echoed, truncated, oversized, wrong-ID/ACK/index and out-of-range packets are rejected.

Both forms use the low seven data bits as percentage and the high bit as charging. No response checksum, fixed TYPE or fixed OFFSET is invented. One query permits one request and one receive, with no retry and no UUID, online, reset, DPI, polling-rate, macro, display, pairing or firmware request.

Issue #315 records the 16-byte reply, stable 23%–98% readings and charging changes on Windows x64. This project has no independent matching hardware. Other models under the shared ID, real 64-byte replies, sleep caching, wake-up, cold start and vendor-driver coexistence remain unverified.

## Flydigi APEX5

The `37D7:2501 / FFA0:0001` GET_INFO battery query is independently implemented from MyFinder `73d99e2087dd70ae8eef4199854e0c495a66f0bc`'s `flydigi.py`, the three batch protocol records and their published license boundaries. A descriptor must contain only 32-byte Input Report `04` and 32-byte Output Report `03`, with one candidate in the interface group.

The sole request is `03 5A A5 01 02 03` plus 26 zeroes. Replies must be 32 bytes and match `04 5A A5 01 01 00 80`, with mode byte 7 equal to `01` or `02`. Byte 12 bits 0–3 encode tiers `0..5`, mapped to 0/20/40/60/80/100% and displayed uniformly as `≈` estimates. Bits 4–7 accept only 0 or 1. A high nibble of 1 is a vendor charging sentinel and is never interpreted as a sixth tier or illegal percentage; it reports charging with unknown level. Other tiers, charge values, echoes and malformed frames are rejected.

No reply checksum is established, so request checksum rules are not applied to replies. Exactly one GET_INFO request is sent; no IMU, rumble, trigger, lighting, mode or configuration command is reachable. No local APEX5 was available; real caps, sleep, charging transitions, 0%/100% and desktop-software coexistence remain pending.

## GameSir Nova / Cyclone 2

Protocol facts are independently implemented from the MIT-licensed Wireless-Device-Battery-Monitor driver records and public GameSir client descriptions; no driver code is copied. The Nova family is limited to `3537:1098/100F/1040` and `FF7A`. A descriptor must prove one unnumbered Report 0 in each direction, with input capacity at least 19 and output at least 3. The request is Windows' Report ID slot `00` followed by `01 01`. A `F4` state frame may arrive first; the reader waits up to 800 ms for a frame beginning with `01` and reads byte 18: 0–100 is an exact percentage and `FF` is a charging sentinel; other values are rejected.

Cyclone 2 is limited to `3537:100B / FFF0:0040`, 64-byte input/output and Output Report `0F`, Input Report `12`. The fixed request is `0F 03`, which only causes the controller to stream state. Replies must be Report `12`, byte 35 accepts only 0/1 and byte 36 is a 0–100 percentage. Other reports, input lengths, charging enums and levels are rejected.

Neither path exposes settings writes; rumble, trigger, lighting, button, mode and configuration commands are unreachable. No matching hardware was available. Real caps, sleep, wired/2.4 GHz transitions, multiple controller instances and vendor-software coexistence remain pending.

## ATK N9 V2 ULTRA / MCHOSE V9 headsets

### Issue #25: V9 PRO additions (unreleased)

Protocol references: BatteryHub `9aee18ba1a8e4c7d50720ba4a2ddef08e10cf055`, `src/drivers/mchose_v9.rs`, and HaloBattery `bd54c9af4e37b6edba99f594df82996d13da7703`, `providers/mchose_v9.py` / PR #248. The latter reports a real `291D:385D` rising from 20% to 60% on the cable with status `00`, unlike the frozen percentage behavior documented for other V9 models.

V9 PRO alone now accepts valid percentages for `00/03` charging and `04` full, preserving the reported level rather than forcing 100%. `02` is discharging; `1A` and a complete `55 0A` report clear the old battery as offline. All replies still require 64 bytes. Echoes, unknown states and out-of-range levels are rejected. The `03/04/55 0A` interpretation comes from BatteryHub's protocol record, not this project's hardware tests.

The existing FF90 device key remains canonical. Other Report IDs may coexist only when the descriptor separately proves Report `55/64` in each direction. The primary collection gets at most two attempts; after failure, a new enumeration may select exactly one `FF82:0001 / 64/64/0` sibling in the same Windows USB interface instance, independently proven to carry Report `55/64`. Missing/ambiguous primary or alternate collections, different receivers and unproven descriptors prevent fallback. All exchanges share the existing channel lock: at most three 1200 ms battery attempts, with no extra card or settings writes. Confirmed firmware below `0008` blocks both routes. Matching hardware retesting of issue #25 is still pending.

### Existing FF90 paths

The FF90 headset backend gates identities by exact `FF90:0001`, Reports `55` in both directions and descriptor capacity. `373B:12D6` ATK N9 V2 ULTRA accepts a 22–64 byte input range; `373B:1262` N9 V2 Ultimate uses the same protocol. The fixed request is `55 65 01` plus 61 zeroes. ATK states `02/03/04` mean discharging, charging and full, all with byte 2 in 0–100; state 4 preserves the reported percentage.

`3837:600A` MCHOSE V9 Turbo+ retains 64/64 bytes. State `02` reads a percentage, `00/03` means external power with unknown level, and `1A` means explicitly offline; other states are rejected. External power carries a charging flag without substituting 100% or the previous percentage. Offline and silence are separate outcomes. The `3837:6008` lighting interface is never probed.

`291D:385D` V9 PRO uses the same FF90 battery protocol but adds a firmware gate. The same physical receiver must expose one `FF22:0001` collection whose descriptor proves Feature `AA/64`. A read-only `AA 01 01` plus 61 zeroes is followed by a 300 ms wait and Feature `AA` receive; bytes 2–5 are concatenated as decimal text to obtain the version. Confirmed versions below `0008` block battery I/O. Unknown versions, failed reads or ambiguous descriptors retain the conservative fallback without repeatedly retrying the firmware query.

None of these headsets has undergone this project's hardware acceptance. Real caps, charging/full/unplug transitions, sleep, firmware versions and vendor-software coexistence remain pending.

## MCHOSE QHW and BY keyboards

The current [M HUB](https://www.mchose.com.cn/) entry was checked on 2026-11-21. Application `assets/main-DIt5vAcV.js` has SHA256 `cb10c9d3d29505bef2e2d3207dbe223601ff84c46d772b4a0f1e93ef02391c1b`; the official manifest points to `cizhou/CZ_SHARED_DATA/main.002bbdb0f17b5f7135ee.js`, SHA256 `d47d1d0e9e86efbbc1888d17f3bc5cd5caba73c06149a6f1fe26bb3d9386cbc3`. No vendor implementation license was found. Files were inspected statically for protocol facts, without executing or distributing their code/assets, and cross-checked with MyFinder `73d99e2`.

The QHW catalog identifies G98 V3 wireless as `3837:1015 / MCHOSE G98 V3 2.4G / FF80:0001`. `getBattery` calls `_simpleGet(2308, [])`: Report `4D`, little-endian command `0904`, payload `01 03 00 04 09 00 ss cc`. Sequence increments modulo 256 and output checksum XOR excludes version, giving `0E XOR ss`. Reply version, flags, command, bizCode and sequence must match, with data length exactly two. Payload fields are charger enum and percentage; enum 2 is full, not actively charging. The official parser extracts the reply checkCode without proving its algorithm, so no incoming XOR rule is invented.

Input and output capacities are proven independently from Windows descriptors, with minimum lengths 11/9 including the report ID. Writes use the actual output capacity and replies must match actual input length. `NORMAL_MAX_PACKET_LENGTH=31` is a code limit, not a hardware descriptor measurement. Only battery GET is sent. Independent cold-start reads and stale sleep responses remain hardware questions.

BY `keyboardPwds` contains six-byte firmware model identifiers, not login credentials. Report `13` / command `05` reads the code at full-frame byte 5. The decoder never shifts bytes to force an expected model. Official `handleCommandResponse` checks packet count/index and discards byte 4 and the last byte; FA09 and new `41E4:2001` therefore do not inherit an unproven length-metadata or reply-checksum rule. Actual Report ID, 20-byte length, command, single-packet framing and echo rejection remain required. Z75S and separate VGN V98 Pro V3 retain their existing strict validation.

Recognized models also accept `0A`, type `05` battery notifications during the bounded battery-query window. M HUB's `batteryParser(false)` skips bytes 2–4 and takes percentage/flags at 6/7. Both flag nibbles must be 0/1; high nibble 1 means charging only below 100%, and full flags never replace the percentage. Unknown FA09 models accept only valid `4A` percentages, with unknown charging. Other named brands do not receive an extra MCHOSE identity query. Wireless BY zero is suppressed because it may be a sleep placeholder.

FA09 retains captured SET_REPORT transport; Z75S and `41E4:2001` use interrupt OUT without fallback resends. The latter requires exact generic product names, a 20-byte bidirectional `FF02:0002` or `FF04:0002` control collection and recognized model codes. FF02 supplies Report 13 directly without cross-interface pairing; a feature-only FF04 mailbox with capacities `0/0/8` is excluded. All entries require bidirectional Report `13` descriptor evidence and an unambiguous interface-group control collection; feature-only AULA/FA09 paths receive no command.

MyFinder #476 supplies two complete recorded frames: the identity does not prove G75 Pro, while battery gives a neutral 100% with unknown charging. #312 supplies a prefix whose trailing test padding is synthetic. No matching keyboard has undergone this project's hardware acceptance.

## MCHOSE G87 V2 GLW keyboard

This reader is independently implemented from pinned static M HUB/CZ SDK evidence and MyFinder `73d99e2087dd70ae8eef4199854e0c495a66f0bc` files `mchose_glw_keyboard.py` and `mchose_keyboard_hid.py`. `3837:3033` is shared by multiple keyboards, so entry requires the exact product `MCHOSE G87 V2 2.4G`, collection `0001:0000` and 65-byte input/output capacities. A descriptor must prove a sole input report ID, which may be zero, and a sole output Report 0. Multiple matching collections in one interface group are refused.

Windows HidP capacities include the Report ID slot, and ReadFile must also use the complete capacity. For descriptor-proven unnumbered input, the leading zero is removed after reception before parsing the 64-byte payload. Interrupt OUT remains restricted to this collection. Only 64-byte payloads with a leading Report ID are allowed:

```text
55 04 00 SS 38 00 00 00 ...    // read 56 bytes of base information
55 05 00 SS 38 OO OO 00 ...    // read the first 56 bytes of the active profile
55 05 00 SS 08 OO OO 00 ...    // read the final 8 bytes of the active profile
```

`SS` is the wrapping sum of payload bytes 4–63 and `OO OO` is the little-endian active-profile offset. Base byte 0 is the current index; a complete `0..3` permutation at bytes 2–5 maps to a real slot, while other layouts retain the documented legacy direct index. Each `05` response must declare 56 or 8 bytes and echo the offset. The combined 64-byte configuration uses byte 32 bits 0–6 for 0–100 percentage and bit 7 for charging.

Replies must match the `AA` marker, command, length and offset. Reply checksum and other header flags are unconfirmed and are neither required nor guessed. Base repair, mode changes, polling-rate, DPI, lighting, macro, pairing and firmware commands are unreachable. No G87 V2 hardware was available; real caps, sleep, cold start, profile changes and vendor-software coexistence remain pending.

## Edifier Halo Space

Battery command `D0` is independently implemented from FerrisPulse `335fb15`'s [public protocol record](https://github.com/Ferris-echo/FerrisPulse/blob/335fb15ba98be94a85e13061dc0812a04b3aadf6/docs/EDIFIER_HALO_SPACE_PROTOCOL.md), helper and packet tests. It specifies `2D99:E049 / FF14:0001`, 64-byte input/output, input prefix `2F BB EC` and output `2E AA EC`. `FF13` is a distinct collection. Upstream's broad collection fallback and permissive alternate headers are not used.

The fixed query is `2E AA EC D0 00 00 66` with zero padding. Its first byte already occupies the Windows report-ID slot; no extra `00` is prepended. Reply big-endian payload length must be one. Sum wire bytes 1–6 against byte 7 before unmasking byte 6 with XOR `A5`. Published prefix `2F BB EC D0 00 01 86 FE` yields 35%. Trailing historical scratch data never supplies battery or charging information.

Descriptors must additionally show only input `2F` and output `2E`; this conservative entry condition needs real caps acceptance. No C8 MAC, C9 name, C6 firmware or unsupported F2 status query is issued. Charging stays unknown rather than borrowing the upstream UI's false as evidence of discharge. Cross-process reply attribution, charging-cable disconnection and sleep-cache behavior remain hardware questions.

Upstream hardware claims are protocol-source evidence; no matching headset has undergone this project's hardware acceptance.

## Dareu Jm mice

Independently implemented from the [official Dareu WebHID driver](https://driver.dareu.com/allinone/) 1.3.26, its pairing map and product JSONs, cross-checked against OpenMouse `5a4f643`'s A950 PRO Mg record and Voltide `c1872c4`'s `DareuA950MouseProvider`. Official `jmdevice.js` SHA256 is `997fb0cb6331a68e730db1d59499cad11aaf0a976db70383f33aa476c1370427`; `global.js` is `cdb0d2db7f36bd53e87f906bc86749e498d45739dc6f815d6c033c441842accf`. Vendor resources were inspected statically and are not distributed.

Entry requires `260D:1114 / 1117 / 1175`, `FF02:0002`, bidirectional Report `08`, 17-byte full reports and a unique management collection in its USB interface group. The official current `ParseDevices` identifies Jm through FF02:2 Report 08. This implementation proves that collection directly; it does not borrow FF05 service collections from another receiver or guess physical associations across USB interfaces. Receiver IDs 1114 and 1175 do not prove a specific paired model.

| Interface PID | Runtime CID / MID | Official model | Capability |
| --- | --- | --- | --- |
| 1114 | 10 / 1, 10 / 3, 10 / 4, 10 / 39 | A950 PRO, A950 PRO Mg, two A950G catalog entries | Battery and actual PAW3395 DPI-stage reads/switching |
| 1117 | 10 / 3 | A950 PRO Mg wired | Same, with unverified wired transport |
| 1175 | 10 / 9, 4 / 9, 10 / 25 | Two A950 AIR entries, A950 GM | Battery and actual PAW3395 DPI-stage reads/switching |
| 1175 | 10 / 37 | LM180T | Battery/name only; PAW3950 settings are not accessed |
| Listed receivers | Unknown or missing identity | Neutral name | Valid battery only, without settings writes |

Command 03 establishes active status. Command 01 returns CID/MID/type at full-frame offsets 10/11/12. Its four random request bytes follow the vendor flow, but no challenge echo is established and they are not treated as a transaction ID. Battery command 04 requires byte 5 equal to two and percentage at byte 6. That conservative length requirement comes from Voltide's driver evidence; other 1114 firmware still needs verification. Charge enums 0/1 mean not charging/charging. Enum 2 remains unknown because the current official Jm energy pages display it as charging while Voltide describes full. Voltage and an unproven incoming checksum are not inferred.

Read the active one of four profiles without changing it. Memory addresses 2/4 contain stage count and zero-based active index with separate checksums. Read the actual 1–5 stages at `12 + 4 × index`; catalog defaults never fill missing settings. PAW3395 high bytes `00/44/88` encode successive 256-value groups at 50 DPI per step, constrained to the paired model's 100–26000, 100–30000 or 50–26000 range. Preserve raw indexes, duplicate values and X/Y values; each record must sum to `55`.

Reverse rereads verify the entire table and identity/profile boundaries. A configuration fingerprint includes identity, receiver type, profile, count, active stage and every record. A click rereads and compares this state before sending command 07 exactly once, changing only the two-byte active-stage pair at address 4. No count, DPI-table, button, macro, polling or profile edits are performed. Lost ACKs are not retried; a full readback must confirm the requested stage and unchanged surrounding records. Without a transaction ID or cross-process atomic lock, an external driver can still race the final check. Replacing a paired unit with the same model also lacks unique identity evidence.

Local validation uses synthetic reports constructed from documented fields. OpenMouse's 1114 hardware report is upstream evidence; no Dareu device has undergone this project's hardware acceptance.

## MCHOSE Feature mice

Cross-checked the current M HUB `main-DIt5vAcV.js` (hash above), including device/config parsers, write schemas, Feature transport and product catalog, against OpenMouse `5a4f643`'s [MCHOSE protocol record](https://github.com/OpenMouse-Project/mouse-protocol/blob/5a4f6433da3d70865d008874c7055016b336c197/docs/mchose-protocol.md) and published L7 Pro+ captures. No vendor or upstream implementation is distributed.

Entry is restricted to `3837:100B/1020/4018/4023/4019/4021/4015` or `5253:1020/1011`, `FF01:0001`, and a 65-byte Feature capacity. Descriptor caps must contain Feature 11/12; Feature 14 is allowed, other IDs are rejected. Firmware collection FF0B, MagDock, QHW keyboards, A7 V3 Report 4D, old A5 and Bluetooth are excluded. Ambiguous management collections are rejected and identical serial strings do not merge receiver instances.

Report 11 commands 03/06 invert the command and 19 zero argument bytes, leaving the remaining wire padding zero. Report 12 command 67 reads configuration. Each query sends once, then accepts two consecutive equal valid payloads within 1.9 seconds/20 reads at 90 ms intervals. Gaps, foreign commands and empty echoes reset that proof. Short replies may be the captured 21 bytes or Windows' 65-byte capacity; only their defined 7/11 bytes count. Config replies must contain 65 bytes, with all 63 configuration bytes stable.

Command 06's VID/PID identifies the mouse, not the shared receiver. The vendor parser's little-endian bit fields start at bit zero: mode is flags bits 0–2 and connection is bit 3. OpenMouse's high-bit interpretation is not reused. Published L7 Pro+ cable data decodes to `3837:4015`, 57%, charging, flags 00; receiver data gives the same mouse, 100%, not charging, flags 09. Wireless reads also check receiver VID/PID, pairing and online status with command 03 before/after. Charge enums other than 0/1 stay unknown. Wireless zero does not renew a sample because the vendor uses it as a sleep placeholder; valid wired zero remains zero. Explicit offline clears old battery, silence does not renew it, samples expire after 120 seconds, and the maximum background wait is ten seconds.

Runtime models include A7 V2 Pro `4018`, Pro+ `4023`, Ultra `4019`, Ultra+ `4021`, L7 Pro+ `4015`, L7 Pro `00B0` and A7 Ultra `1011`. Unknown models may retain valid battery but receive no configuration access. Some old `5253:1020` A7 Ultra receivers are documented to return empty 06 replies; product strings do not fabricate battery or establish A7 Ultra identity.

Read only the active one of three profiles. Config bytes 1/2 contain wired/wireless stage indexes in their low nibbles; byte 16 is the enabled count. Preserve raw indexes, duplicates and 50-DPI steps; six populated slots do not prove six enabled stages. Only the verified X values are displayed, without assuming Y equality or its enable mode. A7 V2 Ultra+ and L7 Pro+ have upstream whole-config write evidence and receive stage switching; other models remain read-only.

The fingerprint includes mouse VID/PID, firmware, transport and all 63 configuration bytes. A click reconfirms link, identity and config twice. Command 57 changes only the live link's stage nibble; all other 62 bytes and the polling-rate nibble are retained. After 400 ms, full readback must match every expected byte and the same connected identity. A send timeout is never retried or blindly rolled back. This switches existing stages only; arbitrary DPI/custom-preset writes are not offered. External-driver races after the last check and replacement by an identical model remain unresolved protocol limits.

Battery/config decoding uses published L7 Pro+ raw frames; other cases use synthetic reports. Wireless-zero placeholders cannot enable settings. Main and tray controls share the configuration token and backend queue. No matching MCHOSE mouse has undergone this project's hardware acceptance; Windows caps, stale receiver caches, complete sleep cycles and stage changes remain unverified.

## AJAZZ AJ179 PRO / GearHub

Cross-checked OpenMouse `5a4f643` [AJ179 PRO notes and original replies](https://github.com/OpenMouse-Project/mouse-protocol/blob/5a4f6433da3d70865d008874c7055016b336c197/docs/ajazz-aj179-pro.md) against the current [GearHub](https://qmk.top/) bundle and its [v4 driver](https://qmk.top/v4/) catalog/Pan1080 classes. Vendor source and assets were inspected statically, not copied into the implementation or distribution. Source SHA256 values are recorded in the corresponding Chinese section, including v4 `f1e16e07.js` (`43e9a29f48d16ee292aea1f229c0e17b984a039971cde54ad3917de2578e90cc`) and the AJ179 subclass `1167ee1d.js` (`af7392515ea3384e4db151de2d2b6c4c5165c9edd3ac5cb1a92424c9207a6106`).

Both vendor catalogs map mouse ID 1851 to AJ179 PRO; command 8F returns its little-endian 32-bit ID at body bytes 1–4. Host `3151:402D/4026` identifies receiver/USB transport only. Discovery requires one `FFFF:0002` management collection per Windows USB interface group, Feature capacity 65 and exclusively ID 0. The public descriptor has an unnumbered 64-byte body; Windows prepends the zero report ID. Truncated or shifted reports are rejected.

The receiver flow is F6/05 target selection, F7 send-ready, mouse command, F7 read-ready, FC notice-read and Feature GET. F7 bytes 0/5 are read/send readiness, byte 4 is mouse offline and byte 2 is mouse percentage; byte 1 is the keyboard's battery. Flags must be 0/1. All-zero, echoed, foreign-command and out-of-range replies fail validation. Each readiness wait is bounded to eight attempts and a deadline; individual Feature transfers use a 150 ms timeout. Charging has no verified field and USB does not query receiver battery.

Mouse requests store the complemented sum of their first seven bytes at byte 7. Reply byte 7 is not recalculated over returned fields, so no invented response checksum is imposed. Responses must match their command and differ from an unchanged request. The protocol has no transaction ID: identity boundaries and reverse configuration rereads reduce mistakes but cannot establish freshness of internally cached replies or exclude other processes' same-command responses.

The vendor's D3 `getMouseOption0` reads the current profile from byte 8; the AJ179 catalog has eight profiles. D4 uses that profile rather than OpenMouse's fixed profile 0. D4 bytes 2/3 carry active index/slot capacity; X starts at byte 8, Y at 24, with 16-bit little-endian values, and three-byte colors begin at 40. Each both-zero X/Y pair is disabled, including internal gaps; raw indices and duplicate values survive. The current catalog allows 50–32000 in steps of 50, whereas upstream hardware write evidence covers 50–26000. Higher valid readings remain visible, but any enabled axis over 26000 prevents whole-table writes.

The configuration token covers model ID and complete D3/D4 blocks. Switching reconfirms identity and configuration twice, then sends command 54 once, changing only command, active index and request checksum. All eight slots, disabled-slot colors and reserved bytes are preserved. After 400 ms, full table, original options and identity must match. Lost send completion leads to readback, never a resend or blind rollback. D3, key maps, macros, profile selection and polling rate are not written. Rate reads only decode established values; unknown codes have no default.

Published original frames decode AJ179 PRO, 85%, active stage 3 at 1000 DPI and five enabled slots in an eight-slot table. Synthetic tests cover nonzero profiles, internal disabled slots, separate axes, high-DPI read-only limits, configuration races, lost completion, ignored writes, altered neighbors, offline/wake and background refresh. No local matching hardware was available. Windows caps/Feature transport, receiver caches, physical switching, persistence, identical-model replacement and cross-transport deduplication remain hardware or protocol limits.

## AULA SC380 PRO

The official SC380 PRO installer (SHA256 `99a0987b762d0dc6e4b3ecb23afc32c2c57debf547f9b0e9ed503830e096b9b5`) contains `Dev/ms/MS.ini`, which identifies wired `258A:0136`, receiver `258A:0138`, model signature `04 00 00 00 00 2E` and PAW3311. The adapter was independently implemented from these facts and OpenMouse `5a4f643`'s [SC380 PRO protocol record](https://github.com/OpenMouse-Project/mouse-protocol/blob/5a4f6433da3d70865d008874c7055016b336c197/docs/aula-sc380-pro.md). Only receiver `FF02:0002 / Feature 09 / 520`, which has upstream Windows evidence, is enabled. A unique management collection per interface group and descriptor proof of exclusively Feature 09 are required. Wired mode, name-based matching and other AULA devices are excluded; vendor resources and upstream code are not distributed.

The Windows header is `09 checksum command argument 01 00 lengthLE16`, with payload at byte 8 padded to 520 bytes. The request checksum sums byte 2 onward. Short replies retain the request-header checksum, while settings replies include their payload in the sum. Full length, command, argument and declared data length must match; stale trailing bytes provide no freshness evidence. `05/01/6` reads the model, `07/00/1` reads link state and `09/01/1` reads battery. Only online value 1 is accepted. The zero battery payload is byte-for-byte the request payload, so this path publishes neither a real 0% nor explicit offline. No charging field is established. Queries wait 30 ms, each Feature transfer is limited to 150 ms and each operation has a 3.5-second deadline.

`44/00/400` reads the full settings block. Marker `64` and the PAW3311 low-five-bit sensor code `18` are required. Byte 3's low nibble is the one-based count 1–6 and its high nibble is the one-based active stage. X starts at byte 7 and Y at 27 as little-endian 16-bit words; DPI is `(word + 1) × 100` from 100–12000. Byte 2's low nibble maps 1–4 to 125/250/500/1000 Hz and is read-only. Original order and duplicate values are retained. The six default stages in the installer are not used as observed device data.

Configuration reads require two identical complete replies. The switching token covers the model and all 400 bytes. Before writing, identity, online state and the complete configuration are rechecked. `04/00/400` changes only byte 3's active-stage nibble and preserves every other byte. After 250 ms, the complete block is read twice and identity/online state is checked again. A lost send completion leads only to readback, never a retry or blind rollback. Device replacement, configuration races or changed neighbor fields fail the operation. The protocol has no cross-process transaction and cannot uniquely distinguish same-model replacement; hardware limits remain open.

Local fixtures are synthetic protocol reports, not matching hardware captures. Actual descriptor caps, wake behavior, physical stage switching and power-cycle persistence remain unverified in this project.

## AULA F75 / F87 PRO keyboards

The [official AULA HUB page](https://www.aulastar.com/aula-hub/) lists F75/F75 MAX, F87 PRO V2, F99 and F108 PRO/V2. Its web application returned 403 on 2026-11-21, so HUB 1.1.22's official offline archive was inspected without installing or running vendor programs. Archive SHA256: `f18f4bfa2a6d66f24bed8d2c17b61eff8530ebc9ad0615344f72003f5bf9db08`. Catalog bundle `index-npIkQlTa.js`: `0b97fd16dc42ad77da883c318af8924318aeebd759270c944518c8afe7278090`; Bytech bundle `index-BPTK-vUa.js`: `3090652c88abbaf61e68f1b643929ff4995068d309dbd6307f8aa6452e00d19b`. Only exact F75 and F87 PRO identities are matched; other catalog entries remain outside the claimed scope.

F75 code `03 00 00 00 00 CD` and F87 PRO code `03 00 00 00 03 E3` join the existing `Keyboard20` shared-receiver backend rather than starting another reader on the same `3554:FA09` channel. The interface must match the existing `FF02:0002`, 20-byte Report `13` and unique management-collection requirements. F87 is excluded because its official wireless catalog entry uses `FF00:0001`, which conflicts with this receiver path. An unknown code is never named as AULA from the receiver ID alone.

The AULA identity request uses Report `13`, command `05`, argument `01`, padded to 20 bytes; its additive checksum covers complete-frame bytes 0–7 and occupies byte 8. Battery command `4A 01` has no corresponding checksum. Replies require 20 bytes, the `13 command 01 00` prefix and freedom from an unchanged request echo; the model occupies complete-frame bytes 5–10. Battery percentages 1–100 are valid, with high nibble 1 indicating charging and low nibble 1 full. Unknown nibbles and the zero-payload placeholder/query echo are rejected. Per the AULA UI, charging may remain true at 100%; MCHOSE's full-battery suppression is not applied.

The shared backend tries a known cached protocol first, then probes AULA before MCHOSE on a fresh channel. A successful choice is cached for that Windows HID instance for 120 seconds, avoiding a 2.2-second timeout against the other framing on every poll. AULA battery is queried only after an exact model match, and identity must match again after the reading. Once a channel is definitively AULA, a failed sleep/wake read is not handed to MCHOSE for reinterpretation. Tests cover both request layouts, both recognized models, wrong codes, charging/full nibbles, unknown flags, zero placeholders, replacement between reads and instance isolation.

F75/F87 Pro receiver catalog entries use `3554:FA09 / FF02:0002` and six-byte model codes `03 00 00 00 00 CD` / `03 00 00 00 03 E3`. Wired entries use `258A:010C / FF00:0001`. The F87 receiver entry instead specifies FF00:1 and cannot be assumed equivalent. The wireless class selects actual input/output report IDs with a 19-byte body, command 05 for identity and 4A for battery. Identity appends an additive checksum at complete-frame byte 8, while the battery request has no equivalent checksum. Existing MCHOSE requests therefore cannot be extended just by adding names.

The wireless parser reads identity and battery from WebHID body byte 4; the following byte's high/low nibbles indicate charging/full. The vendor notification handler gives one message different interpretations by caller, which does not establish reliable standalone connection/battery evidence and is not subscribed here. Wired Feature bodies are 519 bytes, use identity 82/battery 87 and skip seven header bytes after removing the report ID. This does not validate the older eight-byte Feature 06 byte-3 battery guess, contradicted by MyFinder issues #99/#485/#477; that path remains disabled. F108ProV2C now has a separate implementation from its official catalog and 56-byte HFD information reader, described in the MT560, R9 and AULA / Dareu section below. This does not establish support for the non-C variant; actual caps and cold starts still require acceptance.

Local fixtures are synthetic reports constructed from the official static code. No local F75 / F87 PRO hardware validation exists; Windows SET_REPORT transport, receiver caching, switching between MCHOSE and AULA devices on one receiver and vendor-software coexistence remain unverified.

## 8BitDo Pro 3 controller

Cross-checked MyFinder `73d99e2087dd70ae8eef4199854e0c495a66f0bc` against the [8BitDo HID driver](https://github.com/libsdl-org/SDL/blob/5e7b0bd9f1fbe7e661cf6bb0cdbf31d37be2cf50/src/joystick/hidapi/SDL_hidapi_8bitdo.c) at pinned SDL commit `5e7b0bd9f1fbe7e661cf6bb0cdbf31d37be2cf50`. The SDL file SHA256 is `084a79270595e7a99c15b89c7e7b5f167fc1ae0156df8c51537e5c085fe8ed53`. Only battery facts were independently implemented; no SDL source or assets are copied.

Discovery is limited to D-input mode `2DC8:6009`, standard Gamepad `0001:0005`, and a descriptor proving that every Input Report ID is `04` with 15–64-byte input capacity. XInput mode uses another PID and does not enter this parser. The adapter opens a read-only handle for at most 64 reports within 400 ms and sends no Feature, Output, mode, lighting, rumble or initialization command. SDL reads Feature 06 to enable enhanced reports on other 8BitDo models, but a Pro 3 user confirmed Input `04` already carries battery in D-input Bluetooth with Steam closed and the controller freshly started, so that initialization is not copied here.

Byte 14 of the full input report stores the percentage in bits 0–6 and a charging bit at bit 7. Values 0–100 are retained and 101–127 are rejected. Following SDL's charged-state mapping, 100% is treated as full with `charging=false` rather than continuing to show an active charge in the tray. Each valid report supplies a new sample time; silence does not renew the previous value, numbers expire after 120 seconds and background publication remains capped at ten seconds.

Local fixtures are synthetic field constructions. No local Pro 3 hardware validation exists; actual Windows descriptors, charging transitions, sleep recovery, multiple controllers and coexistence with Steam or vendor software remain unverified.

## VGN Dragonfly3 SE

Cross-checked pinned VGN HUB resource `index-ZngoA_qG.js` (SHA256 `53adfab22f478249bdb9117bb26cedf8a7d3c6c561f2f2eb735e7d86e943be63`) at `Yd.GetBattery=48`, `oc.getBattery` and `sendHidBuffer`, against MyFinder `73d99e2087dd70ae8eef4199854e0c495a66f0bc` file `engine/providers/vgn_dragonfly3.py` (SHA256 `e91a2f755b2d6b84de3d088cfd7900d62300b3fb67a3762b88ccea9106c2e4bc`). Only protocol facts are independently implemented; vendor scripts and upstream implementation are not distributed.

The SE path matches 2.4 GHz receiver `391D:1A01 / FF01:0010`. Its descriptor must prove unnumbered input and output Report 0 at 65-byte Windows capacity and one eligible collection per interface group. Pro `1A03` uses the same transport as described below; the diagnosed `FF05:0002` collection, wired `1001` and other PIDs remain excluded. The request is `00 55 30` plus 62 zeroes. ReadFile uses the complete 65-byte capacity, then the zero ID is removed before parsing the 64-byte protocol payload.

The reply is correlated only by byte 1 equal to `30`. Byte 9 of 1 identifies wired mode, publishes no battery and explicitly clears any previous wireless percentage. With byte 9 zero, byte 8 accepts 0–100. Exact request echoes, short frames, out-of-range levels and unknown connection enums create no fresh sample. The vendor path establishes no charging field, so charging remains unknown. Each query has a one-second, 32-report bound; background publication is capped at ten seconds and a silent device stops renewing the old sample.

Local fixtures are synthetic field constructions. No local Dragonfly3 SE hardware validation exists; actual Windows caps, receiver caching, wake recovery, physical accuracy, 0% and vendor-software coexistence remain unverified.

## HECATE G3M PRO

Cross-checked MyFinder `73d99e2087dd70ae8eef4199854e0c495a66f0bc` file `engine/providers/g3m.py` (SHA256 `520c397ec971eba8d8d49eb2720721c3b9bcf15bcf1e5f6426c3991ca848349b`) and the protocol facts it cites from BoBppy/g3mpro-macos commit `6271ac2`. Only battery facts are independently implemented; upstream code and assets are not copied.

Only `320F:706E / FF1C:0092` is enabled, with a descriptor proving that input and output each contain only a 64-byte Report `04` and one eligible collection per interface group. The request is `04 20 00 1A 06` plus 59 zeroes; byte 1 (`20`) equals the sum from request byte 3 onward. Replies require 64 bytes, Report `04`, command `1A`, byte 7 not equal to `FE/FF`, and a percentage byte 8 from 0–100. Exact request echoes, short frames, wrong report IDs or commands and error status are rejected.

No response checksum algorithm or charging field is established, so neither is inferred. The adapter does not start a configuration session or read/write DPI, lighting, online handshakes or firmware. Queries are limited to one second, background publication to ten seconds, failed reads do not renew the old sample, and values expire after 120 seconds. Fixtures are synthetic protocol constructions; no local G3M PRO was available, so actual caps, sleep/wake, 0%, physical battery accuracy and vendor-software coexistence remain unverified.

## Receiver, keyboard and headset protocols

Only reviewed protocol facts are independently implemented. External source code, test tools and vendor assets are not distributed. Exact model, connection and hardware-validation limits are recorded in the [compatibility notes](COMPATIBILITY.en.md).

| Path | Evidence | Protocol facts and limits |
| --- | --- | --- |
| VGN YJX Pro / ryMs | Saved official VGN HUB `vgn-main.js`, SHA256 `2dc306331d30f874eec8a006f975ef5cac3ed2f18d3bef58e5dd089dc8d5cd5f`; FerrisPulse `a916c657c18034a30300dd08b33c6c192c86fb06`'s `VgnDeviceHelper.cs`; MyFinder `aa0228abbc850b693620d466147b35dfe50c8dca`'s `vgn_ry_ms.py` and PR #717 | `1A03` shares YJX command `30` with SE; the official parser identifies a cable flag rather than charging. Six ryMs receivers use F7, complemented-sum byte `08` and Feature 0/65; full-frame bytes 3/5 are percentage/sleep. No F6 initialization or FC configuration command is sent. |
| MCHOSE 4D | Saved official M HUB `main.js`, SHA256 `cb10c9d3d29505bef2e2d3207dbe223601ff84c46d772b4a0f1e93ef02391c1b`; Voltide `c1872c4c93124d62c05bf5887fe89c32c6be8dd6` K7 provider; MyFinder `aa0228a` protocol notes and #535 Windows descriptor | Fixed `4D 01 01 00 00 09 00 00 08`, padded to 64. Version, command, business code, sequence, declared length, optional XOR, mouse VID, connection and level are checked. Public Ultra+ 85%-charging and 42%-discharging payloads are replayed with reconstructed transport padding; they are not local captures. Unknown charge flags remain unknown. |
| MCHOSE K99 V3 (superseded evidence) | [mchose-hid-bridge `ad74f3e75fd5ae099b2ea4af039678c54dea73ac`](https://github.com/arutkowski00/mchose-hid-bridge/tree/ad74f3e75fd5ae099b2ea4af039678c54dea73ac), command03 replies and descriptor; M HUB SDK SHA256 `d47d1d0e9e86efbbc1888d17f3bc5cd5caba73c06149a6f1fe26bb3d9386cbc3` | The interpretation of `AA 03` byte8 as capacity has been withdrawn. Current decoding uses command05 byte40 with complete validation as documented above; actual charging remains unknown. |
| MOONDROP GM01 Pro | [MyFinder #127](https://github.com/wushuai0802/myfinder-device-battery/issues/127#issuecomment-6687188223), pinned `aa0228a` provider; saved BatteryHub `632f204c50c43355616bd32d17483c63b1bcac54`'s `moondrop.cpp`, SHA256 `c6b0bf3bb9496740487f65fa64f3d17d982d99381d8218f41f1195afe617753d` | Public prefix `4B 80 27 06 00 00 00 00 01 32` reports 50%. Firmware 1.5.3 records place all four collections on MI03, with volume and battery collections distinct. The original official HUB script was not independently obtained. |
| Rapoo VT 1851 | [FerrisPulse #76](https://github.com/Ferris-echo/FerrisPulse/pull/76); pinned `a916c657` helper SHA256 `1916585f63a15e2e1108fd5b643d65ad8d9a02f353d470de3c010085302cdee0` | Output BA followed by GET_REPORT(Input), not the ReadFile stream. The reader handles 31/32-byte layouts with a retained or replaced report ID. Configuration marker 0 is rejected; 1/2 mean discharging/charging. No EEPROM writes; receiver caches need hardware validation. |

Windows ReadFile requires the full HID capacity including the zero Report ID slot. A descriptor-proven unnumbered report loses that zero only after reception; subtracting one from the receive-buffer length is incorrect. The shared interrupt-input path used by VGN SE / Pro, K99 V3 and other callers follows this rule. GET_REPORT(Feature) has different returned-length semantics and retains its existing behavior.

All new paths use background polling, sanitized diagnostics and the shared sample-expiry model. Protocol tests, public-reply replays and this project's hardware acceptance remain separate. No newly supported model has been validated on local hardware; sleep caches, charge transitions and vendor-software coexistence remain pending.

## Domestic mouse, keyboard and headset protocols

The following protocols have separate matching rules and query status only.

| Path | Evidence | Implementation and limits |
| --- | --- | --- |
| Rapoo MT760 `24AE:1870` | FerrisPulse `a916c657c18034a30300dd08b33c6c192c86fb06` MT760 helper and PR #75; PyFlat/Device-Battery-Info PR #36 complete Windows 47% reply; Linux descriptor cross-check | One SET_OUTPUT_REPORT sends `BA A5 AA`; GET_INPUT_REPORT requests BA but returns a direct status layout. Only complete 32-byte replies are accepted. Busy `02` repeats GET only, bounded to 24 reads / 700 ms. `01 02 7F` means charging with unknown percentage. No transaction echo; receiver freshness remains unverified. |
| ATK / VXE NANO `373B:1216` | Official [ATK HUB 3.2.33](https://v3-hub.atkgear.com/) `useRemoteConfig-DYQXy-Fo.js`, SHA256 `78a7c52ed2cbd859f47ac68d535a369fa26d7775817d0b20e8c020f1418f24d3`; HaloBattery PR #350 commit `926bfc0affaf293d0c7af0bc949929568281d68f`; atk-tool PR #15 | Fixed BITMOUSE `08 7D 72 02 00 01 07 01` GET07. Input ID and capacity are independently descriptor-proven; Windows Configuration Manager identifies the USB parent for uniqueness. The public 90% record supplies a prefix, with synthetic test padding. Sequence is not interpreted as charging or voltage. |
| AULA F87ProV2 | MyFinder `aa0228a` complete 48% record; official HFD SDK SHA256 `888b4493bf0bcd25aceaefe29f4a9b0a6ee84b486cab92bbd31d531be4394d45` | GET_DEVICE_INFO page 0. Payload bytes 3/4 are low/high address bytes and both must match; byte 25 is percentage. The official FF68 catalog does not widen the observed FF60 path. Charging remains unknown. |
| AULA F99 MAX | [MyFinder #858](https://github.com/wushuai0802/myfinder-device-battery/issues/858) complete 68% two-page reply and 71% after correcting Windows report length; dedicated F99MAX 1.0.1 SDK `index-CPx-FK1k.js` | Model-specific contentSize=48, pages 0/18, each with a 32-byte body plus zero ID. This differs from the generic 56-byte, three-page reader. Firmware `0C45:800A`, wireless mode and battery must match before page two. The charge byte is range-checked as 0/1 without claiming its meaning. |
| EWEADN X87 | futao-awa/EWEADN_x87_Agreement `cea036b` `hid.js`, SHA256 `f04e7dc9c28e9584da2572cd565bf358ee762a9ad944c5a1de80300311683495`; marcelowbr/eweadn-x87 `3316109` `protocol.py`, SHA256 `2b7adb1e158fb8f2ebe1030166ffa674cddfac36b246ea9c6a306c59c38aab8c`; MyFinder #262 Windows interface record | One GET_INFO page, named X87 only after manufacturer=2 / product=5 / mode=2. Zero placeholders are rejected. Shared IDs do not establish other keyboard models. Upstream battery validation is also pending; local fixtures are synthetic. |
| MCHOSE V9 PRO 2 | The complete M HUB `main.js` snapshot and MC codec cited above; saved BatteryHub `632f204c50c43355616bd32d17483c63b1bcac54` hardware record; MyFinder `aa0228a` | Fixed `55 AA 01 00 01 00 01 0B 00`. MC type, subcommand, length and optional XOR validate `0001/0B` replies or `0004/22` notifications. The first body byte indicates sleep; the next contains a low-seven-bit percentage and charging bit. Upstream verified battery only; charging and sleep need local acceptance. |
| MCHOSE X9 | HeadsetControl `62e361b085d7716805a3bf524bc9cca3761e0e15` `mchose_x9.hpp`, documenting USBPcap comparison with M HUB; official BLK codec | Separate `6045 / MI00` identity, existing fixed FF90 query, no V9 PRO firmware request. `02` percentage, `03` charging only, `1A` clears the old value; `04` never fabricates 100%. The test's 20% is synthetic, not an X9 hardware measurement. |
| XIBERIA K06S | [MyFinder #846 hardware reply](https://github.com/wushuai0802/myfinder-device-battery/issues/846#issuecomment-7071675681) | Successful FF90 / Col03 only, fixed `55 65 00 00`; failed FF82 excluded. The public 64-byte reply supplies only prefix `55 65 00 64`, so test padding is reconstructed. Zero is indistinguishable from an echo; charging unknown. |

Shared state now retains fresh charging-only reports by replacing the entire old battery sample. The percentage is cleared, charging is displayed and the new state expires from its own timestamp. No previous percentage is copied into the new sample. Regressions cover first-read unknown charge, numeric-to-charging-only transitions, failure expiry and later percentage recovery across the main window and tray.

Hardware acceptance remains pending for every new model. Offline tests cannot establish NANO's actual topology/descriptor, receiver power-off caches, hot-plug behavior or vendor-software coexistence. The following sections record separate implementations for ATK 8K Nano, Rapoo MT560, MCHOSE K87S and AULA F108 Pro / V2C. Each has its own evidence and matching rules; a shared PID does not establish compatibility.

## ATK 8K Nano, Lingbao, keyboard and headset protocols

The five paths below independently implement protocol facts. Upstream implementations, vendor assets, analysis tools and test-device data are not distributed.

| Path | Evidence | Implementation and limits |
| --- | --- | --- |
| ATK 8K Nano `373B:1178` | Official [ATK HUB 3.2.33](https://v3-hub.atkgear.com/) `AtkRadioGroup-_tra2Wmk.js`, SHA256 `20497b7e1f847bf95474971c585a690a5e3d899a4278c20fe369075b52f8cc2b`; cross-check against BatteryHub `632f204c50c43355616bd32d17483c63b1bcac54` `atk_bitmouse.cpp` | Separate Holtek path: `FF10:0001`, bidirectional Report0/65 and Feature0/9. Input opens first, a bounded drain removes queued reports, then one `00 82 00 00 00 00 00 00 00` query is sent. At most 900ms / 32 replies. In the complete 65-byte Windows frame, payload8 contains the 1–100 percentage and charge bit; payload9=0 clears the old value. Real USB-parent uniqueness is required. No version, pairing or settings command is sent. |
| Lingbao M1 Pro `088D:052F` | Two complete 65% replies in [MyFinder #171](https://github.com/wushuai0802/myfinder-device-battery/issues/171); pinned `aa0228abbc850b693620d466147b35dfe50c8dca` `lingbao.py`, SHA256 `6d243070991a115a03b468495bd03c0fd749129191e0d194de168a40c361c084`, and its protocol note | Exact product, MI01, FF00:0001, real USB parent and sole Feature0F/33 with a proven per-report byte array. One GET_FEATURE and no write transfer. The 33-byte reply requires `M536` at bytes7–10 and `LX` at13–14; byte19 must be0 and byte18 must be1–100. All flag1 placeholders are rejected without renewing old samples. Charging and byte21 semantics remain unknown. |
| MCHOSE K87S `3837:3033` | Official [M HUB SDK](https://www.mchose.com.cn/cizhou/CZ_SHARED_DATA/main.002bbdb0f17b5f7135ee.js), SHA256 `d47d1d0e9e86efbbc1888d17f3bc5cd5caba73c06149a6f1fe26bb3d9386cbc3`, type130 / GLW catalog and codec; official `audioTrayDevices-O2LjYPNA.js`, SHA256 `0ccd97c9d36a216c7c3c0c29f76fd772a25a0f4b0d7964e1a577fcd4cef60d5c` | Exact `MCHOSE K87S 2.4G` only. Command04 reads base,05 reads the active profile in56+8 bytes, then04 verifies the first six base bytes and active slot are unchanged. Four reads within3 seconds, at most32 frames per page. Config32 low7 is a level, but this model has no1%-precision flag, so official ten-point bands are shown with≈. Zero/out-of-range values are rejected; charging unknown, no configuration repair. |
| Original AULA F108 Pro `05AC:024F` | Official [AULA F108Pro Driver1.0.0.3](https://cdn.aulacn.com/keyboard/AULA%20F108Pro%20Driver-1.0.0.3.exe), installer SHA256 `62babdfdca614e5c27919d26278c845c549f3943bf2076cef0b7d56ae7e2afe8`, internal DeviceDriver.exe SHA256 `c5dda120a840de278076c405c5faf3d1137bc440de882087c77f69d61e1a3ad7`; MyFinder#187/#862 interface inventories | Static extraction and disassembly only; vendor executables were not run. Native battery function0x4357D0 calls transaction0x44F4E0 with33-byte `00 20 01 00…21`, checksum at index32. The normalized32-byte reply must echo20/01/00 and byte3 must be1–100; charging remains unknown. Exact product, MI03,FF60:0061 and sole bidirectional Report0/33;600ms/32-frame bound. The F99 MAX HFD protocol is not used. |
| FIFINE HT6 `3142:00C3` | [HeadsetControl `62e361b085d7716805a3bf524bc9cca3761e0e15`](https://github.com/Sapd/HeadsetControl/blob/62e361b085d7716805a3bf524bc9cca3761e0e15/lib/devices/fifine_ht6.hpp) documents SoundLink capture, receiver firmware1.8 and headset4.2;80% prefix in `test_fifine.cpp` | Exact MI00,FF90:0001 and sole55/64 in each direction. One `55 65 01 00` request within1 second/32 frames. `55 65 percent 02/03` means discharging/charging, with0–100 percent. Command0A is power-off; state1A in a65 reply means lost link. Both clear old battery data. A1A byte in another command cannot disconnect the headset. No RGB, sleep-setting or Flash operation. |

A successful Lingbao receiver Feature reply does not independently prove mouse RF presence or a fresh physical measurement. The shared snapshot currently has a boolean connection field; an accepted reading means the receiver query succeeded, not that sleep caches are solved. Only two complete65% replies are public. Other68%/66% and fixed100/flag1 charging observations are tabular, and related test variants are explicitly synthetic. ATK8K Nano, K87S and F108 Pro fixtures are also synthetic; HT6's public prefix is distinguished from its reconstructed padding.

Samples expire after 120 seconds; background publication is capped at 15 seconds for F108 Pro and 10 for the other paths. Silence and Lingbao charging placeholders never renew old values. Local hardware acceptance remains pending for all five models, including actual descriptors and complete replies. Independent MT560 and F108ProV2C implementations are described below; the original F108 Pro protocol is not reused for V2C.

<a id="domestic-147"></a>

## MT560, R9 and AULA / Dareu devices

Independent protocol paths cover MT560, V9Pro+, R9, EM901 / CM610 Pro and three AULA HFD mechanical keyboards. Matching hardware acceptance remains pending. Public contributor observations and synthetic cases are identified separately. Upstream implementations, vendor resources and research files are not distributed with the source release.

### Rapoo MT560: persistent Telink8273 BB input

The official [A HUB script](https://hid.rapoo.cn/AHUB_WEB/dist/assets/js/index-cgGQw9wn.js), SHA256 `09a7906e669d75275a77ab394207bb6ab7264efa6eb6998fea3c792a31a36ecf`, maps MT560 to Telink8273_Mouse: wired `24AE:4504`, wireless `24AE:1872`, primary collection `FF00:000E`. [MyFinder #1060](https://github.com/wushuai0802/myfinder-device-battery/issues/1060) provides the wireless identity and collection inventory, without a complete BB capture or per-report descriptor. Only `1872` is enabled; MT760 and legacy VT BA queries are not used.

The official handler directly consumes Report `BB`, payload marker `B0` and at least six payload bytes. In a full Windows frame, byte 5 = 1 validates byte 6 as 0–100%; byte 5 = 0 is invalid battery data, not proof of disconnection or charging. Runtime selection requires one management collection under the actual USB parent, byte-array input IDs restricted to BA/BB, and a separately proven BB length of at least seven bytes. The parser accepts BB's own length or padding to the proven collection capacity, not arbitrary intermediate lengths. Only a read-only input handle is opened; no Output or Feature operation is sent.

The listener stays open across polls and processes at most 32 frames per batch. Once the queue empties, it publishes the newest valid sample with its original host receipt time. Silence does not renew that timestamp; samples expire after 120 seconds and background publication is capped at two seconds. Thirty seconds of silence or an immediate read failure triggers reopening with a two-second backoff, creating a short gap that may miss sparse reports. This recovery policy still needs real report-cadence testing. Native I/O cancellation waits for Windows completion, so stopping cannot be promised to have a strict deadline under a faulty driver. Receiver arrival time also does not prove a fresh physical measurement.

### AULA V9Pro+: Report 04 battery command 1A

Sources are the pinned [MyFinder `aa0228a` reader](https://github.com/wushuai0802/myfinder-device-battery/blob/aa0228abbc850b693620d466147b35dfe50c8dca/engine/providers/aula_mouse.py) and [protocol record](https://github.com/wushuai0802/myfinder-device-battery/blob/aa0228abbc850b693620d466147b35dfe50c8dca/engine/upstream-protocols.md#aula-v9pro-320f22ba-24-ghz-receiver). On 2026-11-18, three groups of nine unplugged / charging / unplugged observations reported 80→82→82% and charge bytes 0→1→0. These are upstream contributor hardware observations.

Matching is exact `320F:22BA`, `AULA-V9Pro+`, `MI_01 / FF1C:0092`, sole bidirectional byte-array Report `04/64`, and one management collection under the actual USB parent. The sole request is `04 00 00 1A` padded to 64 bytes. A full reply with that prefix uses byte 8 for 0–100% and byte 9 for charging 0/1. Parameter byte 4 is not a transaction echo, and no unproven reply checksum is imposed. Discharging zero is indistinguishable from an echo and rejected; charging zero is retained. One GET has a one-second / 32-frame bound without fallback interfaces. Topology and descriptors are rechecked under the receiver lock; unreadable same-model collections cannot be treated as absent.

### MCHOSE R9: MC battery with separate topology checks

Official [M HUB `main-DIt5vAcV.js`](https://www.mchose.com.cn/assets/main-DIt5vAcV.js), SHA256 `cb10c9d3d29505bef2e2d3207dbe223601ff84c46d772b4a0f1e93ef02391c1b`, maps `3837:6013 / MCHOSE R9` to MC and Report `55`. Public [#373](https://github.com/wushuai0802/myfinder-device-battery/issues/373), [#495](https://github.com/wushuai0802/myfinder-device-battery/issues/495), [#496](https://github.com/wushuai0802/myfinder-device-battery/issues/496) and [#497](https://github.com/wushuai0802/myfinder-device-battery/issues/497) add `FF07:0222`, without a full R9 reply or per-report descriptor. THX audio MI00 is not battery-interface evidence, and V9 PRO 2's MI03 is not borrowed.

Runtime Configuration Manager lookup establishes the actual USB parent, a unique `FF07:0222`, exact product name and bidirectional `55/64` byte arrays. The fixed `55 AA 01 00 01 00 01 0B 00` request is zero-padded to 64 bytes. GET `0001/0B` and notification `0004/22` validate header, version, flags, declared length and optional XOR; unchecked frames still require a zero checksum byte. Body byte 0 = 0 clears battery data; other states use body byte 1's low seven bits for 0–100% and its high bit for charging. Query echoes never create samples.

Enumeration and report proof are refreshed under the physical-parent lock before each query. Unknown topology or unreadable same-model collections block it. After a bounded old-queue drain, one query allows at most one second / 32 frames, without handshakes or settings. Test reports and interface numbers are synthetic; the official codec does not establish local cold-start, charging, sleep or vendor-software acceptance.

### Dareu EM901 / CM610 Pro: Feature 08 and Input 09

The pinned [MyFinder `aa0228a` reader](https://github.com/wushuai0802/myfinder-device-battery/blob/aa0228abbc850b693620d466147b35dfe50c8dca/engine/providers/dareu.py), [protocol record](https://github.com/wushuai0802/myfinder-device-battery/blob/aa0228abbc850b693620d466147b35dfe50c8dca/engine/upstream-protocols.md#dareu-em901-260d1074) and [#81](https://github.com/wushuai0802/myfinder-device-battery/issues/81) document EM901's query. The analyzed driver snapshot has SHA256 `afac433fbd34b67994886a079a917c832c7f5e12cd22189e5fd84b303f56052e`. A [CM610 Pro contributor report in #725](https://github.com/wushuai0802/myfinder-device-battery/issues/725#issuecomment-6969007615) and its [reader script](https://github.com/user-attachments/files/35007352/dareu.py) establish the split collection and reply checksum.

Only `260D:1074` and product `2.4G Wireless Receiver` are enabled. Feature `08/17` sends `08 04`, fourteen zeroes and checksum `49`. Input must be a 17-byte `09 04 00` reply, with byte 6 in 0–100 and nonzero byte 7 meaning charging. If `FF02:0002` declares Input 09, its length must be proven there; a failed response never falls back to another interface. Only when that input is absent may a unique `FF01:0000` under the same actual USB parent receive replies, with manufacturer `Compx` required on both interfaces. Split replies additionally require a modulo-256 byte sum of `55`. No reply checksum is established for the same-collection path, so that rule is not imposed there.

The input handle opens first, old input is drained within a fixed count, and one Feature query is followed by at most one second / 32 reads. Sending itself is limited to 250 ms and failed sends are not retried. Enumeration and reports are rechecked under the receiver lock; unreadable same-model collections block the query. No Output, GET_FEATURE, handshake, configuration, DPI or firmware operation is included. The display name remains EM901 / CM610 Pro because the shared PID and generic product do not prove one retail model; PID `1090` is disabled. Public split-route success is upstream evidence; this project's stricter Windows report checks remain unverified on hardware.

### AULA F108 Pro V2C, F87 Pro V2C and NOVA98: HFD56

The official [AULA HUB download page](https://www.aulastar.com/aula-hub/) links [AULA HUB.zip](https://www.aulastar.com/AULA%20HUB.zip), SHA256 `f18f4bfa2a6d66f24bed8d2c17b61eff8530ebc9ad0615344f72003f5bf9db08`. Static inspection of Hub 1.1.22 covers `index-npIkQlTa.js` (SHA256 `0b97fd16dc42ad77da883c318af8924318aeebd759270c944518c8afe7278090`), `info-DZvc7M4P.js` (`536e776b9dd8daff26a0be434bf47bf9960d550714fffb0b2ec206556bfc79a8`) and `hfd-sdk.es-CwIM3CGY.js` (`888b4493bf0bcd25aceaefe29f4a9b0a6ee84b486cab92bbd31d531be4394d45`). No vendor executable or script was run.

| Exact receiver product, shared `0C45:FEFC` | Collection | Firmware identity gate in information data |
| --- | --- | --- |
| `AULA F108ProV2C Dongle` | `FF68:0061` | `38A6:273A/2749` |
| `AULA F87ProV2C Dongle` | `FF68:0061` | `38A6:2712/2738/2747` |
| `AULA NOVA98 Dongle` | `FF80:0071` | `38A6:273B/275D` |

The catalog routes Pi / qH to the same Info class and 56-byte `getDeviceInfo` reader. FF67 and FF70 are permission aliases or auxiliary collections, not query fallbacks. Each actual USB parent may have only one matching management collection. Runtime proof requires sole Report 0 in each direction and 33/33- or 65/65-byte capacities; no uncaptured MI number is assumed. Discovery and reads re-enumerate under the parent lock, reject unreadable same-PID collections and then prove the target report.

The full Windows request starts `00 AA 10 len addrLo addrHi 00 last 00`. A 33-byte capacity reads offsets 0/24/48 with 24/24/8 data bytes; a 65-byte capacity reads 56 bytes once. After removing Report 0, replies must match `55 10`, both address bytes and the complete frame length; data begins at byte 8. The SDK calls byte 2 `lenOrType` and does not establish a common response checksum or tail flag, so neither is guessed. The first page's data bytes 4/5 and 6/7 must match the firmware identities above before later pages are requested. This is a conservative catalog/field consistency gate, not a mapping confirmed by a complete physical capture.

Only data byte 17 values of 1–100 are accepted. Data byte 16 (work mode) and byte 18 (charging) lack sufficient model-specific evidence and remain uninterpreted. Sample time is the first information page's receipt time, not completion of later pages. Background publication is capped at thirty seconds and samples expire after 120 seconds. At most three pages, 600 ms / 32 frames per page, and two seconds total are allowed. Original F108 Pro, non-C F108ProV2, F99 MAX and other shared-PID models do not enter this reader. No initialization, calibration, lighting, configuration or firmware command is sent.

Public V9Pro+ and CM610 Pro observations remain separate from synthetic MT560, R9 and HFD keyboard data. None constitutes this project's hardware acceptance or whole-brand compatibility.

## DELUX M900 Pro passive status evidence

Source: [VigilWatt c97adc389b60b0e945a62cddacbaaace39887723](https://github.com/evren-oct/vigil-watt/tree/c97adc389b60b0e945a62cddacbaaace39887723), `docs/hardware/brands/delux.md`, `DeluxCodec.cs`, `DeluxPlugin.cs`, `DockChargeFilter.cs`, `DeluxCodecTests.cs`. MIT attribution is retained in THIRD_PARTY_NOTICES.md.

Documented receiver: 1D57:FA65, usage 000A:0000, input 5/output 0/feature 0. Recorded contributor vectors are `03 30 40 01 59` (89%, discharging) and `03 30 40 03 59` (charging). The latter raw percentage is not trusted during dock charging. Flag 02/full-charge is only a synthetic upstream test and is not treated as confirmed telemetry. No complete HID descriptor or local hardware validation is available; report-ID proof is required at runtime. MI/Col positions in local tests are synthetic and are not imposed on real devices.

The Rust adapter independently implements transport, per-receiver state and lifecycle. Unlike upstream's shared filter and first-probe behavior, it never seeds a percentage from charging or synthesizes a fresh timestamp for held numbers. Initial reads, long gaps and read failures restart an 8-second settling window; no-frame/invalid frames fail without refreshing any sample. A valid charging-only or unknown-full frame clears old percentage in the main UI, tray and taskbar without affecting a second receiver. The implementation has no device write path.

Validation: recorded-vector replay plus synthetic transport, identity, ambiguity, multi-device, unplug, charge-transition, stale-state and GUI lifecycle cases. No real-device claim.

## HECATE Wireless Receiver (35BB:D3FB)

Sources are VigilWatt revision `c97adc389b60b0e945a62cddacbaaace39887723`: [HECATE hardware notes section 2](https://github.com/evren-oct/vigil-watt/blob/c97adc389b60b0e945a62cddacbaaace39887723/docs/hardware/brands/hecate.md), `HecateWirelessPlugin.cs`, `HecateWirelessFrameTests.cs` and `PulsarCodec.cs`. Upstream contributor 22469 recorded firmware 0102 interfaces and complete replies. No mouse-model field is known, and charging is unverified; neither the upstream fixed model name nor Pulsar charging semantics is assumed here.

Admission requires `35BB:D3FB / MI_01&Col05 / FF02:0002 / Input17 Output17` and one candidate management collection per receiver interface. Discovery reads metadata/descriptors only; sole Input/Output Report08 is checked before and after transport. A full raw descriptor is not public, so per-report admission still requires local hardware validation.

Only 17-byte STATUS03 / POWER04 queries are sent, with zero payload and checksum 0x55 minus the first 16 bytes, modulo 256. Complete recorded frames:

```text
STATUS request 08 03 00 00 00 00 00 00 00 00 00 00 00 00 00 00 4A
STATUS reply   08 03 00 00 00 01 01 31 AF F9 00 00 00 00 00 00 6F
POWER request  08 04 00 00 00 00 00 00 00 00 00 00 00 00 00 00 49
POWER reply    08 04 00 00 00 02 32 00 0F 08 00 00 00 00 00 00 FE
```

STATUS byte6 accepts offline/online 0/1. POWER byte6 is 0–100%; bytes8/9 contain big-endian millivolts, with 0/FFFF omitted. POWER byte7 always leaves charging unknown; STATUS bytes7–9 are uninterpreted. Replies require exact length, matching command, checksum, valid values and rejection of request echoes.

Each round runs STATUS→POWER→STATUS and timestamps the POWER result. Explicit offline clears the sample; any timeout or invalid reply prevents publication. Per-transfer limit is 1200ms within a 3200ms round budget; transport drains stale input first. Enumeration, handle opens and kernel cancellation completion are not hard real-time guarantees. Per-instance channel locks isolate receivers; removal never falls back to an identical neighbor. Scheduling has a 10-second publication interval cap and samples expire after 120 seconds. No Feature, DPI, polling-rate or identity commands are sent.

The two replies above are complete public captures; zero/full, unknown charge flags, corruption, disconnect, timeout and multiple-device vectors are synthetic. Local hardware acceptance, power-off caching, wake behavior, firmware variants, actual descriptors, charging semantics and vendor-client coexistence remain unverified.

## HECATE G5M Pro (35BB:D00B)

Pinned sources: VigilWatt `c97adc389b60b0e945a62cddacbaaace39887723` [HECATE hardware notes sections1/3](https://github.com/evren-oct/vigil-watt/blob/c97adc389b60b0e945a62cddacbaaace39887723/docs/hardware/brands/hecate.md), `HecatePlugin.cs`, `HecateCodec.cs` and `HecateCodecTests.cs`. Upstream contributors document capacities and comparisons with the official client. Published frames have omitted tails and tests reconstruct them with zeros; they are not complete captures or local hardware acceptance.

Admission requires `35BB:D00B / FF1C:0092 / Input64 Output64 Feature0` and no ambiguous management collection within the physical interface. No MI/Col index is established upstream, so none is borrowed from another model. Sole Report04 in both directions is checked before and after transport; this stricter runtime admission still needs actual-descriptor validation.

The only query is `04 00 00 1A` padded to64 bytes. A status reply must have exact64-byte length, header `04 00 00 1A 00 00 00 00` and byte8 in1–100. Byte9:0=discharging,1=charging,2=full. Full maps to no longer charging only at100%; flag2 below100 remains unknown. Other flags remain unknown regardless of percentage. Zero includes a possible exact request echo and documented sleep/wake transients, so it is rejected without treating it as an offline code.

Documented prefixes include charging22% `04 00 00 1A 00 00 00 00 16 01`, charging/discharging at31% and full100% with flag2. Heartbeat prefix `04 AA 00 AA 00 00 00 00 FF 00` represents a receiver/client session and is not mouse connectivity or battery evidence. Only valid status received during a query transaction creates a sample.

Per-receiver schedules use path and serial fields; queries are at least60 seconds apart with one query write per round. Transport timeout is at most1200ms within a1500ms read-round budget, draining residual input first. Enumeration, opens and kernel cancellation are not hard real-time guarantees. Cached results retain the original measurement time. Failed queries clear the internal cache without refreshing UI readings, which expire after120 seconds. Removal, serial changes or ambiguous management collections clear the schedule; lost descriptor proof or overdue results prevent publication. There is no independent power-off marker; neither silence nor heartbeats infer mouse connectivity. No Feature, identity, DPI, polling-rate or configuration commands are sent.

Tests cover reconstructed prefixes, exact header/length, zero/range boundaries, charge flags and inconsistencies, heartbeat/echo rejection, timeouts, throttling, timestamps, descriptor changes, multiple receivers and GUI expiry/recovery. Actual zero, full frame tails, firmware variants, power-off caching, descriptors and HECATE Connect coexistence await hardware validation.

## AULA G9 headset

Pinned sources: VigilWatt `c97adc389b60b0e945a62cddacbaaace39887723` [AULA hardware notes section3](https://github.com/evren-oct/vigil-watt/blob/c97adc389b60b0e945a62cddacbaaace39887723/docs/hardware/brands/aula.md), `AulaG9Plugin.cs`, `AulaG9Codec.cs` and `AulaG9L9AndVgnV98Tests.cs`. Contributor wx2995 supplied PR#31; the upstream maintainer did not retest hardware. The published76% charging fixture is built from assigned fields and zero padding, not a complete raw capture.

Admission requires `38A6:0030 / FFAB / Input64 Output64` and no duplicate vendor collection within the physical interface. Usage ID, MI/Col and Feature capacity are not recorded, so these are not borrowed from another model. Runtime proof checks the actual usage against enumeration and requires sole input report`AB`; this stricter rule awaits actual-descriptor validation. Output capacity is admission metadata only; no write access, Output or Feature reports are used.

Status frames require exact64-byte length, header `AB 47 4D 86`, byte6 in0–100 and flag byte7. Only02 is established as charging; other flags remain unknown instead of assuming discharging. Zero-level/zero-flag means unavailable on firmwareV0.0.4, publishing presence while clearing old battery/charge state. Other valid frames retain percentage, including synthetic zero-while-charging cases; actual zero remains unverified. Bytes4/5 and the tail are uninterpreted; no checksum is invented.

Upstream reports one frame per second. Each read opens a new read-only handle and waits at most1.5 seconds/32 frames, skipping unrelated/invalid data. Silence, errors, overdue input or lost descriptor proof do not publish samples. Measurements use receipt time, publication intervals are capped at2 seconds and samples expire after10 seconds. Paths and serial fields validate the target, with per-physical-channel locks isolating receivers. This implementation does not maintain a continuous listener, so it does not infer power-off from10 seconds of silence; silence expires the reading and enumeration handles receiver removal.

Tests cover reconstructed fields, zero/zero placeholders, unknown charge flags, battery replacement jumps, length/header/range boundaries, frame/time limits, descriptor loss, multiple receivers, removal and GUI clearing of battery/charging state. Complete frames, actual usage/descriptors, firmware variants, steady reporting cadence, actual low battery and vendor-client coexistence await local hardware validation.

## AULA L9 Ultra

Pinned sources: VigilWatt `c97adc389b60b0e945a62cddacbaaace39887723` [AULA notes section4](https://github.com/evren-oct/vigil-watt/blob/c97adc389b60b0e945a62cddacbaaace39887723/docs/hardware/brands/aula.md),`AulaL9Codec.cs`,`AulaPlugin.cs` and`AulaG9L9AndVgnV98Tests.cs`. The PR31 contributor reports hardware success; the maintainer did not retest.

Admission is`38A6:28FD/FFA8`, with one management collection per physical interface. Complete capacities are not documented, so runtime proof requires sole input Report0A/output Report0B and uses their capacities (input19–64, output3–64). Send only`0B 81 00…` padded to output capacity; replies must match input capacity and prefix`0A 81`. Byte18 is0–100%, byte17 accepts charging0/1; other flags are unknown. Different report IDs exclude request echoes; no checksum or unknown-field semantics are invented.

Discovery reads descriptors only; transport rechecks proof before/after, sends once per round and limits transport to1200ms within1500ms. Each receiver is queried at most once per60 seconds, including failures. Cached timestamps stay unchanged; samples expire after120 seconds. Paths/serials isolate receivers; removal, ambiguity and replacement clear schedules. Enumeration, opens and kernel cancellation are not hard real-time guarantees. The64% charging fixture is reconstructed with zeros; boundaries/timeouts/isolation are synthetic. Actual descriptors, full frames, sleep caching, true zero, dock and client coexistence await hardware validation.

## MCHOSE A5 V2 Ultra

Pinned sources: VigilWatt `c97adc389b60b0e945a62cddacbaaace39887723` [MCHOSE notes section6](https://github.com/evren-oct/vigil-watt/blob/c97adc389b60b0e945a62cddacbaaace39887723/docs/hardware/brands/mchose.md),`MchoseMouseProtocol.cs`,`MchoseA5Codec.cs` and tests, credited to kaniu.

Only`3837:100C / FF01:0001`; Feature capacity21–65/input3–65, runtime proof of Feature11 size21 and sole input Report13, no ambiguous collection. Open read-only input and drain at most8 old notifications (abort before SET if still busy). SET exactly`11 F9` plus19 FF bytes; wait for a complete`13 ?? F9…` input before one GET Feature11. No GET after missing/wrong notification, SET failure or deadline. Notifications lack transaction IDs; late cross-process notifications remain a hardware validation concern.

GET must be exactly21 bytes with`11 F9`, inverted little-endian VID41E4/PID1101 or1102, inverted byte11 percentage0–100 and byte12 charge0/1/2. Zero means discharging, one charging; two means charging stopped only at100%, otherwise unknown. The upstream100% discharging vector is22 bytes (one extra trailing FF). Tests retain it verbatim, reject it as an actual transfer and validate its first21 bytes against the documented transfer size. Original:`11F91BBEFEEEF9FDF9FFF69BFF9BFFFFFFFFFFFFFFFF`. Echoes fail identity checks; inversion is not a checksum.

Each round allows one SET/GET and at most32 input reads. SET/GET are individually capped at400ms; notification plus GET has600ms after SET, within1500ms total. Opens/kernel cancellation are not hard real-time guarantees. Queries are at least60 seconds apart per receiver even on failure; cached timestamps stay unchanged and expire after120 seconds. No DPI/rate/settings writes. Tests include the public reply and synthetic order/length/identity/range/timeout/isolation cases. Notification cadence, full descriptors, firmware variants and official-client coexistence remain unverified.

## Razer Kraken V4

Pinned sources: VigilWatt `c97adc389b60b0e945a62cddacbaaace39887723` [Kraken device notes](https://github.com/evren-oct/vigil-watt/blob/c97adc389b60b0e945a62cddacbaaace39887723/docs/hardware/devices/razer-kraken.md),`RazerKrakenCodec.cs`,`RazerKrakenPlugin.cs` and tests. Upstream kaniu researched Synapse and provided hardware replies.

Admission:`1532:056C / FF14:0001 / Input64 Output64`, sole Report02 both directions. Only commands21(power)/2A(charge), transaction60, request direction00 and dongle flag80. Request byte62 XORs bytes0–61; reply byte62 XORs bytes1–61, excluding report ID. Replies require exact64 bytes, Report02, success02, transaction60, matching command, direction01, payload length1 and checksum. Byte13 is percentage0–100 or charge flag0/1; other charge flags stay unknown.

Each receiver sends one query per round at least60 seconds apart. POWER saves its measurement time; CHARGE follows next round, and only pairs less than120 seconds apart publish. Failure discards the incomplete pair and restarts at POWER. Paired battery_at always comes from POWER. First display waits another round; later updates are roughly120 seconds apart. Readings expire after180 seconds; neither cached publication nor charging queries renew percentages. Paths/serials isolate schedules, removal/ambiguity clears them, descriptors are checked before/after, transport is capped at1200ms within1500ms. Opens/kernel cancellation are not hard real-time guarantees.

Complete public63% power and not-charging replies are used verbatim from pinned tests. Other zero/full, charging/unknown flags, corruption, timeouts, timestamps and multi-instance cases are synthetic. Local hardware acceptance, complete descriptors, firmware variants, sleep caching, full battery and Synapse coexistence remain unverified.

## Inphic 1EA7:0064 receiver

Source: [mouse-battery-tray `c94144bdc24bfcabb01badbbcabcf36b30ecdfa3`](https://github.com/minghao680/mouse-battery-tray/tree/c94144bdc24bfcabb01badbbcabcf36b30ecdfa3), protocol comments and `ReadBattery` in `MouseBatteryTray.cs`. MIT attribution is in THIRD_PARTY_NOTICES.md. Upstream arms Windows input before `HidD_SetOutputReport`. This implementation uses the project's cancellable overlapped `IOCTL_HID_SET_OUTPUT_REPORT` transport and sends no initialization or setting commands.

Admission: `1EA7:0064 / Col01 / FFB5:0001 / Input8 Output8 Feature0`, sole bidirectional Report `B5`, one management collection per group. The only request is `B5 01 00 00 00 00 00 00`; replies must be exactly 8 bytes with prefix `B5 01 01` and byte3 in 0–100. Echoes and other markers are rejected; charging stays unknown. One query per round uses a 2500ms wait budget, with input armed before output and finalized/cancelled on send failure or timeout. Opens, locks and kernel cancellation are not hard real-time guarantees.

The independent Rust adapter locks each receiver channel. Failures publish no sample; readings expire after 120 seconds and publication is capped at 10 seconds. Synthetic tests cover all percentages, length/marker errors, echoes, wrong interfaces and multiple receivers. No complete raw capture or local hardware acceptance is claimed. Actual descriptors, true zero, power-off caching, sleep and vendor-driver coexistence remain unverified.

## Rapoo VT3 PRO MAX 24AE:1244

Primary source: [Wireless-Device-Battery-Monitor `7f78da506cb7bb12904d1a8e988191854e781ede`](https://github.com/ferloom/Wireless-Device-Battery-Monitor/tree/7f78da506cb7bb12904d1a8e988191854e781ede), `rapoo.rs` (`LISTENED`, `decode`, FF00:0002 listener), GPL-3.0. It explicitly lists `1244`, seven-byte `BB B0` reports, byte6 percentage and byte5 charging. Detailed charging captures are from a VT9 PRO using this protocol, not this project's VT3 PRO MAX hardware. The `zbndev/rapoo_battery` protocol notes also document 1244, 0–100 and states 1/2; its GPL-2.0 implementation was not imported.

Admission requires `24AE:1244 / FF00:0002 / Input7 Output7 Feature0` with sole input Report `BB`. Only a read-only handle is opened; no command is sent. A poll waits up to 3500ms or 32 frames and accepts exactly seven bytes beginning `BB B0`, byte5 equal to 1 (discharging) or 2 (charging), and byte6 in 0–100. State admission is stricter than the primary source. Zero is covered as a synthetic range boundary, not a recorded hardware observation. Ten-byte BC transition collections and 19-byte nRF54L reports are excluded.

Ambiguous collections are rejected; receiver identities remain isolated. Silence does not renew samples, which expire after 120 seconds; publication intervals are capped at 10 seconds. This is a bounded per-poll listener, so it may miss pushes and never treats one quiet poll as power-off. Frames in local tests are reconstructed synthetic data. Charging transitions on 1244, zero, cadence, descriptors and driver coexistence await hardware acceptance.

## ROG Azoth through OMNI

Source: [G-Helper `ddece35f5cb3b19b46ad88db1e06d3db036f511f`](https://github.com/seerge/g-helper/tree/ddece35f5cb3b19b46ad88db1e06d3db036f511f), `Azoth.cs`, `AsusKeyboard.cs` and `PeripheralsProvider.cs`, GPL-3.0. It establishes OMNI `1ACE`, `mi_02&col02`, Report02, 64 bytes, keyboard query `12 01` and paired Azoth PID `1A85`. The independent Rust adapter supports only this keyboard, not Azoth Extreme or other shared-receiver models.

Requires unique keyboard `0B05:1ACE / MI_02/Col02 / FF00:0001 / 64/64/0` and sibling management `MI_02/Col01 / FF02:0001 / 64/64/0`, with sole bidirectional Report02/01 proven at runtime. Discovery queries the 64-byte `01 A0 00` pairing table and requires exactly one `1A85 → Report02` entry. Every read checks pairing before and after battery; any mismatch prevents publication. The existing mouse discovery's OMNI pairing query uses the same process-local channel lock so the two readers cannot consume each other's management reply.

The keyboard request is `02 12 01`, zero-padded to64. Replies require exactly64 bytes and the matching prefix, with byte6 in0–100 and byte9 interpreted only for0/1 (not charging/charging). Other charge values stay unknown. Exact request echoes are rejected, so zero battery with an otherwise zero body does not independently establish a valid zero. Each exchange has a1200ms wait budget, with three exchanges per read. Only pairing/battery queries are sent, no mouse settings. A keyboard target replaces its own generic receiver placeholder while independent mouse readings remain.

Synthetic regression covers mouse/keyboard pairing separation, lengths, wrong collections, pairing changes, multiple receivers, shared locks and placeholder replacement. Failures do not renew readings; expiry is120 seconds and publication is capped at10 seconds. Local hardware acceptance, actual descriptors, keyboard-only or mixed pairing, sleep and Armoury Crate coexistence remain unverified.

## Valkyrie VK M3 lite (249A:5C2F)

Source: static disassembly of the vendor driver `VK M3 Series.exe` v1.0.0.4 plus local captures from this project; no third-party implementation was ported. `config.xml` maps `VK M3 lite → M220` and `VK M3 → E023`, with 2.4 GHz at `249A:5C2F` and wired at `248A:5C2E/5D2E/5E2E`, all declared with `hid_interface="...&MI_02"`.

Frame building and exchange (`0x44a240` dedicated query, `0x44a340` generic send): `memset(buf,0,0x41)` → `word[buf]=0x1000` (`[0]=0x00 [1]=0x10`) → checksum `sum([5..=31]) & 0xFF` into `[32]` → `WriteFile(33 bytes)` → poll `ReadFile(33 bytes)` every 30 ms up to 50 times, treating `[1]==0` as success. The shared layout is `00 cmd 00 01 len payload… checksum`; commands are `0x10` device info, `0x11`, `0x12`, `0x13` DPI stages, `0x14` lighting, `0x15`–`0x17`, `0x20`. The vendor start-up order is `0x10 ×2 → 0x11 → 0x12 → 0x13 → 0x14 → 0x15 → 0x16 → 0x17 → 0x20`.

Captured replies (`249A:5C2F`, one mouse across a plug-in and a plug-out round, each reproduced):

`00 10 00 01 0B | 4D 32 32 30 | 84 01 | 11 01 00 5B 01 | 00 ×16 | D4` (discharging)
`00 10 00 01 0B | 4D 32 32 30 | 84 01 | 11 01 01 64 01 | 00 ×16 | DE` (charging)
`00 10 00 01 0B | 4D 32 32 30 | 84 01 | 11 01 00 5E 01 | 00 ×16 | D7` (after unplugging)

- `[4]=0x0B` is the payload length (4+2+5);
- `[5..9]="M220"` matches the dev_id in the XML, and `[9..11]=0x0184` matches the USB bcdDevice;
- `[13]` is the charge flag: `0x01` while plugged in, back to `0x00` immediately after unplugging. Only 0/1 are interpreted; any other value stays unknown;
- `[14]` is the percentage: `91` discharging, `100` charging, `94` after unplugging. Going 91 → 94 within minutes is consistent with a real top-up, so the `100` while charging is a fixed charging-state reading (a cap or placeholder) rather than true remaining capacity. While `[13]=1` this implementation therefore publishes charging only and suppresses `[14]`, matching other charging-only paths such as IN9; once the flag returns to `0` the real value is published again;
- `[15]=0x01` looks like an online flag, but it was not reproduced while disconnected, so it is not published;
- `[32]=0xD4 / 0xDE / 0xD7` equals `sum([5..=31])`, i.e. the vendor's own checksum.

Admission: `249A:5C2F / MI_02 / 0001:0000 / 33/33/0` with a single candidate per collection group. The reply must be exactly 33 bytes with command `0x10`, `[2]=0 [3]=1 [4]=0x0B`, model echo `M220`, a zeroed `[16..32]`, a valid checksum and `[14] ≤ 100`. This collection reports zero Button/Value caps and `IOCTL_HID_GET_REPORT_DESCRIPTOR` is unavailable, so identity has to rest on the model echo and checksum rather than the descriptor; this is the first read-only mouse path in this project to substitute protocol self-identification for descriptor proof.

Reads: each poll sends `0x10`; the detail pass adds `0x12` (polling rate) and `0x13` (DPI stage table). Lighting (`0x14`), buttons and macros (`0x08`/`0x09`) and other session commands are not touched. Samples expire after 120 seconds, publication is capped at 10 seconds, and silence does not renew the sample time. The vendor app contends for the same interface while running, which surfaces as silence and is never shown as 0%.

### Polling rate and DPI stages (read)

- `0x12`: `00 12 00 00 …` → `00 12 00 01 01 <index> …`, rate `= 125 × 2^index` (`02` = 500 Hz on this device). The vendor binary carries the labels `125Hz / 250Hz / 500Hz / 1000Hz / 2000Hz / 4000Hz / 8000Hz` — seven steps, exactly `125 << index` — while `mouse_vk m3 lite.xml` declares `report_max="4"`. Hardware accepts only index 1 (250 Hz) and 2 (500 Hz): writing 0 or 3 answers `03 01` (refused), so the option list carries 250/500 only; any other index still converts for display.
- `0x13`: `00 13 00 00 …` → `00 13 00 01 19 | 16 | 10 00 10 00 18 00 18 00 28 00 28 00 64 00 64 00 A0 00 A0 00 DC 00 DC 00 | 00 00 | 76`. `[4]=1+4×count`; `[5]=(active<<4)|count`; then `x` and `y` per stage as little-endian u16 in units of 50 DPI (`0x16→800`, `0xDC→11000`). This device reports six stages 800/1200/2000/5000/8000/11000 with stage 1 active. The vendor app shows 12000 for the last stage while the device answers 11000, so the read-back is the only trustworthy source.

### Writes (`[3]=1`, `[4]=length`, payload from `[5]`)

- `0x02` polling rate: `00 02 00 01 01 <index>` — one byte, applied immediately.
- `0x03` DPI: `00 03 00 01 25 | (active<<4)|count | x_lo x_hi y_lo y_hi …` — the **whole table in one frame**. In the vendor's `0x434280` the `[4]` byte is the constant `0x25` (`1 + 4×9`, the maximum nine-stage record length), not the real payload length, and is copied verbatim. The head's high nibble is the active stage, so switching a stage is the same table with a different head: writing `… 26 …` made the read-back `[5]` become `0x26`, and `… 16 …` returned to stage 1.
- Sending a single stage (5-byte payload) is taken literally as "the table now holds only this stage", leaving a truncated table behind; the whole table must be rewritten every time.
- **`0x0F` is not a commit but "restore defaults"**: `00 0F 00 01 01 FF` pushes the polling rate back to the XML default of 250 Hz and the DPI table back to its defaults. Measured: writing `00 02 00 01 01 02` (500 Hz) and then `0x0F` reads back `01`; without `0x0F` it stays at `02`. In the vendor app it backs the "reset DPI / reset polling rate" dialogs, so this project never sends it.

Reply status in `[2]/[3]`: `00 01` on a write means "accepted and applied"; `03 01` means **refused** (the frame still echoes the value we sent, only the status differs); `01 00` processing (resend later); `02 FF` failed (every setting command while the mouse sleeps).

Measured: writing `00 02 00 01 01 02` answers `00 02 00 01 01 02` and the very next `0x12` read returns `02`; writing `00 02 00 01 01 03` or `… 00` answers `03 01` and the read never changes. The backend therefore treats "write → read-back matches" as success: `03 01` becomes "the device refused this value", `02 FF` asks for a wake, and only `01 00` or silence is retried (up to 4 times).

The vendor's four profiles live in a local SQLite database (`%LOCALAPPDATA%\VK M3 lite Files\db\mouse_vk m3 lite_data.db`, tables `t_profile_data` / `t_configdata`); switching a profile there is also a block-by-block upload, with no device-side "select slot" command in evidence. This project therefore has no device slots: software presets use the built-in `DpiPresets` (up to 4, stored on the host, mapping DPI values to shortcut stages).

Boundary: 2.4 GHz receiver only. Wired `248A:5C2E/5D2E/5E2E` and `E023` (non-lite VK M3) are not enabled without hardware checks; the `0x11` and `0x14`–`0x20` reply fields were used only for verification and do not reach the UI. The charge flag and the percentage are both settled by the plug-in/plug-out rounds: `[13]` follows charging 1/0, `[14]` pins at 100 while charging and returns to the real value 94 after unplugging. Because 100 is that state's placeholder, charging shows "charging" without a number, and the number returns to the real value after unplugging; `[13]` is still only interpreted as 0/1.
