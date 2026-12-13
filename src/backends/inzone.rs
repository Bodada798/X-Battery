//! INZONE receiver battery queries. No headset setting commands are sent.
use super::*;
use crate::hid::HidDevice;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant};

pub struct Inzone;

const SONY_VID: u16 = 0x054c;
const INZONE_H9_GEN1_PID: u16 = 0x0e53;
const SERIAL_BAUD_RATE: u32 = 460_800;
const SERIAL_LINK_TIMEOUT_MS: u64 = 200;
const SERIAL_INIT_TIMEOUT_MS: u64 = 200;
const SERIAL_BATTERY_TIMEOUT_MS: u64 = 800;

/// Windows 设备管理器“端口 (COM 和 LPT)”类 GUID：{4D36E978-E325-11CE-BFC1-08002BE10318}
const GUID_DEVCLASS_PORTS: crate::win32::Guid = crate::win32::Guid {
    data1: 0x4D36_E978,
    data2: 0xE325,
    data3: 0x11CE,
    data4: [0xBF, 0xC1, 0x08, 0x00, 0x2B, 0xE1, 0x03, 0x18],
};

fn control(i: &HidInterface) -> Option<&'static str> {
    if i.vendor_id != SONY_VID || i.usage_page != 0xff04
        || i.input_len != 64 || i.output_len != 64 { return None; }
    match (i.product_id, i.usage) {
        (0x0ebf, 2) => Some("Sony INZONE H5"),
        (0x0fa8, 1) if i.path.to_ascii_lowercase().split(['#', '&']).any(|p| p == "mi_05") =>
            Some("Sony INZONE H9 II"),
        _ => None,
    }
}

fn is_serial_target(interface: &HidInterface) -> bool {
    interface.vendor_id == SONY_VID
        && interface.product_id == INZONE_H9_GEN1_PID
        && interface.path.starts_with(r"\\.\COM")
}

/// 从端口友好名称（如 `"USB Serial Device (COM5)"`）提取 `COM<N>`。
fn port_from_friendly_name(name: &str) -> Option<String> {
    let mut rest = name;
    while let Some(open) = rest.find('(') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find(')') else { break; };
        let candidate = rest[..close].trim();
        let upper = candidate.to_ascii_uppercase();
        if let Some(digits) = upper.strip_prefix("COM") {
            if !digits.is_empty() && digits.len() <= 4 && digits.bytes().all(|b| b.is_ascii_digit()) {
                return Some(upper);
            }
        }
        rest = &rest[close + 1..];
    }
    None
}

fn device_instance_matches(instance_id: &str, vendor_id: u16, product_id: u16) -> bool {
    let needle = format!("vid_{vendor_id:04x}&pid_{product_id:04x}");
    instance_id.to_ascii_lowercase().contains(&needle)
}

/// 枚举属于指定 VID/PID 的已连接 USB 虚拟串口（COM 口）。
fn com_ports(vendor_id: u16, product_id: u16) -> Vec<String> {
    use crate::win32::{
        DIGCF_PRESENT, Handle, INVALID_HANDLE_VALUE, SPDRP_FRIENDLYNAME, SpDevInfoData,
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW,
        SetupDiGetDeviceRegistryPropertyW,
    };
    use winapi::um::cfgmgr32::{CM_Get_Device_IDW, CR_SUCCESS, MAX_DEVICE_ID_LEN};

    struct DevInfoGuard(Handle);
    impl Drop for DevInfoGuard {
        fn drop(&mut self) {
            unsafe { SetupDiDestroyDeviceInfoList(self.0); }
        }
    }

    let dev_info = unsafe {
        SetupDiGetClassDevsW(&GUID_DEVCLASS_PORTS, core::ptr::null(), core::ptr::null_mut(), DIGCF_PRESENT)
    };
    if dev_info.is_null() || dev_info == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let _guard = DevInfoGuard(dev_info);
    let mut ports = Vec::new();
    let mut index = 0u32;
    loop {
        let mut dev_data = SpDevInfoData::default();
        if unsafe { SetupDiEnumDeviceInfo(dev_info, index, &mut dev_data) } == 0 {
            break;
        }
        index += 1;

        let mut id_buf = [0u16; MAX_DEVICE_ID_LEN];
        if unsafe { CM_Get_Device_IDW(dev_data.dev_inst, id_buf.as_mut_ptr(), id_buf.len() as u32, 0) } != CR_SUCCESS {
            continue;
        }
        let id_end = id_buf.iter().position(|&c| c == 0).unwrap_or(id_buf.len());
        let instance_id = String::from_utf16_lossy(&id_buf[..id_end]);
        if !device_instance_matches(&instance_id, vendor_id, product_id) {
            continue;
        }

        let mut prop_buf = [0u8; 512];
        let mut required = 0u32;
        if unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                dev_info,
                &dev_data,
                SPDRP_FRIENDLYNAME,
                core::ptr::null_mut(),
                prop_buf.as_mut_ptr(),
                prop_buf.len() as u32,
                &mut required,
            )
        } == 0
        {
            continue;
        }
        let byte_len = (required as usize).min(prop_buf.len()) & !1;
        let wchars: Vec<u16> = prop_buf[..byte_len]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_ne_bytes([c[0], c[1]]))
            .collect();
        let name_end = wchars.iter().position(|&c| c == 0).unwrap_or(wchars.len());
        let friendly = String::from_utf16_lossy(&wchars[..name_end]);
        if let Some(port) = port_from_friendly_name(&friendly) {
            if !ports.contains(&port) {
                ports.push(port);
            }
        }
    }
    ports.sort();
    ports
}

