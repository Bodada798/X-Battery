//! Windows-connected Classic Bluetooth and BLE / GATT devices whose battery is exposed via PnP.
use super::*;
use crate::win32::{
    FreeLibrary, GetProcAddress, Handle, SetupDiEnumDeviceInfo,
    SetupDiGetDeviceRegistryPropertyW, SpDevInfoData,
};
use std::{
    collections::{BTreeSet, HashMap},
    ffi::c_void,
    fmt::Write as _,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use winapi::shared::guiddef::GUID;

const ERROR_NO_MORE_ITEMS: u32 = 259;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const DIGCF_PRESENT: u32 = 0x0000_0002;
const DIGCF_ALLCLASSES: u32 = 0x0000_0004;
const DIGCF_DEVICEINTERFACE: u32 = 0x0000_0010;
const DEVPROP_TYPE_BYTE: u32 = 3;
const DEVPROP_TYPE_UINT32: u32 = 7;
const DEVPROP_TYPE_GUID: u32 = 13;
const DEVPROP_TYPE_BOOLEAN: u32 = 17;
const DEVPROP_TYPE_STRING: u32 = 18;
const SPDRP_DEVICEDESC: u32 = 0;
const SPDRP_FRIENDLYNAME: u32 = 12;
const BLUETOOTH_MAX_NAME_SIZE: usize = 248;
const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;
const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;
const BT_SIG_BASE_UUID_TAIL: &str = "00805F9B34FB";
const RO_INIT_MULTITHREADED: i32 = 1;
const S_OK: i32 = 0;
const S_FALSE: i32 = 1;
const RPC_E_CHANGED_MODE: i32 = -2147417850; // 0x80010106

#[repr(C)]
#[derive(Clone, Copy)]
struct DevPropKey {
    fmtid: GUID,
    pid: u32,
}

const BATTERY: DevPropKey = DevPropKey {
    fmtid: GUID {
        Data1: 0x104e_a319,
        Data2: 0x6ee2,
        Data3: 0x4701,
        Data4: [0xbd, 0x47, 0x8d, 0xdb, 0xf4, 0x25, 0xbb, 0xe5],
    },
    pid: 2,
};

// System.Devices.BatteryLife. MagicTrackpad2ForWindows v2.3 publishes this
// alongside the Bluetooth battery property on its physical device node.
const BATTERY_LIFE: DevPropKey = DevPropKey {
    fmtid: GUID {
        Data1: 0x49cd_1f76,
        Data2: 0x5626,
        Data3: 0x4b17,
        Data4: [0xa4, 0xe8, 0x18, 0xb4, 0xaa, 0x1a, 0x22, 0x13],
    },
    pid: 10,
};

const ADDRESS: DevPropKey = DevPropKey {
    fmtid: GUID {
        Data1: 0x2bd6_7d8b,
        Data2: 0x8beb,
        Data3: 0x48d5,
        Data4: [0x87, 0xe0, 0x6c, 0xda, 0x34, 0x28, 0x04, 0x0a],
    },
    pid: 1,
};

const CONTAINER: DevPropKey = DevPropKey {
    fmtid: GUID {
        Data1: 0x8c7e_d206,
        Data2: 0x3f8a,
        Data3: 0x4827,
        Data4: [0xb3, 0xab, 0xae, 0x9e, 0x1f, 0xae, 0xfc, 0x6c],
    },
    pid: 2,
};

/// `DEVPKEY_Aep_IsConnected` — Windows PnP 连接状态属性，用于辅助判断纯 BLE 节点是否在线。
const AEP_IS_CONNECTED: DevPropKey = DevPropKey {
    fmtid: GUID {
        Data1: 0x83da_6326,
        Data2: 0x97a6,
        Data3: 0x4088,
        Data4: [0x94, 0x53, 0xa1, 0x92, 0x3f, 0x57, 0x3b, 0x29],
    },
    pid: 15,
};

/// `DEVPKEY_Bluetooth_ClassOfDevice` — 蓝牙设备类别，用于推断鼠标/键盘/耳机/手柄。
const CLASS_OF_DEVICE: DevPropKey = DevPropKey {
    fmtid: GUID {
        Data1: 0x2bd6_7d8b,
        Data2: 0x8beb,
        Data3: 0x48d5,
        Data4: [0x87, 0xe0, 0x6c, 0xda, 0x34, 0x28, 0x04, 0x0a],
    },
    pid: 10,
};

const IID_IASYNC_INFO: GUID = GUID {
    Data1: 0x0000_0036,
    Data2: 0x0000,
    Data3: 0x0000,
    Data4: [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

const IID_IBLUETOOTH_DEVICE_STATICS: GUID = GUID {
    Data1: 0x0991_df51,
    Data2: 0x57db,
    Data3: 0x4725,
    Data4: [0xbb, 0xd7, 0x84, 0xf6, 0x43, 0x27, 0xec, 0x2c],
};

const IID_IBLUETOOTH_LE_DEVICE_STATICS: GUID = GUID {
    Data1: 0xc8cf_1a19,
    Data2: 0xf0b6,
    Data3: 0x4bf0,
    Data4: [0x86, 0x89, 0x41, 0x30, 0x3d, 0xe2, 0xd9, 0xf4],
};

const HID_DEVICE_INTERFACE: crate::win32::Guid = crate::win32::Guid {
    data1: 0x4d1e_55b2,
    data2: 0xf16f,
    data3: 0x11cf,
    data4: [0x88, 0xcb, 0x00, 0x11, 0x11, 0x00, 0x00, 0x30],
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct BluetoothSearchParams {
    dw_size: u32,
    return_authenticated: i32,
    return_remembered: i32,
    return_unknown: i32,
    return_connected: i32,
    issue_inquiry: i32,
    timeout_multiplier: u8,
    radio: Handle,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[repr(C)]
struct BluetoothDeviceInfo {
    dw_size: u32,
    address: u64,
    class_of_device: u32,
    connected: i32,
    remembered: i32,
    authenticated: i32,
    last_seen: SystemTime,
    last_used: SystemTime,
    name: [u16; BLUETOOTH_MAX_NAME_SIZE],
}

type FindFirst =
    unsafe extern "system" fn(*const BluetoothSearchParams, *mut BluetoothDeviceInfo) -> Handle;
type FindNext = unsafe extern "system" fn(Handle, *mut BluetoothDeviceInfo) -> i32;
type FindClose = unsafe extern "system" fn(Handle) -> i32;

struct BluetoothApi {
    first: FindFirst,
    next: FindNext,
    close: FindClose,
}

impl BluetoothApi {
    fn load() -> Result<&'static Self, String> {
        static API: OnceLock<Result<BluetoothApi, String>> = OnceLock::new();
        API.get_or_init(|| unsafe {
            for library in ["bthprops.cpl", "irprops.cpl"] {
                let module = LoadLibraryExW(
                    crate::win32::to_wide(library).as_ptr(),
                    core::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32,
                );
                if module.is_null() {
                    continue;
                }
                let first = GetProcAddress(module, c"BluetoothFindFirstDevice".as_ptr().cast());
                let next = GetProcAddress(module, c"BluetoothFindNextDevice".as_ptr().cast());
                let close = GetProcAddress(module, c"BluetoothFindDeviceClose".as_ptr().cast());
                if first.is_null() || next.is_null() || close.is_null() {
                    FreeLibrary(module);
                    continue;
                }
                return Ok(BluetoothApi {
                    first: core::mem::transmute::<*mut c_void, FindFirst>(first),
                    next: core::mem::transmute::<*mut c_void, FindNext>(next),
                    close: core::mem::transmute::<*mut c_void, FindClose>(close),
                });
            }
            Err("Windows Bluetooth API is unavailable".into())
        })
        .as_ref()
        .map_err(Clone::clone)
    }
}

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, file: Handle, flags: u32) -> Handle;
}

#[link(name = "setupapi")]
extern "system" {
    fn SetupDiGetDeviceInstanceIdW(
        device_set: Handle,
        device: *const SpDevInfoData,
        instance: *mut u16,
        size: u32,
        required: *mut u32,
    ) -> i32;
    fn SetupDiGetDevicePropertyW(
        device_set: Handle,
        device: *const SpDevInfoData,
        key: *const DevPropKey,
        kind: *mut u32,
        buffer: *mut u8,
        size: u32,
        required: *mut u32,
        flags: u32,
    ) -> i32;
}

#[repr(C)]
struct HStringHeader {
    reserved: [u8; 24],
}

type RoInitFn = unsafe extern "system" fn(i32) -> i32;
type RoUninitFn = unsafe extern "system" fn();
type RoGetFactoryFn = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32;
type WinStrRefFn =
    unsafe extern "system" fn(*const u16, u32, *mut HStringHeader, *mut *mut c_void) -> i32;

struct WinRtBtApi {
    ro_init: RoInitFn,
    ro_uninit: RoUninitFn,
    ro_factory: RoGetFactoryFn,
    win_str_ref: WinStrRefFn,
}

impl WinRtBtApi {
    fn load() -> Option<&'static Self> {
        static API: OnceLock<Option<WinRtBtApi>> = OnceLock::new();
        API.get_or_init(|| unsafe {
            let module = LoadLibraryExW(
                crate::win32::to_wide("combase.dll").as_ptr(),
                core::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if module.is_null() {
                return None;
            }
            let ro_init = GetProcAddress(module, c"RoInitialize".as_ptr().cast());
            let ro_uninit = GetProcAddress(module, c"RoUninitialize".as_ptr().cast());
            let ro_factory = GetProcAddress(module, c"RoGetActivationFactory".as_ptr().cast());
            let win_str_ref =
                GetProcAddress(module, c"WindowsCreateStringReference".as_ptr().cast());
            if ro_init.is_null()
                || ro_uninit.is_null()
                || ro_factory.is_null()
                || win_str_ref.is_null()
            {
                FreeLibrary(module);
                return None;
            }
            Some(WinRtBtApi {
                ro_init: core::mem::transmute::<*mut c_void, RoInitFn>(ro_init),
                ro_uninit: core::mem::transmute::<*mut c_void, RoUninitFn>(ro_uninit),
                ro_factory: core::mem::transmute::<*mut c_void, RoGetFactoryFn>(ro_factory),
                win_str_ref: core::mem::transmute::<*mut c_void, WinStrRefFn>(win_str_ref),
            })
        })
        .as_ref()
    }
}

#[inline]
unsafe fn com_vtable(obj: *mut c_void) -> *const *const c_void {
    *(obj as *const *const *const c_void)
}

#[inline]
unsafe fn com_release(obj: *mut c_void) {
    if obj.is_null() {
        return;
    }
    let release: unsafe extern "system" fn(*mut c_void) -> u32 =
        core::mem::transmute(*com_vtable(obj).add(2));
    let _ = release(obj);
}

/// 按 48 位 MAC 地址直接查询 WinRT `BluetoothLEDevice` 或 `BluetoothDevice` 的连接状态。
/// 仅查询缓存/内核状态，不发起蓝牙空中扫描，且只调用 `Release` 而不调用 `Close` 以免断开设备。
fn winrt_connection_status(address: u64, is_ble: bool) -> Option<bool> {
    if address == 0 {
        return None;
    }
    let api = WinRtBtApi::load()?;
    let hr_ro = unsafe { (api.ro_init)(RO_INIT_MULTITHREADED) };
    let need_uninit = hr_ro == S_OK || hr_ro == S_FALSE;
    if hr_ro < 0 && hr_ro != RPC_E_CHANGED_MODE {
        return None;
    }

    let result = (|| unsafe {
        let class_name = if is_ble {
            "Windows.Devices.Bluetooth.BluetoothLEDevice"
        } else {
            "Windows.Devices.Bluetooth.BluetoothDevice"
        };
        let wide = crate::win32::to_wide(class_name);
        let mut header = HStringHeader { reserved: [0; 24] };
        let mut hstr: *mut c_void = core::ptr::null_mut();
        if (api.win_str_ref)(
            wide.as_ptr(),
            (wide.len() - 1) as u32,
            &mut header,
            &mut hstr,
        ) < 0
        {
            return None;
        }
        let iid = if is_ble {
            &IID_IBLUETOOTH_LE_DEVICE_STATICS
        } else {
            &IID_IBLUETOOTH_DEVICE_STATICS
        };
        let mut factory: *mut c_void = core::ptr::null_mut();
        if (api.ro_factory)(hstr, iid, &mut factory) < 0 || factory.is_null() {
            return None;
        }

        // IBluetoothLEDeviceStatics::FromBluetoothAddressAsync 在槽位 7；
        // IBluetoothDeviceStatics::FromBluetoothAddressAsync 在槽位 8。
        let from_addr_slot = if is_ble { 7 } else { 8 };
        let from_addr: unsafe extern "system" fn(*mut c_void, u64, *mut *mut c_void) -> i32 =
            core::mem::transmute(*com_vtable(factory).add(from_addr_slot));
        let mut op: *mut c_void = core::ptr::null_mut();
        let hr_op = from_addr(factory, address, &mut op);
        com_release(factory);
        if hr_op < 0 || op.is_null() {
            return None;
        }

        let qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
            core::mem::transmute(*com_vtable(op).add(0));
        let mut async_info: *mut c_void = core::ptr::null_mut();
        let mut connected = None;
        if qi(op, &IID_IASYNC_INFO, &mut async_info) >= 0 && !async_info.is_null() {
            let get_status: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
                core::mem::transmute(*com_vtable(async_info).add(7));
            let mut status = 0i32;
            for _ in 0..100 {
                if get_status(async_info, &mut status) < 0 || status != 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            if status == 1 {
                let get_results: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
                    core::mem::transmute(*com_vtable(op).add(8));
                let mut dev: *mut c_void = core::ptr::null_mut();
                if get_results(op, &mut dev) >= 0 && !dev.is_null() {
                    // IBluetoothLEDevice::get_ConnectionStatus 在槽位 9；
                    // IBluetoothDevice::get_ConnectionStatus 在槽位 12。
                    let conn_slot = if is_ble { 9 } else { 12 };
                    let get_conn: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 =
                        core::mem::transmute(*com_vtable(dev).add(conn_slot));
                    let mut conn_val = -1i32;
                    if get_conn(dev, &mut conn_val) >= 0 {
                        connected = Some(conn_val == 1);
                    }
                    com_release(dev);
                }
            }
            if status == 0 {
                let cancel: unsafe extern "system" fn(*mut c_void) -> i32 =
                    core::mem::transmute(*com_vtable(async_info).add(9));
                let _ = cancel(async_info);
            } else {
                let close: unsafe extern "system" fn(*mut c_void) -> i32 =
                    core::mem::transmute(*com_vtable(async_info).add(10));
                let _ = close(async_info);
            }
            com_release(async_info);
        }
        com_release(op);
        connected
    })();

    if need_uninit {
        unsafe { (api.ro_uninit)() };
    }
    result
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Candidate {
    address: String,
    name: String,
    class_of_device: u32,
    audio_hint: bool,
}

fn valid_bluetooth_mac(value: &str) -> bool {
    value.len() == 12
        && value.bytes().all(|b| b.is_ascii_hexdigit())
        && value.bytes().any(|b| b != b'0')
        && !value.eq_ignore_ascii_case(BT_SIG_BASE_UUID_TAIL)
}

fn normalize_address(value: &str) -> Option<String> {
    let address: String = value.chars().filter(char::is_ascii_hexdigit).collect();
    let upper = address.to_ascii_uppercase();
    valid_bluetooth_mac(&upper).then_some(upper)
}

fn first_hex_run(value: &str, minimum: usize) -> Option<String> {
    let mut run = String::new();
    for character in value.chars().chain(std::iter::once('\0')) {
        if character.is_ascii_hexdigit() {
            run.push(character);
        } else {
            if run.len() >= minimum {
                let candidate = run[..minimum].to_ascii_uppercase();
                if valid_bluetooth_mac(&candidate) {
                    return Some(candidate);
                }
            }
            run.clear();
        }
    }
    None
}

fn address_from_id(id: &str) -> Option<String> {
    let upper = id.to_ascii_uppercase();
    if let Some((_, suffix)) = upper.rsplit_once("DEV_") {
        if let Some(address) = first_hex_run(suffix, 12) {
            return Some(address);
        }
    }
    // 兼容 BTHLEDEVICE\..._<MAC>\... 以及经典蓝牙 HFP 服务节点 BTHENUM\...&<MAC>_C00000000。
    let bytes = upper.as_bytes();
    let mut best: Option<String> = None;
    for (idx, &ch) in bytes.iter().enumerate() {
        if (ch == b'_' || ch == b'&') && idx + 13 <= bytes.len() {
            let slice = &upper[idx + 1..idx + 13];
            let after = bytes.get(idx + 13).copied();
            let bounded = matches!(after, None | Some(b'\\' | b'&' | b'_'));
            if bounded && valid_bluetooth_mac(slice) {
                best = Some(slice.to_string());
            }
        }
    }
    if best.is_some() {
        return best;
    }
    let tail = upper.rsplit(['-', '#', '\\']).next().unwrap_or(&upper);
    normalize_address(tail).or_else(|| first_hex_run(tail, 12))
}

fn parse_address_u64(address: &str) -> Option<u64> {
    valid_bluetooth_mac(address)
        .then(|| u64::from_str_radix(address, 16).ok())
        .flatten()
}

fn clean_device_name(raw: &str) -> String {
    let mut name = raw.trim().to_string();
    for suffix in [
        " Hands-Free AG Audio",
        " Hands-Free",
        " 免提音频",
        " 免提",
    ] {
        if name.len() >= suffix.len() {
            let split = name.len() - suffix.len();
            if name.is_char_boundary(split) && name[split..].eq_ignore_ascii_case(suffix) {
                name.truncate(split);
                name = name.trim_end().to_string();
            }
        }
    }
    name
}

fn is_bluetooth_instance_id(upper_id: &str) -> bool {
    upper_id.starts_with("BTHENUM\\")
        || upper_id.starts_with("BTHLE\\")
        || upper_id.starts_with("BTHLEDEVICE\\")
}

// A filter can publish the battery on a HID child whose VID and container
// differ from the original Bluetooth device. Follow only its actual HID
// ancestry, stopping at the first Bluetooth node or any other transport.
fn ancestor_bluetooth_address_with(
    mut instance: u32,
    mut device_id: impl FnMut(u32) -> Option<String>,
    mut parent: impl FnMut(u32) -> Option<u32>,
) -> Option<String> {
    let mut visited = BTreeSet::new();
    for _ in 0..16 {
        if !visited.insert(instance) { return None; }
        let id = device_id(instance)?.to_ascii_uppercase();
        if is_bluetooth_instance_id(&id) { return address_from_id(&id); }
        if !id.starts_with("HID\\") { return None; }
        instance = parent(instance)?;
    }
    None
}

fn ancestor_bluetooth_address(instance: u32) -> Option<String> {
    use winapi::um::cfgmgr32::{CM_Get_Device_IDW, CM_Get_Parent, CR_SUCCESS, MAX_DEVICE_ID_LEN};
    ancestor_bluetooth_address_with(instance, |instance| {
        let mut buffer = [0u16; MAX_DEVICE_ID_LEN];
        if unsafe { CM_Get_Device_IDW(instance, buffer.as_mut_ptr(), buffer.len() as u32, 0) } != CR_SUCCESS {
            return None;
        }
        let end = buffer.iter().position(|&unit| unit == 0)?;
        String::from_utf16(&buffer[..end]).ok()
    }, |instance| {
        let mut parent = 0;
        (unsafe { CM_Get_Parent(&mut parent, instance, 0) } == CR_SUCCESS).then_some(parent)
    })
}

fn is_live_ble_connected(
    winrt_conn: Option<bool>,
    classic_conn: Option<bool>,
    pnp_conn: Option<bool>,
) -> bool {
    if winrt_conn == Some(true) || classic_conn == Some(true) {
        return true;
    }
    if winrt_conn == Some(false) {
        return false;
    }
    if classic_conn == Some(false) {
        return pnp_conn == Some(true);
    }
    pnp_conn == Some(true)
}

fn connected_devices() -> Result<Vec<Candidate>, String> {
    let api = BluetoothApi::load()?;
    let search = BluetoothSearchParams {
        dw_size: core::mem::size_of::<BluetoothSearchParams>() as u32,
        return_authenticated: 1,
        return_remembered: 1,
        return_connected: 1,
        timeout_multiplier: 1,
        ..Default::default()
    };
    let mut info: BluetoothDeviceInfo = unsafe { core::mem::zeroed() };
    info.dw_size = core::mem::size_of::<BluetoothDeviceInfo>() as u32;
    let find = unsafe { (api.first)(&search, &mut info) };
    if find.is_null() || find == INVALID_HANDLE_VALUE {
        let error = crate::win32::last_error();
        if error == ERROR_NO_MORE_ITEMS {
            return Ok(Vec::new());
        }
        return Err(format!("BluetoothFindFirstDevice failed: {error}"));
    }
    let mut out = Vec::new();
    let mut enumeration_error = None;
    loop {
        if info.connected != 0 {
            let address = format!("{:012X}", info.address & 0x0000_ffff_ffff_ffff);
            let end = info
                .name
                .iter()
                .position(|value| *value == 0)
                .unwrap_or(info.name.len());
            let name = String::from_utf16_lossy(&info.name[..end])
                .trim()
                .to_string();
            if !name.is_empty()
                && !out
                    .iter()
                    .any(|device: &Candidate| device.address == address)
            {
                out.push(Candidate {
                    address,
                    name,
                    class_of_device: info.class_of_device,
                    audio_hint: false,
                });
            }
        }
        info = unsafe { core::mem::zeroed() };
        info.dw_size = core::mem::size_of::<BluetoothDeviceInfo>() as u32;
        if unsafe { (api.next)(find, &mut info) } == 0 {
            let error = crate::win32::last_error();
            if error != ERROR_NO_MORE_ITEMS {
                enumeration_error = Some(format!("BluetoothFindNextDevice failed: {error}"));
            }
            break;
        }
    }
    unsafe {
        let _ = (api.close)(find);
    }
    if let Some(error) = enumeration_error {
        return Err(error);
    }
    out.sort_by(|a, b| a.address.cmp(&b.address));
    Ok(out)
}

struct DeviceSet(Handle);

impl Drop for DeviceSet {
    fn drop(&mut self) {
        unsafe {
            let _ = crate::win32::SetupDiDestroyDeviceInfoList(self.0);
        }
    }
}

fn property(set: Handle, device: &SpDevInfoData, key: &DevPropKey) -> Option<(u32, Vec<u8>)> {
    let mut kind = 0u32;
    let mut required = 0u32;
    unsafe {
        let _ = SetupDiGetDevicePropertyW(
            set,
            device,
            key,
            &mut kind,
            core::ptr::null_mut(),
            0,
            &mut required,
            0,
        );
    }
    if crate::win32::last_error() != ERROR_INSUFFICIENT_BUFFER || required == 0 {
        return None;
    }
    let mut bytes = vec![0u8; required as usize];
    let ok = unsafe {
        SetupDiGetDevicePropertyW(
            set,
            device,
            key,
            &mut kind,
            bytes.as_mut_ptr(),
            required,
            &mut required,
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    bytes.truncate(required as usize);
    Some((kind, bytes))
}

fn guid_text(bytes: &[u8]) -> Option<String> {
    let bytes: [u8; 16] = bytes.try_into().ok()?;
    Some(format!(
        "{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        u32::from_ne_bytes(bytes[0..4].try_into().ok()?),
        u16::from_ne_bytes(bytes[4..6].try_into().ok()?),
        u16::from_ne_bytes(bytes[6..8].try_into().ok()?),
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    ))
}

fn container_property(set: Handle, device: &SpDevInfoData) -> Option<String> {
    let (kind, bytes) = property(set, device, &CONTAINER)?;
    decode_container(kind, &bytes)
}

fn decode_container(kind: u32, bytes: &[u8]) -> Option<String> {
    (kind == DEVPROP_TYPE_GUID && bytes.iter().any(|b| *b != 0)).then_some(())?;
    guid_text(bytes)
}

fn instance_id(set: Handle, device: &SpDevInfoData) -> Option<String> {
    let mut required = 0u32;
    unsafe {
        let _ = SetupDiGetDeviceInstanceIdW(set, device, core::ptr::null_mut(), 0, &mut required);
    }
    if crate::win32::last_error() != ERROR_INSUFFICIENT_BUFFER || required == 0 {
        return None;
    }
    let mut value = vec![0u16; required as usize];
    let ok = unsafe {
        SetupDiGetDeviceInstanceIdW(set, device, value.as_mut_ptr(), required, &mut required)
    };
    if ok == 0 {
        return None;
    }
    while value.last() == Some(&0) {
        value.pop();
    }
    Some(String::from_utf16_lossy(&value))
}

fn bluetooth_container(address: &str) -> Option<String> {
    let set = unsafe {
        crate::win32::SetupDiGetClassDevsW(
            core::ptr::null(),
            core::ptr::null(),
            core::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_ALLCLASSES,
        )
    };
    if set.is_null() || set == INVALID_HANDLE_VALUE {
        return None;
    }
    let set = DeviceSet(set);
    let mut containers = BTreeSet::new();
    for index in 0..u32::MAX {
        let mut device: SpDevInfoData = unsafe { core::mem::zeroed() };
        device.cb_size = core::mem::size_of::<SpDevInfoData>() as u32;
        if unsafe { SetupDiEnumDeviceInfo(set.0, index, &mut device) } == 0 {
            break;
        }
        let Some(id) = instance_id(set.0, &device) else {
            continue;
        };
        let id = id.to_ascii_uppercase();
        if !is_bluetooth_instance_id(&id) {
            continue;
        }
        let Some(candidate) =
            property_address(set.0, &device).or_else(|| address_from_id(&id))
        else {
            continue;
        };
        if candidate != address {
            continue;
        }
        if let Some(container) = container_property(set.0, &device) {
            containers.insert(container);
        }
    }
    (containers.len() == 1).then(|| containers.into_iter().next().unwrap())
}

fn hid_interface_container(path: &str) -> Option<String> {
    let set = unsafe {
        crate::win32::SetupDiGetClassDevsW(
            &HID_DEVICE_INTERFACE,
            core::ptr::null(),
            core::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    };
    if set.is_null() || set == INVALID_HANDLE_VALUE {
        return None;
    }
    let set = DeviceSet(set);
    for index in 0..u32::MAX {
        let mut interface = crate::win32::SpDeviceInterfaceData {
            cb_size: core::mem::size_of::<crate::win32::SpDeviceInterfaceData>() as u32,
            ..Default::default()
        };
        if unsafe {
            crate::win32::SetupDiEnumDeviceInterfaces(
                set.0,
                core::ptr::null_mut(),
                &HID_DEVICE_INTERFACE,
                index,
                &mut interface,
            )
        } == 0
        {
            break;
        }
        let mut required = 0u32;
        unsafe {
            let _ = crate::win32::SetupDiGetDeviceInterfaceDetailW(
                set.0,
                &mut interface,
                core::ptr::null_mut(),
                0,
                &mut required,
                core::ptr::null_mut(),
            );
        }
        if crate::win32::last_error() != ERROR_INSUFFICIENT_BUFFER || required == 0 {
            continue;
        }
        let cb_size = if core::mem::size_of::<usize>() == 8 { 8 } else { 6 };
        let mut buffer = vec![0u8; required as usize];
        unsafe {
            core::ptr::write_unaligned(buffer.as_mut_ptr() as *mut u32, cb_size);
        }
        let mut info: SpDevInfoData = unsafe { core::mem::zeroed() };
        info.cb_size = core::mem::size_of::<SpDevInfoData>() as u32;
        if unsafe {
            crate::win32::SetupDiGetDeviceInterfaceDetailW(
                set.0,
                &mut interface,
                buffer.as_mut_ptr() as *mut c_void,
                required,
                core::ptr::null_mut(),
                &mut info as *mut SpDevInfoData as *mut c_void,
            )
        } == 0
        {
            continue;
        }
        let wide: Vec<u16> = buffer[4..]
            .as_chunks::<2>().0.iter()
            .map(|pair| u16::from_ne_bytes([pair[0], pair[1]]))
            .collect();
        let end = wide.iter().position(|value| *value == 0).unwrap_or(wide.len());
        let candidate = String::from_utf16_lossy(&wide[..end]);
        if candidate.eq_ignore_ascii_case(path) {
            return container_property(set.0, &info);
        }
    }
    None
}

fn property_address(set: Handle, device: &SpDevInfoData) -> Option<String> {
    let (kind, bytes) = property(set, device, &ADDRESS)?;
    if kind != DEVPROP_TYPE_STRING || bytes.len() < 2 || bytes.len() % 2 != 0 {
        return None;
    }
    let mut value: Vec<u16> = bytes
        .as_chunks::<2>().0.iter()
        .map(|pair| u16::from_ne_bytes([pair[0], pair[1]]))
        .collect();
    while value.last() == Some(&0) {
        value.pop();
    }
    normalize_address(&String::from_utf16_lossy(&value))
}

fn decode_battery(kind: u32, bytes: &[u8]) -> Option<u8> {
    let level = match (kind, bytes) {
        (kind, [value]) if kind == DEVPROP_TYPE_BYTE => *value,
        (kind, bytes) if kind == DEVPROP_TYPE_UINT32 && bytes.len() == 4 => {
            let value = u32::from_ne_bytes(bytes.try_into().ok()?);
            u8::try_from(value).ok()?
        }
        _ => return None,
    };
    (level <= 100).then_some(level)
}

fn battery_property_with(
    mut get: impl FnMut(&DevPropKey) -> Option<(u32, Vec<u8>)>,
) -> Option<(u32, Vec<u8>)> {
    // Only fall back when the primary property is absent. An invalid primary
    // value must not be hidden by a possibly stale secondary value.
    get(&BATTERY).or_else(|| get(&BATTERY_LIFE))
}

#[derive(Clone, Copy)]
struct TrackedBattery {
    level: u8,
    measured_at: Instant,
}

fn update_battery_times(
    tracked: &mut HashMap<String, TrackedBattery>,
    connected: &BTreeSet<String>,
    batteries: &HashMap<String, u8>,
    now: Instant,
) -> HashMap<String, Instant> {
    tracked.retain(|address, _| connected.contains(address));
    let mut times = HashMap::new();
    for (address, level) in batteries {
        let entry = tracked.entry(address.clone()).or_insert(TrackedBattery {
            level: *level,
            measured_at: now,
        });
        if entry.level != *level {
            entry.level = *level;
            entry.measured_at = now;
        }
        times.insert(address.clone(), entry.measured_at);
    }
    times
}

fn cached_battery_times(
    connected: &BTreeSet<String>,
    batteries: &HashMap<String, u8>,
    now: Instant,
) -> HashMap<String, Instant> {
    static TRACKED: OnceLock<Mutex<HashMap<String, TrackedBattery>>> = OnceLock::new();
    let mut tracked = TRACKED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    update_battery_times(&mut tracked, connected, batteries, now)
}

fn unambiguous_batteries(
    levels: HashMap<String, BTreeSet<u8>>,
) -> HashMap<String, u8> {
    levels
        .into_iter()
        .filter_map(|(address, levels)| {
            (levels.len() == 1).then(|| (address, *levels.first().unwrap()))
        })
        .collect()
}

fn bluetooth_address(target: &Target) -> Option<String> {
    if target.backend != BackendId::Bluetooth {
        return None;
    }
    let interface = target.hid().ok()?;
    normalize_address(&interface.serial).or_else(|| {
        interface
            .path
            .strip_prefix("bluetooth:")
            .and_then(normalize_address)
    })
}

fn compact_hex(value: &str) -> String {
    value
        .chars()
        .filter(char::is_ascii_hexdigit)
        .map(|character| character.to_ascii_uppercase())
        .collect()
}

fn standard_hid_matches_address(interface: &HidInterface, address: &str) -> bool {
    normalize_address(&interface.serial).as_deref() == Some(address)
        || compact_hex(&interface.path).contains(address)
}

/// Windows can expose one Bluetooth peripheral through several HID and system
/// battery routes. Prefer the PnP container ID; retain the address/name check
/// as a conservative fallback for older drivers that do not expose it.
pub(crate) fn same_physical_device(first: &Target, second: &Target) -> bool {
    let (bluetooth, standard) = match (first.backend, second.backend) {
        (BackendId::Bluetooth, BackendId::StandardHid) => (first, second),
        (BackendId::StandardHid, BackendId::Bluetooth) => (second, first),
        _ => return false,
    };
    let same_name = bluetooth
        .name
        .trim()
        .eq_ignore_ascii_case(standard.name.trim());
    let Some(address) = bluetooth_address(bluetooth) else {
        return false;
    };
    if let (Some(bluetooth_container), Ok(interface)) =
        (bluetooth_container(&address), standard.hid())
    {
        if hid_interface_container(&interface.path)
            .is_some_and(|container| container == bluetooth_container)
        {
            return true;
        }
    }
    if !same_name || standard.backend != BackendId::StandardHid {
        return false;
    }
    standard
        .hid()
        .is_ok_and(|interface| standard_hid_matches_address(interface, &address))
}

fn property_connected(set: Handle, device: &SpDevInfoData) -> Option<bool> {
    let (kind, bytes) = property(set, device, &AEP_IS_CONNECTED)?;
    if kind != DEVPROP_TYPE_BOOLEAN || bytes.len() != 1 {
        return None;
    }
    Some(bytes[0] != 0)
}

fn property_class_of_device(set: Handle, device: &SpDevInfoData) -> Option<u32> {
    let (kind, bytes) = property(set, device, &CLASS_OF_DEVICE)?;
    if kind != DEVPROP_TYPE_UINT32 || bytes.len() != 4 {
        return None;
    }
    let value = u32::from_ne_bytes(bytes.try_into().ok()?);
    (value != 0).then_some(value)
}

fn registry_string(set: Handle, device: &SpDevInfoData, prop: u32) -> Option<String> {
    let mut required = 0u32;
    unsafe {
        let _ = SetupDiGetDeviceRegistryPropertyW(
            set,
            device,
            prop,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            0,
            &mut required,
        );
    }
    if crate::win32::last_error() != ERROR_INSUFFICIENT_BUFFER
        || required < 2
        || !required.is_multiple_of(2)
    {
        return None;
    }
    let mut bytes = vec![0u8; required as usize];
    let ok = unsafe {
        SetupDiGetDeviceRegistryPropertyW(
            set,
            device,
            prop,
            core::ptr::null_mut(),
            bytes.as_mut_ptr(),
            required,
            &mut required,
        )
    };
    if ok == 0 {
        return None;
    }
    bytes.truncate(required as usize);
    let mut wide: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_ne_bytes([pair[0], pair[1]]))
        .collect();
    while wide.last() == Some(&0) {
        wide.pop();
    }
    let text = String::from_utf16_lossy(&wide).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn devnode_name(set: Handle, device: &SpDevInfoData) -> Option<String> {
    registry_string(set, device, SPDRP_FRIENDLYNAME)
        .or_else(|| registry_string(set, device, SPDRP_DEVICEDESC))
}

#[derive(Default)]
struct PnpGroup {
    mdr_services: BTreeSet<u128>,
    soundcore_services: BTreeSet<u128>,
    sony_vendor: bool,
    apple_vendor: bool,
    apple_pid: Option<u16>,
    aap_service: bool,
    batteries: BTreeSet<u8>,
    connected_batteries: BTreeSet<u8>,
    inactive_service_batteries: BTreeSet<u8>,
    nodes: usize,
    inherited_nodes: usize,
    ancestor_linked_nodes: usize,
    disconnected_battery_nodes: usize,
    invalid_battery_nodes: usize,
    pnp_connected: Option<bool>,
    class_of_device: u32,
    is_ble: bool,
    is_ble_root: bool,
    is_classic_root: bool,
    has_audio_service: bool,
    is_handsfree: bool,
    root_name: Option<String>,
    battery_name: Option<String>,
}

impl PnpGroup {
    fn selected_batteries(&self) -> &BTreeSet<u8> {
        if self.connected_batteries.is_empty() { &self.batteries } else { &self.connected_batteries }
    }

    // A hands-free service can be inactive while the physical headset is still
    // connected through A2DP. Use its Windows battery only after the device's
    // connection has been independently confirmed, and prefer active sources.
    fn batteries_when_connected(&self) -> &BTreeSet<u8> {
        let selected = self.selected_batteries();
        if selected.is_empty() { &self.inactive_service_batteries } else { selected }
    }

    fn mdr_request(&self, address: &str, name: &str, class: u32) -> Option<sony_mdr::Request> {
        let major = ((class >> 8) & 0x1f) as u8;
        if major != 0 && major != 4 { return None; }
        let audio = major == 4 || self.has_audio_service;
        if self.mdr_services.is_empty() && !(self.sony_vendor && audio) { return None; }
        let services = sony_mdr::SERVICES.iter().rev().copied()
            .filter(|s| self.mdr_services.is_empty() || self.mdr_services.contains(s)).collect();
        Some(sony_mdr::Request { address: parse_address_u64(address)?, services, earbuds: sony_mdr::earbuds(name) })
    }

    fn soundcore_request(&self, address: &str, name: &str, class: u32) -> Option<soundcore::Request> {
        let major = ((class >> 8) & 0x1f) as u8;
        if !soundcore::matches(name) || major != 0 && major != 4 { return None; }
        let services = self.soundcore_services.iter().copied().take(2).chain([soundcore::SPP]).collect();
        Some(soundcore::Request { address: parse_address_u64(address)?, services })
    }

    fn airpods_request(&self, address: &str, name: &str, class: u32) -> Option<airpods::Request> {
        let major = ((class >> 8) & 0x1f) as u8;
        if major != 0 && major != 4 { return None; }
        let apple_audio_pid = self.apple_vendor
            .then_some(self.apple_pid)
            .flatten()
            .filter(|pid| pid & 0xff00 == 0x2000);
        // 有明确非 0x20xx 的 Apple PID（如妙控板 0265）且无 AAP 服务时绝不进入 AirPods 路径。
        if self.apple_vendor && self.apple_pid.is_some() && apple_audio_pid.is_none() && !self.aap_service {
            return None;
        }
        if apple_audio_pid.is_none() && !self.aap_service && !airpods::matches_name(name) {
            return None;
        }
        Some(airpods::Request {
            address: parse_address_u64(address)?,
            pid: apple_audio_pid,
        })
    }
}

fn parse_apple_pid(instance_id: &str) -> Option<u16> {
    let upper = instance_id.to_ascii_uppercase();
    let v = upper.find("_VID&0001004C")?;
    let rest = &upper[v..];
    let p = rest.find("_PID&")?;
    let hex: String = rest[p + 5..].chars().take_while(char::is_ascii_hexdigit).collect();
    u16::from_str_radix(&hex, 16).ok()
}

struct PnpNode {
    id: String,
    address: Option<String>,
    ancestor_address: Option<String>,
    container: Option<String>,
    connected: Option<bool>,
    class_of_device: u32,
    name: Option<String>,
    battery: Option<u8>,
    has_battery_property: bool,
}

#[derive(Default)]
struct PnpScan {
    groups: HashMap<String, PnpGroup>,
    unresolved_battery_nodes: usize,
}

/// Battery-bearing driver/audio/service nodes may not carry an address.
/// Prefer their actual Bluetooth ancestry, then a unique nonzero Windows
/// container. Names never associate one device with another device's battery.
fn group_pnp_nodes(nodes: Vec<PnpNode>) -> PnpScan {
    let mut containers: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    for node in &nodes {
        if let (Some(container), Some(address)) = (&node.container,
            node.address.as_ref().or(node.ancestor_address.as_ref())) {
            containers.entry(container).or_default().insert(address);
        }
    }
    let mut scan = PnpScan::default();
    for node in &nodes {
        let address = node.address.as_deref().or(node.ancestor_address.as_deref()).or_else(|| {
            let addresses = containers.get(node.container.as_deref()?)?;
            (addresses.len() == 1).then(|| *addresses.first().unwrap())
        });
        let Some(address) = address else {
            scan.unresolved_battery_nodes += usize::from(node.has_battery_property);
            continue;
        };
        let group = scan.groups.entry(address.to_string()).or_default();
        if let Some(service) = node.id.strip_prefix("BTHENUM\\{").and_then(|s| s.split_once('}')).map(|(s, _)| s)
            .filter(|s| s.len() == 36).and_then(|s| u128::from_str_radix(&s.replace('-', ""), 16).ok()) {
            if sony_mdr::SERVICES.contains(&service) { group.mdr_services.insert(service); }
            if soundcore::vendor_service(service) { group.soundcore_services.insert(service); }
            if service == airpods::AAP_SERVICE { group.aap_service = true; group.has_audio_service = true; }
            group.sony_vendor |= node.id.contains("_VID&0002054C_");
        }
        if node.id.to_ascii_uppercase().contains("_VID&0001004C") {
            group.apple_vendor = true;
            if let Some(pid) = parse_apple_pid(&node.id) {
                if pid & 0xff00 == 0x2000 || group.apple_pid.is_none() {
                    group.apple_pid = Some(pid);
                }
            }
        }
        group.nodes += 1;
        group.inherited_nodes += usize::from(node.address.is_none() && node.ancestor_address.is_none());
        group.ancestor_linked_nodes += usize::from(node.address.is_none() && node.ancestor_address.is_some());
        let is_ble_root = node.id.starts_with("BTHLE\\DEV_");
        let is_classic_root = node.id.starts_with("BTHENUM\\DEV_");
        group.is_ble |= node.id.starts_with("BTHLE");
        group.is_ble_root |= is_ble_root;
        group.is_classic_root |= is_classic_root;
        group.has_audio_service |= ["0000110B-", "0000111E-", "00001108-", "00001131-"]
            .iter().any(|uuid| node.id.contains(uuid));
        if let Some(connected) = node.connected {
            if connected || group.pnp_connected.is_none() { group.pnp_connected = Some(connected); }
        }
        if group.class_of_device == 0 { group.class_of_device = node.class_of_device; }
        if (is_ble_root || is_classic_root) && group.root_name.is_none() {
            group.root_name = node.name.as_deref().map(clean_device_name).filter(|name| !name.is_empty());
        }
        group.invalid_battery_nodes += usize::from(node.has_battery_property && node.battery.is_none());
        if let Some(level) = node.battery {
            if let Some(raw) = &node.name {
                let lower = raw.to_ascii_lowercase();
                group.is_handsfree |= lower.contains("hands-free") || lower.contains("handsfree") || raw.contains("免提");
                if group.battery_name.is_none() {
                    group.battery_name = Some(clean_device_name(raw)).filter(|name| !name.is_empty());
                }
            }
            if node.connected == Some(false) {
                group.disconnected_battery_nodes += 1;
                group.inactive_service_batteries.insert(level);
                continue;
            }
            group.batteries.insert(level);
            if node.connected == Some(true) { group.connected_batteries.insert(level); }
        }
    }
    scan
}

fn scan_pnp_groups() -> Result<PnpScan, String> {
    let set = unsafe {
        crate::win32::SetupDiGetClassDevsW(
            core::ptr::null(),
            core::ptr::null(),
            core::ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_ALLCLASSES,
        )
    };
    if set.is_null() || set == INVALID_HANDLE_VALUE {
        return Err(format!(
            "SetupDiGetClassDevsW failed: {}",
            crate::win32::last_error()
        ));
    }
    let set = DeviceSet(set);
    let mut nodes = Vec::new();
    for index in 0..u32::MAX {
        let mut device: SpDevInfoData = unsafe { core::mem::zeroed() };
        device.cb_size = core::mem::size_of::<SpDevInfoData>() as u32;
        if unsafe { SetupDiEnumDeviceInfo(set.0, index, &mut device) } == 0 {
            let error = crate::win32::last_error();
            if error != ERROR_NO_MORE_ITEMS {
                return Err(format!("SetupDiEnumDeviceInfo failed: {error}"));
            }
            break;
        }
        let Some(id) = instance_id(set.0, &device) else {
            continue;
        };
        let id = id.to_ascii_uppercase();
        let bluetooth = is_bluetooth_instance_id(&id);
        let battery_property = battery_property_with(|key| property(set.0, &device, key));
        if !bluetooth && battery_property.is_none() { continue; }
        let address = bluetooth.then(|| property_address(set.0, &device).or_else(|| address_from_id(&id))).flatten();
        let ancestor_address = (address.is_none() && battery_property.is_some())
            .then(|| ancestor_bluetooth_address(device.dev_inst)).flatten();
        nodes.push(PnpNode {
            id, address, ancestor_address, container: container_property(set.0, &device),
            connected: property_connected(set.0, &device),
            class_of_device: if bluetooth { property_class_of_device(set.0, &device).unwrap_or(0) } else { 0 },
            name: devnode_name(set.0, &device),
            battery: battery_property.as_ref().and_then(|(kind, bytes)| decode_battery(*kind, bytes)),
            has_battery_property: battery_property.is_some(),
        });
    }
    Ok(group_pnp_nodes(nodes))
}

#[cfg(test)]
fn family_of(name: &str, class_of_device: u32) -> crate::device::DeviceFamily {
    family_of_with_audio(name, class_of_device, false)
}

fn family_of_with_audio(
    name: &str,
    class_of_device: u32,
    audio_hint: bool,
) -> crate::device::DeviceFamily {
    use crate::device::DeviceFamily;
    let major = ((class_of_device >> 8) & 0x1f) as u8;
    let minor = ((class_of_device >> 2) & 0x3f) as u8;
    match major {
        4 => DeviceFamily::Headset,
        5 if minor & 0x10 != 0 => DeviceFamily::Keyboard,
        5 if minor & 0x20 != 0 => DeviceFamily::Mouse,
        5 if minor == 0x01 || minor == 0x02 => DeviceFamily::Gamepad,
        _ => {
            let lower = name.to_ascii_lowercase();
            if [
                "airpods", "earbud", "buds", "tws", "freebuds", "enco", "wf-1000", "wh-1000",
                "ikf", "speaker", "soundlink", "音箱", "音响",
            ]
            .iter()
            .any(|kw| lower.contains(kw))
            {
                return DeviceFamily::Headset;
            }
            if ["keychron", "mx keys", "k380", "k780", "nuphy", "kzzi", "hhkb"]
                .iter()
                .any(|kw| lower.contains(kw))
            {
                return DeviceFamily::Keyboard;
            }
            if ["mx master", "mx anywhere", "mx vertical", "orochi"]
                .iter()
                .any(|kw| lower.contains(kw))
            {
                return DeviceFamily::Mouse;
            }
            let guessed = crate::device::family_of(name);
            if audio_hint && guessed == DeviceFamily::Unknown {
                DeviceFamily::Headset
            } else {
                guessed
            }
        }
    }
}

fn target(candidate: &Candidate) -> Target {
    let interface = HidInterface {
        path: format!("bluetooth:{}", candidate.address),
        serial: candidate.address.clone(),
        product: candidate.name.clone(),
        vendor_id: 0,
        product_id: 0,
        usage_page: 0,
        usage: 0,
        input_len: 0,
        output_len: 0,
        feature_len: 0,
    };
    let mut target = Target::new(BackendId::Bluetooth, &interface, 0);
    target.family = family_of_with_audio(
        &candidate.name,
        candidate.class_of_device,
        candidate.audio_hint,
    );
    target.verified_identity = true;
    target.battery_source = BatterySource::Windows;
    target
}

fn query_ble_live_status(address: &str, group: &PnpGroup) -> Option<bool> {
    let mac = parse_address_u64(address)?;
    if group.is_ble_root || (group.is_ble && !group.is_classic_root) {
        let mut conn = winrt_connection_status(mac, true);
        if conn.is_none() && group.is_classic_root {
            conn = winrt_connection_status(mac, false);
        }
        if conn == Some(false)
            && group.is_classic_root
            && winrt_connection_status(mac, false) == Some(true)
        {
            conn = Some(true);
        }
        conn
    } else {
        let mut conn = winrt_connection_status(mac, false);
        if conn.is_none() && group.is_ble {
            conn = winrt_connection_status(mac, true);
        }
        conn
    }
}

fn report_cache() -> &'static Mutex<String> {
    static REPORT: OnceLock<Mutex<String>> = OnceLock::new();
    REPORT.get_or_init(|| Mutex::new("Bluetooth battery diagnostics: not yet polled\n".into()))
}

/// Already collected on the background poller: opening feedback never starts
/// a new Bluetooth session, and the report contains no names, MACs or paths.
pub(crate) fn diagnostic_report() -> String {
    report_cache().lock().unwrap_or_else(|e| e.into_inner()).clone()
}

fn save_diagnostic_report(report: String) {
    *report_cache().lock().unwrap_or_else(|e| e.into_inner()) = report;
}

fn failed_scan_diagnostics(classic_ok: bool) -> String {
    format!("Bluetooth battery diagnostics\ncollected_at_unix_ms={} (UTC); classic_enumeration={}; pnp_enumeration=failed\n",
        crate::diagnostics::unix_millis(), if classic_ok { "ok" } else { "failed" })
}

fn render_diagnostics(
    scan: &PnpScan,
    classic_ok: bool,
    classic: &BTreeSet<String>,
    live_checks: &HashMap<String, Option<bool>>,
    snapshots: &[Snapshot],
) -> String {
    let mut report = format!("Bluetooth battery diagnostics\ncollected_at_unix_ms={} (UTC); classic_enumeration={}; pnp_enumeration=ok; groups={}; unresolved_battery_nodes={}\n",
        crate::diagnostics::unix_millis(), if classic_ok { "ok" } else { "failed" },
        scan.groups.len(), scan.unresolved_battery_nodes);
    let mut groups: Vec<_> = scan.groups.iter().collect();
    groups.sort_by_key(|(address, _)| *address);
    let reported: BTreeSet<_> = snapshots.iter().filter(|s| s.battery.is_some())
        .filter_map(|s| bluetooth_address(&s.target)).collect();
    let connected: BTreeSet<_> = snapshots.iter().filter_map(|s| bluetooth_address(&s.target)).collect();
    let state = |value: Option<bool>| match value { Some(true) => "connected", Some(false) => "disconnected", None => "unknown" };
    let mut listed = 0;
    for (address, group) in groups {
        let levels = if connected.contains(address) { group.batteries_when_connected() }
            else { group.selected_batteries() };
        let decision = if reported.contains(address) { "reported" }
            else if connected.contains(address) { "connected_without_battery" }
            else if levels.is_empty() { "no_valid_battery" }
            else if levels.len() != 1 { "conflicting_battery" }
            else { "connection_unconfirmed" };
        let source = snapshots.iter().find(|s| bluetooth_address(&s.target).as_ref() == Some(address))
            .map_or("none", |s| if s.battery.is_none() { "none" }
                else if s.target.battery_source == BatterySource::SonyMdr { "sony_mdr" }
                else if s.target.battery_source == BatterySource::Soundcore { "soundcore_a3947" }
                else if s.target.battery_source == BatterySource::AirPods { "airpods_ble" } else { "windows" });
        let row = format!("device={:016x}; nodes={}; container_linked={}; ancestor_linked={}; inactive_service_battery_nodes={}; invalid_battery={}; levels={:?}; classic={}; winrt={}; pnp={}; result={}; source={}\n",
            crate::diagnostics::anonymous_id(address), group.nodes, group.inherited_nodes, group.ancestor_linked_nodes,
            group.disconnected_battery_nodes, group.invalid_battery_nodes, levels,
            if classic.contains(address) { "connected" } else { "not_listed" },
            live_checks.get(address).map_or("not_queried", |v| state(*v)), state(group.pnp_connected), decision, source);
        if report.len() + row.len() > 3900 { break; }
        report.push_str(&row); listed += 1;
    }
    let _ = writeln!(report, "listed_groups={listed}; omitted_groups={}", scan.groups.len() - listed);
    report
}

pub fn poll() -> Result<Poll, String> {
    poll_with_all_protocols(connected_devices(), scan_pnp_groups(), query_ble_live_status,
        sony_mdr::poll, soundcore::poll, airpods::poll)
}

#[cfg(test)]
fn poll_from_scans(
    classic_result: Result<Vec<Candidate>, String>,
    pnp_result: Result<PnpScan, String>,
    live_status: impl FnMut(&str, &PnpGroup) -> Option<bool>,
) -> Result<Poll, String> {
    poll_with_hooks(classic_result, pnp_result, live_status, |_| HashMap::new())
}

#[cfg(test)]
fn poll_with_hooks(
    classic_result: Result<Vec<Candidate>, String>,
    pnp_result: Result<PnpScan, String>,
    live_status: impl FnMut(&str, &PnpGroup) -> Option<bool>,
    mdr_poll: impl FnMut(&[sony_mdr::Request]) -> HashMap<u64, sony_mdr::Outcome>,
) -> Result<Poll, String> {
    poll_with_protocols(classic_result, pnp_result, live_status, mdr_poll, |_| HashMap::new())
}

#[cfg(test)]
fn poll_with_protocols(
    classic_result: Result<Vec<Candidate>, String>,
    pnp_result: Result<PnpScan, String>,
    live_status: impl FnMut(&str, &PnpGroup) -> Option<bool>,
    mdr_poll: impl FnMut(&[sony_mdr::Request]) -> HashMap<u64, sony_mdr::Outcome>,
    soundcore_poll: impl FnMut(&[soundcore::Request]) -> HashMap<u64, soundcore::Outcome>,
) -> Result<Poll, String> {
    poll_with_all_protocols(classic_result, pnp_result, live_status, mdr_poll, soundcore_poll, |_| HashMap::new())
}

fn poll_with_all_protocols(
    classic_result: Result<Vec<Candidate>, String>,
    pnp_result: Result<PnpScan, String>,
    mut live_status: impl FnMut(&str, &PnpGroup) -> Option<bool>,
    mut mdr_poll: impl FnMut(&[sony_mdr::Request]) -> HashMap<u64, sony_mdr::Outcome>,
    mut soundcore_poll: impl FnMut(&[soundcore::Request]) -> HashMap<u64, soundcore::Outcome>,
    mut airpods_poll: impl FnMut(&[airpods::Request]) -> HashMap<u64, airpods::Outcome>,
) -> Result<Poll, String> {
    let classic_ok = classic_result.is_ok();
    let (mut connected, scan) = match (classic_result, pnp_result) {
        (Ok(classic), Ok(pnp)) => (classic, pnp),
        (Err(_), Ok(pnp)) => (Vec::new(), pnp),
        (_, Err(error)) => {
            mdr_poll(&[]);
            soundcore_poll(&[]);
            airpods_poll(&[]);
            save_diagnostic_report(failed_scan_diagnostics(classic_ok));
            return Err(error);
        }
    };
    let pnp_groups = &scan.groups;
    let classic: BTreeSet<_> = connected.iter().map(|d| d.address.clone()).collect();
    let mut live_checks = HashMap::new();

    // 补充经典蓝牙设备缺失的 CoD 与音频服务标记。
    for device in &mut connected {
        if let Some(group) = pnp_groups.get(&device.address) {
            if device.class_of_device == 0 && group.class_of_device != 0 {
                device.class_of_device = group.class_of_device;
            }
            if group.is_handsfree || group.has_audio_service {
                device.audio_hint = true;
            }
        }
    }

    // 合并纯 BLE / GATT 在线设备（仅保留通过 WinRT 或 DEVPKEY_Aep_IsConnected 证实在线的节点）。
    let mut known: BTreeSet<String> = connected.iter().map(|d| d.address.clone()).collect();
    for (address, group) in pnp_groups {
        let name = group.root_name.clone().or_else(|| group.battery_name.clone()).unwrap_or_else(|| "Bluetooth Device".into());
        if known.contains(address) { continue; }
        // Connection checks must not depend on already having a battery: that
        // circular gate hid headsets and their audio controls after an HFP node
        // became inactive. Never infer a live device from a cached level alone.
        let winrt_conn = live_status(address, group);
        live_checks.insert(address.clone(), winrt_conn);
        if !is_live_ble_connected(winrt_conn, None, group.pnp_connected) {
            continue;
        }
        known.insert(address.clone());
        connected.push(Candidate {
            address: address.clone(),
            name,
            class_of_device: group.class_of_device,
            audio_hint: group.is_handsfree || group.has_audio_service,
        });
    }
    connected.sort_by(|a, b| a.address.cmp(&b.address));
    for device in &mut connected {
        if soundcore::matches(&device.name) || airpods::matches_name(&device.name) { device.audio_hint = true; }
    }

    let batteries = unambiguous_batteries(connected.iter().filter_map(|device| {
        let group = pnp_groups.get(&device.address)?;
        Some((device.address.clone(), group.batteries_when_connected().clone()))
    }).collect());

    let requests: Vec<_> = connected.iter().filter_map(|device| pnp_groups.get(&device.address)?
        .mdr_request(&device.address, &device.name, device.class_of_device)).collect();
    let mdr = mdr_poll(&requests);
    let soundcore_requests: Vec<_> = connected.iter().filter_map(|device| pnp_groups.get(&device.address)
        .unwrap_or(&PnpGroup::default()).soundcore_request(&device.address, &device.name, device.class_of_device)).collect();
    let soundcore = soundcore_poll(&soundcore_requests);
    let airpods_requests: Vec<_> = connected.iter().filter_map(|device| pnp_groups.get(&device.address)
        .unwrap_or(&PnpGroup::default()).airpods_request(&device.address, &device.name, device.class_of_device)).collect();
    let airpods = airpods_poll(&airpods_requests);

    let now = Instant::now();
    let connected_addresses: BTreeSet<String> =
        connected.iter().map(|device| device.address.clone()).collect();
    let battery_times = cached_battery_times(&connected_addresses, &batteries, now);
    let mut present = BTreeSet::new();
    let mut snapshots = Vec::new();
    for device in connected {
        let mut target = target(&device);
        present.insert(target.channel_key());
        let fresh_mdr = parse_address_u64(&device.address).and_then(|address| mdr.get(&address))
            .and_then(|outcome| outcome.sample.as_ref())
            .filter(|sample| now.saturating_duration_since(sample.measured_at) < sony_mdr::SAMPLE_LIFETIME);
        let fresh_soundcore = parse_address_u64(&device.address).and_then(|address| soundcore.get(&address))
            .and_then(|outcome| outcome.sample.as_ref())
            .filter(|sample| now.saturating_duration_since(sample.measured_at) < soundcore::SAMPLE_LIFETIME);
        let fresh_airpods = parse_address_u64(&device.address).and_then(|address| airpods.get(&address))
            .and_then(|outcome| outcome.sample.as_ref())
            .filter(|sample| now.saturating_duration_since(sample.measured_at) < airpods::SAMPLE_LIFETIME)
            .and_then(|sample| sample.battery().map(|battery| (battery, sample.measured_at)));
        let (battery, battery_at) = if let Some(sample) = fresh_soundcore {
            target.battery_source = BatterySource::Soundcore;
            (Some(sample.battery()), Some(sample.measured_at))
        } else if let Some(sample) = fresh_mdr {
            target.battery_source = BatterySource::SonyMdr;
            (Some(sample.battery()), Some(sample.measured_at))
        } else if let Some((battery, measured_at)) = fresh_airpods {
            target.battery_source = BatterySource::AirPods;
            (Some(battery), Some(measured_at))
        } else if let Some(level) = batteries.get(&device.address).copied() {
            (Some(Battery {
                percent: Some(level),
                estimated_percent: None,
                charging: None,
                voltage_mv: None,
                approximate: false,
                level: None,
            }), battery_times.get(&device.address).copied())
        } else if target.family == DeviceFamily::Headset {
            (None, None)
        } else { continue; };
        let battery_unavailable = battery.is_none();
        snapshots.push(Snapshot {
            target,
            battery,
            dpi: Dpi::default(),
            polling_rate: Default::default(),
            sensor_mode: Default::default(),
            connected: true,
            battery_at,
            battery_unavailable,
        });
    }
    let mut report = render_diagnostics(&scan, classic_ok, &classic, &live_checks, &snapshots);
    // Keep the entire Bluetooth attachment bounded, including per-ear diagnostics.
    for (address, outcome) in &mdr {
        let row = format!("sony_mdr device={:016x}; {}\n", crate::diagnostics::anonymous_id(&format!("{address:012X}")), outcome.detail());
        if report.len() + row.len() > 4096 { break; }
        report.push_str(&row);
    }
    for (address, outcome) in &soundcore {
        let row = format!("soundcore_a3947 device={:016x}; {}\n", crate::diagnostics::anonymous_id(&format!("{address:012X}")), outcome.detail());
        if report.len() + row.len() > 4096 { break; }
        report.push_str(&row);
    }
    for (address, outcome) in &airpods {
        let row = format!("airpods_ble device={:016x}; {}\n", crate::diagnostics::anonymous_id(&format!("{address:012X}")), outcome.detail());
        if report.len() + row.len() > 4096 { break; }
        report.push_str(&row);
    }
    save_diagnostic_report(report);
    Ok(Poll {
        snapshots,
        present_channels: Some(present),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(address: &str, container: &str) -> PnpNode {
        PnpNode { id: format!("BTHENUM\\DEV_{address}"), address: Some(address.into()),
            ancestor_address: None,
            container: Some(container.into()), connected: None, class_of_device: 0x400,
            name: Some("Private headphone name".into()), battery: None, has_battery_property: false }
    }

    fn sony_service(address: &str, container: &str) -> PnpNode {
        let mut node = root(address, container);
        node.id = format!("BTHENUM\\{{956C7B26-D49A-4BA8-B03F-B17D393CB6E2}}_VID&0002054C_PID&0D58\\8&x&0&{address}_C00000000");
        node.name = Some("WH-1000XM5".into());
        node
    }

    fn soundcore_root(address: &str) -> PnpNode {
        let mut node = root(address, "soundcore");
        node.name = Some("soundcore liberty 4 NC".into()); node
    }

    #[test]
    fn airpods_admission_and_ble_sample_keep_identity_fallback_and_diagnostics() {
        let address = "AABB55667788";
        let make_nodes = || {
            let mut root_node = root(address, "airpods");
            root_node.name = Some("lls的AirPods Pro".into());
            let mut aap_node = root(address, "airpods");
            aap_node.id = format!("BTHENUM\\{{74EC2172-0BAD-4D01-8F77-997B2BE0722A}}_VID&0001004C_PID&2014\\7&1&0&{address}_C00000000");
            (root_node, aap_node)
        };
        let (root_node, aap_node) = make_nodes();
        let scan = group_pnp_nodes(vec![root_node, aap_node]);
        let group = &scan.groups[address];
        let req = group.airpods_request(address, "lls的AirPods Pro", 0x400).unwrap();
        assert_eq!(req.pid, Some(0x2014));
        // 非音频 CoD 或非 0x20xx Apple 外设（如妙控板 0265）不进入 AirPods 路径。
        assert!(group.airpods_request(address, "lls的AirPods Pro", 0x500).is_none());
        let mut trackpad = root("CCDD11223344", "tp");
        trackpad.id = "BTHENUM\\{00001124-0000-1000-8000-00805F9B34FB}_VID&0001004C_PID&0265\\7&x&0&CCDD11223344_C00000000".into();
        let tp_scan = group_pnp_nodes(vec![trackpad]);
        assert!(tp_scan.groups["CCDD11223344"].airpods_request("CCDD11223344", "Magic Trackpad", 0).is_none());

        let now = Instant::now();
        let result = poll_with_all_protocols(Ok(vec![]), Ok(scan), |_, _| Some(true),
            |_| HashMap::new(), |_| HashMap::new(), |requests| {
                assert_eq!(requests.len(), 1);
                assert_eq!(requests[0].pid, Some(0x2014));
                HashMap::from([(requests[0].address, airpods::Outcome {
                    sample: Some(airpods::sample_for_test(now)), status: "sample" })])
            }).unwrap();
        let s = &result.snapshots[0];
        assert_eq!(s.target.family, DeviceFamily::Headset);
        assert_eq!(s.target.battery_source, BatterySource::AirPods);
        assert_eq!(s.target.sample_lifetime(), airpods::SAMPLE_LIFETIME);
        assert_eq!(s.battery.as_ref().unwrap().percent, Some(70));
        assert_eq!(s.battery.as_ref().unwrap().charging, Some(true));
        assert!(s.battery.as_ref().unwrap().approximate);
        let report = diagnostic_report();
        assert!(report.contains("airpods_ble"));
        assert!(report.contains("case=90;charging=false"));
        assert!(!report.contains(address));

        // 过期或无广播时回退 Windows 电量，并在扫描失败时清空监听。
        let (root_node, aap_node) = make_nodes();
        let scan_win = group_pnp_nodes(vec![root_node, aap_node, service("airpods", 65, None)]);
        let fallback = poll_with_all_protocols(Ok(vec![]), Ok(scan_win), |_, _| Some(true),
            |_| HashMap::new(), |_| HashMap::new(), |requests| {
                HashMap::from([(requests[0].address, airpods::Outcome {
                    sample: Some(airpods::sample_for_test(now - airpods::SAMPLE_LIFETIME - Duration::from_secs(1))),
                    status: "sample" })])
            }).unwrap();
        assert_eq!(fallback.snapshots[0].target.battery_source, BatterySource::Windows);
        assert_eq!(fallback.snapshots[0].battery.as_ref().unwrap().percent, Some(65));

        let mut cleared = false;
        assert!(poll_with_all_protocols(Ok(vec![]), Err("scan failed".into()), |_, _| None,
            |_| HashMap::new(), |_| HashMap::new(), |requests| {
                assert!(requests.is_empty()); cleared = true; HashMap::new()
            }).is_err());
        assert!(cleared);
    }

    #[test]
    fn soundcore_admission_limits_model_and_collects_only_its_vendor_services() {
        let address = "001234567890";
        let mut service = soundcore_root(address);
        service.id = format!("BTHENUM\\{{0CF12D31-FAC3-4553-BD80-D6832E70AB12}}\\{address}");
        let scan = group_pnp_nodes(vec![soundcore_root(address), service]);
        let group = &scan.groups[address];
        let request = group.soundcore_request(address, "soundcore liberty 4 NC", 0x400).unwrap();
        assert_eq!(request.services, [0x0cf12d31_fac3_4553_bd80_d6832e70ab12, soundcore::SPP]);
        assert!(group.soundcore_request(address, "Liberty 4 Pro", 0x400).is_none());
        assert!(group.soundcore_request(address, "Liberty 4 NC", 0x500).is_none());
        assert!(group.soundcore_request("000000000000", "Liberty 4 NC", 0x400).is_none());
        assert_eq!(PnpGroup::default().soundcore_request(address, "Liberty 4 NC", 0).unwrap().services, [soundcore::SPP]);
    }

    #[test]
    fn soundcore_sample_keeps_identity_and_diagnostics_without_a_windows_battery() {
        let address = "001234567890";
        let scan = group_pnp_nodes(vec![soundcore_root(address)]);
        let now = Instant::now();
        let result = poll_with_protocols(Ok(vec![]), Ok(scan), |_, _| Some(true), |_| HashMap::new(), |requests| {
            assert_eq!(requests.len(), 1);
            HashMap::from([(requests[0].address, soundcore::Outcome { sample: Some(soundcore::sample_for_test(now)), status: "sample" })])
        }).unwrap();
        let s = &result.snapshots[0];
        assert_eq!(s.target.family, DeviceFamily::Headset);
        assert_eq!(s.target.battery_source, BatterySource::Soundcore);
        assert_eq!(s.target.sample_lifetime(), soundcore::SAMPLE_LIFETIME);
        assert_eq!(s.battery.as_ref().unwrap().percent, Some(40));
        assert!(s.battery.as_ref().unwrap().approximate);
        assert_eq!(s.battery_at, Some(now));
        assert_eq!(s.target.key, target(&Candidate { address: address.into(), name: s.target.name.clone(), class_of_device: 0x400, audio_hint: true }).key);
        let report = diagnostic_report();
        assert!(report.contains("soundcore_a3947")); assert!(report.contains("case=Some(40)"));
        assert!(!report.contains(address)); assert!(!report.contains("liberty")); assert!(report.len() <= 4096);
    }

    #[test]
    fn soundcore_failure_expiry_offline_and_failed_scan_preserve_fallback_and_clear_workers() {
        let address = "001234567890";
        for stale in [false, true] {
            let scan = group_pnp_nodes(vec![soundcore_root(address), service("soundcore", 80, None)]);
            let result = poll_with_protocols(Ok(vec![]), Ok(scan), |_, _| Some(true), |_| HashMap::new(), |requests| {
                assert_eq!(requests.len(), 1);
                HashMap::from([(requests[0].address, soundcore::Outcome {
                    sample: stale.then(|| soundcore::sample_for_test(Instant::now()-soundcore::SAMPLE_LIFETIME-Duration::from_secs(1))),
                    status: "no_valid_a3947_reply_backoff" })])
            }).unwrap();
            assert_eq!(result.snapshots[0].target.battery_source, BatterySource::Windows);
            assert_eq!(result.snapshots[0].battery.as_ref().unwrap().percent, Some(80));
        }
        for state in [Some(false), None] {
            let result = poll_with_protocols(Ok(vec![]), Ok(group_pnp_nodes(vec![soundcore_root(address)])), |_, _| state,
                |_| HashMap::new(), |requests| { assert!(requests.is_empty()); HashMap::new() }).unwrap();
            assert!(result.snapshots.is_empty());
        }
        let mut cleared = false;
        assert!(poll_with_protocols(Ok(vec![]), Err("scan failed".into()), |_, _| None, |_| HashMap::new(), |requests| {
            assert!(requests.is_empty()); cleared = true; HashMap::new()
        }).is_err());
        assert!(cleared);
        let result = poll_with_protocols(Ok(vec![]), Ok(group_pnp_nodes(vec![soundcore_root(address)])), |_, _| Some(true),
            |_| HashMap::new(), |_| HashMap::new()).unwrap();
        assert_eq!(result.snapshots[0].target.family, DeviceFamily::Headset);
        assert!(result.snapshots[0].battery_unavailable);
    }

    #[test]
    fn sony_admission_needs_service_or_sony_audio_evidence_never_just_a_name() {
        let address = "AABB12340001";
        let scan = group_pnp_nodes(vec![sony_service(address, "one")]);
        let group = &scan.groups[address];
        let request = group.mdr_request(address, "WF-1000XM5", 0x400).unwrap();
        assert_eq!(request.services, [sony_mdr::SERVICES[1]]); assert!(request.earbuds);
        assert!(group.mdr_request(address, "WH-1000XM5", 0x500).is_none());
        assert!(PnpGroup::default().mdr_request(address, "WH-1000XM6", 0x400).is_none());
        let mut vendor = sony_service(address, "one");
        vendor.id = vendor.id.replace("956C7B26-D49A-4BA8-B03F-B17D393CB6E2", "0000110B-0000-1000-8000-00805F9B34FB");
        let scan = group_pnp_nodes(vec![vendor]);
        assert_eq!(scan.groups[address].mdr_request(address, "WH-1000XM6", 0x400).unwrap().services.len(), 2);
        assert_eq!(address_from_id(&sony_service(address, "one").id).as_deref(), Some(address));
    }

    #[test]
    fn sony_without_windows_battery_enters_poll_and_keeps_existing_identity() {
        let address = "AABB12340001";
        let scan = group_pnp_nodes(vec![root(address, "one"), sony_service(address, "one")]);
        let now = Instant::now();
        let result = poll_with_hooks(Ok(vec![]), Ok(scan), |_, _| Some(true), |requests| {
            assert_eq!(requests.len(), 1);
            HashMap::from([(requests[0].address, sony_mdr::Outcome { sample: Some(sony_mdr::sample_for_test(15, now)), status: "sample" })])
        }).unwrap();
        let s = &result.snapshots[0];
        assert_eq!(s.target.battery_source, BatterySource::SonyMdr);
        assert_eq!(s.battery.as_ref().unwrap().percent, Some(15));
        assert_eq!(s.battery_at, Some(now));
        let generic = target(&Candidate { address: address.into(), name: s.target.name.clone(), class_of_device: 0x400, audio_hint: true });
        assert_eq!(s.target.key, generic.key);
        assert_eq!(s.target.channel_key(), generic.channel_key());
    }

    #[test]
    fn sony_query_failure_or_expiration_falls_back_and_offline_never_queries() {
        let address = "AABB12340001";
        for stale in [false, true] {
            let scan = group_pnp_nodes(vec![root(address, "one"), sony_service(address, "one"), service("one", 80, None)]);
            let result = poll_with_hooks(Ok(vec![]), Ok(scan), |_, _| Some(true), |requests| {
                assert_eq!(requests.len(), 1);
                HashMap::from([(requests[0].address, sony_mdr::Outcome {
                    sample: stale.then(|| sony_mdr::sample_for_test(15, Instant::now()-sony_mdr::SAMPLE_LIFETIME-Duration::from_secs(1))),
                    status: "no_reply_backoff" })])
            }).unwrap();
            assert_eq!(result.snapshots[0].target.battery_source, BatterySource::Windows);
            assert_eq!(result.snapshots[0].battery.as_ref().unwrap().percent, Some(80));
        }
        for state in [Some(false), None] {
            let scan = group_pnp_nodes(vec![root(address, "one"), sony_service(address, "one")]);
            let result = poll_with_hooks(Ok(vec![]), Ok(scan), |_, _| state, |requests| {
                assert!(requests.is_empty()); HashMap::new()
            }).unwrap();
            assert!(result.snapshots.is_empty());
        }
    }

    fn service(container: &str, percent: u8, connected: Option<bool>) -> PnpNode {
        PnpNode { id: "BTHHFENUM\\PRIVATE_AUDIO_PATH".into(), address: None,
            ancestor_address: None,
            container: Some(container.into()), connected, class_of_device: 0,
            name: Some("Private headphone name Hands-Free AG Audio".into()),
            battery: Some(percent), has_battery_property: true }
    }

    fn trackpad_battery(address: &str, percent: u8) -> PnpNode {
        let mut node = service("driver-container", percent, None);
        node.id = "HID\\VID_8910&PID_0265\\PRIVATE_FILTER_NODE".into();
        node.name = Some("Apple Multi-touch Trackpad HID Filter".into());
        node.ancestor_address = ancestor_bluetooth_address_with(1, |instance| match instance {
            1 => Some(node.id.clone()),
            2 => Some(format!("BTHENUM\\{{00001124-0000-1000-8000-00805F9B34FB}}_VID&0001004C_PID&0265\\7&x&0&{address}_C00000000")),
            _ => None,
        }, |instance| (instance == 1).then_some(2));
        node
    }

    #[test]
    fn trackpad_driver_battery_uses_its_bluetooth_ancestor_despite_different_container_and_vid() {
        let address = "AABB12340001";
        let mut trackpad = root(address, "bluetooth-container");
        trackpad.name = Some("Magic Trackpad 2".into());
        trackpad.class_of_device = 0x580;
        let scan = group_pnp_nodes(vec![trackpad_battery(address, 72), trackpad]);
        assert_eq!(scan.unresolved_battery_nodes, 0);
        assert_eq!(scan.groups[address].ancestor_linked_nodes, 1);
        let result = poll_from_scans(Ok(vec![]), Ok(scan), |actual, _| {
            assert_eq!(actual, address); Some(true)
        }).unwrap();
        assert_eq!(result.snapshots.len(), 1);
        let snapshot = &result.snapshots[0];
        assert_eq!(snapshot.target.name, "Magic Trackpad 2");
        assert_eq!(snapshot.target.family, DeviceFamily::Mouse);
        assert_eq!(snapshot.target.battery_source, BatterySource::Windows);
        assert_eq!(snapshot.battery.as_ref().unwrap().percent, Some(72));
        assert_eq!(snapshot.battery.as_ref().unwrap().charging, None);
        assert!(!snapshot.dpi.writable && !snapshot.polling_rate.writable);
        assert_eq!(bluetooth_address(&snapshot.target).as_deref(), Some(address));
    }

    #[test]
    fn trackpad_ancestry_keeps_identically_named_devices_separate_and_rejects_unrelated_battery() {
        let first = "AABB12340001";
        let second = "AABB12340002";
        let mut nodes = vec![trackpad_battery(second, 31), trackpad_battery(first, 83),
            root(first, "driver-container"), root(second, "driver-container"),
            service("driver-container", 99, None)];
        for node in &mut nodes { node.name = Some("Magic Trackpad 2".into()); }
        let scan = group_pnp_nodes(nodes);
        assert_eq!(scan.unresolved_battery_nodes, 1);
        let result = poll_from_scans(Ok(vec![]), Ok(scan), |_, _| Some(true)).unwrap();
        let readings: HashMap<_, _> = result.snapshots.iter().map(|snapshot| (
            bluetooth_address(&snapshot.target).unwrap(), snapshot.battery.as_ref().unwrap().percent.unwrap()
        )).collect();
        assert_eq!(readings, HashMap::from([(first.to_string(), 83), (second.to_string(), 31)]));
        assert_ne!(result.snapshots[0].target.key, result.snapshots[1].target.key);
    }

    #[test]
    fn trackpad_driver_battery_still_requires_connection_and_a_published_valid_value() {
        let address = "AABB12340001";
        for state in [None, Some(false)] {
            let scan = group_pnp_nodes(vec![root(address, "one"), trackpad_battery(address, 72)]);
            let result = poll_from_scans(Ok(vec![]), Ok(scan), |_, _| state).unwrap();
            assert!(result.snapshots.is_empty());
        }
        let mut disconnected = trackpad_battery(address, 72);
        disconnected.connected = Some(false);
        let mut unpublished = trackpad_battery(address, 0);
        unpublished.battery = None;
        unpublished.has_battery_property = false;
        for node in [disconnected, unpublished] {
            let scan = group_pnp_nodes(vec![root(address, "one"), node]);
            let result = poll_from_scans(Ok(vec![]), Ok(scan), |_, _| Some(false)).unwrap();
            assert!(result.snapshots.is_empty());
        }
        let scan = group_pnp_nodes(vec![root(address, "one"), trackpad_battery(address, 0)]);
        let result = poll_from_scans(Ok(vec![]), Ok(scan), |_, _| Some(true)).unwrap();
        assert_eq!(result.snapshots[0].battery.as_ref().unwrap().percent, Some(0));
    }

    #[test]
    fn battery_life_fallback_is_used_only_when_primary_property_is_absent() {
        for primary in [None, Some((DEVPROP_TYPE_BYTE, vec![72])),
            Some((DEVPROP_TYPE_BYTE, vec![101])), Some((DEVPROP_TYPE_STRING, vec![72]))] {
            let mut reads = 0;
            let value = battery_property_with(|key| {
                reads += 1;
                if key.fmtid.Data1 == BATTERY.fmtid.Data1 {
                    assert_eq!(key.pid, 2); primary.clone()
                } else {
                    assert_eq!(key.fmtid.Data1, 0x49cd_1f76);
                    assert_eq!(key.pid, 10);
                    Some((DEVPROP_TYPE_BYTE, vec![83]))
                }
            });
            assert_eq!(reads, if primary.is_none() { 2 } else { 1 });
            let expected = primary.as_ref().map_or(Some(83), |(kind, bytes)| decode_battery(*kind, bytes));
            assert_eq!(value.and_then(|(kind, bytes)| decode_battery(kind, &bytes)), expected);
        }
        assert!(battery_property_with(|_| None).is_none());
        for value in [vec![], vec![0], vec![100], vec![101], vec![50, 0]] {
            let result = battery_property_with(|key| (key.pid == 10).then(|| (DEVPROP_TYPE_BYTE, value.clone())));
            assert_eq!(result.and_then(|(kind, bytes)| decode_battery(kind, &bytes)),
                match value.as_slice() { [0] => Some(0), [100] => Some(100), _ => None });
        }
    }

    #[test]
    fn bluetooth_ancestry_never_parses_a_hid_identifier_as_a_mac_or_crosses_other_transports() {
        let address = "AABB12340001";
        let child = "HID\\VID_8910&PID_0265\\FAKE_AABB12340099";
        assert_eq!(ancestor_bluetooth_address_with(1, |instance| match instance {
            1 => Some(child.into()), 2 => Some(format!("BTHENUM\\DEV_{address}")), _ => None,
        }, |instance| (instance == 1).then_some(2)).as_deref(), Some(address));
        for boundary in ["USB\\VID_05AC&PID_0265\\wire", "PCI\\radio\\adapter", "ROOT\\system\\0",
            "BTHENUM\\{00001124-0000-1000-8000-00805F9B34FB}\\NO_ADDRESS"] {
            assert!(ancestor_bluetooth_address_with(1, |instance| match instance {
                1 => Some(child.into()), 2 => Some(boundary.into()),
                3 => Some(format!("BTHENUM\\DEV_{address}")), _ => None,
            }, |instance| Some(instance + 1)).is_none());
        }
    }

    #[test]
    fn bluetooth_ancestry_stops_on_missing_nodes_cycles_and_excessive_depth() {
        let child = "HID\\VID_8910&PID_0265\\filter";
        assert!(ancestor_bluetooth_address_with(1, |_| None, |_| panic!("missing node")).is_none());
        assert!(ancestor_bluetooth_address_with(1, |_| Some(child.into()), |_| None).is_none());
        let mut reads = 0;
        assert!(ancestor_bluetooth_address_with(1, |_| {
            reads += 1; Some(child.into())
        }, |instance| Some(if instance == 1 { 2 } else { 1 })).is_none());
        assert_eq!(reads, 2);
        reads = 0;
        assert!(ancestor_bluetooth_address_with(1, |_| {
            reads += 1; Some(child.into())
        }, |instance| Some(instance + 1)).is_none());
        assert_eq!(reads, 16);
    }

    #[test]
    fn addressless_audio_battery_is_joined_by_container_through_the_poll_pipeline() {
        let address = "AABB12340001";
        let scan = group_pnp_nodes(vec![service("headset-one", 72, None), root(address, "headset-one")]);
        let result = poll_from_scans(Ok(Vec::new()), Ok(scan), |actual, _| {
            assert_eq!(actual, address); Some(true)
        }).unwrap();
        assert_eq!(result.snapshots.len(), 1);
        let s = &result.snapshots[0];
        assert_eq!(s.battery.as_ref().unwrap().percent, Some(72));
        assert_eq!(s.target.family, DeviceFamily::Headset);
        assert_eq!(bluetooth_address(&s.target).as_deref(), Some(address));
    }

    #[test]
    fn container_join_is_order_independent_and_does_not_use_headphone_names() {
        let nodes = vec![service("two", 41, None), root("AABB12340001", "one"),
            root("AABB12340002", "two"), service("one", 82, None)];
        let scan = group_pnp_nodes(nodes);
        assert_eq!(scan.groups["AABB12340001"].selected_batteries(), &BTreeSet::from([82]));
        assert_eq!(scan.groups["AABB12340002"].selected_batteries(), &BTreeSet::from([41]));
        assert_eq!(scan.unresolved_battery_nodes, 0);
    }

    #[test]
    fn missing_or_ambiguous_container_never_assigns_a_battery_to_another_device() {
        let mut missing = service("missing", 91, None); missing.container = None;
        let scan = group_pnp_nodes(vec![root("AABB12340001", "shared"),
            root("AABB12340002", "shared"), service("shared", 60, None),
            service("unrelated", 80, None), missing]);
        assert_eq!(scan.unresolved_battery_nodes, 3);
        assert!(scan.groups.values().all(|g| g.selected_batteries().is_empty()));
    }

    #[test]
    fn explicitly_disconnected_service_cannot_hide_the_connected_battery() {
        let scan = group_pnp_nodes(vec![root("AABB12340001", "one"),
            service("one", 20, Some(false)), service("one", 80, Some(true))]);
        assert_eq!(scan.groups["AABB12340001"].disconnected_battery_nodes, 1);
        let result = poll_from_scans(Ok(Vec::new()), Ok(scan), |_, _| Some(true)).unwrap();
        assert_eq!(result.snapshots[0].battery.as_ref().unwrap().percent, Some(80));
    }

    #[test]
    fn live_service_takes_priority_but_conflicting_live_services_stay_unknown() {
        let scan = group_pnp_nodes(vec![root("AABB12340001", "one"),
            service("one", 30, None), service("one", 80, Some(true))]);
        assert_eq!(scan.groups["AABB12340001"].selected_batteries(), &BTreeSet::from([80]));
        let scan = group_pnp_nodes(vec![root("AABB12340001", "one"),
            service("one", 30, Some(true)), service("one", 80, Some(true))]);
        assert!(render_diagnostics(&scan, true, &BTreeSet::new(), &HashMap::new(), &[])
            .contains("result=conflicting_battery"));
        let result = poll_from_scans(Ok(Vec::new()), Ok(scan), |_, _| Some(true)).unwrap();
        assert_eq!(result.snapshots.len(), 1);
        assert!(result.snapshots[0].battery.is_none());
        assert!(result.snapshots[0].battery_unavailable);
    }

    #[test]
    fn disconnected_headset_and_unconfirmed_cached_battery_remain_hidden() {
        for status in [Some(false), None] {
            let scan = group_pnp_nodes(vec![root("AABB12340001", "one"), service("one", 80, None)]);
            let result = poll_from_scans(Ok(Vec::new()), Ok(scan), |_, _| status).unwrap();
            assert!(result.snapshots.is_empty());
        }
        for status in [Some(false), None] {
            let scan = group_pnp_nodes(vec![root("AABB12340001", "one"), service("one", 80, Some(false))]);
            let result = poll_from_scans(Ok(Vec::new()), Ok(scan), |_, _| status).unwrap();
            assert!(result.snapshots.is_empty());
        }
    }

    #[test]
    fn inactive_handsfree_battery_requires_independent_device_connection() {
        let address = "AABB12340001";
        for classic_connected in [false, true] {
            let scan = group_pnp_nodes(vec![root(address, "one"), service("one", 76, Some(false))]);
            assert!(scan.groups[address].selected_batteries().is_empty());
            let classic = if classic_connected { vec![Candidate { address: address.into(),
                name: "Headphones".into(), class_of_device: 0x400, audio_hint: true }] } else { vec![] };
            let mut checks = 0;
            let result = poll_from_scans(Ok(classic), Ok(scan), |actual, _| {
                assert_eq!(actual, address); checks += 1; Some(true)
            }).unwrap();
            assert_eq!(checks, usize::from(!classic_connected));
            assert_eq!(result.snapshots[0].battery.as_ref().unwrap().percent, Some(76));
            assert!(!result.snapshots[0].battery_unavailable);
        }
    }

    #[test]
    fn connected_headset_without_battery_keeps_audio_identity_and_clears_old_level() {
        let address = "AABB12340001";
        let scan = group_pnp_nodes(vec![root(address, "one")]);
        let result = poll_from_scans(Ok(vec![]), Ok(scan), |_, _| Some(true)).unwrap();
        let snapshot = &result.snapshots[0];
        assert_eq!(snapshot.target.family, DeviceFamily::Headset);
        assert_eq!(bluetooth_address(&snapshot.target).as_deref(), Some(address));
        assert!(snapshot.connected && snapshot.battery_unavailable);
        assert!(snapshot.battery.is_none() && snapshot.battery_at.is_none());
        assert!(!snapshot.dpi.writable && !snapshot.polling_rate.writable);
        let scan = group_pnp_nodes(vec![root(address, "one")]);
        let report = render_diagnostics(&scan, true, &BTreeSet::new(), &HashMap::new(), &result.snapshots);
        assert!(report.contains("result=connected_without_battery; source=none"));
    }

    #[test]
    fn inactive_service_conflict_never_fabricates_a_headset_battery() {
        let scan = group_pnp_nodes(vec![root("AABB12340001", "one"),
            service("one", 20, Some(false)), service("one", 80, Some(false))]);
        let result = poll_from_scans(Ok(vec![]), Ok(scan), |_, _| Some(true)).unwrap();
        assert_eq!(result.snapshots.len(), 1);
        assert!(result.snapshots[0].battery.is_none());
    }

    #[test]
    fn classic_connected_device_keeps_zero_and_fallback_works_when_classic_api_fails() {
        let address = "AABB12340001";
        let scan = group_pnp_nodes(vec![root(address, "one"), service("one", 0, None)]);
        let classic = Candidate { address: address.into(), name: "WH-1000XM6".into(), class_of_device: 0x400, audio_hint: true };
        let result = poll_from_scans(Ok(vec![classic]), Ok(scan), |_, _| panic!("already connected")).unwrap();
        assert_eq!(result.snapshots[0].battery.as_ref().unwrap().percent, Some(0));
        let scan = group_pnp_nodes(vec![root(address, "one"), service("one", 80, Some(true))]);
        let result = poll_from_scans(Err("unavailable".into()), Ok(scan), |_, _| None).unwrap();
        assert_eq!(result.snapshots.len(), 1);
    }

    #[test]
    fn bluetooth_diagnostics_are_bounded_and_omit_names_addresses_containers_and_paths() {
        let scan = group_pnp_nodes((1..=100).flat_map(|n| {
            let address = format!("AABB1234{n:04X}");
            [root(&address, &format!("private-container-{n}")), service(&format!("private-container-{n}"), 80, None)]
        }).collect());
        let report = render_diagnostics(&scan, true, &BTreeSet::new(), &HashMap::new(), &[]);
        assert!(report.len() <= 4096);
        assert!(report.contains("result=connection_unconfirmed") && report.contains("omitted_groups="));
        for secret in ["AABB1234", "private-container", "Private headphone", "PRIVATE_AUDIO_PATH"] {
            assert!(!report.contains(secret));
        }
        let result = poll_from_scans(Ok(Vec::new()), Err("PRIVATE_ERROR_TEXT".into()), |_, _| None);
        assert!(result.is_err());
        let report = failed_scan_diagnostics(true);
        assert!(report.contains("pnp_enumeration=failed"));
        assert!(!report.contains("PRIVATE_ERROR_TEXT"));
    }

    #[test]
    fn only_complete_nonzero_guid_containers_can_link_battery_nodes() {
        let mut bytes = [0u8; 16];
        assert_eq!(decode_container(DEVPROP_TYPE_GUID, &bytes), None);
        bytes[15] = 1;
        assert!(decode_container(DEVPROP_TYPE_GUID, &bytes).is_some());
        assert_eq!(decode_container(DEVPROP_TYPE_BYTE, &bytes), None);
        assert_eq!(decode_container(DEVPROP_TYPE_GUID, &bytes[1..]), None);
        let mut long = bytes.to_vec(); long.push(0);
        assert_eq!(decode_container(DEVPROP_TYPE_GUID, &long), None);
    }

    #[test]
    fn bluetooth_addresses_accept_separators_and_instance_suffixes() {
        assert_eq!(
            normalize_address("AABB-0102-0304"),
            Some("AABB01020304".into())
        );
        assert_eq!(
            address_from_id("Bluetooth#7-AABB01020304"),
            Some("AABB01020304".into())
        );
        assert_eq!(
            address_from_id("BTHENUM\\DEV_AABB01020304&0000"),
            Some("AABB01020304".into())
        );
        assert_eq!(normalize_address("AABB0102030"), None);
    }

    #[test]
    fn targets_are_stable_connected_bluetooth_devices_without_write_capabilities() {
        let candidate = Candidate {
            address: ["AA", "BB", "01", "02", "03", "04"].concat(),
            name: "Example Headphones".into(),
            class_of_device: 0,
            audio_hint: false,
        };
        let first = target(&candidate);
        let second = target(&candidate);
        assert_eq!(first.key, second.key);
        assert_eq!(first.backend, BackendId::Bluetooth);
        assert_eq!(first.family, DeviceFamily::Headset);
        assert_eq!(
            first.channel_key(),
            format!("bluetooth:{}", candidate.address)
        );
        assert!(first.verified_identity);
    }

    #[test]
    fn cached_bluetooth_battery_decoder_accepts_only_bounded_windows_types() {
        assert_eq!(decode_battery(DEVPROP_TYPE_BYTE, &[0]), Some(0));
        assert_eq!(decode_battery(DEVPROP_TYPE_BYTE, &[100]), Some(100));
        assert_eq!(
            decode_battery(DEVPROP_TYPE_UINT32, &75u32.to_ne_bytes()),
            Some(75)
        );

        assert_eq!(decode_battery(DEVPROP_TYPE_BYTE, &[101]), None);
        assert_eq!(decode_battery(DEVPROP_TYPE_BYTE, &[50, 0]), None);
        assert_eq!(
            decode_battery(DEVPROP_TYPE_UINT32, &101u32.to_ne_bytes()),
            None
        );
        assert_eq!(decode_battery(DEVPROP_TYPE_UINT32, &[50, 0]), None);
        assert_eq!(decode_battery(DEVPROP_TYPE_STRING, &[50]), None);
    }

    #[test]
    fn unchanged_cached_reading_keeps_its_original_measurement_time() {
        let address = ["AA", "BB", "01", "02", "03", "04"].concat();
        let connected = BTreeSet::from([address.clone()]);
        let mut batteries = HashMap::from([(address.clone(), 50)]);
        let mut tracked = HashMap::new();
        let start = Instant::now();
        assert_eq!(
            update_battery_times(&mut tracked, &connected, &batteries, start).get(&address),
            Some(&start)
        );
        let later = start + std::time::Duration::from_secs(30);
        assert_eq!(
            update_battery_times(&mut tracked, &connected, &batteries, later).get(&address),
            Some(&start)
        );

        batteries.insert(address.clone(), 49);
        let changed = later + std::time::Duration::from_secs(30);
        assert_eq!(
            update_battery_times(&mut tracked, &connected, &batteries, changed).get(&address),
            Some(&changed)
        );

        batteries.clear();
        assert!(update_battery_times(&mut tracked, &connected, &batteries, changed).is_empty());
        assert!(tracked.contains_key(&address));
        update_battery_times(&mut tracked, &BTreeSet::new(), &batteries, changed);
        assert!(!tracked.contains_key(&address));
    }

    #[test]
    fn conflicting_cached_levels_for_one_address_remain_unknown() {
        let address = ["AA", "BB", "01", "02", "03", "04"].concat();
        let consistent = unambiguous_batteries(HashMap::from([(
            address.clone(),
            BTreeSet::from([40]),
        )]));
        assert_eq!(consistent.get(&address), Some(&40));

        let conflicting = unambiguous_batteries(HashMap::from([(
            address.clone(),
            BTreeSet::from([40, 41]),
        )]));
        assert!(!conflicting.contains_key(&address));
    }

    #[test]
    fn windows_container_guid_uses_native_field_endianness() {
        let bytes = [
            0x06, 0xd2, 0x7e, 0x8c, 0x8a, 0x3f, 0x27, 0x48, 0xb3, 0xab, 0xae,
            0x9e, 0x1f, 0xae, 0xfc, 0x6c,
        ];
        assert_eq!(
            guid_text(&bytes).as_deref(),
            Some("8C7ED206-3F8A-4827-B3AB-AE9E1FAEFC6C")
        );
        assert_eq!(guid_text(&bytes[..15]), None);
    }

    #[test]
    fn standard_hid_duplicate_requires_matching_name_and_bluetooth_address() {
        let address = ["AA", "BB", "01", "02", "03", "04"].concat();
        let bluetooth_target = target(&Candidate {
            address: address.clone(),
            name: "Example Headphones".into(),
            class_of_device: 0,
            audio_hint: false,
        });
        let standard_interface = HidInterface {
            path: format!("\\\\?\\HID#BTHENUM#7&{address}&0&0000#{{hid}}"),
            serial: String::new(),
            product: "Example Headphones".into(),
            vendor_id: 0x1234,
            product_id: 0x5678,
            usage_page: 1,
            usage: 2,
            input_len: 8,
            output_len: 0,
            feature_len: 8,
        };
        let standard_target = Target::new(BackendId::StandardHid, &standard_interface, 0);
        assert!(same_physical_device(&bluetooth_target, &standard_target));

        let mut different_name = standard_target.clone();
        different_name.name = "Other Headphones".into();
        assert!(!same_physical_device(&bluetooth_target, &different_name));

        let unrelated_interface = HidInterface {
            path: "\\\\?\\HID#VID_1234&PID_5678#7&FFFFFFFFFFFF&0&0000#{hid}".into(),
            ..standard_interface
        };
        let unrelated = Target::new(BackendId::StandardHid, &unrelated_interface, 0);
        assert!(!same_physical_device(&bluetooth_target, &unrelated));
    }

    #[test]
    fn bluetooth_class_selects_device_type_before_name_fallback() {
        assert_eq!(
            family_of("MX Master 3S", 0x0000_0580),
            crate::device::DeviceFamily::Mouse
        );
        assert_eq!(
            family_of("Generic keys", 0x0000_0540),
            crate::device::DeviceFamily::Keyboard
        );
        assert_eq!(
            family_of("Pro Controller", 0x0000_0508),
            crate::device::DeviceFamily::Gamepad
        );
        assert_eq!(
            family_of("Generic audio", 0x0000_0400),
            crate::device::DeviceFamily::Headset
        );
        assert_eq!(
            family_of("Example Headphones", 0),
            crate::device::DeviceFamily::Headset
        );
    }

    #[test]
    fn ble_and_hfp_instance_ids_extract_mac_and_reject_sig_base_uuid() {
        assert_eq!(
            address_from_id("BTHLEDEVICE\\{0000180F-0000-1000-8000-00805F9B34FB}_DEV_VID&02046D_PID&B034_REV&0009_E1F2A3B4C5D6\\8&1234"),
            Some("E1F2A3B4C5D6".into())
        );
        assert_eq!(
            address_from_id("BTHENUM\\{0000111E-0000-1000-8000-00805F9B34FB}_LOCALMFG&0002\\7&1A2B3C&0&A1B2C3D4E5F6_C00000000"),
            Some("A1B2C3D4E5F6".into())
        );
        assert_eq!(
            address_from_id("BTHLEDEVICE\\{0000180F-0000-1000-8000-00805F9B34FB}\\8&1234"),
            None
        );
        assert_eq!(normalize_address("000000000000"), None);
        assert_eq!(normalize_address("00805F9B34FB"), None);
    }

    #[test]
    fn ble_live_connection_gate_filters_disconnected_cached_nodes() {
        assert!(is_live_ble_connected(Some(true), None, Some(false)));
        assert!(!is_live_ble_connected(Some(false), None, Some(true)));
        assert!(is_live_ble_connected(Some(false), Some(true), None));
        assert!(is_live_ble_connected(None, None, Some(true)));
        assert!(!is_live_ble_connected(None, None, Some(false)));
        assert!(!is_live_ble_connected(None, None, None));
    }

    #[test]
    fn bluetooth_name_cleanup_and_audio_hints_work_for_ble_devices() {
        assert_eq!(clean_device_name("AirPods Pro Hands-Free AG Audio"), "AirPods Pro");
        assert_eq!(clean_device_name("WH-1000XM5 免提音频"), "WH-1000XM5");
        assert_eq!(
            family_of_with_audio("OPPO Enco Free3", 0, false),
            crate::device::DeviceFamily::Headset
        );
        assert_eq!(
            family_of_with_audio("Keychron K3 Pro", 0, false),
            crate::device::DeviceFamily::Keyboard
        );
        assert_eq!(
            family_of_with_audio("Unknown Device", 0, true),
            crate::device::DeviceFamily::Headset
        );
    }
}
