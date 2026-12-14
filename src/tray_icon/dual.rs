//! 两个位置共用一个 HICON。其余外设仅在低电量时点亮提示点。

use crate::device::{DeviceReading, ReadingQuality};
use crate::settings::{Settings, TrayIconStyle, TraySlot};
use crate::ui::gfx::{with_alpha, Painter, R};
use crate::ui::theme::LIGHT;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Level {
    value: Option<u8>,
    low: bool,
    charging: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DualIcon {
    levels: [Level; 2],
    extra_low: bool,
}

fn low(cfg: &Settings, device: &DeviceReading) -> bool {
    device.is_low_below(cfg.low_battery_threshold_for(&device.key))
}

fn pinned<'a>(
    cfg: &Settings,
    devices: &'a [DeviceReading],
    slot: TraySlot,
) -> Option<&'a DeviceReading> {
    let key = cfg.tray_key(slot)?;
    devices.iter().find(|r| r.key == key)
}

impl DualIcon {
    pub(crate) fn from_readings(cfg: &Settings, devices: &[DeviceReading]) -> Self {
        let levels = TraySlot::BOTH.map(|slot| {
            pinned(cfg, devices, slot)
                .map(|device| Level {
                    value: device.display_percent().map(|pct| pct.value),
                    low: low(cfg, device),
                    charging: device.is_charging(),
                })
                .unwrap_or_default()
        });
        let extra_low = devices
            .iter()
            .any(|r| !cfg.is_device_shown_in_tray(&r.key) && low(cfg, r));
        Self { levels, extra_low }
    }

    pub(crate) fn render(&self, style: TrayIconStyle) -> Option<crate::win32::Handle> {
        super::render_with(super::system_theme(), super::icon_size(), |p| {
            self.paint(p, style, 0.0, 0.0)
        })
    }

    /// 在托盘和设置页使用同一套 32 × 32 逻辑坐标。
    pub(crate) fn paint(&self, p: &mut Painter, style: TrayIconStyle, x: f32, y: f32) {
        // GDI+ 默认把像素中心放在整数坐标上，对齐半个物理像素可避免小图标单侧裁切。
        let offset = 0.5 / p.device_scale();
        let (x, y) = (x - offset, y - offset);
        let light = p.t.bg == LIGHT.bg;
        let rings = style == TrayIconStyle::ConcentricRings;
        let ink = if light { 0xff181918 } else { 0xfffafafa };
        let teal = if light { 0xff007a70 } else { 0xff61e4d0 };
        let green = if light { 0xff087d30 } else { 0xff68ed83 };
        let red = if light { 0xffd32423 } else { 0xffff6860 };

        for (i, level) in self.levels.iter().enumerate() {
            let color = if level.charging {
                green
            } else if level.low {
                red
            } else if level.value.is_none() {
                with_alpha(ink, 0x72)
            } else if rings && i == 1 {
                teal
            } else {
                ink
            };
            if rings {
                let radius = if i == 0 { 13.8 } else { 8.0 };
                ring(p, x + 16.0, y + 16.0, radius, level.value, color);
            } else {
                let width = if self.extra_low { 18.0 } else { 28.0 };
                battery(p, x, y + i as f32 * 16.0, width, level.value, color);
            }
        }
        if self.extra_low {
            if rings {
                p.circle(x + 16.0, y + 16.0, 3.7, red);
            } else {
                p.circle(x + 27.5, y + 16.0, 4.0, red);
            }
        }
    }