fn serial_targets(interfaces: &[HidInterface], ports: &[String]) -> Vec<Target> {
    let mut representative = interfaces
        .iter()
        .filter(|i| i.vendor_id == SONY_VID && i.product_id == INZONE_H9_GEN1_PID)
        .collect::<Vec<_>>();
    if representative.is_empty() || ports.is_empty() {
        return Vec::new();
    }
    representative.sort_by(|a, b| {
        (a.usage_page, a.usage, a.path.as_str()).cmp(&(b.usage_page, b.usage, b.path.as_str()))
    });
    let base = representative[0];
    ports
        .iter()
        .map(|port| {
            let mut iface = base.clone();
            iface.path = format!(r"\\.\{port}");
            iface.usage_page = 0;
            iface.usage = 0;
            iface.input_len = 0;
            iface.output_len = 0;
            iface.feature_len = 0;
            let mut target = Target::new(BackendId::Inzone, &iface, 0);
            target.name = "Sony INZONE H9".into();
            target.family = DeviceFamily::Headset;
            target
        })
        .collect()
}

fn next_transaction(counter: &AtomicU16) -> u16 {
    // TID 1 belongs to unsolicited receiver notifications; 0 is reserved.
    loop {
        let next = counter.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        if next > 1 { return next; }
    }
}

fn checksum(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte))
}

fn battery_query(transaction: u16) -> [u8; 64] {
    let mut packet = [0; 64];
    packet[..11].copy_from_slice(&[2, 12, 1, 0, 0xfc, 8, 0x96, 0xc3, 0x41, 4, 1]);
    packet[11..13].copy_from_slice(&transaction.to_le_bytes());
    packet[13] = checksum(&packet[6..13]);
    packet
}

/// 生成 INZONE H9（一代）USB 虚拟串口裸 HCI 查询帧（12 字节，无 2 字节 HID 头）。
fn serial_query(cmd: u8, id: u8, transaction: u16) -> [u8; 12] {
    let mut packet = [0x01, 0x00, 0xfc, 0x08, 0x96, 0xc3, cmd, id, 0x01, 0, 0, 0];
    packet[9..11].copy_from_slice(&transaction.to_le_bytes());
    packet[11] = checksum(&packet[4..11]);
    packet
}

#[derive(Debug, PartialEq, Eq)]
enum Report { Offline, Online(Battery) }

