//! NDIY-狂牙 N1 on the QMK/GearHub 2.4 GHz receiver.
//!
//! The vendor's public driver identifies the two N1 firmware revisions by
//! downstream device IDs and reads battery status from the receiver's
//! unnumbered Feature report. Only the status, temporary mouse-route select,
//! and model identification reports are used here; no settings are changed.
use super::descriptor::FeatureReportProof;
use super::feature::FeatureChannel;
use super::*;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

pub struct NdiyN1;

const VENDOR: u16 = 0x3151;
const RECEIVER: u16 = 0x5045;
const PRODUCT: &str = "2.4G Wireless Mouse";
const REPORT_BYTES: u16 = 65;
const IO_TIMEOUT_MS: u32 = 250;
const SUCCESS_INTERVAL: Duration = Duration::from_secs(60);
const OTHER_MOUSE_BACKOFF: Duration = Duration::from_secs(300);
const N1_VARIANTS: [u32; 2] = [3565, 3644];
const UNAVAILABLE: &str = "NDIY N1 接收器暂未返回有效电量，请唤醒鼠标并重试";

fn management(interface: &HidInterface) -> bool {
    if interface.vendor_id != VENDOR
        || interface.product_id != RECEIVER
        || interface.product != PRODUCT
        || interface.usage_page != 0xffff
        || interface.usage != 2
        || interface.input_len != 0
        || interface.output_len != 0
        || interface.feature_len != REPORT_BYTES
    {
        return false;
    }
    let path = interface.path.to_ascii_lowercase();
    let parts: Vec<_> = path.split('#').collect();
    if parts.len() != 4 || parts[0] != r"\\?\hid" || parts[2].is_empty() || parts[3].is_empty() {
        return false;
    }
    let fields: Vec<_> = parts[1].split('&').collect();
    ["vid_3151", "pid_5045", "mi_02"]
        .iter()
        .all(|required| fields.iter().filter(|field| **field == *required).count() == 1)
        && fields
            .iter()
            .filter(|field| field.starts_with("mi_"))
            .count()
            == 1
}

fn candidates(interfaces: &[HidInterface]) -> Vec<&HidInterface> {
    interfaces
        .iter()
        .filter(|interface| {
            management(interface)
                && interfaces
                    .iter()
                    .filter(|other| {
                        management(other)
                            && channel::collection_group(interface)
                                == channel::collection_group(other)
                    })
                    .count()
                    == 1
        })
        .collect()
}

fn report_proof(api: &HidApi, interface: &HidInterface) -> FeatureReportProof {
    if !management(interface) {
        return FeatureReportProof::Unknown;
    }
    let Some(descriptor) = descriptor::Descriptor::open(api, interface) else {
        return FeatureReportProof::Unknown;
    };
    descriptor.single_feature_report(interface, REPORT_BYTES, &[0])
}

type CacheKey = (String, String);

fn cache_key(interface: &HidInterface) -> CacheKey {
    (
        interface.path.to_ascii_lowercase(),
        interface.serial.clone(),
    )
}

#[derive(Debug, PartialEq, Eq)]
enum ReadError {
    Unavailable,
    OtherMouse,
}

#[derive(Default)]
struct Schedule {
    next: Option<Instant>,
    sample: Option<Snapshot>,
}

impl Schedule {
    fn poll(
        &mut self,
        started: Instant,
        query: impl FnOnce() -> Result<Snapshot, ReadError>,
    ) -> Result<Snapshot, String> {
        // The GUI schedules from the start of a round, not the end of HID I/O.
        // Reuse the original timestamp between rounds, never a new measurement.
        if self.next.is_some_and(|next| started < next) {
            return self.sample.clone().ok_or_else(|| UNAVAILABLE.into());
        }
        let result = query();
        self.next = match &result {
            Ok(_) => Some(started + SUCCESS_INTERVAL),
            Err(ReadError::OtherMouse) => Some(started + OTHER_MOUSE_BACKOFF),
            // Sleeping, busy and silent receivers must accept the next refresh.
            Err(ReadError::Unavailable) => None,
        };
        self.sample = result.as_ref().ok().cloned();
        result.map_err(|_| UNAVAILABLE.into())
    }
}

type Schedules = BTreeMap<CacheKey, Arc<Mutex<Schedule>>>;

fn schedules() -> &'static Mutex<Schedules> {
    static SCHEDULES: OnceLock<Mutex<Schedules>> = OnceLock::new();
    SCHEDULES.get_or_init(Default::default)
}