    /// 显示最需要处理的外设、两个固定位置，再列出其余设备。
    /// NOTIFYICONDATAW::szTip 的 128 个 UTF-16 单元中须预留一个终止符。
    pub(crate) fn tooltip(&self, cfg: &Settings, devices: &[DeviceReading]) -> String {
        let mut others: Vec<_> = devices
            .iter()
            .filter(|r| !cfg.is_device_shown_in_tray(&r.key))
            .collect();
        others.sort_by_key(|r| {
            (
                !low(cfg, r),
                r.display_percent().map(|v| v.value).unwrap_or(101),
            )
        });
        let mut lines = Vec::new();
        let other_line = |r: &DeviceReading| {
            let name = short_name(cfg.device_name(r));
            if low(cfg, r) {
                crate::trf!("低电量 {} · {}", name, status(r))
            } else {
                format!("{name} · {}", status(r))
            }
        };
        let mut others = others.into_iter();
        if self.extra_low {
            if let Some(r) = others.next() {
                lines.push(other_line(r));
            }
        }
        for slot in TraySlot::BOTH {
            let label = slot.label(cfg.tray_icon_style);
            let value = match pinned(cfg, devices, slot) {
                Some(r) => format!("{} · {}", short_name(cfg.device_name(r)), status(r)),
                None if cfg.tray_key(slot).is_some() => {
                    format!(
                        "{} · {}",
                        short_name(cfg.tray_name(slot)),
                        crate::tr!("未连接")
                    )
                }
                None => crate::tr!("等待设备连接").to_string(),
            };
            lines.push(format!("{label}  {value}"));
        }
        lines.extend(others.map(other_line));
        let total = lines.len();
        while lines.len() > 1 {
            let omitted = total - lines.len();
            let suffix = if omitted > 0 {
                format!("\n+{omitted}")
            } else {
                String::new()
            };
            let mut tip = lines.join("\n");
            tip.push_str(&suffix);
            if tip.encode_utf16().count() <= 127 {
                return tip;
            }
            lines.pop();
        }
        lines.pop().unwrap_or_default()
    }
}