/// 从串口接收字节流中提取完整且校验和正确的 Sony HCI 厂商事件帧。
fn extract_serial_frames(buffer: &mut Vec<u8>) -> Vec<Vec<u8>> {
    let mut frames = Vec::new();
    let mut offset = 0;
    while offset < buffer.len() {
        let Some(rel) = buffer[offset..].iter().position(|&b| b == 0x04) else {
            buffer.clear();
            return frames;
        };
        offset += rel;
        if offset + 3 > buffer.len() {
            break;
        }
        if buffer[offset + 1] != 0xff {
            offset += 1;
            continue;
        }
        let param_len = usize::from(buffer[offset + 2]);
        if !(9..=64).contains(&param_len) {
            offset += 2;
            continue;
        }
        let total = 3 + param_len;
        if offset + total > buffer.len() {
            break;
        }
        let frame = &buffer[offset..offset + total];
        if frame[3..6] == [0x00, 0x96, 0xc3] && checksum(&frame[3..total - 1]) == frame[total - 1] {
            frames.push(frame.to_vec());
            offset += total;
        } else {
            offset += 1;
        }
    }
    if offset > 0 {
        buffer.drain(..offset);
    }
    frames
}

/// 解析一代 H9 串口链路状态响应（`cmd=0x21, id=0x01` -> `resp_cmd=0x12, id=0x01`）。
fn parse_serial_link(frame: &[u8], transaction: u16) -> Option<bool> {
    if transaction < 2 || frame.len() < 13 || frame[0..2] != [0x04, 0xff] {
        return None;
    }
    let total = 3 + usize::from(frame[2]);
    if frame.len() != total
        || frame[3..8] != [0x00, 0x96, 0xc3, 0x12, 0x01]
        || !matches!(frame[8], 0x10 | 0xa0)
        || u16::from_le_bytes([frame[9], frame[10]]) != transaction
        || checksum(&frame[3..total - 1]) != frame[total - 1]
    {
        return None;
    }
    match frame[total - 2] {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// 解析一代 H9 串口状态初始化响应（`cmd=0x41, id=0x02` -> `resp_cmd=0x14, id=0x02`）。
fn is_serial_status_init_reply(frame: &[u8], transaction: u16) -> bool {
    if transaction < 2 || frame.len() < 12 || frame[0..2] != [0x04, 0xff] {
        return false;
    }
    let total = 3 + usize::from(frame[2]);
    frame.len() == total
        && frame[3..8] == [0x00, 0x96, 0xc3, 0x14, 0x02]
        && matches!(frame[8], 0x10 | 0xa0)
        && u16::from_le_bytes([frame[9], frame[10]]) == transaction
        && checksum(&frame[3..total - 1]) == frame[total - 1]
}

/// 解析一代 H9 串口电量响应（`cmd=0x41, id=0x04` -> `resp_cmd=0x14, id=0x04`）。
fn parse_serial_battery(frame: &[u8], transaction: u16) -> Option<Report> {
    if transaction < 2 || frame.len() != 14 || frame[..3] != [0x04, 0xff, 11]
        || frame[3..8] != [0x00, 0x96, 0xc3, 0x14, 0x04]
        || !matches!(frame[8], 0x10 | 0xa0)
        || u16::from_le_bytes([frame[9], frame[10]]) != transaction
        || checksum(&frame[3..13]) != frame[13]
    {
        return None;
    }
    let percent = match frame[12] {
        0xff => return Some(Report::Offline),
        value @ 0..=100 => value,
        _ => return None,
    };
    let charging = match frame[11] { 0 => Some(false), 1 => Some(true), _ => None };
    Some(Report::Online(Battery {
        percent: Some(percent),
        estimated_percent: None,
        charging,
        voltage_mv: None,
        approximate: false,
        level: None,
    }))
}

struct SerialPort(crate::win32::Handle);

impl Drop for SerialPort {
    fn drop(&mut self) {
        unsafe { crate::win32::CloseHandle(self.0); }
    }
}

impl SerialPort {
    fn open(path: &str) -> Result<Self, String> {
        use crate::win32::{
            CreateFileW, GENERIC_READ, GENERIC_WRITE, GetCommState, INVALID_HANDLE_VALUE,
            OPEN_EXISTING, PurgeComm, SetCommState, SetCommTimeouts, to_wide,
        };
        use winapi::um::winbase::{
            COMMTIMEOUTS, DCB, DTR_CONTROL_ENABLE, NOPARITY, ONESTOPBIT, PURGE_RXCLEAR,
            PURGE_TXCLEAR, RTS_CONTROL_ENABLE,
        };
        let unavailable = || crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试").to_string();

        let wide = to_wide(path);
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                core::ptr::null_mut(),
                OPEN_EXISTING,
                0,
                core::ptr::null_mut(),
            )
        };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            return Err(unavailable());
        }
        let port = Self(handle);

        unsafe {
            let mut dcb: DCB = core::mem::zeroed();
            dcb.DCBlength = core::mem::size_of::<DCB>() as u32;
            if GetCommState(port.0, &mut dcb) == 0 {
                return Err(unavailable());
            }
            dcb.BaudRate = SERIAL_BAUD_RATE;
            dcb.ByteSize = 8;
            dcb.Parity = NOPARITY;
            dcb.StopBits = ONESTOPBIT;
            dcb.set_fBinary(1);
            dcb.set_fParity(0);
            dcb.set_fOutxCtsFlow(0);
            dcb.set_fOutxDsrFlow(0);
            dcb.set_fDtrControl(DTR_CONTROL_ENABLE);
            dcb.set_fDsrSensitivity(0);
            dcb.set_fOutX(0);
            dcb.set_fInX(0);
            dcb.set_fRtsControl(RTS_CONTROL_ENABLE);
            dcb.set_fAbortOnError(0);
            if SetCommState(port.0, &mut dcb) == 0 {
                return Err(unavailable());
            }
            let mut timeouts = COMMTIMEOUTS {
                ReadIntervalTimeout: 10,
                ReadTotalTimeoutMultiplier: 0,
                ReadTotalTimeoutConstant: 50,
                WriteTotalTimeoutMultiplier: 0,
                WriteTotalTimeoutConstant: 250,
            };
            if SetCommTimeouts(port.0, &mut timeouts) == 0 {
                return Err(unavailable());
            }
            let _ = PurgeComm(port.0, PURGE_RXCLEAR | PURGE_TXCLEAR);
        }
        Ok(port)
    }

    fn write_all(&self, data: &[u8]) -> bool {
        let mut written = 0u32;
        unsafe {
            crate::win32::WriteFile(
                self.0,
                data.as_ptr().cast(),
                data.len() as u32,
                &mut written,
                core::ptr::null_mut(),
            ) != 0
                && written as usize == data.len()
        }
    }

    fn read_chunk(&self, buf: &mut [u8]) -> usize {
        let mut read = 0u32;
        let ok = unsafe {
            crate::win32::ReadFile(
                self.0,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut read,
                core::ptr::null_mut(),
            )
        };
        if ok != 0 { read as usize } else { 0 }
    }
}