fn target(interface: &HidInterface) -> Target {
    let mut target = Target::new(BackendId::NdiyN1, interface, 0);
    target.family = DeviceFamily::Mouse;
    target
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ReceiverStatus {
    online: bool,
    can_read: bool,
    can_send: bool,
    battery: u8,
}

/// QMK's bridge removes the Feature report ID and decodes these offsets from
/// its 64-byte payload. X-Battery receives the 65-byte Windows buffer.
fn status(frame: &[u8]) -> Option<ReceiverStatus> {
    if frame.len() != usize::from(REPORT_BYTES) || frame[0] != 0 {
        return None;
    }
    let payload = &frame[1..];
    if !matches!(payload[6], 2 | 3)
        || payload[0] > 1
        || payload[2] > 100
        || payload[3] > 1
        || payload[4] > 1
        || payload[5] > 1
        || payload[8] != 0
    {
        return None;
    }
    Some(ReceiverStatus {
        online: payload[4] == 0,
        can_read: payload[0] == 1,
        can_send: payload[5] == 1,
        battery: payload[2],
    })
}

fn mouse_id(frame: &[u8]) -> Option<u32> {
    if frame.len() != usize::from(REPORT_BYTES) || frame[0] != 0 {
        return None;
    }
    let payload = &frame[1..];
    if payload[0] != 0x8f {
        return None;
    }
    let id = u32::from_le_bytes(payload[1..5].try_into().ok()?);
    (!matches!(id, 0 | u32::MAX)).then_some(id)
}

fn identify_request() -> [u8; 10] {
    // Windows buffer starts with Feature report ID 0. QMK's Bit7 checksum is
    // at payload byte 7: 0xFF - sum(payload[0..=6]) modulo 256.
    [0, 0x8f, 0, 0, 0, 0, 0, 0, 0x70, 0]
}

trait Channel {
    fn send(&mut self, packet: &[u8]) -> bool;
    fn receive(&mut self) -> Option<Vec<u8>>;
    fn pause(&mut self, millis: u64);
}

struct NativeChannel(FeatureChannel);

impl Channel for NativeChannel {
    fn send(&mut self, packet: &[u8]) -> bool {
        self.0.send(packet, IO_TIMEOUT_MS).is_ok()
    }

    fn receive(&mut self) -> Option<Vec<u8>> {
        self.0.receive(0, IO_TIMEOUT_MS).ok()
    }

    fn pause(&mut self, millis: u64) {
        std::thread::sleep(std::time::Duration::from_millis(millis));
    }
}

fn query_status(channel: &mut impl Channel) -> Option<Vec<u8>> {
    channel.pause(10);
    if !channel.send(&[0, 0xf7]) {
        return None;
    }
    channel.pause(10);
    channel.receive()
}

fn online_status(
    interface: &HidInterface,
    channel: &mut impl Channel,
    operation: &'static str,
) -> Result<ReceiverStatus, ReadError> {
    let started = Instant::now();
    let reply = query_status(channel);
    let state = reply.as_deref().and_then(status);
    let outcome = match state {
        Some(s) if !s.online => trace::Outcome::Offline,
        Some(_) => trace::Outcome::Ok,
        None if reply.is_some() => trace::Outcome::InvalidData,
        None => trace::Outcome::NoReply,
    };
    trace::record(
        interface,
        BackendId::NdiyN1,
        operation,
        0,
        0xf7,
        REPORT_BYTES.into(),
        reply.as_ref().map_or(0, Vec::len),
        started,
        outcome,
    );
    state.filter(|s| s.online).ok_or(ReadError::Unavailable)
}

fn wait_ready(
    interface: &HidInterface,
    channel: &mut impl Channel,
    ready: impl Fn(ReceiverStatus) -> bool,
) -> Result<(), ReadError> {
    for attempt in 0..5 {
        if attempt > 0 {
            channel.pause(100);
        }
        if ready(online_status(interface, channel, "query-status")?) {
            return Ok(());
        }
    }
    Err(ReadError::Unavailable)
}

fn read_with(interface: &HidInterface, channel: &mut impl Channel) -> Result<Snapshot, ReadError> {
    // F6 selects the mouse route; 8F asks only for its ID. Don't consume the
    // queued reply with FC until the receiver reports that it is readable.
    wait_ready(interface, channel, |s| s.can_send)?;
    channel.pause(10);
    if !channel.send(&[0, 0xf6, 5]) {
        return Err(ReadError::Unavailable);
    }
    channel.pause(20);
    let started = Instant::now();
    if !channel.send(&identify_request()) {
        return Err(ReadError::Unavailable);
    }
    channel.pause(110);
    wait_ready(interface, channel, |s| s.can_read)?;
    channel.pause(10);
    if !channel.send(&[0, 0xfc]) {
        return Err(ReadError::Unavailable);
    }
    channel.pause(10);
    let identity = channel.receive();
    let id = identity.as_deref().and_then(mouse_id);
    let outcome = match id {
        Some(id) if N1_VARIANTS.contains(&id) => trace::Outcome::Ok,
        _ if identity.is_some() => trace::Outcome::InvalidData,
        _ => trace::Outcome::NoReply,
    };
    trace::record(
        interface,
        BackendId::NdiyN1,
        "identify-mouse",
        0,
        0x8f,
        REPORT_BYTES.into(),
        identity.as_ref().map_or(0, Vec::len),
        started,
        outcome,
    );
    if !N1_VARIANTS.contains(&id.ok_or(ReadError::Unavailable)?) {
        return Err(ReadError::OtherMouse);
    }

    let current = online_status(interface, channel, "query-battery")?;
    let mut target = target(interface);
    target.name = BackendId::NdiyN1.name().into();
    target.verified_identity = true;
    Ok(Snapshot {
        target,
        battery: Some(Battery {
            percent: Some(current.battery),
            estimated_percent: None,
            charging: None,
            voltage_mv: None,
            approximate: false,
            level: None,
        }),
        battery_at: Some(Instant::now()),
        battery_unavailable: false,
        connected: true,
        dpi: Dpi::default(),
        polling_rate: Default::default(),
        sensor_mode: Default::default(),
    })
}

impl DeviceBackend for NdiyN1 {
    fn discover(&self, api: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let eligible: Vec<_> = candidates(interfaces)
            .into_iter()
            .filter(|interface| report_proof(api, interface) == FeatureReportProof::Match(0))
            .collect();
        // Unplugging the only receiver must forget its sample and any backoff,
        // even though there is no worker left to call read().
        schedules()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|key, _| eligible.iter().any(|i| cache_key(i) == *key));
        Ok(eligible.into_iter().map(target).collect())
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let interface = t.hid()?;
        if t.backend != BackendId::NdiyN1
            || t.address != 0
            || !management(interface)
            || t.key != target(interface).key
        {
            return Err(UNAVAILABLE.into());
        }
        let lock = channel::lock(&channel::collection_group(interface));
        let _guard = lock.lock().unwrap_or_else(|error| error.into_inner());
        let schedule = schedules()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(cache_key(interface))
            .or_default()
            .clone();
        let mut schedule = schedule.lock().unwrap_or_else(|e| e.into_inner());
        schedule.poll(Instant::now(), || {
            let interfaces = enumeration::scan(api)
                .map_err(|_| ReadError::Unavailable)?
                .interfaces;
            let current = candidates(&interfaces)
                .into_iter()
                .find(|candidate| {
                    candidate.path.eq_ignore_ascii_case(&interface.path)
                        && candidate.serial == interface.serial
                        && report_proof(api, candidate) == FeatureReportProof::Match(0)
                })
                .ok_or(ReadError::Unavailable)?;
            let feature = FeatureChannel::open(current).map_err(|_| ReadError::Unavailable)?;
            read_with(current, &mut NativeChannel(feature))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface() -> HidInterface {
        HidInterface { path: r"\\?\hid#vid_3151&pid_5045&mi_02&col02#7&deadbeef&0&0001#{4d1e55b2-f16f-11cf-88cb-001111000030}".into(),
            vendor_id: VENDOR, product_id: RECEIVER, usage_page: 0xffff, usage: 2,
            input_len: 0, output_len: 0, feature_len: REPORT_BYTES,
            product: PRODUCT.into(), serial: "receiver-test".into() }
    }

    fn status_frame(online: bool, can_read: bool, can_send: bool, percent: u8) -> Vec<u8> {
        let mut frame = vec![0; usize::from(REPORT_BYTES)];
        frame[1] = u8::from(can_read);
        frame[3] = percent;
        frame[5] = u8::from(!online);
        frame[6] = u8::from(can_send);
        frame[7] = 2;
        frame
    }

    fn id_frame(id: u32) -> Vec<u8> {
        let mut frame = vec![0; usize::from(REPORT_BYTES)];
        frame[1] = 0x8f;
        frame[2..6].copy_from_slice(&id.to_le_bytes());
        frame
    }

    #[test]
    fn management_gate_requires_the_reported_receiver_collection() {
        let interface = interface();
        assert!(management(&interface));
        for (vid, pid, page, usage, input, output, feature, path, product) in [
            (
                0,
                RECEIVER,
                0xffff,
                2,
                0,
                0,
                REPORT_BYTES,
                interface.path.clone(),
                PRODUCT,
            ),
            (
                VENDOR,
                0,
                0xffff,
                2,
                0,
                0,
                REPORT_BYTES,
                interface.path.clone(),
                PRODUCT,
            ),
            (
                VENDOR,
                RECEIVER,
                1,
                2,
                0,
                0,
                REPORT_BYTES,
                interface.path.clone(),
                PRODUCT,
            ),
            (
                VENDOR,
                RECEIVER,
                0xffff,
                1,
                0,
                0,
                REPORT_BYTES,
                interface.path.clone(),
                PRODUCT,
            ),
            (
                VENDOR,
                RECEIVER,
                0xffff,
                2,
                1,
                0,
                REPORT_BYTES,
                interface.path.clone(),
                PRODUCT,
            ),
            (
                VENDOR,
                RECEIVER,
                0xffff,
                2,
                0,
                1,
                REPORT_BYTES,
                interface.path.clone(),
                PRODUCT,
            ),
            (
                VENDOR,
                RECEIVER,
                0xffff,
                2,
                0,
                0,
                64,
                interface.path.clone(),
                PRODUCT,
            ),
            (
                VENDOR,
                RECEIVER,
                0xffff,
                2,
                0,
                0,
                REPORT_BYTES,
                interface.path.replace("mi_02", "mi_01"),
                PRODUCT,
            ),
            (
                VENDOR,
                RECEIVER,
                0xffff,
                2,
                0,
                0,
                REPORT_BYTES,
                interface.path.clone(),
                "Other mouse",
            ),
        ] {
            let mut candidate = interface.clone();
            candidate.vendor_id = vid;
            candidate.product_id = pid;
            candidate.usage_page = page;
            candidate.usage = usage;
            candidate.input_len = input;
            candidate.output_len = output;
            candidate.feature_len = feature;
            candidate.path = path;
            candidate.product = product.into();
            assert!(!management(&candidate));
        }
    }

    #[test]
    fn receiver_status_requires_report_id_mouse_identity_and_valid_fields() {
        assert_eq!(
            status(&status_frame(true, true, true, 61)),
            Some(ReceiverStatus {
                online: true,
                can_read: true,
                can_send: true,
                battery: 61
            })
        );
        assert_eq!(
            status(&status_frame(true, true, true, 0)).unwrap().battery,
            0
        );
        assert!(!status(&status_frame(false, true, true, 61)).unwrap().online);

        let mut bad = status_frame(true, true, true, 61);
        bad[0] = 1;
        assert!(status(&bad).is_none());
        assert!(status(&[0; 64]).is_none());
        let bad = status_frame(true, true, true, 101);
        assert!(status(&bad).is_none());
        let mut bad = status_frame(true, true, true, 61);
        bad[7] = 1;
        assert!(status(&bad).is_none());
        let mut bad = status_frame(true, true, true, 61);
        bad[6] = 2;
        assert!(status(&bad).is_none());
        let mut bad = status_frame(true, true, true, 61);
        bad[4] = 2;
        assert!(status(&bad).is_none());
        let mut bootloader = status_frame(true, true, true, 61);
        bootloader[9] = 1;
        assert!(status(&bootloader).is_none());
    }

    #[test]
    fn identity_accepts_only_the_two_official_n1_variants() {
        for id in N1_VARIANTS {
            assert_eq!(mouse_id(&id_frame(id)), Some(id));
        }
        assert!(!N1_VARIANTS.contains(&mouse_id(&id_frame(9999)).unwrap()));
        let mut bad = id_frame(N1_VARIANTS[0]);
        bad[0] = 1;
        assert!(mouse_id(&bad).is_none());
        assert!(mouse_id(&id_frame(0xffff_ffff)).is_none());
    }

    #[test]
    fn identify_request_uses_the_qmk_bit7_checksum() {
        let request = identify_request();
        let sum = request[1..8]
            .iter()
            .fold(0u8, |sum, value| sum.wrapping_add(*value));
        assert_eq!(request[0], 0);
        assert_eq!(request[1], 0x8f);
        assert_eq!(request[8], 0xffu8.wrapping_sub(sum));
        assert_eq!(request[8], 0x70);
    }

    #[test]
    fn sleeping_mouse_and_timeouts_can_recover_on_the_next_refresh() {
        let i = interface();
        let now = Instant::now();
        let mut schedule = Schedule::default();
        let mut sleeping = MockChannel::new([status_frame(false, false, false, 0)]);
        assert!(schedule.poll(now, || read_with(&i, &mut sleeping)).is_err());
        assert_eq!(sleeping.sent, [vec![0, 0xf7]]);
        let mut silent = MockChannel::new([]);
        assert!(schedule
            .poll(now + Duration::from_secs(1), || read_with(&i, &mut silent))
            .is_err());
        assert_eq!(silent.sent, [vec![0, 0xf7]]);
        let woke = now + Duration::from_secs(10);
        let sample = schedule
            .poll(woke, || read_with(&i, &mut online(3565, 73)))
            .unwrap();
        assert_eq!(sample.battery.unwrap().percent, Some(73));
        let early = schedule
            .poll(woke + Duration::from_secs(59), || panic!("duplicate I/O"))
            .unwrap();
        assert_eq!(early.battery_at, sample.battery_at);
        let next = schedule
            .poll(woke + SUCCESS_INTERVAL, || {
                read_with(&i, &mut online(3565, 72))
            })
            .unwrap();
        assert_eq!(next.battery.unwrap().percent, Some(72));
    }

    fn online(id: u32, percent: u8) -> MockChannel {
        let mut channel = MockChannel::new([
            status_frame(true, false, true, 23),
            status_frame(true, true, true, 23),
            status_frame(true, false, true, percent),
        ]);
        channel.mouse_reply = Some(id_frame(id));
        channel
    }

    #[test]
    fn read_requires_online_n1_identity_before_publishing_battery() {
        let mut channel = online(3644, 63);
        let snapshot = read_with(&interface(), &mut channel).unwrap();
        assert_eq!(
            channel.sent,
            [
                vec![0, 0xf7],
                vec![0, 0xf6, 5],
                identify_request().to_vec(),
                vec![0, 0xf7],
                vec![0, 0xfc],
                vec![0, 0xf7]
            ]
        );
        assert_eq!(snapshot.target.name, BackendId::NdiyN1.name());
        assert_eq!(snapshot.target.family, DeviceFamily::Mouse);
        assert!(snapshot.target.verified_identity);
        let battery = snapshot.battery.unwrap();
        assert_eq!(battery.percent, Some(63));
        assert_eq!(battery.charging, None);
    }

    #[test]
    fn only_a_different_mouse_id_triggers_long_backoff() {
        let now = Instant::now();
        let i = interface();
        let mut schedule = Schedule::default();
        assert!(schedule
            .poll(now, || read_with(&i, &mut online(9999, 90)))
            .is_err());
        assert!(schedule
            .poll(now + Duration::from_secs(60), || panic!("foreign mouse"))
            .is_err());
        assert!(schedule
            .poll(now + OTHER_MOUSE_BACKOFF, || read_with(
                &i,
                &mut online(3565, 80)
            ))
            .is_ok());
    }

    struct MockChannel {
        replies: std::collections::VecDeque<Vec<u8>>,
        pending: Option<Vec<u8>>,
        mouse_reply: Option<Vec<u8>>,
        sent: Vec<Vec<u8>>,
    }

    impl MockChannel {
        fn new(replies: impl IntoIterator<Item = Vec<u8>>) -> Self {
            Self {
                replies: replies.into_iter().collect(),
                pending: None,
                mouse_reply: None,
                sent: Vec::new(),
            }
        }
    }

    impl Channel for MockChannel {
        fn send(&mut self, packet: &[u8]) -> bool {
            self.sent.push(packet.to_vec());
            if packet == [0, 0xf7] {
                self.pending = self.replies.pop_front();
            } else if packet == [0, 0xfc] {
                self.pending = self.mouse_reply.take();
            }
            true
        }
        fn receive(&mut self) -> Option<Vec<u8>> {
            self.pending.take()
        }
        fn pause(&mut self, _: u64) {}
    }

    #[test]
    fn only_release_a_ready_reply_from_an_online_mouse() {
        let mut channel = online(3565, 45);
        channel
            .replies
            .insert(1, status_frame(true, false, false, 0));
        let result = read_with(&interface(), &mut channel).unwrap();
        assert_eq!(result.battery.unwrap().percent, Some(45));
        assert_eq!(
            channel
                .sent
                .iter()
                .map(|packet| packet[1])
                .collect::<Vec<_>>(),
            [0xf7, 0xf6, 0x8f, 0xf7, 0xf7, 0xfc, 0xf7]
        );
        let mut lost = online(3565, 45);
        lost.replies[1] = status_frame(false, true, true, 0);
        assert!(read_with(&interface(), &mut lost).is_err());
        assert!(!lost.sent.iter().any(|p| p[1] == 0xfc));
        let mut lost = online(3565, 45);
        lost.replies[2] = status_frame(false, true, true, 0);
        assert!(read_with(&interface(), &mut lost).is_err());
    }
}