fn short_name(name: &str) -> String {
    let mut out = String::new();
    let mut units = 0;
    for ch in name.chars().filter(|c| !c.is_control()) {
        units += ch.len_utf16();
        if units > 18 {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn status(r: &DeviceReading) -> String {
    if !r.connected {
        return crate::tr!("未连接").to_owned();
    }
    if r.is_discovering() {
        return crate::tr!("确认中").to_owned();
    }
    let value = r
        .display_percent()
        .map(|pct| pct.label(true))
        .or_else(|| {
            r.coarse_level()
                .map(|level| crate::i18n::battery_level(level).to_string())
        })
        .unwrap_or_else(|| crate::tr!("未知").to_owned());
    if r.quality == ReadingQuality::Cached {
        crate::trf!("缓存 {}", value)
    } else if r.is_charging() {
        format!("⚡{value}")
    } else {
        value
    }
}

fn battery(p: &mut Painter, x: f32, y: f32, width: f32, value: Option<u8>, color: u32) {
    p.round_stroke(
        R::new(x + 1.0, y + 3.0, width - 2.0, 10.0),
        2.6,
        color,
        2.0 * p.device_scale(),
    );
    p.round(R::new(x + width + 1.0, y + 5.0, 2.8, 6.0), 1.2, color);
    if let Some(percent) = value.filter(|v| *v > 0) {
        let fill = ((width - 8.0) * f32::from(percent) / 100.0).max(1.8);
        p.round(R::new(x + 4.0, y + 6.0, fill, 4.0), 0.8, color);
    }
}

fn ring(p: &mut Painter, x: f32, y: f32, radius: f32, value: Option<u8>, color: u32) {
    let width = 3.8;
    let stroke = width * p.device_scale();
    let Some(percent) = value else {
        for i in 0..8 {
            p.arc(
                x,
                y,
                radius,
                3.0 * p.device_scale(),
                i as f32 * 45.0,
                27.0,
                color,
            );
        }
        return;
    };
    if percent == 100 {
        p.circle_stroke(x, y, radius, color, stroke);
        return;
    }
    p.circle_stroke(
        x,
        y,
        radius,
        with_alpha(color, if percent == 0 { 0x98 } else { 0x44 }),
        stroke,
    );
    if percent == 0 {
        return;
    }
    // 把圆头的长度算入进度，避免 95% 在小内环上看起来已经满电。
    let cap = (width / (2.0 * radius)).asin().to_degrees();
    let sweep = 3.6 * f32::from(percent);
    let start = -90.0 + cap.min(sweep * 0.5);
    let arc = (sweep - cap * 2.0).max(0.0);
    if arc > 0.0 {
        p.arc(x, y, radius, stroke, start, arc, color);
    }
    for angle in [start, start + arc] {
        let (sin, cos) = angle.to_radians().sin_cos();
        p.circle(x + radius * cos, y + radius * sin, width * 0.5, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme::DARK;

    fn sample() -> (Settings, Vec<DeviceReading>) {
        let devices = crate::mock::parse(
            "mouse|Mouse|76|0\nkeyboard|Keyboard|100|0\nheadset|Headset|12|0\ngamepad|Pad|58|0",
        );
        let mut cfg = Settings {
            tray_icon_style: TrayIconStyle::ConcentricRings,
            ..Default::default()
        };
        cfg.ensure_tray_device(&devices);
        (cfg, devices)
    }

    #[test]
    fn extra_low_only_uses_live_unpinned_devices_and_honors_overrides() {
        let (mut cfg, mut devices) = sample();
        let icon = DualIcon::from_readings(&cfg, &devices);
        assert!(icon.extra_low);
        assert_eq!(icon.levels.map(|v| v.value), [Some(76), Some(100)]);
        let tip = icon.tooltip(&cfg, &devices);
        assert!(tip.lines().next().unwrap().contains("Headset · 12%"));
        assert!(
            tip.contains("Mouse · 76%")
                && tip.contains("Keyboard · 100%")
                && tip.contains("Pad · 58%")
        );
        cfg.set_device_low_threshold(&devices[2].key, Some(10));
        assert!(!DualIcon::from_readings(&cfg, &devices).extra_low);
        cfg.set_device_low_threshold(&devices[2].key, Some(12));
        assert!(DualIcon::from_readings(&cfg, &devices).extra_low);
        for quality in [
            ReadingQuality::Stale,
            ReadingQuality::Cached,
            ReadingQuality::Discovering,
            ReadingQuality::Unavailable,
        ] {
            devices[2].quality = quality;
            assert!(!DualIcon::from_readings(&cfg, &devices).extra_low);
        }
        devices[2].quality = ReadingQuality::Live;
        devices[2].battery.as_mut().unwrap().charging = Some(true);
        devices[0].battery.as_mut().unwrap().percent = Some(0);
        let icon = DualIcon::from_readings(&cfg, &devices);
        assert!(icon.levels[0].low && !icon.extra_low);
        assert_eq!(icon.levels[0].value, Some(0));
        devices[0].connected = false;
        assert_eq!(
            DualIcon::from_readings(&cfg, &devices).levels[0],
            Level::default()
        );
        devices[0].connected = true;
        devices[0].battery.as_mut().unwrap().charging = Some(true);
        let icon = DualIcon::from_readings(&cfg, &devices);
        assert!(icon.levels[0].charging && !icon.levels[0].low);
    }

    #[test]
    fn tooltip_keeps_both_positions_and_the_lowest_device_with_long_unicode_names() {
        let (mut cfg, mut devices) = sample();
        devices.extend(crate::mock::parse(
            "gamepad|A|42|0\nheadset|B|6|0\nheadset|C|7|0",
        ));
        for (i, r) in devices.iter().enumerate() {
            cfg.set_device_name(&r.key, &format!("D{i}{}", "🎧台".repeat(22)))
                .unwrap();
        }
        for style in [
            TrayIconStyle::ConcentricRings,
            TrayIconStyle::StackedBatteries,
        ] {
            cfg.tray_icon_style = style;
            let tip = DualIcon::from_readings(&cfg, &devices).tooltip(&cfg, &devices);
            assert!(tip.encode_utf16().count() <= 127);
            assert!(tip.lines().next().unwrap().contains("D5"));
            assert!(tip.contains("D0") && tip.contains("D1") && tip.contains('+'));
            assert!(
                tip.contains(TraySlot::Primary.label(style))
                    && tip.contains(TraySlot::Secondary.label(style))
            );
        }
    }

    #[test]
    fn dual_icons_render_as_native_handles_across_dpi_and_themes() {
        let (cfg, devices) = sample();
        for theme in [&LIGHT, &DARK] {
            for style in [
                TrayIconStyle::ConcentricRings,
                TrayIconStyle::StackedBatteries,
            ] {
                for size in [16, 20, 24, 32, 40, 48] {
                    for readings in [&devices[..], &devices[..2], &devices[..1], &[]] {
                        let icon = DualIcon::from_readings(&cfg, readings);
                        let handle = crate::tray_icon::render_with(theme, size, |p| {
                            icon.paint(p, style, 0.0, 0.0)
                        })
                        .unwrap();
                        unsafe {
                            crate::win32::DestroyIcon(handle);
                        }
                    }
                }
            }
        }
    }
}