struct SerialCommand {
    cmd: u8,
    id: u8,
    tid: u16,
    timeout_ms: u64,
}

fn serial_exchange<T>(
    rx: &mut Vec<u8>,
    write_fn: &mut impl FnMut(&[u8]) -> bool,
    read_fn: &mut impl FnMut(&mut [u8]) -> usize,
    command: SerialCommand,
    mut parse: impl FnMut(&[u8], u16) -> Option<T>,
) -> Option<(T, usize)> {
    let req = serial_query(command.cmd, command.id, command.tid);
    if !write_fn(&req) {
        return None;
    }
    let deadline = Instant::now() + Duration::from_millis(command.timeout_ms);
    let mut chunk = [0u8; 64];
    while Instant::now() < deadline {
        let n = read_fn(&mut chunk);
        if n > 0 {
            rx.extend_from_slice(&chunk[..n]);
            if rx.len() > 512 {
                let drop_len = rx.len() - 256;
                rx.drain(..drop_len);
            }
            for frame in extract_serial_frames(rx) {
                if let Some(parsed) = parse(&frame, command.tid) {
                    return Some((parsed, frame.len()));
                }
            }
        }
    }
    None
}

fn read_serial_with(
    mut write_fn: impl FnMut(&[u8]) -> bool,
    mut read_fn: impl FnMut(&mut [u8]) -> usize,
    next_tid: impl Fn() -> u16,
) -> Option<(Report, usize)> {
    let mut rx = Vec::with_capacity(128);

    // 1. 链路状态检查（离线时直接返回 Offline，避免继续等待电量超时）。
    let link_cmd = SerialCommand { cmd: 0x21, id: 0x01, tid: next_tid(), timeout_ms: SERIAL_LINK_TIMEOUT_MS };
    if let Some((false, len)) = serial_exchange(&mut rx, &mut write_fn, &mut read_fn, link_cmd, parse_serial_link) {
        return Some((Report::Offline, len));
    }

    // 2. 状态初始化（部分固件需先发 0x41/0x02 后才响应电量查询；未收到回复仍继续尝试电量查询）。
    let init_cmd = SerialCommand { cmd: 0x41, id: 0x02, tid: next_tid(), timeout_ms: SERIAL_INIT_TIMEOUT_MS };
    let _ = serial_exchange(
        &mut rx,
        &mut write_fn,
        &mut read_fn,
        init_cmd,
        |frame, tid| is_serial_status_init_reply(frame, tid).then_some(()),
    );

    // 3. 查询电量（0x41/0x04）。
    let batt_cmd = SerialCommand { cmd: 0x41, id: 0x04, tid: next_tid(), timeout_ms: SERIAL_BATTERY_TIMEOUT_MS };
    serial_exchange(&mut rx, &mut write_fn, &mut read_fn, batt_cmd, parse_serial_battery)
}

fn battery_reply(frame: &[u8], transaction: u16) -> Option<Report> {
    // These two headsets return exactly two payload bytes. Buds use a different
    // component layout and must not be collapsed into this percentage field.
    if transaction < 2 || frame.len() != 64 || frame[..4] != [2, 14, 4, 0xff]
        || frame[5..10] != [0, 0x96, 0xc3, 0x14, 4]
        || !matches!(frame[10], 0x10 | 0xa0)
        || u16::from_le_bytes([frame[11], frame[12]]) != transaction
        || checksum(&frame[5..15]) != frame[15] { return None; }
    // The HCI parameter-length byte varies in captures; the enclosing length,
    // source, event, transaction and checksum establish the frame boundaries.
    let percent = match frame[14] {
        0xff => return Some(Report::Offline),
        value @ 0..=100 => value,
        _ => return None,
    };
    let charging = match frame[13] { 0 => Some(false), 1 => Some(true), _ => None };
    Some(Report::Online(Battery { percent: Some(percent), estimated_percent: None,
        charging, voltage_mv: None, approximate: false, level: None }))
}

fn snapshot(target: &Target, report: Report, received: Instant) -> Snapshot {
    let (connected, battery) = match report {
        Report::Offline => (false, None), Report::Online(battery) => (true, Some(battery)),
    };
    Snapshot { target: target.clone(), connected, battery_unavailable: !connected,
        battery_at: battery.as_ref().map(|_| received), battery,
        dpi: Dpi::default(), polling_rate: Default::default(), sensor_mode: Default::default() }
}

impl DeviceBackend for Inzone {
    fn discover(&self, _: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let mut targets: Vec<Target> = interfaces.iter().filter_map(|i| {
            let name = control(i)?;
            let mut target = Target::new(BackendId::Inzone, i, 0);
            target.name = name.into();
            target.family = DeviceFamily::Headset;
            Some(target)
        }).collect();
        if interfaces.iter().any(|i| i.vendor_id == SONY_VID && i.product_id == INZONE_H9_GEN1_PID) {
            let ports = com_ports(SONY_VID, INZONE_H9_GEN1_PID);
            targets.extend(serial_targets(interfaces, &ports));
        }
        Ok(targets)
    }

    fn read(&self, _: &HidApi, target: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = target.hid()?;
        static TRANSACTION: AtomicU16 = AtomicU16::new(1);
        if is_serial_target(interface) {
            let lock = channel::lock(&interface.path);
            let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
            let started = Instant::now();
            let port = SerialPort::open(&interface.path)?;
            let result = read_serial_with(
                |req| port.write_all(req),
                |buf| port.read_chunk(buf),
                || next_transaction(&TRANSACTION),
            );
            trace::record(
                interface,
                BackendId::Inzone,
                "serial-query-battery",
                0,
                4,
                12,
                result.as_ref().map_or(0, |(_, len)| *len),
                started,
                if result.is_some() { trace::Outcome::Ok } else { trace::Outcome::NoReply },
            );
            let (report, _) = result
                .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
            return Ok(snapshot(target, report, Instant::now()));
        }
        control(interface).ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
        let lock = channel::lock(&interface.path);
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let mut device = HidDevice::open(interface)?;
        let transaction = next_transaction(&TRANSACTION);
        let query = battery_query(transaction);
        let started = Instant::now();
        let response = device.transact(&query, 800, |r| battery_reply(r, transaction).is_some());
        trace::record(interface, BackendId::Inzone, "query-battery", 0, 4,
            query.len(), response.as_ref().map_or(0, Vec::len), started,
            if response.is_some() { trace::Outcome::Ok } else { trace::Outcome::NoReply });
        let report = response.as_deref().and_then(|r| battery_reply(r, transaction))
            .ok_or_else(|| crate::i18n::translate("设备暂未响应，请唤醒或检查连接后重试"))?;
        Ok(snapshot(target, report, Instant::now()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(transaction: u16, charger: u8, percent: u8) -> [u8; 64] {
        let mut frame = [0; 64];
        frame[..11].copy_from_slice(&[2, 14, 4, 0xff, 11, 0, 0x96, 0xc3, 0x14, 4, 0x10]);
        frame[11..13].copy_from_slice(&transaction.to_le_bytes());
        frame[13] = charger; frame[14] = percent;
        frame[15] = checksum(&frame[5..15]);
        frame
    }

    fn interface() -> HidInterface {
        HidInterface { path: "headset-a".into(), vendor_id: 0x054c, product_id: 0x0ebf,
            usage_page: 0xff04, usage: 2, input_len: 64, output_len: 64, feature_len: 0,
            product: "USB Headset".into(), serial: "shared".into() }
    }

    #[test]
    fn queries_match_hci_wire_format_and_transactions_skip_reserved_values() {
        let query = battery_query(2);
        assert_eq!(&query[..14], &[2, 12, 1, 0, 0xfc, 8, 0x96, 0xc3, 0x41, 4, 1, 2, 0, 0xa1]);
        assert!(query[14..].iter().all(|b| *b == 0));
        assert_eq!(&battery_query(0x1234)[11..14], &[0x34, 0x12, 0xe5]);
        let counter = AtomicU16::new(u16::MAX - 1);
        assert_eq!(next_transaction(&counter), u16::MAX);
        assert_eq!(next_transaction(&counter), 2);
        assert_eq!(next_transaction(&counter), 3);
    }

    #[test]
    fn percentages_charging_and_offline_have_independent_meanings() {
        for percent in 0..=100 {
            for charger in [0, 1, 2, 0xff] {
                let Report::Online(battery) = battery_reply(&response(2, charger, percent), 2).unwrap()
                    else { panic!("expected online"); };
                assert_eq!(battery.percent, Some(percent));
                assert_eq!(battery.estimated_percent, None);
                assert_eq!(battery.charging, match charger { 0 => Some(false), 1 => Some(true), _ => None });
                assert_eq!(battery.display_percent().unwrap().label(true), format!("{percent}%"));
                assert!(!battery.approximate);
            }
        }
        for invalid in 101..=254 { assert!(battery_reply(&response(2, 1, invalid), 2).is_none()); }
        assert_eq!(battery_reply(&response(2, 0xff, 0xff), 2), Some(Report::Offline));
    }

    #[test]
    fn captured_notification_and_old_transactions_cannot_answer_a_query() {
        // Published H5 charger notification: [charger=1, percent=100], TID=1.
        let mut notification = [0; 64];
        notification[..16].copy_from_slice(&[2, 14, 4, 0xff, 11, 0, 0x96, 0xc3, 0x14, 4, 0xa0, 1, 0, 1, 100, 0x77]);
        assert_eq!(checksum(&notification[5..15]), 0x77);
        assert!(battery_reply(&notification, 1).is_none());
        assert!(battery_reply(&notification, 2).is_none());
        assert!(battery_reply(&response(0, 0, 50), 0).is_none());
        assert!(battery_reply(&response(2, 0, 50), 3).is_none());
        assert!(battery_reply(&battery_query(2), 2).is_none());
        notification[11] = 2; notification[15] = checksum(&notification[5..15]);
        assert!(matches!(battery_reply(&notification, 2), Some(Report::Online(_))));
    }

    #[test]
    fn unrelated_events_wrong_sources_bad_checksums_and_partial_reports_are_rejected() {
        let valid = response(0x1234, 0, 61);
        for length in 0..64 { assert!(battery_reply(&valid[..length], 0x1234).is_none()); }
        let mut long = valid.to_vec(); long.push(0);
        assert!(battery_reply(&long, 0x1234).is_none());
        for (index, byte) in [(0, 0), (1, 13), (1, 15), (2, 1), (3, 0), (5, 1),
            (6, 0), (7, 0), (8, 0x12), (8, 0x41), (9, 0x24), (10, 0x20), (11, 1), (12, 0)] {
            let mut corrupt = valid; corrupt[index] = byte;
            corrupt[15] = checksum(&corrupt[5..15]);
            assert!(battery_reply(&corrupt, 0x1234).is_none(), "field {index}");
        }
        let mut corrupt = valid; corrupt[15] ^= 1;
        assert!(battery_reply(&corrupt, 0x1234).is_none());
        let mut variant = valid; variant[4] = 0;
        assert_eq!(battery_reply(&variant, 0x1234), battery_reply(&valid, 0x1234));
    }

    #[test]
    fn model_specific_interfaces_exclude_buds_and_keep_same_model_instances_separate() {
        let h5 = interface();
        assert_eq!(control(&h5), Some("Sony INZONE H5"));
        let mut other = h5.clone(); other.usage = 1;
        assert!(control(&other).is_none());
        other.product_id = 0x0fa8;
        assert!(control(&other).is_none());
        other.path = "\\\\?\\HID#VID_054C&PID_0FA8&MI_05&COL03#headset-b".into();
        assert_eq!(control(&other), Some("Sony INZONE H9 II"));
        other.path = other.path.replace("MI_05", "MI_04");
        assert!(control(&other).is_none());
        for pid in [0x0ec2, 0x0ce6, 0x0e53] {
            other = h5.clone(); other.product_id = pid;
            assert!(control(&other).is_none());
        }
        other = h5.clone(); other.input_len = 65;
        assert!(control(&other).is_none());
        other = h5.clone(); other.output_len = 0;
        assert!(control(&other).is_none());
        other = h5.clone(); other.usage_page = 0xff13;
        assert!(control(&other).is_none());
        other = h5.clone(); other.path = "headset-b".into();
        let first = Target::new(BackendId::Inzone, &h5, 0);
        let second = Target::new(BackendId::Inzone, &other, 0);
        assert_ne!(first.key, second.key);
        assert!(!first.same_channel(&second));
    }

    #[test]
    fn offline_placeholder_clears_battery_without_recording_a_measurement() {
        let target = Target::new(BackendId::Inzone, &interface(), 0);
        let now = Instant::now();
        let offline = snapshot(&target, battery_reply(&response(2, 0xff, 0xff), 2).unwrap(), now);
        assert!(!offline.connected);
        assert!(offline.battery_unavailable);
        assert!(offline.battery.is_none());
        assert!(offline.battery_at.is_none());
        let wake = snapshot(&target, battery_reply(&response(3, 0, 51), 3).unwrap(), now);
        assert!(wake.connected);
        assert!(!wake.battery_unavailable);
        assert_eq!(wake.battery_at, Some(now));
        assert_eq!(wake.battery.unwrap().percent, Some(51));
        assert!(!wake.dpi.writable);
        assert!(!wake.polling_rate.writable);
    }

    fn serial_frame(resp_cmd: u8, id: u8, status: u8, transaction: u16, payload: &[u8]) -> Vec<u8> {
        let mut frame = vec![0x04, 0xff, (9 + payload.len()) as u8, 0x00, 0x96, 0xc3, resp_cmd, id, status];
        frame.extend_from_slice(&transaction.to_le_bytes());
        frame.extend_from_slice(payload);
        let cs = checksum(&frame[3..]);
        frame.push(cs);
        frame
    }

    #[test]
    fn serial_port_matching_and_h9_gen1_targets() {
        assert_eq!(port_from_friendly_name("USB Serial Device (COM5)"), Some("COM5".into()));
        assert_eq!(port_from_friendly_name("USB 串行设备 (COM12)"), Some("COM12".into()));
        assert_eq!(port_from_friendly_name("Sony (Audio) (com7)"), Some("COM7".into()));
        assert_eq!(port_from_friendly_name("USB Serial Device (LPT1)"), None);
        assert_eq!(port_from_friendly_name("USB Serial Device (COM)"), None);
        assert!(device_instance_matches(r"USB\VID_054C&PID_0E53&MI_04\7&1234", 0x054c, 0x0e53));
        assert!(!device_instance_matches(r"USB\VID_054C&PID_0EBF&MI_04\7&1234", 0x054c, 0x0e53));

        let mut h9_hid = interface();
        h9_hid.product_id = INZONE_H9_GEN1_PID;
        h9_hid.usage_page = 0x000c;
        h9_hid.usage = 1;
        let targets = serial_targets(&[h9_hid], &["COM6".into()]);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].name, "Sony INZONE H9");
        assert_eq!(targets[0].family, DeviceFamily::Headset);
        assert!(is_serial_target(targets[0].hid().unwrap()));
        assert_eq!(targets[0].hid().unwrap().path, r"\\.\COM6");
    }

    #[test]
    fn serial_frames_and_sequence_parse_online_offline_and_reject_corrupt() {
        let query = serial_query(0x41, 0x04, 2);
        assert_eq!(query, [0x01, 0x00, 0xfc, 0x08, 0x96, 0xc3, 0x41, 0x04, 0x01, 2, 0, 0xa1]);

        let link_on = serial_frame(0x12, 0x01, 0x10, 2, &[1]);
        assert_eq!(parse_serial_link(&link_on, 2), Some(true));
        assert_eq!(parse_serial_link(&link_on, 3), None);
        let link_off = serial_frame(0x12, 0x01, 0x10, 2, &[0]);
        assert_eq!(parse_serial_link(&link_off, 2), Some(false));

        let init_ok = serial_frame(0x14, 0x02, 0x10, 3, &[0]);
        assert!(is_serial_status_init_reply(&init_ok, 3));
        assert!(!is_serial_status_init_reply(&init_ok, 4));

        let batt_ok = serial_frame(0x14, 0x04, 0x10, 4, &[1, 82]);
        let Report::Online(battery) = parse_serial_battery(&batt_ok, 4).unwrap() else {
            panic!("expected online battery");
        };
        assert_eq!(battery.percent, Some(82));
        assert_eq!(battery.charging, Some(true));

        let batt_off = serial_frame(0x14, 0x04, 0xa0, 4, &[0xff, 0xff]);
        assert_eq!(parse_serial_battery(&batt_off, 4), Some(Report::Offline));

        let mut corrupt = batt_ok.clone();
        *corrupt.last_mut().unwrap() ^= 1;
        assert!(parse_serial_battery(&corrupt, 4).is_none());

        // 模拟完整串口交互序列（前导垃圾字节 + 分块到达）。
        let counter = AtomicU16::new(1);
        let mut sent = Vec::new();
        let mut replies = std::collections::VecDeque::from(vec![
            [vec![0xaa, 0xbb], serial_frame(0x12, 0x01, 0x10, 2, &[1])].concat(),
            serial_frame(0x14, 0x02, 0x10, 3, &[0]),
            serial_frame(0x14, 0x04, 0x10, 4, &[0, 67]),
        ]);
        let (report, len) = read_serial_with(
            |req| {
                sent.push(req.to_vec());
                true
            },
            |buf| {
                if let Some(chunk) = replies.pop_front() {
                    let n = chunk.len().min(buf.len());
                    buf[..n].copy_from_slice(&chunk[..n]);
                    n
                } else {
                    0
                }
            },
            || next_transaction(&counter),
        )
        .unwrap();
        assert_eq!(sent.len(), 3);
        assert_eq!(len, 14);
        assert_eq!(
            report,
            Report::Online(Battery {
                percent: Some(67),
                estimated_percent: None,
                charging: Some(false),
                voltage_mv: None,
                approximate: false,
                level: None,
            })
        );

        // 链路状态明确返回离线时，直接短路返回 Report::Offline，不再发送后续查询。
        let counter = AtomicU16::new(1);
        let mut sent_offline = Vec::new();
        let mut replies_offline = std::collections::VecDeque::from(vec![
            serial_frame(0x12, 0x01, 0x10, 2, &[0]),
        ]);
        let (report, _) = read_serial_with(
            |req| {
                sent_offline.push(req.to_vec());
                true
            },
            |buf| {
                if let Some(chunk) = replies_offline.pop_front() {
                    let n = chunk.len().min(buf.len());
                    buf[..n].copy_from_slice(&chunk[..n]);
                    n
                } else {
                    0
                }
            },
            || next_transaction(&counter),
        )
        .unwrap();
        assert_eq!(sent_offline.len(), 1);
        assert_eq!(report, Report::Offline);
    }
}
