//! 表驱动通用只读外设电量后端（`ReadonlyTable`）。
//!
//! 用于以声明式配置表承载公模与只读电量外设协议，新增同家族设备只需在 `TABLE` 追加表项并补充单测。
//! 部分只读协议帧与 VID/PID 映射参考自 GPL-3.0 项目 `s0ng1v/Octans`（Copyright s0ng1v, GPL-3.0-only），
//! 并按 X-Battery 规范以 Rust 独立实现严格帧头/校验和与只读门禁。
use super::*;
use crate::hid::HidDevice;
use std::{
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

pub struct ReadonlyTable;

const UNAVAILABLE: &str = "设备暂未响应，请唤醒或检查连接后重试";
const QUERY_TIMEOUT_MS: u32 = 450;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProtoKind {
    /// 海盗船 Bragi / Slipstream：`02 <route> 02 0F` → `01 [src] 02 00 <lo> <hi>`（0.1% 精度），
    /// Virtuoso 系列可选查 `0x10` 充电属性。
    CorsairBragi { route: u8, query_charging: bool },
    /// 海盗船 Void Elite：`C9 64` → `64 .. <lvl> B1 <state>`。
    CorsairVoidElite,
    /// 赛睿 Apex Pro TKL / Mini 无线键盘：先查链路 `00 BC`，在线后查 `00 D2`。
    SteelSeriesApexPro,
    /// Keychron 无线键盘：Feature `B3 06` → `B4 06 ... [20] = pct`。
    KeychronKeyboard,
    /// Keychron 1K Telink 无线鼠标：`51 06` → `06 .. [10] = pct, [11] = state`。
    KeychronTelink,
    /// Keychron 4K/8K / Darmoshark Nordic 无线鼠标：`41 00 81 01 ... cksum` → 电量 + 充电。
    NordicMouse { wireless: bool },
    /// 索尼 DualShock 4（USB/0BA0 报告 `0x01`；蓝牙只读 GetFeature 0x05/0x02 激活 78B `0x11`）。
    DualShock4 { dongle: bool },
    /// 任天堂 Switch Pro / Joy-Con（被动监听 `0x30` 输入报告）。
    SwitchPro,
    /// 北通鲲鹏系列 2.4G/有线手柄：`02 15`（明文/半字节混淆/双试）→ `02 15 <pct> 00 <0x5x>`。
    BeitongKp40 { mode: u8 },
    /// CompX 17 字节标准 Report `0x08`：`08 04` + 校验和 → 百分比 + 充电 + 电压。
    CompX17Output,
    /// VAXEE / ZYGEN 无线鼠标：Feature `0E A5 0B 01 01` → byte 5 × 5%。
    VaxeeFeature,
    /// 酷冷至尊 MM712 / MM731：`46 81` → `47 81 ... [10]=pct [11]=chg`。
    CoolerMasterMm,
    /// 雷蛇 BlackShark V2 Pro 2020：Feature `FF 0A 00 FD 04 12 F1 02 05` → GetFeature `0xFF`。
    RazerBsV2_2020,
    /// 雷蛇 PA 系列无线耳机（BlackShark V2 Pro 2023 / V3 / Barracuda Pro / X 2022）：`PA` 唤醒 + `0x21`/`0x2A`。
    RazerPaHeadset,
    /// 赛睿 Arctis 1 Wireless / 7X / 7P：`06 12` → `[2]==1` 离线 / `[3]=pct`。
    SteelSeriesArctis1,
    /// 赛睿 Arctis 7 / Pro 2019：`06 14` 链路检测（`0x12AD`）+ `06 18` → `[2]=pct`。
    SteelSeriesArctis7 { check_link: bool },
    /// 赛睿 Arctis 9：`00 20` → `AA 01 .. <0x64..0x9A> <chg>`。
    SteelSeriesArctis9,
    /// 赛睿 Arctis Pro Wireless：`41 AA` 在线检测 + `40 AA` → `0..=4` × 25%。
    SteelSeriesProWireless,
    /// 赛睿 Arctis Nova Pro Wireless：`06 B0` → `[6]/8` 估算电量与 `[15]` 充/离线态。
    SteelSeriesNovaPro,
    /// 赛睿 Arctis Nova Elite：`01 B0` → `[6]=pct`、`[14]==1` 离线、`[15]==2` 充电。
    SteelSeriesNovaElite,
    /// 赛睿 Arctis GameBuds / GameBuds X：`00 B0` → 取在线左右耳较低电量。
    SteelSeriesGameBuds,
    /// HyperX Pulsefire Haste 2 Wireless：`50 02` → `51 02 <pct> <state> .. <mv LE>`。
    HyperXHaste2,
    /// HyperX Cloud III S：`0C 02 03 01 00 06/48` → 电量与充电态。
    HyperXCloud3S,
    /// HyperX Cloud Flight：`21 FF 05` → 电压曲线估算电量与充电态。
    HyperXFlight,
    /// Sinowealth 65B 公模无线鼠标（Glorious / WLmouse / G-Wolves / LAMZU / ThundeRobot X7s）：Feature `00 83`。
    Sinowealth65B,
    /// CompX 17 字节 Feature 变体（Pulsar X2 / AJAZZ AJ199 / i-Rocks）；WE 双集合走独立后端。
    CompX17Feature,
    /// Sony PULSE 3D：被动监听 `0xB0`。
    SonyPulse3D,
    /// Logitech Astro A50 Gen 5：`02 0C 03 00 06 0C` → `[6]=pct [8]=chg`。
    LogiAstro,
    /// Audeze Maxwell：`05 5D 04 00 D6 0C` → `[6]=pct`。
    AudezeMaxwell,
    /// JBL Quantum 910：被动监听 `0x08`。
    JblQ910,
    /// Alienware Pro Wireless Keyboard：Feature `00 0E A1` → `0E A1 <pct> <chg==4>`。
    AlienwareKb,
    /// NZXT Lift Elite Wireless：`4E 02 81 00 B0` → `4E 02 97` 电量/电压/充电态。
    NzxtLiftElite,
    /// MSI VERSA 300 Elite / VERSA PRO Wireless：`0F 20` / `0D B0 ... 05`。
    MsiVersa { pro_mode: bool },
    /// Finalmouse UltralightX：链路 `36` + 电量 `38`/`5` + 充电 `37`。
    FinalmouseUlx,
    /// NVIDIA SHIELD Controller 2017：`04 07` + `04 3A` 精确电量与充电态。
    NvidiaShield,
    /// Amazon Luna Wireless Controller：被动监听 `0x04`。
    AmazonLuna,
    /// Valve Steam Controller 2025（Proteus / Nereid）：被动监听 `0x43`。
    Steam2025,
    /// SInput 开源协议手柄（ProGCC 等）：被动监听 `0x01`。
    SInput,
    /// Darmoshark M3 V2 8K：`B5 05` → `B6 05 .. [20]=chg|pct`。
    DarmosharkV2,
    /// 融源 F7 Feature 协议（WOB Rainy S1 / Valkyrie / Akko / MonsGeek）。
    RongYuanF7,
    /// 机械师 / 雷神 ITON 私有协议（L8 MAX / ML9 mini / ML903 NearLink / X7s Pro Max）。
    MachenikeIton { prefer_50: bool },
    /// INCOTT PixArt 093A Feature `09 89`（及 Input 0x09 兼容）。
    Incott09,
    /// 联想拯救者 Legion M6X S / SE / L：`0x10` GET_INFO → `0x10`/`0xC0`。
    LenovoM6x,
    /// 联想 Wireless VoIP 耳机：Feature `24 01` → `27 01`。
    LenovoVoip,
    /// 红龙 Redragon M690 PRO：Feature `05 80` 链路检测 + `05 90` 电量。
    RedragonM690,
    /// 华硕 ROG Pelta 无线耳机：`CC 12 07` 电量 + `CC 12 08` 充电态。
    RogPelta,
    /// Zebronics 无线鼠标：零写入 `GetFeature(0x06)` → `buf[5]` 电量。
    ZebronicsF6,
    /// Jabra Link 380 / 390（addr=0x04）与 Evolve2 65 Flex / Evolve3 75 USB（addr=0x08）：
    /// GNP `05 <addr> 00 <seq> 46 12 02`。
    JabraGnp { addr: u8 },
    /// EPOS H3PRO Hybrid：107 字节 CRC8-EPOS 帧。
    EposH3Pro { wired: bool },
    /// JBL Quantum 810 / 910：零写入 `GetFeature(0x68)` 在线 + `GetFeature(0x49)` 电量。
    JblFeature,
    /// 杰理方案 2.4G 无线耳机：JL_RCSP TLV + CRC16-CCITT-FALSE。
    JieliTlv,
    /// 华硕 ROG Avnera 耳机（TUF Gaming H3 Wireless / ROG Strix Go 2.4）：Feature `0xFF`。
    RogAvneraHs { pid: u16 },
    /// CHAOS M1 / M2 / M3 无线鼠标：`02 11 02/01` → `02 03 <pct>`。
    ChaosM2 { wired: bool },
    /// CROCIRIS X7 / X7S 系列鼠标：`AA 12` → `55 12` 电量/充电/在线态。
    CrocirisX7,
    /// Delux M618XSD / M900 Pro+ / M800 Ultra / M700 Pro+：`04 20 00 1A 06`。
    DeluxM618,
    /// Delux M800 Pro（USB）：Feature `0C 01 20 00 01` → `[18]=pct [19]=state`。
    DeluxM800,
    /// 联想拯救者 Legion M6X Pro（Feature 33B）与 M6X Pro 8K（64B Output）。
    LenovoM6xPro { is_8k: bool },
    /// Ninjutso Sora V3：Feature `06 12 00 00 01` → `[8]=pct`。
    NinjutsoV3,
    /// 小米无线鼠标 4 Pro（M002）：Feature `05 <prefix> 16`。
    XiaomiM002 { prefix: u8 },
    /// CHERRY MW5500：Feature `00 82`（9B）→ 65B Input `[9]&0x7F`。
    CherryMw5500,
    /// 惠普 HP Engineer 1（E1LV）：8B `B5 01` 链路检测 + `B5 05 00 60` 寄存器回包。
    HpEngineer1,
    /// RAWM 无线鼠标（SA-MH01 / ES21 等）：JSON 电量流协议。
    RawmJson { wired: bool },
    /// Logitech G325 LIGHTSPEED 无线耳机：`50 23 0B ... 07 0A` → `[12]=pct [13]==02`。
    LogiG325,
    /// 华为星跃鼠标 GT 竞技版（CD28S）：`05 20 00 1A 06` → `[8]=pct [9]=state`。
    HuaweiCd28s,
    /// Alienware AW610M 无线/有线鼠标：`00 C0 0A 00` → `C0 0A 04 ... [6]=chg [10]=pct`。
    AlienwareAw610m,
    /// AJAZZ AJ200 / 阿斯盾 AUSDOM 363C HECHI 鼠标家族：`0B 13 00` → `[18]=pct [17]=chg [20]=rx`。
    AjazzHechi363c,
    /// SKN Ultra-Link 8K / 京造 JZ M5 / VGN 蜻蜓 3 Turbo 系列：`B3 06` → `B4 06` 或 `B6 E2`。
    SknUltraLink8k,
    /// 狼蛛 AULA X5 / 昆仑 L5 鼠标：`0B D0` 链路检测 + `0B 81` 电量查询。
    AulaX5Mouse,
    /// 狼蛛 38A6 无线耳机家族（A7Pro / G7Pro V2 / A7Max / G7 V2 / G7Max / G7L）：`55 65 01`。
    AulaHeadset55,
    /// Royal Kludge MG6 Pro 鼠标：`00 01 01 02 01` → `[6]=pct [10]==01`。
    RkMg6Mouse,
    /// LEOBOG GM5 SE 鼠标：零写入被动监听 Report `0x09`（9B）。
    LeobogGm5Se,
    /// CHERRY XTRFY M50 Wireless 鼠标：`A0 02` → `A1 02 ... 02 25 <pct>`。
    CherryM50,
    /// ASUS ROG 无线键盘（Falchion / Azoth / Claymore II / Scope II 96）：`00 12 01` → `12 01`。
    AsusRogKb { pct_off: usize },
    /// 雷蛇 FF14 Report 0x02 无线/有线耳机（BlackShark V2 HS / V3 / V3 Pro / Barracuda X Chroma / Kraken V4）：
    /// 先被动监听 200ms，无回包时发只读 `0x21` 查询 + XOR 校验。
    RazerFf14Headset { domain: u8, xbox: bool },
    /// 雷蛇 BlackShark V3 X HyperSpeed 耳机：FF82 Feature Report `0x07`（64B）+ XOR 校验。
    RazerBsV3xFeature,
    /// CHERRY 樱桃 FF1C:0092 键盘（K63W Pro / MX 2.0S / MX 3.0S / MX 8.2 / MX 8.3）。
    CherryFf1cKb { variant: u8 },
    /// Akko / AJAZZ AK992（FF1C:0092 Report `0x04`：`04 00 00 1A 06` 回退 `04 20 00 1A 06`）。
    AkkoFf1c1a,
    /// 西伯利亚 XIBERIA 36F9 无线耳机（FF90:0001 Report `0x55`：`55 65 01` 兼容 `55 65 00 00`）。
    Xiberia55,
    /// VGN 蜻蜓 F1 V2 Extreme / Falcon 3 Extreme 鼠标（FFA0:0002 `A0 02 25`，兼容 33B 与 64B 固件）。
    VgnLdms,
    /// SAVAGE SG5/SG6/SG7 Pro 鼠标（FF02:0001 65B：`00 8B ... 74` → `8B <pct>`）。
    SavageSg,
    /// IPI 雾（Bytech Mouse Uni，FF04:0001 Report `0x08`：`08 FD 00 FA` 门禁 + `08 02 ... F5`）。
    BytechMouseUni,
    /// 狼途 / 攻击鲨 X98 / 黑爵 AK820 Max Plus 键盘（FF02:0002 65B：`00 AA 55 CC 33 0E`）。
    LangtuAa55,
    /// EWEADN 372E Beiyin 2.4G 接收器家族（FF00:0001 Feature Report `0x03` 64B：`03 22 50 00 02 4F 81`）。
    EweadnBeiyinFeature,
    /// 机械师 MACHENIKE L7 Air 1K 鼠标（FF1C:0092：`04 AA 00 AA` 门禁 + `04 1C 00 1A 02`）。
    MachenikeL7Air,
    /// Keychron Nape Pro 有线/无线鼠标（FF60:0061 33B：`00 A7 31` → `A7 31 <pct> <chg>`）。
    KeychronNapePro,
    /// Raigor 1EA7 / 32C2 鼠标（FFB5:0001 Report `0xB5` 8B：先听 `B5 67` 心跳，无声查 `B5 05`）。
    RaigorB5,
    /// HS6219 无线鼠标（32C2:0027，FF0F:0001 16B Out / 32B In：`0E 20`）。
    Hs6219,
    /// 杜伽 DURGOD K330W 键盘（2F68:8041，FFC2:0002 65B 零写入被动监听 `83 07 E3`）。
    DurgodK330w,
    /// Bytech 916 有线键盘（VGN N75 V2 / 银雕 YD-Y95，FF02:0002 Feature Report `0x09` 520B）。
    Bytech916Feature { has_charging: bool },
    /// 索尼 INZONE Mouse-A（054C:0FAE 有线 / 0FAF 2.4G，65B Protocol A `00 A0 03/04/09`）。
    SonyInzoneMouse { dongle: bool },
    /// 罗技 Centurion 0x50 协议耳机（G522 LIGHTSPEED / PRO X 3 LIGHTSPEED，`50 23` 桥接 0x0104）。
    LogiCenturion50,
    /// 罗技 G735 / ASTRO A30 LIGHTSPEED（FF03:0001 Report `0xF2` 封装 HID++ 2.0 0x0104）。
    LogiF2Headset,
    /// HyperX Cloud Stinger Core / Cloud Core Wireless（FF00:0001 Feature `0xFF` 电压曲线）。
    HyperxStingerCore { cloud_core: bool, hp_retry: bool },
    /// ATK 星闪 EVISION 鼠标家族（X1 / F1 / A9 Ultimate NearLink，FFB2:0001 64B `rid seq 00 1A`）。
    AtkNearlink { report_id: u8 },
    /// ATK HFD 2.4G 键盘（ATK A98，FF60:0061 33B 无编号 `00 02 96 24`）。
    AtkHfdKeyboard,
    /// 小米无线鼠标 4 Pro（M001，2717:50FC，MI_02 FF03:0000 33B `00 00 16`）。
    XiaomiMouseM001,
    /// 达尔优 HS/TG 2.4G 与有线键鼠（A980 Pro / EK75 Pro，000C:0001 Feature 65B `rid slot 03 07 80`）。
    DareuHsFeature { rid: u8, target_slot: u8 },
    /// 北通宙斯 2（BTP-T9，20BC:5073/5075，FF00/00FF:0002 零写入被动监听 Report `0x04`）。
    BetopT9Passive,
    /// Ninjutso Sora V2 / Sora V2 8K（1915:AE11..AE16 / AE1C / AE8A / AE8C，FFA0:0001 Feature 5/4）。
    NinjutsoLegacy { compact: bool },
    /// 黑爵 AJ179 NLP 星闪接收器（7768:642E，MI_01 FFB2:0001 64B Report `0x06`）。
    AjazzAj179Nlp,
    /// 狼途 M8LED PRO / SXS W910（B6A4:40C1/4101，FF01:0001 Feature `0x06` 41B）。
    LangtuM8Led { sxs_w910: bool },
    /// 机械师 Machenike L7 Mix（248A:FF4C/FF4E，008C:0001 Feature `0x51`）。
    MachenikeL7Mix { cable: bool },
    /// Lunafury LUNA33 8K / TYPE33EVO / 由刃破荒零 8K（373E，Feature `0x00` 65B `00 00 00 02 02 00 83`）。
    LunafuryXvi,
    /// 达摩鲨 Darmoshark M3 / M3S / N3（248A:FF30，MI_01 008C:0001 Feature `51 0C 02` → Input `54 E3`）。
    DarmosharkM3Telink,
    /// iKBC W200 / W210（1A81:1202，MI_01 FF02:0002 零写入 `GetFeature(0x06, 8)`）。
    Ikbc1a81,
    /// iKF LinkCodec 耳机（38B1:3419/3412，FF00:0001 64B Out `0x02` / In `0x03`）。
    IkfLinkCodec,
    /// Akko / 御斧 Y98 / 达摩鲨 K7 Pro 2.4G（25A7:2420，MI_00 0001:0006 Feature `00 FD` + `00 FB`）。
    AkkoYzw,
    /// 寸渊影弑 DARKRIM SHADOW（3654:6901，MI_03 FF02:0002 65B `00 FE 00 10 ...` + CRC16）。
    DarkrimShadow,
    /// VGN ZHOU 周听 / Lomz Clear W C-Media Report `0x55`（`55 65 01` → `55 65 <pct>`）。
    VgnZhou55,
    /// 血手幽灵 Bloody R72 Pro Duo（1956:3064/3031，FF02:0001 Feature `00 8B ... 74` → Input `8B <pct>`）。
    BloodyR72Direct,
    /// VGN V98Pro V4 / GravaStar K98 PRO / LEOBOG Hi87 Pro / VGN V87Pro V2（FF60:0061 64B `09 87` 直连）。
    VgnV4Direct,
    /// PMO Aurora 80 / Wave75 / P75 / PMO 80 USB（36B0，FF60:0061 RDR `AA 10` + `AA 30` + `AA 11`）。
    PmoRdrKeyboard,
    /// 狼蛛 AULA V5Pro（0738:A0AF，MI_02 FF00:FF00 33B `00 0A AA FF DD ... 6F`）。
    AulaV5Pro,
    /// 戴灵 DaiLing G4（3654:4255，MI_03 FF02:0002 65B `00 55 65 01`）。
    DailingG4,
    /// SAVAGE TR50 耳机（36EB:1074，MI_03 008C:0001 64B `02 12 01 ... 71 12`）。
    SavageTr50,
    /// VGN Dragonfly King（372E:10AD，MI_02 FF10:0010 64B `20 11 00 28 01 00 01 00 08`）。
    VgnKing,
    /// AJAZZ 8K（997C:7003，MI_02 FF10:0010 65B `20 11 64 29 01 00 01 00 08`）。
    Ajazz997c,
    /// VGN Dragonfly F1 V2 SE+（391D:1A2E，MI_01 FF04:0001 21B `08 02 00 00 00 F5`）。
    BytechUni21,
    /// Scyrox V12L / V12M Ultra（395A:0004/000A，FF00:0002 64B `08 2E ... 36`）。
    ScyroxV12,
    /// MicLink AiMouse（248A:60AB，MI_02 FF91:0000 33B `0C 4D 04 61 4C` + `0C 4D 04 69 4C`）。
    MicLinkAiMouse,
    /// NUT108 2.4G SignalRGB（342D:E554，MI_02 FF60:0061 33B `00 28` 门禁 + `00 2E`）。
    Nut108SignalRgb,
    /// 迈从 MCHOSE K99 V3 有线（3837:2020，0001:0000 65B `00 55 05 00 38 38`）。
    MchoseK99Usb,
    /// 迈从 MCHOSE G75 V2 / G87 有线（3837:3016 / 41E4:2201，FF00:0001 Feature `0x06` 520B）。
    MchoseFeat520 { is_g87: bool },
    /// Ulu Games Reload（3554:FB35，MI_01 FF02:0002 17B `08 04 ... 49` 电压曲线）。
    UluReload,
    /// 漫步者 HECATE G3/G4/G5 Max 无线（`0xD0`）与有线（`0xE0`）耳机：`rid 35 BB 01 00`。
    HecateMax { report_id: u8 },
    /// 漫步者 HECATE GX03 Ultra TWS 耳机（35BB:A217，`0xD0 35 BB 01 00` → 左右耳掩码与电量）。
    HecateGx03Tws,
    /// 花再 Halo Space（2D99:E048，FF14:0001 64B Out `0x2E` / In `0x2F` EC 协议 + XOR 解密）。
    EdifierHaloSpaceEc,
    /// HyperX Cloud III / Cloud II Core Wireless（FF13:0001 62B `66 89` 电量 + `66 8A` 充电态）。
    HyperxCloud3,
    /// HyperX Cloud Flight S（0951:16EA）与 Cloud II Wireless Kingston（0951:1718，FF13:0001 `0x06`）。
    HyperxFlightS { cloud2_kingston: bool },
    /// 八位堂 8BitDo Ultimate 2 / Ultimate 3 D-Input 模式：零写入被动监听 `01/03/04` 报告。
    EightBitDoDinput,
    /// 八位堂 8BitDo Ultimate 2 2.4G 接收器（2DC8:310B，FF7A:0001 `81 04 00 01` 验 `0x6013` + 电量）。
    EightBitDoUltimate2Dongle,
    /// ATK Holtek 无线鼠标接收器（373B:10D8/10F0/10F1，FF10:0001 Feature `00 82` → Input `82`）。
    AtkHoltekF0,
    /// Astro A50 Gen 4 无线耳机（9886:002C，FF32:0074 64B `02 54` 链路门禁 + `02 7C` 电量）。
    AstroA50Gen4,
    /// 赛睿 Rival 650 Wireless（`0xAA`）与 Sensei Pro / Rival Pro（`0x92`）无线鼠标（FFC0:0001）。
    SteelSeriesRivalMouse { cmd: u8 },
    /// 雷柏 VT9 PRO Dual 8K（24AE:1221，FF0B:0104 零写入 `GetFeature(0x2A)`）。
    RapooVt9Feature2A,
    /// 雷柏 VT9 PRO / VT9 Air 被动电量通道（FF00:0002 / FF00:000E 零写入监听 `0xBB B0`）。
    RapooVt9Passive,
    /// 雷柏 V700DIY-98 长续航版键盘（24AE:1924/4824，FF00:0002/000E 零写入监听 `0xBD 01` / `0x07`）。
    RapooV700Passive,
    /// 联想拯救者 Legion M7 / M5 / M5 Pro（17EF，FF02:0002 Feature `0x09` 520B：`0x07` 在线 + `0x09` 电量）。
    LenovoLegion520 { wireless: bool },
    /// ATK 8K L0 / M1 / PHANTOM（373B:124F/12F5，FF05:0001 64B `08 <sum> 72 02 00 01 07/0F 01`）。
    AtkPhantom8k,
    /// 弱水时砂 ROSESELSA ROSE FIRST ANGEL（38FF:0001，FF66:0001 MI_03 64B `FF seq 02 FA 0C sum AA`）。
    RoseFirstAngel,
    /// ilovbee B75pro / VK87（3151:504E，FFFF:0002 MI_02 65B Feature `00 F7` 含休眠位 `buf[4]`）。
    IlovbeeRongyuanF7,
    /// 西伯利亚 XIBERIA K03S（10D6:4801 / 36F9:F016，FF90:0001 64B `55 10 01` 含 `55 10 09` 主动上报）。
    XiberiaK03s,
    /// JBL Quantum HIDv3 无线耳机家族（0ECB，FF12 Feature `88 00 DD 01 00 01 00 02 00 0D 00` → Input `86`）。
    JblHidV3,
    /// JBL Quantum 350 / 360 / 610（0ECB，零写入 `GetFeature(0x68)` 链路 + `GetFeature(0x49)` 电量）。
    JblQuantum350,
    /// G-Wolves 旧协议无线鼠标（33E4，65B Feature `00 00 02 8F <0|1>` → `A1 02 8F`）。
    GwolvesOld { cable: bool },
    /// Angry Miao AM Infinity 8K 鼠标（3151:5007，FFFF:0002 Feature `00 F7` → `GetFeature(0x05)`）。
    AmInfinity8k,
    /// Press Play ICARUS V2 Nearlink（7768:6434，FFB2:0001 64B `06 05` → `06 05 26`）。
    PressPlayIcarusV2,
    /// Logitech G930 Wireless（046D:0A1F，FF00:0001 64B Feature `FF 09 00 FD F4 10 05 B1 BF A0 04`）。
    LogitechG930,
}

#[derive(Clone, Copy)]
struct ProtoEntry {
    name: &'static str,
    vid: u16,
    pid: u16,
    /// `0` 表示忽略该字段匹配。
    usage_page: u16,
    /// `0` 表示忽略该字段匹配。
    usage: u16,
    /// 可选 Windows 接口编号过滤（如 `Some(3)` 匹配 `mi_03`）。
    mi: Option<u8>,
    family: DeviceFamily,
    proto: ProtoKind,
}

/// 精确匹配的只读外设协议表（按具体 VID/PID 登记，避免盲扫不兼容设备）。
const TABLE: &[ProtoEntry] = &[
    // ── 海盗船 Corsair 键盘与耳机（无线鼠标由 corsair_mouse 后端负责读写）──
    ProtoEntry {
        name: "Corsair K65 PLUS Wireless",
        vid: 0x1b1c,
        pid: 0x2b07,
        usage_page: 0xff42,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Keyboard,
        proto: ProtoKind::CorsairBragi { route: 0x09, query_charging: false },
    },
    ProtoEntry {
        name: "Corsair Void v2 Wireless",
        vid: 0x1b1c,
        pid: 0x2a08,
        usage_page: 0,
        usage: 0,
        mi: Some(4),
        family: DeviceFamily::Headset,
        proto: ProtoKind::CorsairBragi { route: 0x09, query_charging: true },
    },
    ProtoEntry {
        name: "Corsair Virtuoso Max",
        vid: 0x1b1c,
        pid: 0x2a02,
        usage_page: 0xff42,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::CorsairBragi { route: 0x09, query_charging: false },
    },
    ProtoEntry {
        name: "Corsair Virtuoso RGB SE",
        vid: 0x1b1c,
        pid: 0x0a40,
        usage_page: 0xff42,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::CorsairBragi { route: 0x09, query_charging: true },
    },
    ProtoEntry {
        name: "Corsair Virtuoso RGB SE",
        vid: 0x1b1c,
        pid: 0x0a3e,
        usage_page: 0xff42,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::CorsairBragi { route: 0x09, query_charging: true },
    },
    ProtoEntry {
        name: "Corsair Virtuoso RGB SE",
        vid: 0x1b1c,
        pid: 0x0a3d,
        usage_page: 0xff42,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::CorsairBragi { route: 0x08, query_charging: true },
    },
    ProtoEntry {
        name: "Corsair Virtuoso RGB XT",
        vid: 0x1b1c,
        pid: 0x0a64,
        usage_page: 0xff42,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::CorsairBragi { route: 0x09, query_charging: true },
    },
    ProtoEntry {
        name: "Corsair Virtuoso RGB XT",
        vid: 0x1b1c,
        pid: 0x0a62,
        usage_page: 0xff42,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::CorsairBragi { route: 0x08, query_charging: true },
    },
    ProtoEntry {
        name: "Corsair HS80 Max",
        vid: 0x1b1c,
        pid: 0x0a97,
        usage_page: 0xff42,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::CorsairBragi { route: 0x09, query_charging: true },
    },
    ProtoEntry {
        name: "Corsair HS80 RGB Wireless",
        vid: 0x1b1c,
        pid: 0x0a69,
        usage_page: 0xff42,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::CorsairBragi { route: 0x08, query_charging: false },
    },
    ProtoEntry {
        name: "Corsair Void Elite Wireless",
        vid: 0x1b1c,
        pid: 0x0a55,
        usage_page: 0xffc5,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::CorsairVoidElite,
    },
    // ── 赛睿 SteelSeries 键盘（无线鼠标由 steelseries_mouse 后端负责读写）──
    ProtoEntry {
        name: "SteelSeries Apex Pro TKL Wireless",
        vid: 0x1038,
        pid: 0x1644,
        usage_page: 0xffc0,
        usage: 0x0001,
        mi: Some(3),
        family: DeviceFamily::Keyboard,
        proto: ProtoKind::SteelSeriesApexPro,
    },
    ProtoEntry {
        name: "SteelSeries Apex Pro Mini Wireless",
        vid: 0x1038,
        pid: 0x1624,
        usage_page: 0xffc0,
        usage: 0x0001,
        mi: Some(3),
        family: DeviceFamily::Keyboard,
        proto: ProtoKind::SteelSeriesApexPro,
    },
    // ── Keychron 渴创无线键盘与鼠标 ──────────────────────────
    ProtoEntry {
        name: "Keychron Wireless Keyboard",
        vid: 0x3434,
        pid: 0xd028,
        usage_page: 0,
        usage: 0,
        mi: Some(4),
        family: DeviceFamily::Keyboard,
        proto: ProtoKind::KeychronKeyboard,
    },
    ProtoEntry {
        name: "Keychron Wireless Keyboard",
        vid: 0x3434,
        pid: 0xd048,
        usage_page: 0,
        usage: 0,
        mi: Some(4),
        family: DeviceFamily::Keyboard,
        proto: ProtoKind::KeychronKeyboard,
    },
    ProtoEntry {
        name: "Keychron Wireless Receiver",
        vid: 0x3434,
        pid: 0xd031,
        usage_page: 0,
        usage: 0,
        mi: Some(4),
        family: DeviceFamily::Keyboard,
        proto: ProtoKind::KeychronKeyboard,
    },
    ProtoEntry {
        name: "Keychron Nape Pro",
        vid: 0x3434,
        pid: 0xd026,
        usage_page: 0xffc1,
        usage: 0x0001,
        mi: Some(1),
        family: DeviceFamily::Keyboard,
        proto: ProtoKind::KeychronKeyboard,
    },
    ProtoEntry {
        name: "Keychron M3 4K",
        vid: 0x3434,
        pid: 0xd03c,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::NordicMouse { wireless: true },
    },
    ProtoEntry {
        name: "Keychron M3 Mini 4K",
        vid: 0x3434,
        pid: 0xd037,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::NordicMouse { wireless: true },
    },
    ProtoEntry {
        name: "Keychron M3 Mini 4K",
        vid: 0x3434,
        pid: 0xd041,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::NordicMouse { wireless: true },
    },
    ProtoEntry {
        name: "Keychron M3 Mini 4K",
        vid: 0x3434,
        pid: 0xd045,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::NordicMouse { wireless: true },
    },
    ProtoEntry {
        name: "Keychron M6 4K",
        vid: 0x3434,
        pid: 0xd046,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::NordicMouse { wireless: true },
    },
    ProtoEntry {
        name: "Keychron Wireless Mouse 8K",
        vid: 0x3434,
        pid: 0xd049,
        usage_page: 0xffc1,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::NordicMouse { wireless: true },
    },
    ProtoEntry {
        name: "Keychron Wireless Mouse",
        vid: 0x3434,
        pid: 0xd030,
        usage_page: 0x008c,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::KeychronTelink,
    },
    // ── 主机与国产热门手柄（PS4 / Switch / 北通鲲鹏）─────────
    ProtoEntry {
        name: "Sony DualShock 4",
        vid: 0x054c,
        pid: 0x05c4,
        usage_page: 0x0001,
        usage: 0x0005,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::DualShock4 { dongle: false },
    },
    ProtoEntry {
        name: "Sony DualShock 4",
        vid: 0x054c,
        pid: 0x09cc,
        usage_page: 0x0001,
        usage: 0x0005,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::DualShock4 { dongle: false },
    },
    ProtoEntry {
        name: "Sony DualShock 4 Wireless Adapter",
        vid: 0x054c,
        pid: 0x0ba0,
        usage_page: 0x0001,
        usage: 0x0005,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::DualShock4 { dongle: true },
    },
    ProtoEntry {
        name: "Nintendo Switch Pro Controller",
        vid: 0x057e,
        pid: 0x2009,
        usage_page: 0x0001,
        usage: 0x0005,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::SwitchPro,
    },
    ProtoEntry {
        name: "Nintendo Joy-Con (L)",
        vid: 0x057e,
        pid: 0x2006,
        usage_page: 0x0001,
        usage: 0x0005,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::SwitchPro,
    },
    ProtoEntry {
        name: "Nintendo Joy-Con (R)",
        vid: 0x057e,
        pid: 0x2007,
        usage_page: 0x0001,
        usage: 0x0005,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::SwitchPro,
    },
    ProtoEntry {
        name: "Beitong KP40D",
        vid: 0x20bc,
        pid: 0x515c,
        usage_page: 0,
        usage: 0x0003,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::BeitongKp40 { mode: 0 },
    },
    // ── 公模只读无线鼠标（VAXEE / 酷冷至尊）─────────
    // 注：VID=0x3554 / 0x373B 的 FF02:0002 17 字节 CompX 鼠标（如 Scyrox、EWEADN 8K 等）
    // 均由专用 `CompX` 后端统一接管并保留真实产品名，此处不再重复录入以免同机双显。
    ProtoEntry {
        name: "VAXEE Wireless Mouse",
        vid: 0x3057,
        pid: 0x0001,
        usage_page: 0xff05,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::VaxeeFeature,
    },
    ProtoEntry {
        name: "VAXEE Wireless Mouse",
        vid: 0x3057,
        pid: 0x0002,
        usage_page: 0xff05,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::VaxeeFeature,
    },
    ProtoEntry {
        name: "VAXEE Wireless Mouse",
        vid: 0x3057,
        pid: 0x0003,
        usage_page: 0xff05,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::VaxeeFeature,
    },
    ProtoEntry {
        name: "VAXEE Wireless Mouse",
        vid: 0x3057,
        pid: 0x0004,
        usage_page: 0xff05,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::VaxeeFeature,
    },
    ProtoEntry { name: "VAXEE 4K Receiver", vid: 0x3057, pid: 0x1001, usage_page: 0xff05, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::VaxeeFeature },
    ProtoEntry { name: "VAXEE 4K Receiver", vid: 0x3057, pid: 0x1002, usage_page: 0xff05, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::VaxeeFeature },
    ProtoEntry { name: "VAXEE 4K Receiver", vid: 0x3057, pid: 0x2001, usage_page: 0xff05, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::VaxeeFeature },
    ProtoEntry { name: "VAXEE 4K Receiver", vid: 0x3057, pid: 0x2002, usage_page: 0xff05, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::VaxeeFeature },
    ProtoEntry { name: "VAXEE Wireless Mouse", vid: 0x3057, pid: 0, usage_page: 0xff05, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::VaxeeFeature },
    ProtoEntry {
        name: "Cooler Master MM712 / MM731",
        vid: 0x2516,
        pid: 0x01b7,
        usage_page: 0xff0a,
        usage: 0,
        mi: Some(3),
        family: DeviceFamily::Mouse,
        proto: ProtoKind::CoolerMasterMm,
    },
    ProtoEntry {
        name: "Cooler Master MM712",
        vid: 0x2516,
        pid: 0x0169,
        usage_page: 0xff0a,
        usage: 0,
        mi: Some(3),
        family: DeviceFamily::Mouse,
        proto: ProtoKind::CoolerMasterMm,
    },
    ProtoEntry {
        name: "Cooler Master MM731",
        vid: 0x2516,
        pid: 0x0167,
        usage_page: 0xff0a,
        usage: 0,
        mi: Some(3),
        family: DeviceFamily::Mouse,
        proto: ProtoKind::CoolerMasterMm,
    },
    // ── 雷蛇 Razer 无线耳机（与现有 Kraken V4 `056C` 零冲突）──
    ProtoEntry {
        name: "Razer BlackShark V2 Pro (2020)",
        vid: 0x1532,
        pid: 0x0528,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::RazerBsV2_2020,
    },
    ProtoEntry {
        name: "Razer BlackShark V2 Pro (2023)",
        vid: 0x1532,
        pid: 0x0555,
        usage_page: 0xff00,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::RazerPaHeadset,
    },
    ProtoEntry {
        name: "Razer BlackShark V2 Pro (2023)",
        vid: 0x1532,
        pid: 0x0556,
        usage_page: 0xff00,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::RazerPaHeadset,
    },
    ProtoEntry {
        name: "Razer Barracuda Pro",
        vid: 0x1532,
        pid: 0x053a,
        usage_page: 0xff00,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::RazerPaHeadset,
    },
    ProtoEntry {
        name: "Razer Barracuda X (2022)",
        vid: 0x1532,
        pid: 0x0536,
        usage_page: 0xff00,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::RazerPaHeadset,
    },
    ProtoEntry {
        name: "Razer BlackShark Wireless",
        vid: 0x1532,
        pid: 0x0583,
        usage_page: 0xff00,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::RazerPaHeadset,
    },
    ProtoEntry {
        name: "Razer BlackShark V3",
        vid: 0x1532,
        pid: 0x057a,
        usage_page: 0xff14,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::RazerPaHeadset,
    },
    // ── 赛睿 SteelSeries 全系无线耳机扩展（与 Nova 5/7/Arctis 7+ 零冲突）──
    ProtoEntry {
        name: "SteelSeries Arctis 1 Wireless",
        vid: 0x1038,
        pid: 0x12b3,
        usage_page: 0xff43,
        usage: 0x0202,
        mi: Some(3),
        family: DeviceFamily::Headset,
        proto: ProtoKind::SteelSeriesArctis1,
    },
    ProtoEntry {
        name: "SteelSeries Arctis 1 Xbox",
        vid: 0x1038,
        pid: 0x12b6,
        usage_page: 0xff43,
        usage: 0x0202,
        mi: Some(3),
        family: DeviceFamily::Headset,
        proto: ProtoKind::SteelSeriesArctis1,
    },
    ProtoEntry {
        name: "SteelSeries Arctis 7X",
        vid: 0x1038,
        pid: 0x12d7,
        usage_page: 0xff43,
        usage: 0x0202,
        mi: Some(3),
        family: DeviceFamily::Headset,
        proto: ProtoKind::SteelSeriesArctis1,
    },
    ProtoEntry {
        name: "SteelSeries Arctis 7P",
        vid: 0x1038,
        pid: 0x12d5,
        usage_page: 0xff43,
        usage: 0x0202,
        mi: Some(3),
        family: DeviceFamily::Headset,
        proto: ProtoKind::SteelSeriesArctis1,
    },
    ProtoEntry {
        name: "SteelSeries Arctis 7 (2018)",
        vid: 0x1038,
        pid: 0x12ad,
        usage_page: 0xffff,
        usage: 0,
        mi: Some(5),
        family: DeviceFamily::Headset,
        proto: ProtoKind::SteelSeriesArctis7 { check_link: true },
    },
    ProtoEntry {
        name: "SteelSeries Arctis 7",
        vid: 0x1038,
        pid: 0x1260,
        usage_page: 0xffff,
        usage: 0,
        mi: Some(5),
        family: DeviceFamily::Headset,
        proto: ProtoKind::SteelSeriesArctis7 { check_link: false },
    },
    ProtoEntry {
        name: "SteelSeries Arctis Pro (2019)",
        vid: 0x1038,
        pid: 0x1252,
        usage_page: 0xffff,
        usage: 0,
        mi: Some(5),
        family: DeviceFamily::Headset,
        proto: ProtoKind::SteelSeriesArctis7 { check_link: false },
    },
    ProtoEntry {
        name: "SteelSeries Arctis 9",
        vid: 0x1038,
        pid: 0x12c2,
        usage_page: 0xffff,
        usage: 0,
        mi: Some(0),
        family: DeviceFamily::Headset,
        proto: ProtoKind::SteelSeriesArctis9,
    },
    ProtoEntry {
        name: "SteelSeries Arctis Pro Wireless",
        vid: 0x1038,
        pid: 0x1290,
        usage_page: 0xffff,
        usage: 0,
        mi: Some(0),
        family: DeviceFamily::Headset,
        proto: ProtoKind::SteelSeriesProWireless,
    },
    ProtoEntry {
        name: "SteelSeries Arctis Nova Pro",
        vid: 0x1038,
        pid: 0x12e0,
        usage_page: 0xffc0,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::SteelSeriesNovaPro,
    },
    ProtoEntry {
        name: "SteelSeries Arctis Nova Pro",
        vid: 0x1038,
        pid: 0x12e5,
        usage_page: 0xffc0,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::SteelSeriesNovaPro,
    },
    ProtoEntry {
        name: "SteelSeries Arctis Nova Elite",
        vid: 0x1038,
        pid: 0x2244,
        usage_page: 0xffc0,
        usage: 0,
        mi: Some(3),
        family: DeviceFamily::Headset,
        proto: ProtoKind::SteelSeriesNovaElite,
    },
    ProtoEntry {
        name: "SteelSeries Arctis GameBuds",
        vid: 0x1038,
        pid: 0x230a,
        usage_page: 0xffc0,
        usage: 0x0001,
        mi: Some(3),
        family: DeviceFamily::Headset,
        proto: ProtoKind::SteelSeriesGameBuds,
    },
    ProtoEntry {
        name: "SteelSeries Arctis GameBuds X",
        vid: 0x1038,
        pid: 0x2317,
        usage_page: 0xffc0,
        usage: 0x0001,
        mi: Some(3),
        family: DeviceFamily::Headset,
        proto: ProtoKind::SteelSeriesGameBuds,
    },
    // ── HyperX 极度未知（鼠标与新增耳机，与现有 hyperx.rs 零冲突）──
    ProtoEntry {
        name: "HyperX Pulsefire Haste 2 Wireless",
        vid: 0x03f0,
        pid: 0x0d97,
        usage_page: 0xff00,
        usage: 0,
        mi: Some(2),
        family: DeviceFamily::Mouse,
        proto: ProtoKind::HyperXHaste2,
    },
    ProtoEntry {
        name: "HyperX Pulsefire Haste 2 Wireless",
        vid: 0x03f0,
        pid: 0x0f98,
        usage_page: 0xff00,
        usage: 0,
        mi: Some(2),
        family: DeviceFamily::Mouse,
        proto: ProtoKind::HyperXHaste2,
    },
    ProtoEntry {
        name: "HyperX Cloud III S Wireless",
        vid: 0x03f0,
        pid: 0x02cc,
        usage_page: 0xffff,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::HyperXCloud3S,
    },
    ProtoEntry {
        name: "HyperX Cloud III S Wireless",
        vid: 0x03f0,
        pid: 0x06be,
        usage_page: 0xffff,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::HyperXCloud3S,
    },
    ProtoEntry {
        name: "HyperX Cloud Flight",
        vid: 0x0951,
        pid: 0x16c4,
        usage_page: 0xffff,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::HyperXFlight,
    },
    ProtoEntry {
        name: "HyperX Cloud Flight",
        vid: 0x0951,
        pid: 0x1723,
        usage_page: 0xffff,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::HyperXFlight,
    },
    // ── Sinowealth 65B 公模无线鼠标（Glorious / WLmouse / G-Wolves / LAMZU / ThundeRobot）──
    ProtoEntry {
        name: "Glorious Model O Wireless",
        vid: 0x258a,
        pid: 0x2022,
        usage_page: 0xffa0,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::Sinowealth65B,
    },
    ProtoEntry {
        name: "WLmouse Beast X",
        vid: 0x36a7,
        pid: 0,
        usage_page: 0xffff,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::Sinowealth65B,
    },
    ProtoEntry {
        name: "G-Wolves 8K Wireless Mouse",
        vid: 0x33e4,
        pid: 0,
        usage_page: 0xffff,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::Sinowealth65B,
    },
    ProtoEntry {
        name: "LAMZU Maya X",
        vid: 0x373e,
        pid: 0,
        usage_page: 0xffff,
        usage: 0,
        mi: Some(2),
        family: DeviceFamily::Mouse,
        proto: ProtoKind::Sinowealth65B,
    },
    ProtoEntry {
        name: "LAMZU Inca",
        vid: 0x37b0,
        pid: 0,
        usage_page: 0xffff,
        usage: 0,
        mi: Some(2),
        family: DeviceFamily::Mouse,
        proto: ProtoKind::Sinowealth65B,
    },
    ProtoEntry {
        name: "ThundeRobot X7s Pro",
        vid: 0x3973,
        pid: 0x0210,
        usage_page: 0xffa0,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::Sinowealth65B,
    },
    ProtoEntry {
        name: "ThundeRobot X7s Ultra",
        vid: 0x3973,
        pid: 0x0214,
        usage_page: 0xffa0,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::Sinowealth65B,
    },
    ProtoEntry {
        name: "ThundeRobot X7s Ultra",
        vid: 0x3973,
        pid: 0x0215,
        usage_page: 0xffa0,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::Sinowealth65B,
    },
    // ── CompX 公模扩展（Hitscan / Endgame Gear / Pulsar / AJAZZ / i-Rocks / VXE / HECATE）──
    ProtoEntry {
        name: "Hitscan Hyperlight",
        vid: 0x3770,
        pid: 0,
        usage_page: 0xff02,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::CompX17Output,
    },
    ProtoEntry {
        name: "VXE R1 Wireless",
        vid: 0x3537,
        pid: 0x2106,
        usage_page: 0xff02,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::CompX17Output,
    },
    ProtoEntry {
        name: "HECATE G5M Pro / Ultra",
        vid: 0x35bb,
        pid: 0xd013,
        usage_page: 0xff02,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::CompX17Output,
    },
    ProtoEntry {
        name: "HECATE G5M Ultra",
        vid: 0x35bb,
        pid: 0xd017,
        usage_page: 0xff02,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::CompX17Output,
    },
    ProtoEntry {
        name: "HECATE G2M Pro",
        vid: 0x35bb,
        pid: 0xd011,
        usage_page: 0xff02,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::CompX17Output,
    },
    ProtoEntry {
        name: "Pulsar X2 / AJAZZ AJ199",
        vid: 0x25a7,
        pid: 0xfa7c,
        usage_page: 0xff02,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::CompX17Feature,
    },
    ProtoEntry {
        name: "Pulsar X2 / AJAZZ AJ199",
        vid: 0x25a7,
        pid: 0xfa7b,
        usage_page: 0xff02,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::CompX17Feature,
    },
    ProtoEntry {
        name: "i-Rocks M31R",
        vid: 0x14a5,
        pid: 0,
        usage_page: 0xff02,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::CompX17Feature,
    },
    // ── 国际大牌独立只读外设（Sony / Astro / Audeze / JBL / Alienware / NZXT / MSI / Finalmouse）──
    ProtoEntry {
        name: "Sony PULSE 3D",
        vid: 0x054c,
        pid: 0x0d5e,
        usage_page: 0xff01,
        usage: 0x0020,
        mi: Some(3),
        family: DeviceFamily::Headset,
        proto: ProtoKind::SonyPulse3D,
    },
    ProtoEntry {
        name: "Logitech Astro A50 Gen 5",
        vid: 0x046d,
        pid: 0x0b1c,
        usage_page: 0xff32,
        usage: 0x0074,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::LogiAstro,
    },
    ProtoEntry {
        name: "Audeze Maxwell",
        vid: 0x3329,
        pid: 0x4b19,
        usage_page: 0xff13,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::AudezeMaxwell,
    },
    ProtoEntry {
        name: "Audeze Maxwell",
        vid: 0x3329,
        pid: 0x4b1a,
        usage_page: 0xff13,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::AudezeMaxwell,
    },
    ProtoEntry {
        name: "JBL Quantum 910",
        vid: 0x0ecb,
        pid: 0x2088,
        usage_page: 0xff13,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::JblQ910,
    },
    ProtoEntry {
        name: "Alienware Pro Wireless Keyboard",
        vid: 0x413c,
        pid: 0x211d,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Keyboard,
        proto: ProtoKind::AlienwareKb,
    },
    ProtoEntry {
        name: "NZXT Lift Elite Wireless",
        vid: 0x1e71,
        pid: 0x2101,
        usage_page: 0xffca,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::NzxtLiftElite,
    },
    ProtoEntry {
        name: "NZXT Lift Elite (USB)",
        vid: 0x1e71,
        pid: 0x2129,
        usage_page: 0xffca,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::NzxtLiftElite,
    },
    ProtoEntry {
        name: "MSI VERSA 300 Elite Wireless",
        vid: 0x0db0,
        pid: 0x9e22,
        usage_page: 0xff0d,
        usage: 0x00b0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::MsiVersa { pro_mode: false },
    },
    ProtoEntry {
        name: "MSI VERSA PRO Wireless",
        vid: 0x0db0,
        pid: 0x1fc6,
        usage_page: 0x00ff,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::MsiVersa { pro_mode: true },
    },
    ProtoEntry {
        name: "Finalmouse UltralightX",
        vid: 0x361d,
        pid: 0x0100,
        usage_page: 0xff00,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::FinalmouseUlx,
    },
    // ── 主机与开源手柄补全（SHIELD / Luna / Steam 2025 / SInput）──
    ProtoEntry {
        name: "NVIDIA SHIELD Controller",
        vid: 0x0955,
        pid: 0x7214,
        usage_page: 0,
        usage: 0,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::NvidiaShield,
    },
    ProtoEntry {
        name: "Amazon Luna Controller",
        vid: 0x0171,
        pid: 0x0419,
        usage_page: 0x0001,
        usage: 0x0005,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::AmazonLuna,
    },
    ProtoEntry {
        name: "Steam Controller (Proteus)",
        vid: 0x28de,
        pid: 0x1304,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::Steam2025,
    },
    ProtoEntry {
        name: "Steam Controller (Nereid)",
        vid: 0x28de,
        pid: 0x1305,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::Steam2025,
    },
    ProtoEntry {
        name: "SInput Controller",
        vid: 0x2e8a,
        pid: 0x10c6,
        usage_page: 0x0001,
        usage: 0x0005,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::SInput,
    },
    ProtoEntry {
        name: "SInput Controller",
        vid: 0x2e8a,
        pid: 0x10df,
        usage_page: 0x0001,
        usage: 0x0005,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::SInput,
    },
    ProtoEntry {
        name: "SInput Controller",
        vid: 0x2e8a,
        pid: 0x10dd,
        usage_page: 0x0001,
        usage: 0x0005,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::SInput,
    },
    ProtoEntry {
        name: "SInput Controller",
        vid: 0x2e8a,
        pid: 0x10e0,
        usage_page: 0x0001,
        usage: 0x0005,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::SInput,
    },
    ProtoEntry {
        name: "SInput Controller",
        vid: 0x2e8a,
        pid: 0x10e5,
        usage_page: 0x0001,
        usage: 0x0005,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::SInput,
    },
    ProtoEntry {
        name: "SInput Controller",
        vid: 0x38d2,
        pid: 0x1014,
        usage_page: 0x0001,
        usage: 0x0005,
        mi: None,
        family: DeviceFamily::Gamepad,
        proto: ProtoKind::SInput,
    },
    // ── CHAOS M1 / M2 / M3（精确 PID，须置于 1915 通配之前）──
    ProtoEntry {
        name: "CHAOS M1",
        vid: 0x1915,
        pid: 0x520c,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::ChaosM2 { wired: false },
    },
    ProtoEntry {
        name: "CHAOS M1",
        vid: 0x1915,
        pid: 0x520b,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::ChaosM2 { wired: true },
    },
    ProtoEntry {
        name: "CHAOS M1",
        vid: 0x1915,
        pid: 0x521c,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::ChaosM2 { wired: false },
    },
    ProtoEntry {
        name: "CHAOS M1 PRO",
        vid: 0x1915,
        pid: 0x530c,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::ChaosM2 { wired: false },
    },
    ProtoEntry {
        name: "CHAOS M1 PRO",
        vid: 0x1915,
        pid: 0x530b,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::ChaosM2 { wired: true },
    },
    ProtoEntry {
        name: "CHAOS M1 PRO",
        vid: 0x1915,
        pid: 0x531c,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::ChaosM2 { wired: false },
    },
    ProtoEntry {
        name: "CHAOS M2 PRO",
        vid: 0x1915,
        pid: 0x540c,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::ChaosM2 { wired: false },
    },
    ProtoEntry {
        name: "CHAOS M2 PRO",
        vid: 0x1915,
        pid: 0x540b,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::ChaosM2 { wired: true },
    },
    ProtoEntry {
        name: "CHAOS M2 PRO",
        vid: 0x1915,
        pid: 0x541c,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::ChaosM2 { wired: false },
    },
    ProtoEntry {
        name: "CHAOS M3 PRO",
        vid: 0x1915,
        pid: 0x550c,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::ChaosM2 { wired: false },
    },
    ProtoEntry {
        name: "CHAOS M3 PRO",
        vid: 0x1915,
        pid: 0x550b,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::ChaosM2 { wired: true },
    },
    ProtoEntry {
        name: "CHAOS M3 PRO",
        vid: 0x1915,
        pid: 0x551c,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::ChaosM2 { wired: false },
    },
    // ── 达摩鲨 Darmoshark & Waizowl 无线鼠标 ─────────────────
    ProtoEntry {
        name: "Waizowl OGM 8K",
        vid: 0x1915,
        pid: 0x0728,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::NordicMouse { wireless: true },
    },
    ProtoEntry {
        name: "Darmoshark Wireless Mouse",
        vid: 0x1915,
        pid: 0,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::NordicMouse { wireless: true },
    },
    ProtoEntry {
        name: "Darmoshark Wireless Mouse",
        vid: 0x362d,
        pid: 0,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::NordicMouse { wireless: true },
    },
    ProtoEntry {
        name: "Darmoshark Wireless Mouse",
        vid: 0x0bda,
        pid: 0,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::NordicMouse { wireless: true },
    },
    ProtoEntry {
        name: "Darmoshark M3 / M3S / N3",
        vid: 0x248a,
        pid: 0,
        usage_page: 0x008c,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::KeychronTelink,
    },
    ProtoEntry {
        name: "Darmoshark M3 V2 (8K)",
        vid: 0x0bda,
        pid: 0xffe0,
        usage_page: 0xffc1,
        usage: 0x0001,
        mi: Some(4),
        family: DeviceFamily::Mouse,
        proto: ProtoKind::DarmosharkV2,
    },
    // ── 融源 F7 协议（WOB / Valkyrie / Akko·MonsGeek，与 gearhub/veekos/vgn_ry 零冲突）──
    ProtoEntry {
        name: "WOB Rainy S1",
        vid: 0x3151,
        pid: 0x5043,
        usage_page: 0xffff,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RongYuanF7,
    },
    ProtoEntry {
        name: "Valkyrie VK M3 Basic",
        vid: 0x374a,
        pid: 0x0331,
        usage_page: 0xffff,
        usage: 0x0002,
        mi: Some(2),
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RongYuanF7,
    },
    ProtoEntry {
        name: "Valkyrie Wireless",
        vid: 0x374a,
        pid: 0,
        usage_page: 0xffff,
        usage: 0x0002,
        mi: Some(2),
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RongYuanF7,
    },
    ProtoEntry {
        name: "Akko / MonsGeek Wireless",
        vid: 0x38ee,
        pid: 0,
        usage_page: 0xffff,
        usage: 0x0002,
        mi: Some(2),
        family: DeviceFamily::Keyboard,
        proto: ProtoKind::RongYuanF7,
    },
    // ── 机械师 Machenike & 雷神 ThundeRobot ITON（精确 PID，与 369B:0234 零冲突）──
    ProtoEntry {
        name: "Machenike L8 MAX",
        vid: 0x369b,
        pid: 0x0123,
        usage_page: 0xffa0,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::MachenikeIton { prefer_50: false },
    },
    ProtoEntry {
        name: "ThundeRobot ML9 mini",
        vid: 0x369b,
        pid: 0x00f3,
        usage_page: 0xffa0,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::MachenikeIton { prefer_50: false },
    },
    ProtoEntry {
        name: "ThundeRobot ML9 mini",
        vid: 0x369b,
        pid: 0x0114,
        usage_page: 0xffa0,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::MachenikeIton { prefer_50: false },
    },
    ProtoEntry {
        name: "ThundeRobot ML903 NearLink",
        vid: 0x369b,
        pid: 0x0024,
        usage_page: 0xffa0,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::MachenikeIton { prefer_50: true },
    },
    ProtoEntry {
        name: "ThundeRobot ML903 NearLink",
        vid: 0x369b,
        pid: 0x0023,
        usage_page: 0xffa0,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::MachenikeIton { prefer_50: true },
    },
    ProtoEntry {
        name: "ThundeRobot X7s Pro Max",
        vid: 0x3973,
        pid: 0x0212,
        usage_page: 0xffa0,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::MachenikeIton { prefer_50: false },
    },
    ProtoEntry {
        name: "ThundeRobot X7s Pro Max",
        vid: 0x3973,
        pid: 0x0213,
        usage_page: 0xffa0,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::MachenikeIton { prefer_50: false },
    },
    // ── INCOTT / 联想拯救者 / 红龙 / ROG Pelta / Zebronics ───
    ProtoEntry {
        name: "INCOTT Wireless Mouse",
        vid: 0x093a,
        pid: 0x522c,
        usage_page: 0xff05,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::Incott09,
    },
    ProtoEntry {
        name: "INCOTT Wireless Mouse",
        vid: 0x093a,
        pid: 0x622c,
        usage_page: 0xff05,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::Incott09,
    },
    ProtoEntry {
        name: "Lenovo Legion M6X S",
        vid: 0x17ef,
        pid: 0x61de,
        usage_page: 0x0001,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::LenovoM6x,
    },
    ProtoEntry {
        name: "Lenovo Legion M6X S",
        vid: 0x17ef,
        pid: 0x61dd,
        usage_page: 0x0001,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::LenovoM6x,
    },
    ProtoEntry {
        name: "Lenovo Legion M6X SE",
        vid: 0x17ef,
        pid: 0x61db,
        usage_page: 0x0001,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::LenovoM6x,
    },
    ProtoEntry {
        name: "Lenovo Legion M6X SE",
        vid: 0x17ef,
        pid: 0x61da,
        usage_page: 0x0001,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::LenovoM6x,
    },
    ProtoEntry {
        name: "Lenovo Legion M6X L",
        vid: 0x17ef,
        pid: 0x62de,
        usage_page: 0x0001,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::LenovoM6x,
    },
    ProtoEntry {
        name: "Lenovo Legion M6X L",
        vid: 0x17ef,
        pid: 0x62dd,
        usage_page: 0x0001,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::LenovoM6x,
    },
    ProtoEntry {
        name: "Lenovo Wireless VoIP Headset",
        vid: 0x17ef,
        pid: 0xa07d,
        usage_page: 0,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::LenovoVoip,
    },
    ProtoEntry {
        name: "Redragon M690 PRO",
        vid: 0x258a,
        pid: 0x002f,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: Some(1),
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RedragonM690,
    },
    ProtoEntry {
        name: "ASUS ROG Pelta",
        vid: 0x0b05,
        pid: 0x1b84,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: Some(3),
        family: DeviceFamily::Headset,
        proto: ProtoKind::RogPelta,
    },
    ProtoEntry {
        name: "Zebronics Wireless Mouse",
        vid: 0x3554,
        pid: 0xfc0a,
        usage_page: 0xff02,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::ZebronicsF6,
    },
    // ── 专业音频品牌（Jabra / EPOS / JBL Feature / 杰理方案耳机）──
    ProtoEntry {
        name: "Jabra Link 380",
        vid: 0x0b0e,
        pid: 0x24c7,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::JabraGnp { addr: 0x04 },
    },
    ProtoEntry {
        name: "Jabra Link 380",
        vid: 0x0b0e,
        pid: 0x24c8,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::JabraGnp { addr: 0x04 },
    },
    ProtoEntry {
        name: "Jabra Link 380",
        vid: 0x0b0e,
        pid: 0x24c9,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::JabraGnp { addr: 0x04 },
    },
    ProtoEntry {
        name: "Jabra Link 380",
        vid: 0x0b0e,
        pid: 0x24ca,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::JabraGnp { addr: 0x04 },
    },
    ProtoEntry {
        name: "Jabra Link 380",
        vid: 0x0b0e,
        pid: 0x24e9,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::JabraGnp { addr: 0x04 },
    },
    ProtoEntry {
        name: "Jabra Link 390",
        vid: 0x0b0e,
        pid: 0x2e57,
        usage_page: 0xff00,
        usage: 0x0005,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::JabraGnp { addr: 0x04 },
    },
    ProtoEntry {
        name: "EPOS H3PRO Hybrid",
        vid: 0x1395,
        pid: 0x0303,
        usage_page: 0xffff,
        usage: 0x0001,
        mi: Some(3),
        family: DeviceFamily::Headset,
        proto: ProtoKind::EposH3Pro { wired: false },
    },
    ProtoEntry {
        name: "EPOS H3PRO Hybrid",
        vid: 0x1395,
        pid: 0x0101,
        usage_page: 0xffff,
        usage: 0x0001,
        mi: Some(3),
        family: DeviceFamily::Headset,
        proto: ProtoKind::EposH3Pro { wired: true },
    },
    ProtoEntry {
        name: "JBL Quantum 810",
        vid: 0x0ecb,
        pid: 0x2069,
        usage_page: 0xff13,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::JblFeature,
    },
    ProtoEntry {
        name: "Jieli Wireless Headset",
        vid: 0x3654,
        pid: 0,
        usage_page: 0xff02,
        usage: 0x0002,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::JieliTlv,
    },
    // ── 第五批长尾：ROG Avnera / CROCIRIS / Delux / 联想 Pro / Ninjutso / 小米 / CHERRY / HP / RAWM ──
    ProtoEntry {
        name: "ASUS TUF Gaming H3 Wireless",
        vid: 0x0b05,
        pid: 0x1963,
        usage_page: 0xffff,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::RogAvneraHs { pid: 0x1963 },
    },
    ProtoEntry {
        name: "ASUS ROG Strix Go 2.4",
        vid: 0x0b05,
        pid: 0x18d6,
        usage_page: 0xffff,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::RogAvneraHs { pid: 0x18d6 },
    },
    ProtoEntry {
        name: "ASUS ROG Strix Go 2.4",
        vid: 0x0b05,
        pid: 0x18d7,
        usage_page: 0xffff,
        usage: 0,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::RogAvneraHs { pid: 0x18d7 },
    },
    ProtoEntry {
        name: "CROCIRIS X7",
        vid: 0x36f9,
        pid: 0xaa20,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::CrocirisX7,
    },
    ProtoEntry {
        name: "CROCIRIS X7S",
        vid: 0x36f9,
        pid: 0xaa22,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::CrocirisX7,
    },
    ProtoEntry {
        name: "CROCIRIS Wireless Mouse",
        vid: 0x36f9,
        pid: 0,
        usage_page: 0xff0a,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::CrocirisX7,
    },
    ProtoEntry {
        name: "Delux M618XSD",
        vid: 0x320f,
        pid: 0x221d,
        usage_page: 0xff1c,
        usage: 0x0092,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::DeluxM618,
    },
    ProtoEntry {
        name: "Delux M900 Pro+",
        vid: 0x320f,
        pid: 0x2260,
        usage_page: 0xff1c,
        usage: 0x0092,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::DeluxM618,
    },
    ProtoEntry {
        name: "Delux M900 Pro+",
        vid: 0x320f,
        pid: 0x226d,
        usage_page: 0xff1c,
        usage: 0x0092,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::DeluxM618,
    },
    ProtoEntry {
        name: "Delux M800 / M600 Ultra",
        vid: 0x320f,
        pid: 0x225b,
        usage_page: 0xff1c,
        usage: 0x0092,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::DeluxM618,
    },
    ProtoEntry {
        name: "Delux M800 / M600 Ultra",
        vid: 0x320f,
        pid: 0x225a,
        usage_page: 0xff1c,
        usage: 0x0092,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::DeluxM618,
    },
    ProtoEntry {
        name: "Delux M700 Pro+",
        vid: 0x320f,
        pid: 0x2271,
        usage_page: 0xff1c,
        usage: 0x0092,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::DeluxM618,
    },
    ProtoEntry {
        name: "Delux M800 Ultra",
        vid: 0x320f,
        pid: 0x2289,
        usage_page: 0xff1c,
        usage: 0x0092,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::DeluxM618,
    },
    ProtoEntry {
        name: "Delux M800 Pro",
        vid: 0x248a,
        pid: 0x5b2e,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::DeluxM800,
    },
    ProtoEntry {
        name: "Lenovo Legion M6X Pro",
        vid: 0x17ef,
        pid: 0x61b8,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::LenovoM6xPro { is_8k: false },
    },
    ProtoEntry {
        name: "Lenovo Legion M6X Pro 8K",
        vid: 0x17ef,
        pid: 0x61e0,
        usage_page: 0xff1c,
        usage: 0x0092,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::LenovoM6xPro { is_8k: true },
    },
    ProtoEntry {
        name: "Ninjutso Sora V3",
        vid: 0x093a,
        pid: 0xeb02,
        usage_page: 0xff01,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::NinjutsoV3,
    },
    ProtoEntry {
        name: "Ninjutso Sora V3",
        vid: 0x093a,
        pid: 0xe010,
        usage_page: 0xff01,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::NinjutsoV3,
    },
    ProtoEntry {
        name: "Xiaomi Wireless Mouse 4 Pro",
        vid: 0x2717,
        pid: 0x5110,
        usage_page: 0xffef,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::XiaomiM002 { prefix: 0 },
    },
    ProtoEntry {
        name: "Xiaomi Wireless Mouse 4 Pro",
        vid: 0x2717,
        pid: 0x5111,
        usage_page: 0xffef,
        usage: 0,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::XiaomiM002 { prefix: 1 },
    },
    ProtoEntry {
        name: "CHERRY MW5500",
        vid: 0x046a,
        pid: 0x0133,
        usage_page: 0xff10,
        usage: 0x0001,
        mi: Some(2),
        family: DeviceFamily::Mouse,
        proto: ProtoKind::CherryMw5500,
    },
    ProtoEntry {
        name: "HP Engineer 1 Mouse",
        vid: 0x276d,
        pid: 0x3507,
        usage_page: 0xffb5,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::HpEngineer1,
    },
    ProtoEntry {
        name: "RAWM SA-MH01",
        vid: 0x1915,
        pid: 0x232a,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RawmJson { wired: false },
    },
    ProtoEntry {
        name: "RAWM SA-MH01",
        vid: 0x1915,
        pid: 0x232c,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RawmJson { wired: true },
    },
    ProtoEntry {
        name: "RAWM Wireless Mouse",
        vid: 0x1915,
        pid: 0x232b,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RawmJson { wired: false },
    },
    ProtoEntry {
        name: "RAWM Wireless Mouse",
        vid: 0x1915,
        pid: 0x2328,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RawmJson { wired: false },
    },
    ProtoEntry {
        name: "RAWM Wireless Mouse",
        vid: 0x1915,
        pid: 0x2335,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RawmJson { wired: false },
    },
    ProtoEntry {
        name: "RAWM Wireless Mouse",
        vid: 0x1915,
        pid: 0x2336,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RawmJson { wired: false },
    },
    ProtoEntry {
        name: "RAWM Wireless Mouse",
        vid: 0x1915,
        pid: 0x233b,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RawmJson { wired: false },
    },
    ProtoEntry {
        name: "RAWM Wireless Mouse",
        vid: 0x1915,
        pid: 0x233c,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RawmJson { wired: false },
    },
    ProtoEntry {
        name: "RAWM Wireless Mouse",
        vid: 0x1915,
        pid: 0x2346,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RawmJson { wired: false },
    },
    ProtoEntry {
        name: "RAWM Wireless Mouse",
        vid: 0x1915,
        pid: 0x2347,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RawmJson { wired: false },
    },
    ProtoEntry {
        name: "RAWM Wireless Mouse",
        vid: 0x1915,
        pid: 0x234b,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RawmJson { wired: false },
    },
    ProtoEntry {
        name: "RAWM Wireless Mouse",
        vid: 0x1915,
        pid: 0x2348,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RawmJson { wired: true },
    },
    ProtoEntry {
        name: "RAWM Wireless Mouse",
        vid: 0x1915,
        pid: 0x2349,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RawmJson { wired: true },
    },
    ProtoEntry {
        name: "RAWM Wireless Mouse",
        vid: 0x1915,
        pid: 0x2352,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Mouse,
        proto: ProtoKind::RawmJson { wired: true },
    },
    // ── Logitech G325 LIGHTSPEED（046D:0B21，Centurion 64B）──
    ProtoEntry {
        name: "Logitech G325 LIGHTSPEED",
        vid: 0x046d,
        pid: 0x0b21,
        usage_page: 0xffa0,
        usage: 0x0001,
        mi: None,
        family: DeviceFamily::Headset,
        proto: ProtoKind::LogiG325,
    },
    // ── 华为星跃鼠标 GT 竞技版（CD28S，12D1:10DB）──
    ProtoEntry {
        name: "华为星跃鼠标 GT 竞技版（CD28S）",
        vid: 0x12d1,
        pid: 0x10db,
        usage_page: 0xffb3,
        usage: 0x0001,
        mi: Some(1),
        family: DeviceFamily::Mouse,
        proto: ProtoKind::HuaweiCd28s,
    },
    // ── 外星人 Alienware AW610M（0461:4EC0 / 4E9D）──
    ProtoEntry {
        name: "Alienware AW610M",
        vid: 0x0461,
        pid: 0x4ec0,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: Some(2),
        family: DeviceFamily::Mouse,
        proto: ProtoKind::AlienwareAw610m,
    },
    ProtoEntry {
        name: "Alienware AW610M",
        vid: 0x0461,
        pid: 0x4e9d,
        usage_page: 0xff00,
        usage: 0x0001,
        mi: Some(2),
        family: DeviceFamily::Mouse,
        proto: ProtoKind::AlienwareAw610m,
    },
    // ── 黑爵 AJAZZ AJ200 / 阿斯盾 AUSDOM M05–M06 & G02–G04 鼠标家族（363C，FFA0:0002）──
    ProtoEntry { name: "AUSDOM M06 Pro", vid: 0x363c, pid: 0xea00, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM M06 Pro", vid: 0x363c, pid: 0xea01, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM M05 Pro", vid: 0x363c, pid: 0xea03, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AJAZZ AJ200", vid: 0x363c, pid: 0xed00, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AJAZZ AJ200", vid: 0x363c, pid: 0xed05, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AJAZZ AJ200", vid: 0x363c, pid: 0xed08, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AJAZZ AJ200", vid: 0x363c, pid: 0xed0a, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AJAZZ AJ200", vid: 0x363c, pid: 0xed0c, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AJAZZ AJ200P", vid: 0x363c, pid: 0xed1c, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AJAZZ AJ200", vid: 0x363c, pid: 0xed1e, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AJAZZ AJ200", vid: 0x363c, pid: 0xed26, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AJAZZ AJ200", vid: 0x363c, pid: 0xfc08, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AJAZZ AJ200", vid: 0x363c, pid: 0xfc0a, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AJAZZ AJ200", vid: 0x363c, pid: 0xfc0c, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AJAZZ AJ200P", vid: 0x363c, pid: 0xfc1c, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AJAZZ AJ200", vid: 0x363c, pid: 0xfc1e, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AJAZZ AJ200", vid: 0x363c, pid: 0xfc26, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G03 SE", vid: 0x363c, pid: 0xfd01, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G03 SE", vid: 0x363c, pid: 0xfd02, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G03 GT", vid: 0x363c, pid: 0xfd05, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G03 GT", vid: 0x363c, pid: 0xfd06, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G02", vid: 0x363c, pid: 0xfd07, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G02", vid: 0x363c, pid: 0xfd08, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G02 Max", vid: 0x363c, pid: 0xfd09, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G02 Max", vid: 0x363c, pid: 0xfd0a, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G04 AIR Nearlink", vid: 0x363c, pid: 0xff92, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G04 AIR", vid: 0x363c, pid: 0xff93, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G03 AIR", vid: 0x363c, pid: 0xff94, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G03 AIR", vid: 0x363c, pid: 0xff95, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G03 Pro", vid: 0x363c, pid: 0xff98, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G03 Pro", vid: 0x363c, pid: 0xff99, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G04 Pro", vid: 0x363c, pid: 0xff9a, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G04 Pro", vid: 0x363c, pid: 0xff9b, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G04 Ultra", vid: 0x363c, pid: 0xff9c, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G04 Ultra", vid: 0x363c, pid: 0xff9d, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G03 Ultra", vid: 0x363c, pid: 0xff9e, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "AUSDOM G03 Ultra", vid: 0x363c, pid: 0xff9f, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    // ── SKN Ultra-Link 8K / 京造 JZ M5 / VGN 蜻蜓 3 Turbo & F1 V5 系列（FFC1:0001）──
    ProtoEntry { name: "SKN Ultra-Link 8K", vid: 0x362d, pid: 0xd028, usage_page: 0xffc1, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "京造 JZ M5", vid: 0x362d, pid: 0xd107, usage_page: 0xffc1, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN Dragonfly 3 Turbo", vid: 0x391d, pid: 0x1023, usage_page: 0xffc1, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN Dragonfly 3 Turbo+", vid: 0x391d, pid: 0x1024, usage_page: 0xffc1, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN Dragonfly F1 V5 Turbo", vid: 0x391d, pid: 0x1025, usage_page: 0xffc1, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN Dragonfly F1 V5 Turbo+", vid: 0x391d, pid: 0x1026, usage_page: 0xffc1, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN Dragonfly 3 MINI Turbo", vid: 0x391d, pid: 0x103c, usage_page: 0xffc1, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN Dragonfly 3 MINI Turbo+", vid: 0x391d, pid: 0x103d, usage_page: 0xffc1, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN Dragonfly F1 V5 Air Turbo", vid: 0x391d, pid: 0x1042, usage_page: 0xffc1, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN Dragonfly F1 V5 Air Turbo+", vid: 0x391d, pid: 0x1043, usage_page: 0xffc1, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN Dragonfly 3 RT+", vid: 0x391d, pid: 0x1045, usage_page: 0xffc1, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    // ── 狼蛛 AULA X5 / 昆仑 L5 鼠标（38A6:28FD 由 aula_l9 后端独占，此处不重复认领）──
    ProtoEntry { name: "AULA X5", vid: 0x38a6, pid: 0x28f9, usage_page: 0xffa8, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AulaX5Mouse },
    ProtoEntry { name: "狼蛛昆仑 L5 / L5 Ultra", vid: 0x38a6, pid: 0x2f1a, usage_page: 0xffa8, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AulaX5Mouse },
    // ── 狼蛛 38A6 无线耳机家族（FF90:0001 Report 0x55）──
    ProtoEntry { name: "AULA A7Pro", vid: 0x38a6, pid: 0x0001, usage_page: 0xff90, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::AulaHeadset55 },
    ProtoEntry { name: "AULA G7Pro V2 / A7Max", vid: 0x38a6, pid: 0x001a, usage_page: 0xff90, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::AulaHeadset55 },
    ProtoEntry { name: "AULA G7 V2", vid: 0x38a6, pid: 0x0025, usage_page: 0xff90, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::AulaHeadset55 },
    ProtoEntry { name: "AULA G7Max", vid: 0x38a6, pid: 0x0027, usage_page: 0xff90, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::AulaHeadset55 },
    ProtoEntry { name: "AULA G7L", vid: 0x38a6, pid: 0x0029, usage_page: 0xff90, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::AulaHeadset55 },
    // ── Royal Kludge MG6 Pro 鼠标（2E3C）──
    ProtoEntry { name: "Royal Kludge MG6 Pro", vid: 0x2e3c, pid: 0x00a5, usage_page: 0xfff2, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::RkMg6Mouse },
    ProtoEntry { name: "Royal Kludge MG6 Pro", vid: 0x2e3c, pid: 0x00e5, usage_page: 0xfff2, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::RkMg6Mouse },
    ProtoEntry { name: "Royal Kludge MG6 Pro", vid: 0x2e3c, pid: 0x00a6, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::RkMg6Mouse },
    ProtoEntry { name: "Royal Kludge MG6 Pro", vid: 0x2e3c, pid: 0x00e6, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::RkMg6Mouse },
    // ── LEOBOG GM5 SE 鼠标（248A:5B4A，零写入被动监听）──
    ProtoEntry { name: "LEOBOG GM5 SE", vid: 0x248a, pid: 0x5b4a, usage_page: 0xff05, usage: 0x0001, mi: Some(2), family: DeviceFamily::Mouse, proto: ProtoKind::LeobogGm5Se },
    // ── CHERRY XTRFY M50 Wireless 鼠标（046A:01D3）──
    ProtoEntry { name: "CHERRY XTRFY M50 Wireless", vid: 0x046a, pid: 0x01d3, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::CherryM50 },
    // ── ASUS ROG 无线键盘（避开 src/devices.rs 与 rog_keyboard 独占型号，仅收录其余 6 款）──
    ProtoEntry { name: "ROG Falchion", vid: 0x0b05, pid: 0x193c, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::AsusRogKb { pct_off: 10 } },
    ProtoEntry { name: "ROG Falchion", vid: 0x0b05, pid: 0x193e, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::AsusRogKb { pct_off: 10 } },
    ProtoEntry { name: "ROG Falchion RX Low Profile", vid: 0x0b05, pid: 0x1b04, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::AsusRogKb { pct_off: 10 } },
    ProtoEntry { name: "ROG Claymore II", vid: 0x0b05, pid: 0x196b, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::AsusRogKb { pct_off: 5 } },
    ProtoEntry { name: "ROG Strix Scope II 96 RX Wireless", vid: 0x0b05, pid: 0x1b78, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::AsusRogKb { pct_off: 5 } },
    ProtoEntry { name: "ROG Strix Scope RX TKL Wireless", vid: 0x0b05, pid: 0x1a07, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::AsusRogKb { pct_off: 5 } },
    // ── 雷蛇 FF14 / FF82 无线与有线耳机家族（1532:056C 由 razer_kraken 独占，057A 已在上方登记）──
    ProtoEntry { name: "Razer Barracuda X Chroma", vid: 0x1532, pid: 0x0574, usage_page: 0xff14, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::RazerFf14Headset { domain: 0x80, xbox: false } },
    ProtoEntry { name: "Razer BlackShark V2 HyperSpeed", vid: 0x1532, pid: 0x056e, usage_page: 0xff14, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::RazerFf14Headset { domain: 0x00, xbox: false } },
    ProtoEntry { name: "Razer Kraken V4", vid: 0x1532, pid: 0x056b, usage_page: 0xff14, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::RazerFf14Headset { domain: 0x00, xbox: false } },
    ProtoEntry { name: "Razer Kraken V4 Pro", vid: 0x1532, pid: 0x0567, usage_page: 0xff14, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::RazerFf14Headset { domain: 0x00, xbox: false } },
    ProtoEntry { name: "Razer BlackShark V3 Pro", vid: 0x1532, pid: 0x0576, usage_page: 0xff14, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::RazerFf14Headset { domain: 0x80, xbox: false } },
    ProtoEntry { name: "Razer BlackShark V3", vid: 0x1532, pid: 0x0579, usage_page: 0xff14, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::RazerFf14Headset { domain: 0x80, xbox: false } },
    ProtoEntry { name: "Razer BlackShark V3 Pro PS", vid: 0x1532, pid: 0x101b, usage_page: 0xff14, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::RazerFf14Headset { domain: 0x80, xbox: false } },
    ProtoEntry { name: "Razer BlackShark V3 Pro 2.4G Receiver", vid: 0x1532, pid: 0x0577, usage_page: 0xff14, usage: 0x0001, mi: Some(5), family: DeviceFamily::Headset, proto: ProtoKind::RazerFf14Headset { domain: 0x80, xbox: false } },
    ProtoEntry { name: "Razer BlackShark V3 Pro Xbox 2.4G Receiver", vid: 0x1532, pid: 0x0a55, usage_page: 0xff14, usage: 0x0001, mi: Some(5), family: DeviceFamily::Headset, proto: ProtoKind::RazerFf14Headset { domain: 0x80, xbox: true } },
    ProtoEntry { name: "Razer BlackShark V3 X HyperSpeed", vid: 0x1532, pid: 0x057d, usage_page: 0xff82, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::RazerBsV3xFeature },
    ProtoEntry { name: "Razer BlackShark V3 X HyperSpeed", vid: 0x1532, pid: 0x057c, usage_page: 0xff82, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::RazerBsV3xFeature },
    // ── CHERRY 樱桃无线键盘家族（01E0/01DE/01E4/01E2 由 cherry 后端独占）──
    ProtoEntry { name: "CHERRY XTRFY K63W Pro", vid: 0x046a, pid: 0x0144, usage_page: 0xff1c, usage: 0x0092, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::CherryFf1cKb { variant: 0 } },
    ProtoEntry { name: "CHERRY MX 2.0S Wireless", vid: 0x046a, pid: 0x01ac, usage_page: 0xff1c, usage: 0x0092, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::CherryFf1cKb { variant: 1 } },
    ProtoEntry { name: "CHERRY MX 3.0S Wireless", vid: 0x046a, pid: 0x00ea, usage_page: 0xff1c, usage: 0x0092, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::CherryFf1cKb { variant: 2 } },
    ProtoEntry { name: "CHERRY MX 3.0S Wireless", vid: 0x046a, pid: 0x00e3, usage_page: 0xff1c, usage: 0x0092, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::CherryFf1cKb { variant: 2 } },
    ProtoEntry { name: "CHERRY MX 8.2 Xaga", vid: 0x046a, pid: 0x01c3, usage_page: 0xff1c, usage: 0x0092, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::CherryFf1cKb { variant: 2 } },
    ProtoEntry { name: "CHERRY MX 3.0S Pokemon", vid: 0x046a, pid: 0x01cf, usage_page: 0xff1c, usage: 0x0092, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::CherryFf1cKb { variant: 2 } },
    ProtoEntry { name: "CHERRY MX 8.3", vid: 0x046a, pid: 0x01da, usage_page: 0xff1c, usage: 0x0092, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::CherryFf1cKb { variant: 2 } },
    ProtoEntry { name: "CHERRY MX 8.3", vid: 0x046a, pid: 0x01db, usage_page: 0xff1c, usage: 0x0092, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::CherryFf1cKb { variant: 2 } },
    // ── Akko / AJAZZ AK992（FF1C:0092 Report 0x04）──
    ProtoEntry { name: "Akko V9 MAX", vid: 0x38ee, pid: 0x0024, usage_page: 0xff1c, usage: 0x0092, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AkkoFf1c1a },
    ProtoEntry { name: "Akko / Wobkey 2.4G", vid: 0x38ee, pid: 0x000f, usage_page: 0xff1c, usage: 0x0092, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::AkkoFf1c1a },
    ProtoEntry { name: "AJAZZ AK992", vid: 0x320f, pid: 0x50c3, usage_page: 0xff1c, usage: 0x0092, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::AkkoFf1c1a },
    // ── 西伯利亚 XIBERIA 无线耳机家族（36F9:F002 由 xiberia 后端独占）──
    ProtoEntry { name: "XIBERIA Wireless Headset", vid: 0x36f9, pid: 0xc001, usage_page: 0xff90, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::Xiberia55 },
    ProtoEntry { name: "XIBERIA T7", vid: 0x36f9, pid: 0xf008, usage_page: 0xff90, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::Xiberia55 },
    ProtoEntry { name: "XIBERIA K03S", vid: 0x36f9, pid: 0xf016, usage_page: 0xff90, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::XiberiaK03s },
    ProtoEntry { name: "XIBERIA K03S", vid: 0x10d6, pid: 0x4801, usage_page: 0xff90, usage: 0x0001, mi: Some(0), family: DeviceFamily::Headset, proto: ProtoKind::XiberiaK03s },
    ProtoEntry { name: "XIBERIA T10", vid: 0x36f9, pid: 0xf001, usage_page: 0xff90, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::Xiberia55 },
    ProtoEntry { name: "XIBERIA S21GS", vid: 0x36f9, pid: 0xf039, usage_page: 0xff90, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::Xiberia55 },
    ProtoEntry { name: "XIBERIA K03S", vid: 0x36f9, pid: 0xc009, usage_page: 0xff90, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::Xiberia55 },
    // ── VGN 蜻蜓 F1 V2 Extreme / Falcon 3 Extreme 系列（FFA0:0002，33B/64B 双兼容）──
    ProtoEntry { name: "VGN Dragonfly F1 V2 Extreme", vid: 0x391d, pid: 0x101b, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::VgnLdms },
    ProtoEntry { name: "VGN Dragonfly F1 V2 Extreme", vid: 0x391d, pid: 0x1a18, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::VgnLdms },
    ProtoEntry { name: "VGN Falcon 3 Extreme", vid: 0x391d, pid: 0x102e, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::VgnLdms },
    ProtoEntry { name: "VGN Falcon 3 Extreme", vid: 0x391d, pid: 0x1a2a, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::VgnLdms },
    ProtoEntry { name: "VGN Falcon 3 Extreme+", vid: 0x391d, pid: 0x1037, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::VgnLdms },
    ProtoEntry { name: "VGN Falcon 3 Extreme+", vid: 0x391d, pid: 0x1a29, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::VgnLdms },
    // ── SAVAGE SG5 / SG6 / SG7 Pro 鼠标家族（38C4）──
    ProtoEntry { name: "SAVAGE SG5/SG6/SG7 Pro", vid: 0x38c4, pid: 0xc795, usage_page: 0xff02, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::SavageSg },
    ProtoEntry { name: "SAVAGE SG5 Pro", vid: 0x38c4, pid: 0xc746, usage_page: 0xff02, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::SavageSg },
    ProtoEntry { name: "SAVAGE SG6 Pro", vid: 0x38c4, pid: 0xc747, usage_page: 0xff02, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::SavageSg },
    ProtoEntry { name: "SAVAGE SG7 Pro", vid: 0x38c4, pid: 0xc748, usage_page: 0xff02, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::SavageSg },
    ProtoEntry { name: "SAVAGE SG5 Ultra Dock", vid: 0x38c4, pid: 0xc750, usage_page: 0xff02, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::SavageSg },
    // ── IPI 雾（Bytech Mouse Uni，372E:10F9 / 10F8）──
    ProtoEntry { name: "IPI 雾", vid: 0x372e, pid: 0x10f9, usage_page: 0xff04, usage: 0x0001, mi: Some(3), family: DeviceFamily::Mouse, proto: ProtoKind::BytechMouseUni },
    ProtoEntry { name: "IPI 雾", vid: 0x372e, pid: 0x10f8, usage_page: 0xff04, usage: 0x0001, mi: Some(3), family: DeviceFamily::Mouse, proto: ProtoKind::BytechMouseUni },
    // ── 攻击鲨 X98 / 黑爵 AK820 Max Plus / 狼途 T75（1A2C:8FFF 由 langtu 后端独占）──
    ProtoEntry { name: "Attack Shark X98", vid: 0x1a2c, pid: 0xa034, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::LangtuAa55 },
    ProtoEntry { name: "AJAZZ AK820 Max Plus", vid: 0x1a2c, pid: 0xa036, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::LangtuAa55 },
    ProtoEntry { name: "LANGTU T75", vid: 0x1a2c, pid: 0xa071, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::LangtuAa55 },
    // ── EWEADN 372E Beiyin 2.4G 接收器家族（372E:1026 由 eweadn_s9pro 后端独占）──
    ProtoEntry { name: "EWEADN 2.4G 鼠标", vid: 0x372e, pid: 0x1027, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "EWEADN 2.4G 鼠标", vid: 0x372e, pid: 0x1029, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "EWEADN 2.4G 鼠标", vid: 0x372e, pid: 0x103d, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "EWEADN 2.4G 鼠标", vid: 0x372e, pid: 0x105e, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "EWEADN 2.4G 鼠标", vid: 0x372e, pid: 0x106e, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "EWEADN 2.4G 鼠标", vid: 0x372e, pid: 0x107b, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "EWEADN 2.4G 鼠标", vid: 0x372e, pid: 0x107c, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "EWEADN 2.4G 鼠标", vid: 0x372e, pid: 0x108a, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "EWEADN 2.4G 鼠标", vid: 0x372e, pid: 0x108d, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    // ── 融源 F7 校验和键盘扩展（避开 ndiy_n1 5045 与 gearhub 4026/402d）──
    ProtoEntry { name: "AJAZZ AK870", vid: 0x3151, pid: 0x4011, usage_page: 0xffff, usage: 0x0002, mi: Some(2), family: DeviceFamily::Keyboard, proto: ProtoKind::RongYuanF7 },
    ProtoEntry { name: "CAROTMAS Mars68", vid: 0x3151, pid: 0x502b, usage_page: 0xffff, usage: 0x0002, mi: Some(2), family: DeviceFamily::Keyboard, proto: ProtoKind::RongYuanF7 },
    ProtoEntry { name: "ZAP68", vid: 0x3151, pid: 0x502f, usage_page: 0xffff, usage: 0x0002, mi: Some(2), family: DeviceFamily::Keyboard, proto: ProtoKind::RongYuanF7 },
    ProtoEntry { name: "MonsGeek M2 V5 HE", vid: 0x3151, pid: 0x5038, usage_page: 0xffff, usage: 0x0002, mi: Some(2), family: DeviceFamily::Keyboard, proto: ProtoKind::RongYuanF7 },
    ProtoEntry { name: "VGN Neon75 Air", vid: 0x391d, pid: 0x2a05, usage_page: 0xffff, usage: 0x0002, mi: Some(2), family: DeviceFamily::Keyboard, proto: ProtoKind::RongYuanF7 },
    ProtoEntry { name: "VGN Neon75 Turbo", vid: 0x391d, pid: 0x2a07, usage_page: 0xffff, usage: 0x0002, mi: Some(2), family: DeviceFamily::Keyboard, proto: ProtoKind::RongYuanF7 },
    ProtoEntry { name: "VGN Neon75 Extreme", vid: 0x3151, pid: 0x5055, usage_page: 0xffff, usage: 0x0002, mi: Some(2), family: DeviceFamily::Keyboard, proto: ProtoKind::RongYuanF7 },
    // ── 其他高装机量单品（机械师 L7 Air / Keychron Nape Pro / Raigor / HS6219 / 杜伽 K330W / Bytech 916 / Sony Gold·Platinum）──
    ProtoEntry { name: "MACHENIKE L7 Air 1K", vid: 0x320f, pid: 0x226f, usage_page: 0xff1c, usage: 0x0092, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::MachenikeL7Air },
    ProtoEntry { name: "Keychron Nape Pro", vid: 0x3434, pid: 0x0440, usage_page: 0xff60, usage: 0x0061, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::KeychronNapePro },
    ProtoEntry { name: "2.4G 无线鼠标（1EA7）", vid: 0x1ea7, pid: 0x0066, usage_page: 0xffb5, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::RaigorB5 },
    ProtoEntry { name: "Inphic 2.4G Mouse", vid: 0x32c2, pid: 0x0064, usage_page: 0xffb5, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::RaigorB5 },
    ProtoEntry { name: "2.4G 无线鼠标（32C2）", vid: 0x32c2, pid: 0x0066, usage_page: 0xffb5, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::RaigorB5 },
    ProtoEntry { name: "2.4G 无线鼠标（HS6219）", vid: 0x32c2, pid: 0x0027, usage_page: 0xff0f, usage: 0x0001, mi: Some(2), family: DeviceFamily::Mouse, proto: ProtoKind::Hs6219 },
    ProtoEntry { name: "DURGOD K330W", vid: 0x2f68, pid: 0x8041, usage_page: 0xffc2, usage: 0x0002, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::DurgodK330w },
    ProtoEntry { name: "VGN N75 V2", vid: 0x391d, pid: 0x2003, usage_page: 0xff02, usage: 0x0002, mi: Some(1), family: DeviceFamily::Keyboard, proto: ProtoKind::Bytech916Feature { has_charging: true } },
    ProtoEntry { name: "银雕 YD-Y95", vid: 0x258a, pid: 0x019d, usage_page: 0xff02, usage: 0x0002, mi: Some(1), family: DeviceFamily::Keyboard, proto: ProtoKind::Bytech916Feature { has_charging: false } },
    ProtoEntry { name: "Sony Wireless Stereo Headset (Gold)", vid: 0x12ba, pid: 0x0035, usage_page: 0xff01, usage: 0x0020, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::SonyPulse3D },
    ProtoEntry { name: "Sony Platinum Wireless Headset", vid: 0x12ba, pid: 0x0050, usage_page: 0xff01, usage: 0x0020, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::SonyPulse3D },
    // ── 第三批上游适配：复用既有协议模板（Audeze Maxwell 2 / ROG 无线耳机 / 赛睿 Nova Pro Omni / Jabra / 机械师 L8 Max / ATK HECHI / VGN KC2 / CHERRY / C-Media 55）──
    ProtoEntry { name: "Audeze Maxwell 2", vid: 0x3329, pid: 0x4b29, usage_page: 0xff13, usage: 0x0001, mi: Some(5), family: DeviceFamily::Headset, proto: ProtoKind::AudezeMaxwell },
    ProtoEntry { name: "Audeze Maxwell 2 (Xbox)", vid: 0x3329, pid: 0x4b28, usage_page: 0xff13, usage: 0x0001, mi: Some(5), family: DeviceFamily::Headset, proto: ProtoKind::AudezeMaxwell },
    ProtoEntry { name: "Audeze Maxwell 2 ANC", vid: 0x3329, pid: 0x4ba9, usage_page: 0xff13, usage: 0x0001, mi: Some(5), family: DeviceFamily::Headset, proto: ProtoKind::AudezeMaxwell },
    ProtoEntry { name: "ASUS ROG Delta II", vid: 0x0b05, pid: 0x1afa, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::RogPelta },
    ProtoEntry { name: "ASUS ROG Delta II KJP", vid: 0x0b05, pid: 0x1d41, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::RogPelta },
    ProtoEntry { name: "ASUS ROG Pelta (USB)", vid: 0x0b05, pid: 0x1b82, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::RogPelta },
    ProtoEntry { name: "ASUS ROG Cetra SpeedNova", vid: 0x0b05, pid: 0x1ad3, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::RogPelta },
    ProtoEntry { name: "SteelSeries Arctis Nova Pro Omni", vid: 0x1038, pid: 0x2290, usage_page: 0xffc0, usage: 0x0001, mi: Some(3), family: DeviceFamily::Headset, proto: ProtoKind::SteelSeriesNovaElite },
    ProtoEntry { name: "Jabra Link 390", vid: 0x0b0e, pid: 0x2e50, usage_page: 0xff00, usage: 0x0005, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JabraGnp { addr: 0x04 } },
    ProtoEntry { name: "Jabra Link 390", vid: 0x0b0e, pid: 0x2e51, usage_page: 0xff00, usage: 0x0005, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JabraGnp { addr: 0x04 } },
    ProtoEntry { name: "Jabra Link 390", vid: 0x0b0e, pid: 0x2e56, usage_page: 0xff00, usage: 0x0005, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JabraGnp { addr: 0x04 } },
    ProtoEntry { name: "Jabra Evolve2 65 Flex", vid: 0x0b0e, pid: 0x2517, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JabraGnp { addr: 0x08 } },
    ProtoEntry { name: "Jabra Evolve2 65 Flex", vid: 0x0b0e, pid: 0x2518, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JabraGnp { addr: 0x08 } },
    ProtoEntry { name: "Jabra Evolve2 65 Flex", vid: 0x0b0e, pid: 0x2519, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JabraGnp { addr: 0x08 } },
    ProtoEntry { name: "Jabra Evolve3 75", vid: 0x0b0e, pid: 0x2546, usage_page: 0xff00, usage: 0x0005, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JabraGnp { addr: 0x08 } },
    ProtoEntry { name: "Jabra Evolve3 75", vid: 0x0b0e, pid: 0x2547, usage_page: 0xff00, usage: 0x0005, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JabraGnp { addr: 0x08 } },
    ProtoEntry { name: "Jabra Evolve3 75", vid: 0x0b0e, pid: 0x2548, usage_page: 0xff00, usage: 0x0005, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JabraGnp { addr: 0x08 } },
    ProtoEntry { name: "MACHENIKE L8 Max (USB)", vid: 0x369b, pid: 0x0043, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::MachenikeIton { prefer_50: true } },
    ProtoEntry { name: "MACHENIKE L8 Max", vid: 0x369b, pid: 0x0044, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::MachenikeIton { prefer_50: true } },
    ProtoEntry { name: "ATK A9 PRO MAX 8K", vid: 0x373b, pid: 0x1196, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "ATK HECHI 1K Mouse", vid: 0x373b, pid: 0x1148, usage_page: 0xffa0, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AjazzHechi363c },
    ProtoEntry { name: "VGN 蜻蜓 3 Turbo", vid: 0x391d, pid: 0x1a20, usage_page: 0xffc1, usage: 0x0001, mi: Some(1), family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN 蜻蜓 3 Turbo+", vid: 0x391d, pid: 0x1a21, usage_page: 0xffc1, usage: 0x0001, mi: Some(1), family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN 蜻蜓 F1 V5 Turbo", vid: 0x391d, pid: 0x1a22, usage_page: 0xffc1, usage: 0x0001, mi: Some(1), family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN 蜻蜓 F1 V5 Turbo+", vid: 0x391d, pid: 0x1a23, usage_page: 0xffc1, usage: 0x0001, mi: Some(1), family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN 蜻蜓 3 MINI Turbo", vid: 0x391d, pid: 0x1a35, usage_page: 0xffc1, usage: 0x0001, mi: Some(1), family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN 蜻蜓 3 MINI Turbo+", vid: 0x391d, pid: 0x1a36, usage_page: 0xffc1, usage: 0x0001, mi: Some(1), family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN 蜻蜓 F1 V5 Air Turbo", vid: 0x391d, pid: 0x1a3b, usage_page: 0xffc1, usage: 0x0001, mi: Some(1), family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN 蜻蜓 F1 V5 Air Turbo+", vid: 0x391d, pid: 0x1a3c, usage_page: 0xffc1, usage: 0x0001, mi: Some(1), family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN 蜻蜓 3 RT+", vid: 0x391d, pid: 0x1a3e, usage_page: 0xffc1, usage: 0x0001, mi: Some(2), family: DeviceFamily::Mouse, proto: ProtoKind::SknUltraLink8k },
    ProtoEntry { name: "VGN 蜻蜓 F1 V2 Pro+", vid: 0x391d, pid: 0x1a37, usage_page: 0xff04, usage: 0x0001, mi: Some(1), family: DeviceFamily::Mouse, proto: ProtoKind::BytechMouseUni },
    ProtoEntry { name: "iKF-V11 Max", vid: 0x0d8c, pid: 0x0334, usage_page: 0xff02, usage: 0x0002, mi: Some(3), family: DeviceFamily::Headset, proto: ProtoKind::AulaHeadset55 },
    ProtoEntry { name: "TAIDU THS326", vid: 0x0d8c, pid: 0x035b, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::AulaHeadset55 },
    ProtoEntry { name: "CHERRY MX 8.2 TKL Wireless", vid: 0x046a, pid: 0x00ec, usage_page: 0xff1c, usage: 0x0092, mi: Some(0), family: DeviceFamily::Keyboard, proto: ProtoKind::CherryFf1cKb { variant: 3 } },
    ProtoEntry { name: "CHERRY PIXIU98", vid: 0x046a, pid: 0x01e8, usage_page: 0xff1c, usage: 0x0092, mi: Some(1), family: DeviceFamily::Keyboard, proto: ProtoKind::CherryFf1cKb { variant: 3 } },
    // ── 第三批上游适配：索尼 INZONE Mouse-A / 罗技 Centurion 0x50 & F2 / HyperX Stinger Core ──
    ProtoEntry { name: "Sony INZONE Mouse-A (USB)", vid: 0x054c, pid: 0x0fae, usage_page: 0xff00, usage: 0x0001, mi: Some(2), family: DeviceFamily::Mouse, proto: ProtoKind::SonyInzoneMouse { dongle: false } },
    ProtoEntry { name: "Sony INZONE Mouse-A", vid: 0x054c, pid: 0x0faf, usage_page: 0xff90, usage: 0xff00, mi: Some(2), family: DeviceFamily::Mouse, proto: ProtoKind::SonyInzoneMouse { dongle: true } },
    ProtoEntry { name: "Logitech G522 LIGHTSPEED", vid: 0x046d, pid: 0x0b18, usage_page: 0xffa0, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::LogiCenturion50 },
    ProtoEntry { name: "Logitech PRO X 3 LIGHTSPEED", vid: 0x046d, pid: 0x0b45, usage_page: 0xffa0, usage: 0x0001, mi: Some(3), family: DeviceFamily::Headset, proto: ProtoKind::LogiCenturion50 },
    ProtoEntry { name: "Logitech G735", vid: 0x046d, pid: 0x0ad8, usage_page: 0xff03, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::LogiF2Headset },
    ProtoEntry { name: "ASTRO A30", vid: 0x9886, pid: 0x0062, usage_page: 0xff03, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::LogiF2Headset },
    ProtoEntry { name: "HyperX Cloud Stinger Core Wireless DTS", vid: 0x03f0, pid: 0x0a8e, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HyperxStingerCore { cloud_core: false, hp_retry: true } },
    ProtoEntry { name: "HyperX Cloud Stinger Core Wireless DTS", vid: 0x03f0, pid: 0x0a93, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HyperxStingerCore { cloud_core: false, hp_retry: true } },
    ProtoEntry { name: "HyperX Cloud Stinger Core Wireless", vid: 0x03f0, pid: 0x0b93, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HyperxStingerCore { cloud_core: false, hp_retry: true } },
    ProtoEntry { name: "HyperX Cloud Stinger Core Wireless DTS", vid: 0x0951, pid: 0x170b, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HyperxStingerCore { cloud_core: false, hp_retry: false } },
    ProtoEntry { name: "HyperX Cloud Stinger Core Wireless", vid: 0x0951, pid: 0x1713, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HyperxStingerCore { cloud_core: false, hp_retry: true } },
    ProtoEntry { name: "HyperX Cloud Core Wireless", vid: 0x0951, pid: 0x173f, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HyperxStingerCore { cloud_core: true, hp_retry: false } },
    ProtoEntry { name: "HyperX Cloud Core Wireless", vid: 0x0951, pid: 0x1740, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HyperxStingerCore { cloud_core: true, hp_retry: false } },
    // ── 第三批上游适配：ATK 星闪 & HFD / 小米 4 Pro / 达尔优 HS / 北通宙斯 2 / Ninjutso Sora V2 ──
    ProtoEntry { name: "ATK X1 NearLink", vid: 0x373b, pid: 0x108c, usage_page: 0xffb2, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AtkNearlink { report_id: 0x05 } },
    ProtoEntry { name: "ATK F1 NearLink", vid: 0x373b, pid: 0x1179, usage_page: 0xffb2, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AtkNearlink { report_id: 0x05 } },
    ProtoEntry { name: "ATK X1 NearLink (USB)", vid: 0x373b, pid: 0x108b, usage_page: 0xffb2, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AtkNearlink { report_id: 0x04 } },
    ProtoEntry { name: "ATK F1 NearLink (USB)", vid: 0x373b, pid: 0x1156, usage_page: 0xffb2, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AtkNearlink { report_id: 0x04 } },
    ProtoEntry { name: "ATK A9 Ultimate NearLink (USB)", vid: 0x373b, pid: 0x11b5, usage_page: 0xffb2, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AtkNearlink { report_id: 0x04 } },
    ProtoEntry { name: "ATK A98", vid: 0x373b, pid: 0x114e, usage_page: 0xff60, usage: 0x0061, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::AtkHfdKeyboard },
    ProtoEntry { name: "Xiaomi 无线鼠标 4 Pro", vid: 0x2717, pid: 0x50fc, usage_page: 0xff03, usage: 0x0000, mi: Some(2), family: DeviceFamily::Mouse, proto: ProtoKind::XiaomiMouseM001 },
    ProtoEntry { name: "Dareu A980 Pro", vid: 0x260d, pid: 0x1131, usage_page: 0x000c, usage: 0x0001, mi: Some(1), family: DeviceFamily::Mouse, proto: ProtoKind::DareuHsFeature { rid: 0x0a, target_slot: 0x10 } },
    ProtoEntry { name: "Dareu A980 Pro (USB)", vid: 0x260d, pid: 0x1148, usage_page: 0x000c, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::DareuHsFeature { rid: 0x0a, target_slot: 0x00 } },
    ProtoEntry { name: "Dareu 2.4G Keyboard", vid: 0x260d, pid: 0x0037, usage_page: 0x000c, usage: 0x0001, mi: Some(3), family: DeviceFamily::Keyboard, proto: ProtoKind::DareuHsFeature { rid: 0x00, target_slot: 0x10 } },
    ProtoEntry { name: "Dareu EK75 Pro", vid: 0x260d, pid: 0x0042, usage_page: 0x000c, usage: 0x0001, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::DareuHsFeature { rid: 0x0a, target_slot: 0x10 } },
    ProtoEntry { name: "北通宙斯 2 (BTP-T9)", vid: 0x20bc, pid: 0x5073, usage_page: 0xff00, usage: 0x0002, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BetopT9Passive },
    ProtoEntry { name: "北通宙斯 2 (BTP-T9)", vid: 0x20bc, pid: 0x5073, usage_page: 0x00ff, usage: 0x0002, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BetopT9Passive },
    ProtoEntry { name: "北通宙斯 2 (BTP-T9)", vid: 0x20bc, pid: 0x5075, usage_page: 0xff00, usage: 0x0002, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BetopT9Passive },
    ProtoEntry { name: "北通宙斯 2 (BTP-T9)", vid: 0x20bc, pid: 0x5075, usage_page: 0x00ff, usage: 0x0002, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BetopT9Passive },
    ProtoEntry { name: "Ninjutso Sora V2", vid: 0x1915, pid: 0xae1c, usage_page: 0xffa0, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::NinjutsoLegacy { compact: false } },
    ProtoEntry { name: "Ninjutso Sora V2", vid: 0x1915, pid: 0xae11, usage_page: 0xffa0, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::NinjutsoLegacy { compact: false } },
    ProtoEntry { name: "Ninjutso Sora V2", vid: 0x1915, pid: 0xae12, usage_page: 0xffa0, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::NinjutsoLegacy { compact: false } },
    ProtoEntry { name: "Ninjutso Sora V2", vid: 0x1915, pid: 0xae13, usage_page: 0xffa0, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::NinjutsoLegacy { compact: false } },
    ProtoEntry { name: "Ninjutso Sora V2", vid: 0x1915, pid: 0xae14, usage_page: 0xffa0, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::NinjutsoLegacy { compact: false } },
    ProtoEntry { name: "Ninjutso Sora V2", vid: 0x1915, pid: 0xae15, usage_page: 0xffa0, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::NinjutsoLegacy { compact: false } },
    ProtoEntry { name: "Ninjutso Sora V2", vid: 0x1915, pid: 0xae16, usage_page: 0xffa0, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::NinjutsoLegacy { compact: false } },
    ProtoEntry { name: "Ninjutso Sora V2 8K", vid: 0x1915, pid: 0xae8a, usage_page: 0xffa0, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::NinjutsoLegacy { compact: true } },
    ProtoEntry { name: "Ninjutso Sora V2 8K", vid: 0x1915, pid: 0xae8c, usage_page: 0xffa0, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::NinjutsoLegacy { compact: true } },
    // Sprime PM1（与 Sora V2 共享 05 15 32B Feature 状态协议）
    ProtoEntry { name: "Sprime PM1 (USB)", vid: 0x1915, pid: 0xac11, usage_page: 0xffa0, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::NinjutsoLegacy { compact: false } },
    ProtoEntry { name: "Sprime PM1 (USB)", vid: 0x1915, pid: 0xac12, usage_page: 0xffa0, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::NinjutsoLegacy { compact: false } },
    ProtoEntry { name: "Sprime PM1 (USB)", vid: 0x1915, pid: 0xac13, usage_page: 0xffa0, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::NinjutsoLegacy { compact: false } },
    ProtoEntry { name: "Sprime PM1", vid: 0x1915, pid: 0xac1c, usage_page: 0xffa0, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::NinjutsoLegacy { compact: false } },
    ProtoEntry { name: "Sprime PM1", vid: 0x1915, pid: 0xad8c, usage_page: 0xffa0, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::NinjutsoLegacy { compact: false } },
    // ── 第三批上游适配：黑爵 AJ179 NLP / 狼途 M8LED / 机械师 L7 Mix / Lunafury / 达摩鲨 M3 / iKBC / iKF / Akko YZW / DARKRIM / VGN 周听 / 血手幽灵 R72 ──
    ProtoEntry { name: "AJAZZ AJ179 NLP (NearLink)", vid: 0x7768, pid: 0x642e, usage_page: 0xffb2, usage: 0x0001, mi: Some(1), family: DeviceFamily::Mouse, proto: ProtoKind::AjazzAj179Nlp },
    ProtoEntry { name: "狼途 M8LED PRO", vid: 0xb6a4, pid: 0x40c1, usage_page: 0xff01, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::LangtuM8Led { sxs_w910: false } },
    ProtoEntry { name: "SXS W910", vid: 0xb6a4, pid: 0x4101, usage_page: 0xff01, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::LangtuM8Led { sxs_w910: true } },
    ProtoEntry { name: "Machenike L7 Mix", vid: 0x248a, pid: 0xff4c, usage_page: 0x008c, usage: 0x0001, mi: Some(1), family: DeviceFamily::Mouse, proto: ProtoKind::MachenikeL7Mix { cable: false } },
    ProtoEntry { name: "Machenike L7 Mix (USB)", vid: 0x248a, pid: 0xff4e, usage_page: 0x008c, usage: 0x0001, mi: Some(2), family: DeviceFamily::Mouse, proto: ProtoKind::MachenikeL7Mix { cable: true } },
    ProtoEntry { name: "Lunafury LUNA33 8K", vid: 0x373e, pid: 0x0033, usage_page: 0xffff, usage: 0x0000, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::LunafuryXvi },
    ProtoEntry { name: "Lunafury TYPE33EVO", vid: 0x373e, pid: 0x0084, usage_page: 0xffff, usage: 0x0000, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::LunafuryXvi },
    ProtoEntry { name: "由刃 破荒零 PONG ZERO 8K", vid: 0x373e, pid: 0x0086, usage_page: 0xffff, usage: 0x0000, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::LunafuryXvi },
    ProtoEntry { name: "Darmoshark 2.4G Mouse", vid: 0x248a, pid: 0xff30, usage_page: 0x008c, usage: 0x0001, mi: Some(1), family: DeviceFamily::Mouse, proto: ProtoKind::DarmosharkM3Telink },
    ProtoEntry { name: "iKBC W200 / W210", vid: 0x1a81, pid: 0x1202, usage_page: 0xff02, usage: 0x0002, mi: Some(1), family: DeviceFamily::Keyboard, proto: ProtoKind::Ikbc1a81 },
    ProtoEntry { name: "iKF-V11 Pro 2.0", vid: 0x38b1, pid: 0x3419, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::IkfLinkCodec },
    ProtoEntry { name: "iKF Wireless Headset", vid: 0x38b1, pid: 0x3412, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::IkfLinkCodec },
    ProtoEntry { name: "Akko / 御斧 Y98 / 达摩鲨 K7 Pro", vid: 0x25a7, pid: 0x2420, usage_page: 0x0001, usage: 0x0006, mi: Some(0), family: DeviceFamily::Keyboard, proto: ProtoKind::AkkoYzw },
    ProtoEntry { name: "DARKRIM SHADOW", vid: 0x3654, pid: 0x6901, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::DarkrimShadow },
    ProtoEntry { name: "VGN ZHOU", vid: 0x372e, pid: 0x10bb, usage_page: 0x000c, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::VgnZhou55 },
    ProtoEntry { name: "Lomz Clear W", vid: 0x2b0d, pid: 0x0168, usage_page: 0xffff, usage: 0x0000, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::VgnZhou55 },
    ProtoEntry { name: "血手幽灵 R72 Pro Duo（充电基站）", vid: 0x1956, pid: 0x3064, usage_page: 0xff02, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::BloodyR72Direct },
    ProtoEntry { name: "血手幽灵 R72 Pro Duo", vid: 0x1956, pid: 0x3031, usage_page: 0xff02, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::BloodyR72Direct },
    // ── 第三批上游适配：VGN V4 直连 / PMO USB / 定向单品协议 ──
    ProtoEntry { name: "VGN V98Pro V4 (USB)", vid: 0x391d, pid: 0x200b, usage_page: 0xff60, usage: 0x0061, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::VgnV4Direct },
    ProtoEntry { name: "VGN V98Pro V4 (USB)", vid: 0x391d, pid: 0x200c, usage_page: 0xff60, usage: 0x0061, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::VgnV4Direct },
    ProtoEntry { name: "VGN V98Pro V4 TIMI (USB)", vid: 0x391d, pid: 0x201c, usage_page: 0xff60, usage: 0x0061, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::VgnV4Direct },
    ProtoEntry { name: "VGN V87Pro V2", vid: 0x391d, pid: 0x2a06, usage_page: 0xff60, usage: 0x0061, mi: Some(3), family: DeviceFamily::Keyboard, proto: ProtoKind::VgnV4Direct },
    ProtoEntry { name: "GravaStar Mercury K98 PRO", vid: 0x372e, pid: 0x10fe, usage_page: 0xff60, usage: 0x0061, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::VgnV4Direct },
    ProtoEntry { name: "LEOBOG Hi87 Pro / EWEADN X98 Pro", vid: 0x258a, pid: 0x02d7, usage_page: 0xff60, usage: 0x0061, mi: Some(3), family: DeviceFamily::Keyboard, proto: ProtoKind::VgnV4Direct },
    ProtoEntry { name: "PMO Aurora 80", vid: 0x36b0, pid: 0x3004, usage_page: 0xff60, usage: 0x0061, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::PmoRdrKeyboard },
    ProtoEntry { name: "PMO Wave75", vid: 0x36b0, pid: 0x3009, usage_page: 0xff60, usage: 0x0061, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::PmoRdrKeyboard },
    ProtoEntry { name: "PMO 80", vid: 0x36b0, pid: 0x3012, usage_page: 0xff60, usage: 0x0061, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::PmoRdrKeyboard },
    ProtoEntry { name: "PMO P75", vid: 0x36b0, pid: 0x302b, usage_page: 0xff60, usage: 0x0061, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::PmoRdrKeyboard },
    ProtoEntry { name: "AULA V5Pro", vid: 0x0738, pid: 0xa0af, usage_page: 0xff00, usage: 0xff00, mi: Some(2), family: DeviceFamily::Mouse, proto: ProtoKind::AulaV5Pro },
    ProtoEntry { name: "DaiLing G4", vid: 0x3654, pid: 0x4255, usage_page: 0xff02, usage: 0x0002, mi: Some(3), family: DeviceFamily::Headset, proto: ProtoKind::DailingG4 },
    ProtoEntry { name: "SAVAGE TR50", vid: 0x36eb, pid: 0x1074, usage_page: 0x008c, usage: 0x0001, mi: Some(3), family: DeviceFamily::Headset, proto: ProtoKind::SavageTr50 },
    ProtoEntry { name: "VGN Dragonfly King", vid: 0x372e, pid: 0x10ad, usage_page: 0xff10, usage: 0x0010, mi: Some(2), family: DeviceFamily::Mouse, proto: ProtoKind::VgnKing },
    ProtoEntry { name: "AJAZZ 8K", vid: 0x997c, pid: 0x7003, usage_page: 0xff10, usage: 0x0010, mi: Some(2), family: DeviceFamily::Mouse, proto: ProtoKind::Ajazz997c },
    ProtoEntry { name: "VGN 蜻蜓 F1 V2 SE+", vid: 0x391d, pid: 0x1a2e, usage_page: 0xff04, usage: 0x0001, mi: Some(1), family: DeviceFamily::Mouse, proto: ProtoKind::BytechUni21 },
    ProtoEntry { name: "Scyrox V12L", vid: 0x395a, pid: 0x0004, usage_page: 0xff00, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::ScyroxV12 },
    ProtoEntry { name: "Scyrox V12M", vid: 0x395a, pid: 0x0006, usage_page: 0xff00, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::ScyroxV12 },
    ProtoEntry { name: "Scyrox V12M Ultra", vid: 0x395a, pid: 0x000a, usage_page: 0xff00, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::ScyroxV12 },
    ProtoEntry { name: "Scyrox V8s", vid: 0x395a, pid: 0x000e, usage_page: 0xff00, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::ScyroxV12 },
    ProtoEntry { name: "MicLink AiMouse", vid: 0x248a, pid: 0x60ab, usage_page: 0xff91, usage: 0x0000, mi: Some(2), family: DeviceFamily::Mouse, proto: ProtoKind::MicLinkAiMouse },
    ProtoEntry { name: "NUT108 2.4G", vid: 0x342d, pid: 0xe554, usage_page: 0xff60, usage: 0x0061, mi: Some(2), family: DeviceFamily::Keyboard, proto: ProtoKind::Nut108SignalRgb },
    ProtoEntry { name: "MCHOSE K99 V3 (USB)", vid: 0x3837, pid: 0x2020, usage_page: 0x0001, usage: 0x0000, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::MchoseK99Usb },
    ProtoEntry { name: "MCHOSE G75 V2 (USB)", vid: 0x3837, pid: 0x3016, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::MchoseFeat520 { is_g87: false } },
    ProtoEntry { name: "MCHOSE G87 (USB)", vid: 0x41e4, pid: 0x2201, usage_page: 0xff00, usage: 0x0001, mi: Some(1), family: DeviceFamily::Keyboard, proto: ProtoKind::MchoseFeat520 { is_g87: true } },
    ProtoEntry { name: "Ulu Games Reload", vid: 0x3554, pid: 0xfb35, usage_page: 0xff02, usage: 0x0002, mi: Some(1), family: DeviceFamily::Mouse, proto: ProtoKind::UluReload },
    // ── 第四批：北通鲲鹏全系 / 瓦尔基里 / CompX / 漫步者 / HyperX / 八位堂 / ROG OMNI / ATK Holtek / Astro / 赛睿 / 雷柏 ──
    // 北通鲲鹏 20 / 40 / 70C（明文 mode=0，混淆 mode=1，双试 mode=2；跳过需 XInput 门禁的 511C/5191）
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20bc, pid: 0x5125, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 2 } },
    ProtoEntry { name: "BETOP Kunpeng 20", vid: 0x20bc, pid: 0x5126, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20bc, pid: 0x5127, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 2 } },
    ProtoEntry { name: "BETOP Kunpeng 20", vid: 0x20bc, pid: 0x5128, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x512f, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x5130, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x5133, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x5134, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20bc, pid: 0x5145, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20bc, pid: 0x5146, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x5149, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x514a, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x5150, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x5151, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x5152, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x5153, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20bc, pid: 0x5154, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20bc, pid: 0x5155, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x5158, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x5159, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20bc, pid: 0x515b, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20bc, pid: 0x515d, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20bc, pid: 0x515e, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x515f, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x5160, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20bc, pid: 0x5163, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20bc, pid: 0x5164, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20bc, pid: 0x5165, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20bc, pid: 0x5166, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20bc, pid: 0x5169, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20bc, pid: 0x516a, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x516d, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x516e, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x516f, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20bc, pid: 0x5170, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 70C", vid: 0x20bc, pid: 0x5174, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20dd, pid: 0x5125, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 2 } },
    ProtoEntry { name: "BETOP Kunpeng 20", vid: 0x20dd, pid: 0x5126, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20dd, pid: 0x5127, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 2 } },
    ProtoEntry { name: "BETOP Kunpeng 20", vid: 0x20dd, pid: 0x5128, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x512f, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x5130, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x5133, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x5134, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20dd, pid: 0x5145, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20dd, pid: 0x5146, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x5149, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x514a, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x5150, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x5151, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x5152, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x5153, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20dd, pid: 0x5154, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20dd, pid: 0x5155, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x5158, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x5159, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20dd, pid: 0x515b, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20dd, pid: 0x515c, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20dd, pid: 0x515d, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20dd, pid: 0x515e, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x515f, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x5160, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20dd, pid: 0x5163, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20dd, pid: 0x5164, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20dd, pid: 0x5165, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20dd, pid: 0x5166, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20dd, pid: 0x5169, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Kunpeng 40", vid: 0x20dd, pid: 0x516a, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 1 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x516d, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x516e, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x516f, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    ProtoEntry { name: "BETOP Gamepad", vid: 0x20dd, pid: 0x5170, usage_page: 0, usage: 0x0003, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::BeitongKp40 { mode: 0 } },
    // 瓦尔基里 Valkyrie VK 无线鼠标（FF00/FF06:0001 Feature 03，与既有 usage=0x0002 RongYuanF7 零冲突）
    ProtoEntry { name: "Valkyrie M1 PRO", vid: 0x374a, pid: 0xa301, usage_page: 0xffff, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "Valkyrie M1 PRO", vid: 0x374a, pid: 0xa302, usage_page: 0xffff, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "Valkyrie M2", vid: 0x374a, pid: 0xa304, usage_page: 0xffff, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "Valkyrie M2", vid: 0x374a, pid: 0xa305, usage_page: 0xffff, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "Valkyrie M2 Pro", vid: 0x374a, pid: 0xa307, usage_page: 0xffff, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "Valkyrie M2 Pro", vid: 0x374a, pid: 0xa308, usage_page: 0xffff, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "Valkyrie M3", vid: 0x374a, pid: 0xa312, usage_page: 0xffff, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "Valkyrie M3", vid: 0x374a, pid: 0xa313, usage_page: 0xffff, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "Valkyrie M3 PRO", vid: 0x374a, pid: 0xa315, usage_page: 0xffff, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "Valkyrie M3 PRO", vid: 0x374a, pid: 0xa316, usage_page: 0xffff, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "Valkyrie M5 PRO", vid: 0x374a, pid: 0xa324, usage_page: 0xffff, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "Valkyrie M5 PRO", vid: 0x374a, pid: 0xa325, usage_page: 0xffff, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    ProtoEntry { name: "Valkyrie M5 PRO", vid: 0x374a, pid: 0xa327, usage_page: 0xffff, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::EweadnBeiyinFeature },
    // Pulsar / VGN CompX 17B 鼠标（FF02:0002 Report 0x08，避开 compx.rs 专属 3554/373B）
    ProtoEntry { name: "Pulsar X2 CrazyLight Mini (USB)", vid: 0x3710, pid: 0x3414, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::CompX17Output },
    ProtoEntry { name: "Pulsar X2 CrazyLight Mini", vid: 0x3710, pid: 0x5406, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::CompX17Output },
    ProtoEntry { name: "Pulsar Link 8K Dongle", vid: 0x3710, pid: 0x5501, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::CompX17Output },
    ProtoEntry { name: "VGN Dragonfly 3 Master (USB)", vid: 0x391d, pid: 0x1005, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::CompX17Output },
    ProtoEntry { name: "VGN Dragonfly F2 MasterGT", vid: 0x391d, pid: 0x102d, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::CompX17Output },
    ProtoEntry { name: "VGN Dragonfly 3 MINI SE+", vid: 0x391d, pid: 0x1039, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::CompX17Output },
    ProtoEntry { name: "VGN Dragonfly 3 Master", vid: 0x391d, pid: 0x1a05, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::CompX17Output },
    ProtoEntry { name: "VGN Dragonfly 3 MasterGT", vid: 0x391d, pid: 0x1a1a, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::CompX17Output },
    ProtoEntry { name: "VGN Dragonfly Y2 V2 MasterGT", vid: 0x391d, pid: 0x1a2f, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::CompX17Output },
    ProtoEntry { name: "VGN Dragonfly F2 Turbo", vid: 0x391d, pid: 0x1a30, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::CompX17Output },
    ProtoEntry { name: "VGN Dragonfly F2 Turbo+", vid: 0x391d, pid: 0x1a31, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::CompX17Output },
    ProtoEntry { name: "VGN Dragonfly F1 V2 SE+", vid: 0x391d, pid: 0x1a32, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::CompX17Output },
    // 漫步者 HECATE G3/G4/G5 Max 无线与有线耳机 + GX03 Ultra TWS + 花再 Halo Space
    ProtoEntry { name: "HECATE G5 Max", vid: 0x35bb, pid: 0xa00b, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HecateMax { report_id: 0xd0 } },
    ProtoEntry { name: "HECATE G3 Max", vid: 0x35bb, pid: 0xa226, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HecateMax { report_id: 0xd0 } },
    ProtoEntry { name: "HECATE G5 Max 底座版", vid: 0x35bb, pid: 0xa228, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HecateMax { report_id: 0xd0 } },
    ProtoEntry { name: "HECATE G3 Max 底座版", vid: 0x35bb, pid: 0xa22b, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HecateMax { report_id: 0xd0 } },
    ProtoEntry { name: "HECATE G4 Max 底座版", vid: 0x35bb, pid: 0xa22d, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HecateMax { report_id: 0xd0 } },
    ProtoEntry { name: "HECATE G5 Max V2", vid: 0x35bb, pid: 0xa23f, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HecateMax { report_id: 0xd0 } },
    ProtoEntry { name: "HECATE G5 Max (USB)", vid: 0x35bb, pid: 0xa211, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HecateMax { report_id: 0xe0 } },
    ProtoEntry { name: "HECATE G5 Max 底座版 (USB)", vid: 0x35bb, pid: 0xa229, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HecateMax { report_id: 0xe0 } },
    ProtoEntry { name: "HECATE G4 Max 底座版 (USB)", vid: 0x35bb, pid: 0xa22c, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HecateMax { report_id: 0xe0 } },
    ProtoEntry { name: "HECATE G5 Max V2 (USB)", vid: 0x35bb, pid: 0xa23e, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HecateMax { report_id: 0xe0 } },
    ProtoEntry { name: "HECATE GX03 Ultra", vid: 0x35bb, pid: 0xa217, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HecateGx03Tws },
    ProtoEntry { name: "花再 Halo Space", vid: 0x2d99, pid: 0xe048, usage_page: 0xff14, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::EdifierHaloSpaceEc },
    // HyperX Cloud III / Cloud II Core Wireless & Cloud Flight S / Cloud II Wireless (Kingston)
    ProtoEntry { name: "HyperX Cloud III Wireless", vid: 0x03f0, pid: 0x05b7, usage_page: 0xff13, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HyperxCloud3 },
    ProtoEntry { name: "HyperX Cloud III Wireless", vid: 0x03f0, pid: 0x0c9d, usage_page: 0xff13, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HyperxCloud3 },
    ProtoEntry { name: "HyperX Cloud III Wireless", vid: 0x03f0, pid: 0x0fcc, usage_page: 0xff13, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HyperxCloud3 },
    ProtoEntry { name: "HyperX Cloud II Core Wireless", vid: 0x03f0, pid: 0x069f, usage_page: 0xff13, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HyperxCloud3 },
    ProtoEntry { name: "HyperX Cloud II Core Wireless", vid: 0x03f0, pid: 0x0795, usage_page: 0xff13, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HyperxCloud3 },
    ProtoEntry { name: "HyperX Cloud II Core Wireless", vid: 0x03f0, pid: 0x0995, usage_page: 0xff13, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HyperxCloud3 },
    ProtoEntry { name: "HyperX Cloud Flight S", vid: 0x0951, pid: 0x16ea, usage_page: 0xff13, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HyperxFlightS { cloud2_kingston: false } },
    ProtoEntry { name: "HyperX Cloud II Wireless (Kingston)", vid: 0x0951, pid: 0x1718, usage_page: 0xff13, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::HyperxFlightS { cloud2_kingston: true } },
    // 八位堂 8BitDo Ultimate 2 / Ultimate 3（避开 eightbitdo.rs 专属 2DC8:6009）
    ProtoEntry { name: "8BitDo Ultimate 2 Wireless", vid: 0x2dc8, pid: 0x6012, usage_page: 0x0001, usage: 0, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::EightBitDoDinput },
    ProtoEntry { name: "8BitDo Ultimate 2 Bluetooth", vid: 0x2dc8, pid: 0x6011, usage_page: 0x0001, usage: 0, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::EightBitDoDinput },
    ProtoEntry { name: "8BitDo Ultimate 3", vid: 0x2dc8, pid: 0x202f, usage_page: 0x0001, usage: 0, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::EightBitDoDinput },
    ProtoEntry { name: "8BitDo Ultimate 2 (2.4G)", vid: 0x2dc8, pid: 0x310b, usage_page: 0xff7a, usage: 0x0001, mi: None, family: DeviceFamily::Gamepad, proto: ProtoKind::EightBitDoUltimate2Dongle },
    // ATK Holtek 无线鼠标接收器（避开 atk_holtek.rs 专属 373B:1178）
    ProtoEntry { name: "ATK X1", vid: 0x373b, pid: 0x10d8, usage_page: 0xff10, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AtkHoltekF0 },
    ProtoEntry { name: "ATK Holtek 1K Receiver", vid: 0x373b, pid: 0x10f0, usage_page: 0xff10, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AtkHoltekF0 },
    ProtoEntry { name: "ATK Holtek 8K Receiver", vid: 0x373b, pid: 0x10f1, usage_page: 0xff10, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AtkHoltekF0 },
    // Astro A50 Gen 4 & 赛睿 Rival 650 / Sensei Pro
    ProtoEntry { name: "Astro A50 Gen 4", vid: 0x9886, pid: 0x002c, usage_page: 0xff32, usage: 0x0074, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::AstroA50Gen4 },
    ProtoEntry { name: "SteelSeries Rival 650 Wireless", vid: 0x1038, pid: 0x1726, usage_page: 0xffc0, usage: 0x0001, mi: Some(3), family: DeviceFamily::Mouse, proto: ProtoKind::SteelSeriesRivalMouse { cmd: 0xaa } },
    ProtoEntry { name: "SteelSeries Rival 650 Wireless", vid: 0x1038, pid: 0x172b, usage_page: 0xffc0, usage: 0x0001, mi: Some(3), family: DeviceFamily::Mouse, proto: ProtoKind::SteelSeriesRivalMouse { cmd: 0xaa } },
    ProtoEntry { name: "SteelSeries Sensei Pro / Rival Pro", vid: 0x1038, pid: 0x1880, usage_page: 0xffc0, usage: 0x0001, mi: Some(2), family: DeviceFamily::Mouse, proto: ProtoKind::SteelSeriesRivalMouse { cmd: 0x92 } },
    // 雷柏 VT9 PRO / Air（零写入只读）& V700DIY-98 长续航版键盘（避开 rapoo_vt3pro / rapoo_legacy 既有 PID）
    ProtoEntry { name: "Rapoo VT9 PRO Dual 8K", vid: 0x24ae, pid: 0x1221, usage_page: 0xff0b, usage: 0x0104, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::RapooVt9Feature2A },
    ProtoEntry { name: "Rapoo VT9 PRO Dual 8K", vid: 0x24ae, pid: 0x1221, usage_page: 0xff00, usage: 0x000e, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::RapooVt9Passive },
    ProtoEntry { name: "Rapoo VT9 Air", vid: 0x24ae, pid: 0x1200, usage_page: 0xff00, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::RapooVt9Passive },
    ProtoEntry { name: "Rapoo VT9 PRO", vid: 0x24ae, pid: 0x1211, usage_page: 0xff00, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::RapooVt9Passive },
    ProtoEntry { name: "Rapoo Wireless Mouse", vid: 0x24ae, pid: 0x1214, usage_page: 0xff00, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::RapooVt9Passive },
    ProtoEntry { name: "Rapoo VT9 PRO", vid: 0x24ae, pid: 0x1601, usage_page: 0xff00, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::RapooVt9Passive },
    ProtoEntry { name: "Rapoo VT9 PRO (USB)", vid: 0x24ae, pid: 0x4405, usage_page: 0xff00, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::RapooVt9Passive },
    ProtoEntry { name: "Rapoo V700DIY-98 长续航版", vid: 0x24ae, pid: 0x1924, usage_page: 0xff00, usage: 0, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::RapooV700Passive },
    ProtoEntry { name: "Rapoo V700DIY-98 长续航版 (USB)", vid: 0x24ae, pid: 0x4824, usage_page: 0xff00, usage: 0, mi: None, family: DeviceFamily::Keyboard, proto: ProtoKind::RapooV700Passive },
    // 联想拯救者 Legion M7 / M5 / M5 Pro（依据官方 Legion Edge DLL 520B Feature 0x09 协议）
    ProtoEntry { name: "Lenovo Legion M7", vid: 0x17ef, pid: 0x6166, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::LenovoLegion520 { wireless: true } },
    ProtoEntry { name: "Lenovo Legion M7 (USB)", vid: 0x17ef, pid: 0x6168, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::LenovoLegion520 { wireless: false } },
    ProtoEntry { name: "Lenovo Legion M5", vid: 0x17ef, pid: 0x617e, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::LenovoLegion520 { wireless: true } },
    ProtoEntry { name: "Lenovo Legion M5 (USB)", vid: 0x17ef, pid: 0x617d, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::LenovoLegion520 { wireless: false } },
    ProtoEntry { name: "Lenovo Legion M5 Pro", vid: 0x17ef, pid: 0x618b, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::LenovoLegion520 { wireless: true } },
    ProtoEntry { name: "Lenovo Legion M5 Pro (USB)", vid: 0x17ef, pid: 0x618a, usage_page: 0xff02, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::LenovoLegion520 { wireless: false } },
    // ── 第六批上游适配：Octans v2.1.16–v2.1.19 + HaloBattery v2.0 + HeadsetControl ──
    // ATK 8K L0 / M1 / PHANTOM（避开 atk_nano 既有 4 PID）
    ProtoEntry { name: "ATK 8K L0", vid: 0x373b, pid: 0x124f, usage_page: 0xff05, usage: 0x0001, mi: Some(3), family: DeviceFamily::Mouse, proto: ProtoKind::AtkPhantom8k },
    ProtoEntry { name: "ATK 8K M1", vid: 0x373b, pid: 0x12f5, usage_page: 0xff05, usage: 0x0001, mi: Some(1), family: DeviceFamily::Mouse, proto: ProtoKind::AtkPhantom8k },
    ProtoEntry { name: "ATK PHANTOM", vid: 0x373b, pid: 0x12f5, usage_page: 0xff05, usage: 0x0001, mi: Some(3), family: DeviceFamily::Mouse, proto: ProtoKind::AtkPhantom8k },
    // 弱水时砂 ROSE FIRST ANGEL / ilovbee B75pro / VK87 / Angry Miao AM Infinity 8K / Press Play ICARUS V2 / Logitech G930
    ProtoEntry { name: "ROSE FIRST ANGEL", vid: 0x38ff, pid: 0x0001, usage_page: 0xff66, usage: 0x0001, mi: Some(3), family: DeviceFamily::Headset, proto: ProtoKind::RoseFirstAngel },
    ProtoEntry { name: "ilovbee B75pro / VK87", vid: 0x3151, pid: 0x504e, usage_page: 0xffff, usage: 0x0002, mi: Some(2), family: DeviceFamily::Keyboard, proto: ProtoKind::IlovbeeRongyuanF7 },
    ProtoEntry { name: "AM Infinity 8K Mouse", vid: 0x3151, pid: 0x5007, usage_page: 0xffff, usage: 0x0002, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::AmInfinity8k },
    ProtoEntry { name: "Press Play ICARUS V2 Nearlink", vid: 0x7768, pid: 0x6434, usage_page: 0xffb2, usage: 0x0001, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::PressPlayIcarusV2 },
    ProtoEntry { name: "Logitech G930", vid: 0x046d, pid: 0x0a1f, usage_page: 0xff00, usage: 0x0001, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::LogitechG930 },
    // JBL Quantum HIDv3（14 精确 PID）与 Quantum 350 / 360 / 610（3 精确 PID）
    ProtoEntry { name: "JBL Quantum 650 Wireless", vid: 0x0ecb, pid: 0x2125, usage_page: 0xff12, usage: 0, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JblHidV3 },
    ProtoEntry { name: "JBL Quantum 650 Wireless (USB)", vid: 0x0ecb, pid: 0x2126, usage_page: 0xff12, usage: 0, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JblHidV3 },
    ProtoEntry { name: "JBL Quantum 650X Wireless", vid: 0x0ecb, pid: 0x213b, usage_page: 0xff12, usage: 0, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JblHidV3 },
    ProtoEntry { name: "JBL Quantum 650X Wireless (USB)", vid: 0x0ecb, pid: 0x213d, usage_page: 0xff12, usage: 0, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JblHidV3 },
    ProtoEntry { name: "JBL Quantum 950 Wireless", vid: 0x0ecb, pid: 0x2127, usage_page: 0xff12, usage: 0, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JblHidV3 },
    ProtoEntry { name: "JBL Quantum 950 Wireless (USB)", vid: 0x0ecb, pid: 0x2128, usage_page: 0xff12, usage: 0, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JblHidV3 },
    ProtoEntry { name: "JBL Quantum 950X Wireless", vid: 0x0ecb, pid: 0x213e, usage_page: 0xff12, usage: 0, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JblHidV3 },
    ProtoEntry { name: "JBL Quantum 950X Wireless (USB)", vid: 0x0ecb, pid: 0x2140, usage_page: 0xff12, usage: 0, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JblHidV3 },
    ProtoEntry { name: "JBL Quantum 520 Wireless", vid: 0x0ecb, pid: 0x218d, usage_page: 0xff12, usage: 0, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JblHidV3 },
    ProtoEntry { name: "JBL Quantum 520 Wireless (USB)", vid: 0x0ecb, pid: 0x218e, usage_page: 0xff12, usage: 0, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JblHidV3 },
    ProtoEntry { name: "JBL Quantum 520X Wireless", vid: 0x0ecb, pid: 0x21a7, usage_page: 0xff12, usage: 0, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JblHidV3 },
    ProtoEntry { name: "JBL Quantum 520X Wireless (USB)", vid: 0x0ecb, pid: 0x21a9, usage_page: 0xff12, usage: 0, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JblHidV3 },
    ProtoEntry { name: "JBL Quantum 850 Wireless", vid: 0x0ecb, pid: 0x219a, usage_page: 0xff12, usage: 0, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JblHidV3 },
    ProtoEntry { name: "JBL Quantum 850 Wireless (USB)", vid: 0x0ecb, pid: 0x219b, usage_page: 0xff12, usage: 0, mi: None, family: DeviceFamily::Headset, proto: ProtoKind::JblHidV3 },
    ProtoEntry { name: "JBL Quantum 350 Wireless", vid: 0x0ecb, pid: 0x206b, usage_page: 0x0001, usage: 0x0000, mi: Some(3), family: DeviceFamily::Headset, proto: ProtoKind::JblQuantum350 },
    ProtoEntry { name: "JBL Quantum 360 Wireless", vid: 0x0ecb, pid: 0x2115, usage_page: 0x0001, usage: 0x0001, mi: Some(5), family: DeviceFamily::Headset, proto: ProtoKind::JblQuantum350 },
    ProtoEntry { name: "JBL Quantum 610 Wireless", vid: 0x0ecb, pid: 0x205c, usage_page: 0, usage: 0, mi: Some(5), family: DeviceFamily::Headset, proto: ProtoKind::JblQuantum350 },
    // G-Wolves 60 精确型号（40 款旧协议 02 8F + 20 款新协议精确命名）
    ProtoEntry { name: "G-Wolves HTX Mini (USB)", vid: 0x33e4, pid: 0x2708, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves HTX Mini", vid: 0x33e4, pid: 0x2717, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves Fenrir (USB)", vid: 0x33e4, pid: 0x3508, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves Fenrir", vid: 0x33e4, pid: 0x3517, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves Fenrir Pro (USB)", vid: 0x33e4, pid: 0x3608, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves Fenrir Pro", vid: 0x33e4, pid: 0x3617, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves Fenrir Max (USB)", vid: 0x33e4, pid: 0x3708, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves Fenrir Max", vid: 0x33e4, pid: 0x3717, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HTM Plus (USB)", vid: 0x33e4, pid: 0x3808, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves HTM Plus", vid: 0x33e4, pid: 0x3817, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves VUK (USB)", vid: 0x33e4, pid: 0x3908, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves VUK", vid: 0x33e4, pid: 0x3917, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HTS Ultra (USB)", vid: 0x33e4, pid: 0x5308, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves HTS Ultra", vid: 0x33e4, pid: 0x5317, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HTS Plus ACE (USB)", vid: 0x33e4, pid: 0x5404, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves HTS Plus ACE", vid: 0x33e4, pid: 0x5403, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HTS Plus (USB)", vid: 0x33e4, pid: 0x5408, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves HTS Plus", vid: 0x33e4, pid: 0x5417, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HTS Plus", vid: 0x33e4, pid: 0x5407, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HTXU (USB)", vid: 0x33e4, pid: 0x5608, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves HTXU", vid: 0x33e4, pid: 0x5617, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves HTX ACE (USB)", vid: 0x33e4, pid: 0x5704, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves HTX ACE", vid: 0x33e4, pid: 0x5703, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HTX (USB)", vid: 0x33e4, pid: 0x5708, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves HTX", vid: 0x33e4, pid: 0x5717, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HTX", vid: 0x33e4, pid: 0x5707, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HSK Pro ACE (USB)", vid: 0x33e4, pid: 0x5804, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves HSK Pro ACE", vid: 0x33e4, pid: 0x5803, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HSK Pro (USB)", vid: 0x33e4, pid: 0x5808, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves HSK Pro", vid: 0x33e4, pid: 0x5817, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HSK Pro", vid: 0x33e4, pid: 0x5807, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HSK Plus ACE (USB)", vid: 0x33e4, pid: 0x5904, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves HSK Plus ACE", vid: 0x33e4, pid: 0x5903, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HSK Plus (USB)", vid: 0x33e4, pid: 0x5908, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves HSK Plus", vid: 0x33e4, pid: 0x5917, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HSK Plus", vid: 0x33e4, pid: 0x5907, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HSK Pro 2.0 (USB)", vid: 0x33e4, pid: 0x6808, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves HSK Pro 2.0", vid: 0x33e4, pid: 0x6817, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves HSK Lite (USB)", vid: 0x33e4, pid: 0x7204, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves HSK Lite", vid: 0x33e4, pid: 0x7203, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HTR (USB)", vid: 0x33e4, pid: 0x7704, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves HTR", vid: 0x33e4, pid: 0x7713, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HTR Pro (USB)", vid: 0x33e4, pid: 0x7708, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves HTR Pro", vid: 0x33e4, pid: 0x7717, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HT-S2 (USB)", vid: 0x33e4, pid: 0x7904, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves HT-S2", vid: 0x33e4, pid: 0x7913, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves HT-S2 Pro (USB)", vid: 0x33e4, pid: 0x7908, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: true } },
    ProtoEntry { name: "G-Wolves HT-S2 Pro", vid: 0x33e4, pid: 0x7917, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::GwolvesOld { cable: false } },
    ProtoEntry { name: "G-Wolves Mouse (USB)", vid: 0x33e4, pid: 0x5418, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves Mouse (USB)", vid: 0x33e4, pid: 0x5419, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves Mouse (USB)", vid: 0x33e4, pid: 0x5219, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves Mouse (USB)", vid: 0x33e4, pid: 0x4718, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves Mouse (USB)", vid: 0x33e4, pid: 0x4719, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves Mouse (USB)", vid: 0x33e4, pid: 0x5618, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves Mouse (USB)", vid: 0x33e4, pid: 0x5619, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves Mouse (USB)", vid: 0x33e4, pid: 0x3619, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves Mouse (USB)", vid: 0x33e4, pid: 0x3519, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves Mouse (USB)", vid: 0x33e4, pid: 0x2719, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves Mouse (USB)", vid: 0x33e4, pid: 0x4219, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
    ProtoEntry { name: "G-Wolves Mouse (USB)", vid: 0x33e4, pid: 0x3854, usage_page: 0xffff, usage: 0, mi: None, family: DeviceFamily::Mouse, proto: ProtoKind::Sinowealth65B },
];

fn path_has_mi(path: &str, expected: u8) -> bool {
    let lower = path.to_ascii_lowercase();
    let needle = format!("mi_{expected:02x}");
    lower
        .split('#')
        .nth(1)
        .is_some_and(|hw| hw.split('&').any(|part| part == needle))
}

fn reserved_by_rog(i: &HidInterface) -> bool {
    i.vendor_id == crate::hid::VID_ASUS
        && (crate::devices::find(i.product_id).is_some()
            || crate::devices::find_dongle(i.product_id).is_some())
}

fn capacities_match(proto: ProtoKind, i: &HidInterface) -> bool {
    match proto {
        ProtoKind::CorsairBragi { .. } => i.output_len >= 64 && i.input_len >= 5,
        ProtoKind::CorsairVoidElite => i.output_len >= 2 && i.input_len >= 5,
        ProtoKind::SteelSeriesApexPro => i.output_len >= 64 && i.input_len >= 3,
        ProtoKind::KeychronKeyboard => i.feature_len >= 64,
        ProtoKind::KeychronTelink => i.output_len >= 21 && i.input_len >= 11,
        ProtoKind::NordicMouse { .. } => i.output_len >= 64 && i.input_len >= 12,
        ProtoKind::DualShock4 { .. } => i.input_len == 64 || i.input_len >= 78,
        ProtoKind::SwitchPro => i.input_len >= 49,
        ProtoKind::BeitongKp40 { .. } => {
            matches!(i.usage_page, 0x00ff | 0xff00)
                && (5..=64).contains(&i.output_len)
                && (5..=64).contains(&i.input_len)
        }
        ProtoKind::CompX17Output => {
            i.output_len == 17
                && i.input_len == 17
                && !(matches!(i.vendor_id, 0x3554 | 0x373b)
                    && i.usage_page == 0xff02
                    && i.usage == 0x0002)
        }
        ProtoKind::VaxeeFeature => i.feature_len >= 64,
        ProtoKind::CoolerMasterMm => i.output_len >= 4 && i.input_len >= 12,
        ProtoKind::RazerBsV2_2020 => i.feature_len >= 64,
        ProtoKind::RazerPaHeadset => i.output_len >= 64 && i.input_len >= 16,
        ProtoKind::SteelSeriesArctis1 | ProtoKind::SteelSeriesArctis7 { .. } | ProtoKind::SteelSeriesArctis9 => {
            i.output_len >= 8 && i.input_len >= 4
        }
        ProtoKind::SteelSeriesProWireless => i.output_len >= 31 && i.input_len >= 1,
        ProtoKind::SteelSeriesNovaPro | ProtoKind::SteelSeriesNovaElite => i.output_len >= 64 && i.input_len >= 16,
        ProtoKind::SteelSeriesGameBuds => i.output_len >= 64 && i.input_len >= 7,
        ProtoKind::HyperXHaste2 => i.output_len >= 52 && i.input_len >= 8,
        ProtoKind::HyperXCloud3S => i.output_len >= 64 && i.input_len >= 7,
        ProtoKind::HyperXFlight => i.output_len >= 20 && i.input_len >= 15,
        ProtoKind::Sinowealth65B => i.feature_len >= 64,
        ProtoKind::CompX17Feature => i.feature_len >= 17,
        ProtoKind::SonyPulse3D => i.input_len >= 5,
        ProtoKind::LogiAstro => i.output_len >= 64 && i.input_len >= 9,
        ProtoKind::AudezeMaxwell => i.output_len >= 64 && i.input_len >= 7,
        ProtoKind::JblQ910 => i.input_len >= 2,
        ProtoKind::AlienwareKb => i.feature_len >= 65,
        ProtoKind::NzxtLiftElite => i.output_len >= 64 && i.input_len >= 23,
        ProtoKind::MsiVersa { .. } => i.output_len >= 64 && i.input_len >= 10,
        ProtoKind::FinalmouseUlx => i.output_len >= 64 && i.input_len >= 6,
        ProtoKind::NvidiaShield => i.output_len >= 33 && i.input_len >= 33,
        ProtoKind::AmazonLuna => i.input_len >= 2,
        ProtoKind::Steam2025 | ProtoKind::SInput => i.input_len >= 3,
        ProtoKind::DarmosharkV2 => i.output_len == 64 && i.input_len == 64,
        ProtoKind::RongYuanF7 => i.feature_len >= 64,
        ProtoKind::MachenikeIton { .. } => i.output_len >= 3 && i.input_len >= 3,
        ProtoKind::Incott09 => i.feature_len >= 9,
        ProtoKind::LenovoM6x => {
            i.usage == 0 && matches!(i.output_len, 32 | 33) && matches!(i.input_len, 32 | 33)
        }
        ProtoKind::LenovoVoip => i.feature_len >= 61 && i.input_len >= 8,
        ProtoKind::RedragonM690 => i.feature_len >= 8,
        ProtoKind::RogPelta => i.output_len == 64 && i.input_len == 64,
        ProtoKind::ZebronicsF6 => i.feature_len >= 6,
        ProtoKind::JabraGnp { .. } => i.output_len >= 64 && i.input_len >= 9,
        ProtoKind::EposH3Pro { .. } => i.output_len >= 107 && i.input_len >= 19,
        ProtoKind::JblFeature => i.feature_len >= 2,
        ProtoKind::JieliTlv => i.output_len >= 64 && i.input_len >= 14,
        ProtoKind::RogAvneraHs { .. } => i.feature_len >= 64,
        ProtoKind::ChaosM2 { .. } => i.output_len >= 33 && i.input_len >= 3,
        ProtoKind::CrocirisX7 => i.output_len >= 64 && i.input_len >= 9,
        ProtoKind::DeluxM618 => i.output_len >= 64 && i.input_len >= 10,
        ProtoKind::DeluxM800 => i.feature_len >= 33,
        ProtoKind::LenovoM6xPro { is_8k: false } => i.feature_len == 33,
        ProtoKind::LenovoM6xPro { is_8k: true } => i.output_len == 64 && i.input_len == 64,
        ProtoKind::NinjutsoV3 => i.feature_len >= 16,
        ProtoKind::XiaomiM002 { .. } => i.feature_len >= 6,
        ProtoKind::CherryMw5500 => i.input_len == 65 && i.output_len == 65 && i.feature_len == 9,
        ProtoKind::HpEngineer1 => i.input_len == 8 && i.output_len == 8 && i.feature_len == 0,
        ProtoKind::RawmJson { .. } => i.output_len >= 64 && i.input_len >= 64,
        ProtoKind::LogiG325
        | ProtoKind::HuaweiCd28s
        | ProtoKind::SknUltraLink8k
        | ProtoKind::AulaX5Mouse
        | ProtoKind::CherryM50 => i.output_len == 64 && i.input_len == 64,
        ProtoKind::AjazzHechi363c => {
            i.input_len == 64 && matches!(i.output_len, 64 | 256)
        }
        ProtoKind::AulaHeadset55 => {
            i.output_len == 64
                && i.input_len == 64
                && (!(i.vendor_id == 0x0d8c && i.product_id == 0x0334)
                    || i.product.trim().eq_ignore_ascii_case("ikf-v11 max"))
        }
        ProtoKind::AlienwareAw610m | ProtoKind::RkMg6Mouse => {
            i.output_len == 65 && i.input_len == 65
        }
        ProtoKind::LeobogGm5Se => i.input_len == 9,
        ProtoKind::AsusRogKb { .. } | ProtoKind::SavageSg | ProtoKind::LangtuAa55 => {
            i.output_len == 65 && i.input_len == 65
        }
        ProtoKind::RazerFf14Headset { .. }
        | ProtoKind::CherryFf1cKb { .. }
        | ProtoKind::AkkoFf1c1a
        | ProtoKind::Xiberia55
        | ProtoKind::BytechMouseUni
        | ProtoKind::MachenikeL7Air => i.output_len == 64 && i.input_len == 64,
        ProtoKind::RazerBsV3xFeature => i.feature_len == 64,
        ProtoKind::EweadnBeiyinFeature => {
            i.feature_len == 64
                && (i.vendor_id != 0x374a || matches!(i.usage_page, 0xff00 | 0xff06))
        }
        ProtoKind::VgnLdms => {
            (i.output_len == 33 && i.input_len == 33) || (i.output_len == 64 && i.input_len == 64)
        }
        ProtoKind::KeychronNapePro => i.output_len == 33 && i.input_len == 33,
        ProtoKind::RaigorB5 => i.output_len == 8 && i.input_len == 8,
        ProtoKind::Hs6219 => i.output_len == 16 && i.input_len == 32,
        ProtoKind::DurgodK330w => i.input_len == 65,
        ProtoKind::Bytech916Feature { .. } => i.feature_len == 520,
        ProtoKind::SonyInzoneMouse { .. }
        | ProtoKind::DarkrimShadow
        | ProtoKind::DailingG4
        | ProtoKind::Ajazz997c
        | ProtoKind::MchoseK99Usb => i.output_len == 65 && i.input_len == 65,
        ProtoKind::LogiCenturion50
        | ProtoKind::AtkNearlink { .. }
        | ProtoKind::AjazzAj179Nlp
        | ProtoKind::IkfLinkCodec
        | ProtoKind::SavageTr50
        | ProtoKind::VgnKing
        | ProtoKind::ScyroxV12 => i.output_len == 64 && i.input_len == 64,
        ProtoKind::LogiF2Headset => {
            i.output_len == i.input_len && (24..=512).contains(&i.output_len)
        }
        ProtoKind::HyperxStingerCore { .. } => (32..=128).contains(&i.feature_len),
        ProtoKind::AtkHfdKeyboard | ProtoKind::XiaomiMouseM001 => {
            i.output_len == 33 && i.input_len == 33
        }
        ProtoKind::DareuHsFeature { .. } | ProtoKind::AkkoYzw => i.feature_len == 65,
        ProtoKind::BetopT9Passive => (2..=512).contains(&i.input_len),
        ProtoKind::NinjutsoLegacy { compact } => {
            if matches!(i.product_id, 0xac11 | 0xac12 | 0xac13 | 0xac1c | 0xad8c) {
                i.feature_len >= 32
            } else {
                let expected_len = if compact { 74 } else { 704 };
                let expected_name = if compact { "Ninjutso Sora V2 8K" } else { "Ninjutso Sora V2" };
                i.feature_len == expected_len && i.product.trim() == expected_name
            }
        }
        ProtoKind::LangtuM8Led { .. } => i.feature_len == 41,
        ProtoKind::MachenikeL7Mix { .. } => {
            (21..=65).contains(&i.feature_len)
                && i.product.to_ascii_lowercase().contains("l7 mix")
        }
        ProtoKind::LunafuryXvi => {
            matches!(
                (i.usage_page, i.usage),
                (0xffa0, 0x0001) | (0xffff, 0x0000) | (0xffff, 0x0001)
            ) && i.feature_len == 65
        }
        ProtoKind::DarmosharkM3Telink => {
            i.input_len == 33
                && i.feature_len >= 21
                && i.product.trim().eq_ignore_ascii_case("rf dongle")
        }
        ProtoKind::Ikbc1a81 => i.input_len == 0 && i.output_len == 0 && i.feature_len == 8,
        ProtoKind::VgnZhou55 => {
            i.output_len == 64
                && (3..=64).contains(&i.input_len)
                && (i.vendor_id != 0x2b0d
                    || (matches!(i.usage_page, 0xff22 | 0xff82 | 0xff90)
                        && i.product.trim().eq_ignore_ascii_case("lomz clear w")))
        }
        ProtoKind::BloodyR72Direct => i.feature_len == 9 && i.input_len >= 8,
        ProtoKind::VgnV4Direct => {
            i.output_len == 64
                && i.input_len == 64
                && (!(i.vendor_id == 0x258a && i.product_id == 0x02d7)
                    || matches!(i.product.trim(), "LB Hi87 Pro" | "X98 Wireless 8K Dongle"))
        }
        ProtoKind::PmoRdrKeyboard => {
            (i.output_len == 33 && i.input_len == 33) || (i.output_len == 65 && i.input_len == 65)
        }
        ProtoKind::AulaV5Pro => {
            i.output_len == 33
                && i.input_len == 33
                && i.product.trim().eq_ignore_ascii_case("aula-v5pro")
        }
        ProtoKind::BytechUni21 => i.output_len == 21 && i.input_len == 21,
        ProtoKind::MicLinkAiMouse => {
            i.output_len == 33
                && i.input_len == 33
                && i.product.trim().eq_ignore_ascii_case("aimouse")
        }
        ProtoKind::Nut108SignalRgb => {
            i.output_len == 33
                && i.input_len == 33
                && i.product.trim().eq_ignore_ascii_case("nut108 2.4g wireless")
        }
        ProtoKind::MchoseFeat520 { is_g87 } => {
            i.feature_len == 520
                && if is_g87 {
                    i.path.to_ascii_lowercase().contains("&mi_01&col06#")
                } else {
                    i.input_len == 8 && i.output_len == 0
                }
        }
        ProtoKind::UluReload => {
            i.output_len == 17
                && i.input_len == 17
                && i.product.trim().eq_ignore_ascii_case("reload")
        }
        ProtoKind::HecateMax { .. } | ProtoKind::HecateGx03Tws => {
            (5..=512).contains(&i.output_len) && (8..=512).contains(&i.input_len)
        }
        ProtoKind::EdifierHaloSpaceEc => {
            (64..=512).contains(&i.output_len) && (64..=512).contains(&i.input_len)
        }
        ProtoKind::HyperxCloud3 => {
            (i.output_len >= 62 || i.feature_len >= 62) && i.input_len >= 5
        }
        ProtoKind::HyperxFlightS { .. } => {
            (16..=512).contains(&i.output_len) && (8..=512).contains(&i.input_len)
        }
        ProtoKind::EightBitDoDinput => {
            matches!(i.usage, 0x0004 | 0x0005) && (15..=128).contains(&i.input_len)
        }
        ProtoKind::EightBitDoUltimate2Dongle => {
            (8..=64).contains(&i.output_len) && (24..=64).contains(&i.input_len)
        }
        ProtoKind::AtkHoltekF0 => i.feature_len == 9 && i.input_len >= 10,
        ProtoKind::AstroA50Gen4 => i.output_len == 64 && i.input_len == 64,
        ProtoKind::SteelSeriesRivalMouse { .. } => i.output_len >= 64 && i.input_len >= 4,
        ProtoKind::RapooVt9Feature2A => (10..=4096).contains(&i.feature_len),
        ProtoKind::RapooVt9Passive => (7..=4096).contains(&i.input_len),
        ProtoKind::RapooV700Passive => {
            matches!(i.usage, 0x0002 | 0x000e) && (9..=4096).contains(&i.input_len)
        }
        ProtoKind::LenovoLegion520 { .. } => i.feature_len == 520 && i.input_len == 8,
        ProtoKind::AtkPhantom8k => {
            i.input_len == 64
                && i.output_len == 64
                && ((i.product_id == 0x124f && path_has_mi(&i.path, 3) && i.feature_len == 0)
                    || (i.product_id == 0x12f5
                        && ((path_has_mi(&i.path, 3) && i.feature_len == 0)
                            || (path_has_mi(&i.path, 1) && i.feature_len == 32))))
        }
        ProtoKind::RoseFirstAngel => {
            i.input_len == 64
                && i.output_len == 64
                && i.feature_len == 0
                && i.product.trim().eq_ignore_ascii_case("rose first angel")
        }
        ProtoKind::IlovbeeRongyuanF7 => {
            i.feature_len == 65 && i.input_len == 0 && i.output_len == 0
        }
        ProtoKind::XiberiaK03s => {
            i.input_len == 64
                && i.output_len == 64
                && (i.vendor_id != 0x36f9 || i.feature_len == 0)
        }
        ProtoKind::JblHidV3 => i.feature_len >= 11 && i.input_len >= 16,
        ProtoKind::JblQuantum350 => i.feature_len >= 2,
        ProtoKind::GwolvesOld { .. } => i.feature_len == 65,
        ProtoKind::AmInfinity8k => i.feature_len >= 65,
        ProtoKind::PressPlayIcarusV2 => i.input_len >= 14 && i.output_len >= 2,
        ProtoKind::LogitechG930 => i.feature_len >= 64,
    }
}

fn match_entry(i: &HidInterface) -> Option<&'static ProtoEntry> {
    if reserved_by_rog(i) {
        return None;
    }
    let matches_usage = |entry: &ProtoEntry| {
        i.vendor_id == entry.vid
            && match entry.usage_page {
                0 => true,
                0xffff => i.usage_page >= 0xff00,
                up => i.usage_page == up,
            }
            && (entry.usage == 0 || i.usage == entry.usage)
    };
    let matches_iface = |entry: &&ProtoEntry| {
        matches_usage(entry)
            && entry.mi.is_none_or(|mi| path_has_mi(&i.path, mi))
            && capacities_match(entry.proto, i)
    };
    // 精确 PID 条目始终优先于 pid == 0 的厂商通配条目；
    // 若表中已为该 VID/PID 的同一 Usage 集合声明精确条目，则不再回退到通配条目，
    // 既避免同一设备辅助接口（如 3654:6901 的 64B FF02:0002）生成重复卡片，
    // 又不影响共享 VID 下不同 Usage 集合的通配识别（如 362D FF0A / 374A usage=2）。
    if let Some(exact) = TABLE
        .iter()
        .find(|entry| entry.pid != 0 && entry.pid == i.product_id && matches_iface(entry))
    {
        return Some(exact);
    }
    if TABLE
        .iter()
        .any(|entry| entry.pid != 0 && entry.pid == i.product_id && matches_usage(entry))
    {
        return None;
    }
    TABLE
        .iter()
        .find(|entry| entry.pid == 0 && matches_iface(entry))
}

fn target(i: &HidInterface, entry: &ProtoEntry) -> Target {
    let mut t = Target::new(BackendId::ReadonlyTable, i, 0);
    let product = i.product.trim();
    t.name = if product.is_empty()
        || product.eq_ignore_ascii_case("Wireless Receiver")
        || product.eq_ignore_ascii_case("2.4G Wireless Receiver")
        || product.eq_ignore_ascii_case("USB Composite Device")
    {
        entry.name.into()
    } else {
        product.into()
    };
    t.family = entry.family;
    t
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Parsed {
    Battery(Battery),
    Offline,
}

fn exact_battery(percent: u8, charging: Option<bool>, voltage_mv: Option<u16>) -> Parsed {
    Parsed::Battery(Battery {
        percent: Some(percent),
        estimated_percent: None,
        charging,
        voltage_mv,
        approximate: false,
        level: None,
    })
}

fn estimated_battery(percent: u8, charging: Option<bool>) -> Parsed {
    let level = match percent {
        0..=9 => BatteryLevel::Critical,
        10..=20 => BatteryLevel::Low,
        21..=50 => BatteryLevel::Medium,
        51..=99 => BatteryLevel::Good,
        _ => BatteryLevel::Full,
    };
    Parsed::Battery(Battery {
        percent: None,
        estimated_percent: Some(percent),
        charging,
        voltage_mv: None,
        approximate: true,
        level: Some(level),
    })
}

// ── 各协议家族纯解析函数（全部有独立单测覆盖）────────────────

fn build_corsair_bragi(route: u8, prop: u8, len: usize) -> Vec<u8> {
    let mut buf = vec![0u8; len.clamp(64, 65)];
    let off = usize::from(buf.len() >= 65);
    buf[off] = 0x02;
    buf[off + 1] = route;
    buf[off + 2] = 0x02;
    buf[off + 3] = prop;
    buf
}

fn parse_corsair_bragi_raw(buf: &[u8]) -> Option<u16> {
    let d = if buf.len() >= 6 && buf[0] == 0x00 && buf[1] == 0x01 {
        &buf[1..]
    } else {
        buf
    };
    if d.len() < 5 || d[0] != 0x01 {
        return None;
    }
    if d[1] == 0x02 && d[2] == 0x00 {
        return Some(u16::from_le_bytes([d[3], d[4]]));
    }
    if d.len() >= 6 && d[2] == 0x02 && d[3] == 0x00 {
        return Some(u16::from_le_bytes([d[4], d[5]]));
    }
    None
}

fn parse_corsair_void_elite(buf: &[u8]) -> Option<Parsed> {
    let d = if buf.len() >= 6 && buf[0] == 0x00 && buf[1] == 0x64 {
        &buf[1..]
    } else {
        buf
    };
    if d.len() < 5 || d[0] != 0x64 || d[3] != 0xb1 {
        return None;
    }
    if d[4] == 0 {
        return Some(Parsed::Offline);
    }
    let level = d[2] & 0x7f;
    if level > 100 {
        return None;
    }
    Some(exact_battery(level, Some(d[4] == 4 || d[4] == 5), None))
}

fn parse_steelseries_aerox(buf: &[u8]) -> Option<Parsed> {
    let d = if buf.len() >= 3 && buf[0] == 0x00 && buf[1] == 0xd2 {
        &buf[1..]
    } else {
        buf
    };
    if d.len() < 2 || d[0] != 0xd2 {
        return None;
    }
    let raw = d[1];
    let charging = (raw & 0x80) != 0;
    let v = raw & 0x7f;
    if (1..=21).contains(&v) {
        Some(estimated_battery((v - 1) * 5, Some(charging)))
    } else if v <= 100 {
        Some(exact_battery(v, Some(charging), None))
    } else {
        None
    }
}

fn parse_keychron_keyboard(buf: &[u8]) -> Option<Parsed> {
    if buf.len() >= 21 && buf[0] == 0xb4 && buf[1] == 0x06 && buf[20] <= 100 {
        Some(exact_battery(buf[20], None, None))
    } else {
        None
    }
}

fn parse_keychron_telink(buf: &[u8]) -> Option<Parsed> {
    let body = if buf.len() >= 12 && buf[0] == 0x51 && buf[1] == 0x06 {
        &buf[1..]
    } else {
        buf
    };
    if body.len() < 11 || body[0] != 0x06 {
        return None;
    }
    if body[1] != 0x01 && !(body[3] == 0x34 && body[4] == 0x34) {
        return None;
    }
    let pct = body[10];
    if !(1..=100).contains(&pct) {
        return None;
    }
    let charging = body.get(11).map(|&b| (b & 0x03) == 1);
    Some(exact_battery(pct, charging, None))
}

fn build_nordic_mouse(wireless: bool, len: usize) -> Vec<u8> {
    let mut req = vec![0u8; len.clamp(64, 65)];
    let off = usize::from(req.len() >= 65);
    let body = &mut req[off..off + 64];
    body[0] = 0x01 | if wireless { 0x40 } else { 0x00 };
    body[2] = 0x81;
    body[3] = 0x01;
    let sum: u8 = body[..63].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    body[63] = 0xa1u8.wrapping_sub(sum);
    req
}

fn parse_nordic_mouse(buf: &[u8]) -> Option<Parsed> {
    let d = if buf.len() >= 13 && buf[0] == 0x00 && (buf[1] & 0x3f) == 0x01 && buf[4] == 0x01 {
        &buf[1..]
    } else {
        buf
    };
    if d.len() < 12 || (d[0] & 0x3f) != 0x01 || d[3] != 0x01 {
        return None;
    }
    let is_v2 = matches!(
        (d[6], d[7]),
        (0x15, 0x19) | (0x2d, 0x36) | (0xda, 0x0b) | (0x8a, 0x24) | (0x34, 0x34)
    ) || (d[6] > 100 && d[11] <= 100)
        || (d[6] == 0 && d[10] <= 3 && (1..=100).contains(&d[11]));
    let pct = if is_v2 { d[11] } else { d[6] };
    if pct > 100 || (pct == 0 && (!is_v2 || d[10] == 0)) {
        return None;
    }
    let raw_st = if is_v2 { d[10] } else { d[5] };
    let charging = match raw_st {
        1 => Some(true),
        0 | 2 | 3 => Some(false),
        _ => None,
    };
    Some(exact_battery(pct, charging, None))
}

fn parse_dualshock4(buf: &[u8], dongle: bool) -> Option<Parsed> {
    let b = if buf.len() >= 32 && buf[0] == 0x01 {
        if dongle && (buf[31] & 0x04) != 0 {
            return Some(Parsed::Offline);
        }
        buf[30]
    } else if buf.len() >= 34 && buf[0] == 0x11 {
        buf[32]
    } else {
        return None;
    };
    let lvl = b & 0x0f;
    let cable = (b & 0x10) != 0;
    let (pct, charging) = if cable {
        if lvl < 10 {
            ((lvl * 10 + 5).min(100), true)
        } else if lvl == 10 {
            (100, false)
        } else {
            return None;
        }
    } else if lvl <= 10 {
        ((lvl * 10 + 5).min(100), false)
    } else {
        return None;
    };
    Some(estimated_battery(pct, Some(charging)))
}

fn parse_switch_pro(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 3 || buf[0] != 0x30 {
        return None;
    }
    let hi = (buf[2] >> 4) & 0x0f;
    let charging = (hi & 0x01) != 0;
    let step = (hi >> 1) & 0x07;
    if step > 4 {
        return None;
    }
    Some(estimated_battery(step * 25, Some(charging)))
}

fn beitong_scramble(v: u8) -> u8 {
    const NIBBLES: [u8; 16] = [
        0x0, 0xa, 0x6, 0xf, 0x1, 0xc, 0x2, 0x9, 0xe, 0x3, 0x7, 0xd, 0x4, 0xb, 0x5, 0x8,
    ];
    (NIBBLES[usize::from(v >> 4)] << 4) | ((v & 0x0f) ^ 0x08)
}

fn beitong_unscramble(v: u8) -> u8 {
    const INV: [u8; 16] = [
        0x0, 0x4, 0x6, 0x9, 0xc, 0xe, 0x2, 0xa, 0xf, 0x7, 0x1, 0xd, 0x5, 0xb, 0x8, 0x3,
    ];
    (INV[usize::from(v >> 4)] << 4) | ((v & 0x0f) ^ 0x08)
}

fn parse_beitong_kp40_mode(buf: &[u8], scrambled: bool) -> Option<Parsed> {
    if buf.len() < 5 || buf[0] != 0x02 {
        return None;
    }
    if scrambled {
        if beitong_unscramble(buf[1]) != 0x15 || beitong_unscramble(buf[3]) != 0x00 {
            return None;
        }
        let pct = beitong_unscramble(buf[2]);
        if !(1..=100).contains(&pct) {
            return None;
        }
        let state = beitong_unscramble(buf[4]);
        return Some(exact_battery(pct, Some((state & 0x0f) != 0), None));
    }
    if buf[1] != 0x15 || buf[3] != 0x00 || (buf[4] & 0xf0) != 0x50 || !(1..=100).contains(&buf[2]) {
        return None;
    }
    Some(exact_battery(buf[2], Some((buf[4] & 0x0f) != 0), None))
}

#[cfg(test)]
fn parse_beitong_kp40(buf: &[u8]) -> Option<Parsed> {
    parse_beitong_kp40_mode(buf, false)
}

fn compx_checksum(frame: &[u8; 16]) -> u8 {
    let sum: u8 = frame.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    0x55u8.wrapping_sub(sum)
}

fn build_compx17_battery() -> [u8; 17] {
    let mut frame = [0u8; 17];
    frame[0] = 0x08;
    frame[1] = 0x04;
    let head: [u8; 16] = frame[..16].try_into().unwrap();
    frame[16] = compx_checksum(&head);
    frame
}

fn parse_compx17(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 17 || !matches!(buf[0], 0x08 | 0x09) || buf[1] != 0x04 {
        return None;
    }
    let head: [u8; 16] = buf[..16].try_into().ok()?;
    let expected = compx_checksum(&head);
    let mut alt = head;
    alt[0] = 0x08;
    let expected_alt = compx_checksum(&alt);
    let expected_no_rid = expected.wrapping_add(buf[0]);
    if buf[16] != expected && buf[16] != expected_alt && buf[16] != expected_no_rid {
        return None;
    }
    if buf[6] > 100 {
        return None;
    }
    let mv = u16::from_be_bytes([buf[8], buf[9]]);
    Some(exact_battery(buf[6], Some(buf[7] != 0), (mv > 0).then_some(mv)))
}

fn parse_vaxee(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 6 || buf[5] > 20 {
        return None;
    }
    Some(estimated_battery(buf[5] * 5, None))
}

fn parse_cooler_master_mm(buf: &[u8]) -> Option<Parsed> {
    let d = if buf.len() >= 13 && buf[0] == 0x00 && buf[1] == 0x47 && buf[2] == 0x81 {
        &buf[1..]
    } else {
        buf
    };
    if d.len() < 12 || d[0] != 0x47 || d[1] != 0x81 || !(1..=100).contains(&d[10]) {
        return None;
    }
    Some(exact_battery(d[10], Some(d[11] != 0), None))
}

fn interpolate_mv_curve(mv: u16, curve_mv: &[u16], curve_pct: &[u8]) -> u8 {
    if mv <= curve_mv[0] {
        return curve_pct[0];
    }
    let last = curve_mv.len() - 1;
    if mv >= curve_mv[last] {
        return curve_pct[last];
    }
    for idx in 0..last {
        if mv <= curve_mv[idx + 1] {
            let num = u32::from(mv - curve_mv[idx]) * u32::from(curve_pct[idx + 1] - curve_pct[idx]);
            let den = u32::from(curve_mv[idx + 1] - curve_mv[idx]);
            let pct = u32::from(curve_pct[idx]) + (num + den / 2) / den;
            return pct.min(100) as u8;
        }
    }
    100
}

fn parse_razer_bsv2_2020(buf: &[u8]) -> Option<Parsed> {
    const PREFIX: [u8; 9] = [0xff, 0x0f, 0x05, 0xfe, 0x12, 0x04, 0x1f, 0x08, 0x05];
    if buf.len() < 15 || !buf.starts_with(&PREFIX) || buf[14] > 100 {
        return None;
    }
    let state = buf[11];
    let mv = u16::from_be_bytes([buf[12], buf[13]]);
    let voltage = (2500..=5000).contains(&mv).then_some(mv);
    let charging = Some(state == 0x09);
    let mut b = estimated_battery(buf[14], charging);
    if let Parsed::Battery(ref mut bat) = b {
        bat.voltage_mv = voltage;
    }
    Some(b)
}

fn build_razer_pa(cmd_id: u8, cmd_type: u8, len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len.clamp(64, 65)];
    out[0] = 0x02;
    out[1] = 0x80;
    out[2] = if cmd_type == 0x02 { 0x07 } else { 0x08 };
    out[5] = 0x50; // 'P'
    out[6] = 0x41; // 'A'
    out[7] = if cmd_type == 0x02 { 0x0e } else { 0x08 };
    out[9] = cmd_type;
    out[10] = cmd_id;
    if cmd_type == 0x02 {
        out[11] = 0x01;
    }
    out
}

fn parse_razer_pa(buf: &[u8], cmd_id: u8) -> Option<u8> {
    for off in [0isize, -1isize] {
        let c = (12 + off) as usize;
        if off == 0 && buf.first().copied() != Some(0x02) {
            continue;
        }
        if c + 3 < buf.len() && buf[c] == cmd_id && buf[c + 1] == 0x01 {
            return Some(buf[c + 3]);
        }
    }
    None
}

fn parse_ss_arctis1(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 4 {
        return None;
    }
    if buf[2] == 0x01 {
        return Some(Parsed::Offline);
    }
    if buf[3] > 100 {
        return None;
    }
    Some(exact_battery(buf[3], Some(false), None))
}

fn parse_ss_arctis7(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 4 || buf[0] != 0x06 || buf[1] != 0x18 || buf[2] == 0 {
        return None;
    }
    Some(exact_battery(buf[2].min(100), Some(false), None))
}

fn parse_ss_arctis9(buf: &[u8]) -> Option<Parsed> {
    let d = if buf.len() >= 6 && buf[0] == 0x00 && buf[1] == 0xaa { &buf[1..] } else { buf };
    if d.len() < 5 || d[0] != 0xaa || d[1] != 0x01 {
        return None;
    }
    let raw = d[3].clamp(0x64, 0x9a);
    let pct = (u32::from(raw - 0x64) * 100 / u32::from(0x9au8 - 0x64u8)) as u8;
    Some(exact_battery(pct, Some(d[4] == 0x01), None))
}

fn parse_ss_pro_wireless(buf: &[u8]) -> Option<Parsed> {
    if buf.is_empty() {
        return None;
    }
    let step = if buf[0] == 0x00 && buf.len() >= 2 && buf[1] <= 4 { buf[1] } else { buf[0] };
    (step <= 4).then(|| estimated_battery(step * 25, Some(false)))
}

fn parse_ss_nova_pro(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 16 || buf[0] != 0x06 || buf[15] == 0x01 || buf[6] > 8 {
        return None;
    }
    let pct = ((u32::from(buf[6]) * 100 + 4) / 8).min(100) as u8;
    Some(estimated_battery(pct, Some(buf[15] == 0x02)))
}

fn parse_ss_nova_elite(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 16 || buf[0] != 0x01 || buf[1] != 0xb0 || buf[6] > 100 {
        return None;
    }
    if buf[14] == 0x01 || buf[15] == 0x01 {
        return Some(Parsed::Offline);
    }
    Some(exact_battery(buf[6], Some(buf[15] == 0x02), None))
}

fn parse_ss_gamebuds(buf: &[u8]) -> Option<Parsed> {
    let d = if buf.len() >= 8 && buf[0] == 0x00 && buf[1] == 0xb0 { &buf[1..] } else { buf };
    if d.len() < 7 || d[0] != 0xb0 {
        return None;
    }
    let left = (d[3] == 0x03 && d[5] <= 100).then_some(d[5]);
    let right = (d[4] == 0x03 && d[6] <= 100).then_some(d[6]);
    match (left, right) {
        (Some(l), Some(r)) => Some(exact_battery(l.min(r), Some(false), None)),
        (Some(p), None) | (None, Some(p)) => Some(exact_battery(p, Some(false), None)),
        (None, None) => Some(Parsed::Offline),
    }
}

fn parse_hyperx_haste2(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 8 || buf[0] != 0x51 || buf[1] != 0x02 || buf[2] > 100 {
        return None;
    }
    let mv = u16::from_le_bytes([buf[6], buf[7]]);
    let voltage = (2500..=5000).contains(&mv).then_some(mv);
    Some(exact_battery(buf[2], Some(buf[3] == 1), voltage))
}

fn parse_hyperx_cloud3s(buf: &[u8]) -> Option<(Option<u8>, Option<bool>)> {
    if buf.len() < 7 || buf[0] != 0x0c || buf[6] == 0xff {
        return None;
    }
    if buf[5] == 0x06 && buf[6] <= 100 {
        return Some((Some(buf[6]), Some(false)));
    }
    if buf[5] == 0x48 {
        return Some((None, Some(buf[6] != 0)));
    }
    None
}

fn parse_hyperx_flight(buf: &[u8]) -> Option<Parsed> {
    if !(buf.len() == 15 || buf.len() == 20 || (buf.len() >= 15 && buf[0] == 0x21)) {
        return None;
    }
    let mv = u16::from_be_bytes([buf[3], buf[4]]);
    if mv == 0 {
        return None;
    }
    if mv > 0x100b {
        let mut p = estimated_battery(100, Some(true));
        if let Parsed::Battery(ref mut b) = p {
            b.voltage_mv = Some(mv);
        }
        return Some(p);
    }
    const MV: [u16; 9] = [3300, 3648, 3700, 3750, 3800, 3850, 3900, 3940, 3975];
    const PCT: [u8; 9] = [0, 5, 15, 30, 50, 70, 85, 95, 100];
    let pct = interpolate_mv_curve(mv, &MV, &PCT);
    let mut p = estimated_battery(pct, Some(false));
    if let Parsed::Battery(ref mut b) = p {
        b.voltage_mv = Some(mv);
    }
    Some(p)
}

fn build_sinowealth65(len: usize) -> Vec<u8> {
    let mut full = [0u8; 65];
    full[3] = 0x02;
    full[4] = 0x02;
    full[5] = 0x00;
    full[6] = 0x83;
    if len == 64 {
        full[1..].to_vec()
    } else {
        full.to_vec()
    }
}

fn parse_sinowealth65(buf: &[u8]) -> Option<Parsed> {
    if buf.len() >= 4 && buf[0] == 0x03 && buf[1] == 0x00 && buf[2] <= 100 {
        return Some(exact_battery(buf[2], Some(buf[3] != 0), None));
    }
    if buf.len() < 8 {
        return None;
    }
    for idx in 5..buf.len().saturating_sub(2) {
        if buf[idx] == 0x83
            && buf[idx - 1] == 0x00
            && buf[idx - 2] == 0x02
            && (buf[idx - 5] == 0xa1 || buf[idx - 5] == 0xa2)
        {
            return Some(exact_battery(buf[idx + 2].min(100), Some(buf[idx + 1] != 0), None));
        }
    }
    None
}

fn parse_sony_pulse3d(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 5 || buf[0] != 0xb0 {
        return None;
    }
    if (buf[4] & 0x08) == 0 {
        return Some(Parsed::Offline);
    }
    if buf[3] == 0x80 {
        return Some(estimated_battery(100, Some(true)));
    }
    (buf[3] <= 100).then(|| exact_battery(buf[3], Some(false), None))
}

fn parse_logi_astro(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 9 || buf[0] != 0x02 || buf[1] != 0x0c || buf[4] != 0x06 || buf[6] > 100 {
        return None;
    }
    Some(exact_battery(buf[6], Some(buf[8] != 0), None))
}

fn parse_audeze_maxwell(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 7
        || buf[0] != 0x05
        || buf[1] != 0x5d
        || buf[4] != 0xd6
        || buf[5] != 0x0c
        || buf[6] > 100
    {
        return None;
    }
    Some(exact_battery(buf[6], Some(false), None))
}

fn parse_jbl_q910(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 2 || buf[0] != 0x08 || buf[1] > 100 {
        return None;
    }
    Some(exact_battery(buf[1], Some(false), None))
}

fn parse_alienware_kb(buf: &[u8]) -> Option<Parsed> {
    let d = if buf.len() >= 5 && buf[0] == 0x00 && buf[1] == 0x0e && buf[2] == 0xa1 {
        &buf[1..]
    } else {
        buf
    };
    if d.len() < 4 || d[0] != 0x0e || d[1] != 0xa1 || d[2] > 100 {
        return None;
    }
    Some(exact_battery(d[2], Some(d[3] == 0x04), None))
}

fn parse_nzxt_lift_elite(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 23 || buf[0] != 0x4e || buf[1] != 0x02 || buf[2] != 0x97 {
        return None;
    }
    let pct = u16::from_le_bytes([buf[17], buf[18]]);
    if pct > 100 {
        return None;
    }
    let mv = u16::from_le_bytes([buf[8], buf[9]]);
    let voltage = (2500..=5000).contains(&mv).then_some(mv);
    Some(exact_battery(pct as u8, Some((buf[22] & 0x01) != 0), voltage))
}

fn parse_msi_versa(buf: &[u8], pro_mode: bool) -> Option<Parsed> {
    if pro_mode {
        let d = if buf.len() >= 11 && buf[0] == 0x00 && buf[7] == 0x05 { &buf[1..] } else { buf };
        if d.len() < 10 || d[6] != 0x05 || !(1..=100).contains(&d[8]) {
            return None;
        }
        return Some(exact_battery(d[8], Some(d[9] == 0x01), None));
    }
    let d = if buf.len() >= 16 && buf[0] == 0x00 && buf[1] == 0x0f && buf[2] == 0x20 {
        &buf[1..]
    } else {
        buf
    };
    if d.len() < 15 || d[0] != 0x0f || d[1] != 0x20 || (d[14] & 0x7f) > 100 {
        return None;
    }
    if d[14] == 0 {
        return Some(Parsed::Offline);
    }
    Some(exact_battery(d[14] & 0x7f, Some((d[14] & 0x80) != 0), None))
}

fn build_finalmouse(cmd: u8, len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len.clamp(64, 65)];
    out[0] = 0x04;
    out[1] = 0x02;
    out[2] = 0x80 | (cmd & 0x7f);
    out
}

fn parse_finalmouse(buf: &[u8], expected_cmd: u8) -> Option<Parsed> {
    if buf.len() < 4 || buf[0] != 0x05 || (buf[2] & 0x7f) != expected_cmd {
        return None;
    }
    let plen = usize::from(buf[3]);
    if buf.len() < 4 + plen {
        return None;
    }
    let p = &buf[4..4 + plen];
    match expected_cmd {
        36 if plen >= 1 => (p[0] == 0).then_some(Parsed::Offline),
        38 if plen >= 3 && p[0] <= 100 => {
            let mv = u16::from_le_bytes([p[1], p[2]]);
            let voltage = (2500..=5000).contains(&mv).then_some(mv);
            Some(exact_battery(p[0], Some(false), voltage))
        }
        5 if plen >= 2 => {
            let mv = u16::from_le_bytes([p[0], p[1]]);
            if mv == 0 || mv == 0xffff {
                return None;
            }
            const MV: [u16; 7] = [3000, 3620, 3660, 3740, 3880, 4170, 4380];
            const PCT: [u8; 7] = [0, 5, 10, 25, 50, 75, 100];
            let pct = interpolate_mv_curve(mv, &MV, &PCT);
            let mut out = estimated_battery(pct, Some(false));
            if let Parsed::Battery(ref mut b) = out {
                b.voltage_mv = Some(mv);
            }
            Some(out)
        }
        _ => None,
    }
}

fn parse_nvidia_shield_pct(buf: &[u8]) -> Option<u8> {
    if buf.len() >= 15 && buf[0] == 0x03 && buf[1] == 0x07 && buf[2] == 0x00 && buf[14] <= 100 {
        Some(buf[14])
    } else {
        None
    }
}

fn parse_nvidia_shield_charge(buf: &[u8]) -> Option<bool> {
    if buf.len() < 15 || buf[0] != 0x03 || buf[1] != 0x3a || buf[2] != 0x00 {
        return None;
    }
    let (conn, ctype, st) = (buf[3], buf[4], buf[5]);
    if conn > 1 || ctype > 2 || (st > 3 && st != 8) || (conn == 1 && st == 0) {
        return None;
    }
    Some(conn == 1 && st == 2)
}

fn parse_amazon_luna(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 2 || buf[0] != 0x04 || buf[1] == 0 {
        return None;
    }
    let pct = ((u32::from(buf[1]) * 100 + 127) / 255).min(100) as u8;
    Some(exact_battery(pct, Some(false), None))
}

fn parse_steam_2025(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 3 || buf[0] != 0x43 || buf[2] > 100 {
        return None;
    }
    Some(exact_battery(buf[2], Some(buf[1] == 2), None))
}

fn parse_sinput(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 3 || buf[0] != 0x01 || !matches!(buf[1], 2..=4) {
        return None;
    }
    if buf[1] == 3 {
        return Some(exact_battery(100, Some(false), None));
    }
    if !(1..=100).contains(&buf[2]) {
        return None;
    }
    Some(exact_battery(buf[2], Some(buf[1] == 2), None))
}

fn parse_darmoshark_v2(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 22 || buf[0] != 0xb6 || buf[1] != 0x05 {
        return None;
    }
    let p = buf[20];
    let pct = p & 0x7f;
    if pct > 100 {
        return None;
    }
    Some(exact_battery(pct, Some((p & 0x80) != 0), None))
}

fn parse_rongyuan_f7(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 7 {
        return None;
    }
    let d = if buf.len() >= 8
        && matches!(buf[0], 0x00 | 0x03)
        && ((buf[5] == 0x01 && buf[7] == 0x01)
            || (buf[1] <= 0x01 && buf[6] == 0x01 && (1..=3).contains(&buf[7])))
    {
        &buf[1..]
    } else if (buf[4] == 0x01 && buf[6] == 0x01)
        || (buf[0] <= 0x01 && buf[5] == 0x01 && (1..=3).contains(&buf[6]))
    {
        buf
    } else {
        return None;
    };
    if d.len() < 7 {
        return None;
    }
    if d[4] == 0x01 && d[6] == 0x01 {
        if d[1] > 100 || d[3] > 1 || (d[1] == 0 && d[3] == 0) {
            return None;
        }
        return Some(exact_battery(d[1], Some(d[3] == 1), None));
    }
    if d[0] <= 0x01 && d[5] == 0x01 {
        if d[6] == 0x02 || (d[6] == 0x03 && d[4] == 0 && (1..=100).contains(&d[2])) {
            if d[4] != 0 {
                return Some(Parsed::Offline);
            }
            return (1..=100).contains(&d[2]).then(|| exact_battery(d[2], Some(false), None));
        }
        if d[6] == 0x01 || d[6] == 0x03 {
            if d[3] != 0 {
                return Some(Parsed::Offline);
            }
            return (1..=100).contains(&d[1]).then(|| exact_battery(d[1], Some(false), None));
        }
    }
    None
}

fn parse_machenike_iton(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 3 {
        return None;
    }
    let p = if buf[0] == 0xa1 && buf.len() >= 3 { &buf[1..] } else { buf };
    if p[0] == 0x50 && p.len() >= 2 {
        let ws = p[1];
        if ws == 0x00 {
            return Some(Parsed::Offline);
        }
        let mut bat = None;
        if p.len() >= 5 && p[2] == 0x03 {
            let end = (4 + usize::from(p[3])).min(p.len());
            if end >= 8 && p[4] == 0x02 && p[5] == 0x04 && p[6] == 0x25 {
                bat = Some(p[7]);
            }
            if bat.is_none() {
                for k in 4..end.saturating_sub(2) {
                    if p[k] == 0x02 && p[k + 1] == 0x25 {
                        bat = Some(p[k + 2]);
                        break;
                    }
                }
            }
            if bat.is_none() {
                for k in 4..end.saturating_sub(1) {
                    if p[k] == 0x25 && (p[k + 1] == 0xbc || (1..=100).contains(&p[k + 1])) {
                        bat = Some(p[k + 1]);
                        break;
                    }
                }
            }
        }
        return match bat {
            Some(0xbc) => Some(estimated_battery(100, Some(true))),
            Some(v @ 1..=100) => Some(exact_battery(v, Some(ws == 0x02), None)),
            _ if ws == 0x02 => Some(estimated_battery(100, Some(true))),
            _ => None,
        };
    }
    if p.len() >= 3 && p[0] == 0x02 {
        let bat = if p[1] == 0x25 {
            Some(p[2])
        } else {
            (0..p.len().saturating_sub(2)).find_map(|k| (p[k] == 0x02 && p[k + 1] == 0x25).then(|| p[k + 2]))
        };
        return match bat {
            Some(0xbc) => Some(estimated_battery(100, Some(true))),
            Some(v @ 1..=100) => Some(exact_battery(v, Some(false), None)),
            _ => None,
        };
    }
    None
}

fn parse_incott09(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 3 || buf[0] != 0x09 {
        return None;
    }
    if buf[1] == 0x89 {
        if buf.len() < 9 || buf[8] != 0x5a || !(1..=100).contains(&buf[2]) {
            return None;
        }
        return Some(exact_battery(buf[2], Some(false), None));
    }
    let d = &buf[1..];
    if d.len() >= 7 && d[0] <= 1 && (1..=100).contains(&d[1]) && d[2] <= 5 && d[3] <= 6 && d[5] == 0 && d[6] == 0 {
        return Some(exact_battery(d[1], Some(d[0] != 0), None));
    }
    let pct = d[0] & 0x7f;
    (1..=100).contains(&pct).then(|| exact_battery(pct, Some((d[0] & 0x80) != 0), None))
}

fn parse_lenovo_m6x(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 6 {
        return None;
    }
    let r = if buf[0] == 0x00
        && ((buf.len() >= 33 && matches!(buf[1], 0x10 | 0xc0)) || (buf.len() >= 7 && buf[1] == 0xc0))
    {
        &buf[1..]
    } else {
        buf
    };
    let (online, bat, chg) = if r[0] == 0x10 && r.len() >= 32 && r[1] == 0x00 && r[14] <= 1 {
        (r[14], r[13], r[12])
    } else if r[0] == 0xc0 && r.len() >= 6 {
        (r[1], r[2], r[3])
    } else {
        return None;
    };
    if online == 0 {
        return Some(Parsed::Offline);
    }
    if chg > 2 || bat > 100 || (bat == 0 && chg == 0) {
        return None;
    }
    Some(exact_battery(bat, Some(chg == 1), None))
}

fn parse_lenovo_voip(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 8 || buf[0] != 0x27 || buf[1] != 0x01 {
        return None;
    }
    if buf[2] != 0 {
        return Some(Parsed::Offline);
    }
    (buf[7] <= 100).then(|| exact_battery(buf[7], Some(false), None))
}

fn parse_rog_pelta_batt(buf: &[u8]) -> Option<Parsed> {
    if buf.len() != 64 || buf[0] != 0xcc {
        return None;
    }
    let echoed = buf[1] == 0x12 && buf[2] == 0x07 && buf[3] == 0 && buf[4] == 0;
    if (buf[1] == 0xff && buf[2] == 0xaa) || (echoed && buf[5] == 0xff && buf[6] == 0xaa) {
        return Some(Parsed::Offline);
    }
    if !echoed || buf[6] > 100 {
        return None;
    }
    Some(exact_battery(buf[6], None, None))
}

fn parse_rog_pelta_charge(buf: &[u8]) -> Option<bool> {
    if buf.len() == 64 && buf[0] == 0xcc && buf[1] == 0x12 && buf[2] == 0x08 && buf[3] == 0 && buf[4] == 0 && buf[5] <= 1 {
        Some(buf[5] != 0)
    } else {
        None
    }
}

fn parse_jabra_gnp(buf: &[u8], addr: u8, seq: u8) -> Option<Parsed> {
    if buf.len() < 9
        || buf[0] != 0x05
        || buf[1] != 0x00
        || buf[2] != addr
        || buf[3] != seq
        || (buf[4] & 0xc0) != 0xc0
        || buf[5] != 0x12
        || buf[6] != 0x02
    {
        return None;
    }
    let flen = usize::from(buf[4] & 0x3f);
    if flen < 8 || flen + 1 > buf.len() || buf[8] > 100 {
        return None;
    }
    Some(exact_battery(buf[8], Some((buf[7] & 0x01) != 0), None))
}

fn crc8_epos(data: &[u8]) -> u8 {
    let mut crc = 0xffu8;
    for &byte in data {
        crc ^= byte;
        for _ in 0..8 {
            crc = if (crc & 0x80) != 0 { (crc << 1) ^ 0x07 } else { crc << 1 };
        }
    }
    crc
}

fn build_epos_h3pro(wired: bool, len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len.max(107)];
    out[0] = 0x01;
    out[1] = 0xeb;
    out[2] = 0xfe;
    out[3] = 0x01;
    out[5] = 0x04;
    out[7] = if wired { 0x01 } else { 0x05 };
    out[9] = 0x04;
    out[13] = 0x12;
    out[15] = 0x03;
    out[11] = crc8_epos(&out[13..17]);
    out
}

fn parse_epos_h3pro(buf: &[u8], wired: bool) -> Option<Parsed> {
    if buf.len() < 19 || buf[0] != 0x01 || buf[1] != 0xeb || buf[2] != 0xfe || buf[5] != 0x04 || buf[6] != 0x00 {
        return None;
    }
    let target = u16::from_le_bytes([buf[7], buf[8]]);
    if !wired && target == 0x0001 {
        return Some(Parsed::Offline);
    }
    let expected = if wired { 0x0000 } else { 0x0004 };
    if target != expected {
        return None;
    }
    let plen = u16::from_le_bytes([buf[9], buf[10]]);
    if plen < 6 || buf[13] != 0x12 || buf[14] != 0x00 || buf[15] != 0x03 || buf[16] != 0x00 || buf[17] > 100 {
        return None;
    }
    Some(exact_battery(buf[17], Some(false), None))
}

fn crc16_ccitt_false(data: &[u8]) -> u16 {
    let mut crc = 0xffffu16;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if (crc & 0x8000) != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

fn build_jieli_tlv(seq: u8, target: u8, tlv_type: u8, len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len.clamp(64, 65)];
    out[1] = 0xfe;
    out[2] = seq;
    out[3] = target;
    out[5] = 0x02;
    out[8] = 0x02;
    out[10] = tlv_type;
    let crc = crc16_ccitt_false(&out[1..12]);
    out[12] = (crc >> 8) as u8;
    out[13] = (crc & 0xff) as u8;
    out
}

fn parse_jieli_tlv(buf: &[u8], expected_seq: u8) -> Option<Parsed> {
    if buf.len() < 14 || buf[1] != 0xfe || buf[2] != expected_seq {
        return None;
    }
    let plen = usize::from(u16::from_le_bytes([buf[8], buf[9]]));
    if 10 + plen + 2 > buf.len() {
        return None;
    }
    let calc = crc16_ccitt_false(&buf[1..10 + plen]);
    let got = u16::from_be_bytes([buf[10 + plen], buf[11 + plen]]);
    if calc != got {
        return None;
    }
    let mut pos = 10;
    let end = 10 + plen;
    while pos + 2 <= end {
        let t = buf[pos];
        let l = usize::from(buf[pos + 1]);
        pos += 2;
        if pos + l > end {
            break;
        }
        if t == 0x01 && l >= 1 && buf[pos] <= 100 {
            return Some(exact_battery(buf[pos], Some(false), None));
        }
        pos += l;
    }
    None
}

fn parse_rog_avnera_hs(buf: &[u8], pid: u16) -> Option<Parsed> {
    if buf.len() < 13 || buf[0] != 0xff {
        return None;
    }
    let raw = u16::from_le_bytes([buf[11], buf[12]]);
    if pid == 0x1963 {
        if buf[1] != 0x12 || buf[3] != 0xfe || buf[9] == 0x0a {
            return None;
        }
        if raw == 0 {
            return Some(Parsed::Offline);
        }
        if !(2500..=4500).contains(&raw) {
            return None;
        }
        const MV: [u16; 8] = [3320, 3500, 3600, 3700, 3800, 3900, 4000, 4150];
        const PCT: [u8; 8] = [0, 8, 20, 35, 55, 70, 85, 100];
        let lin = interpolate_mv_curve(raw, &MV, &PCT);
        let step25 = (u16::from(lin).div_ceil(25) * 25).min(100) as u8;
        let mut p = estimated_battery(step25, Some(buf[9] == 0x05));
        if let Parsed::Battery(ref mut b) = p {
            b.voltage_mv = Some(raw);
        }
        return Some(p);
    }
    if buf[1] == 0x00 || raw == 0 {
        return Some(Parsed::Offline);
    }
    if buf[1] != 0x1b || !(2500..=4500).contains(&raw) {
        return None;
    }
    let chg = buf[9] == 0x0a || pid == 0x18d7;
    let mv = raw.saturating_sub(if chg { 160 } else { 0 });
    let pct = if mv >= 4100 { 100 } else if mv >= 3800 { 75 } else if mv >= 3700 { 50 } else if mv >= 3500 { 25 } else { 10 };
    let mut p = estimated_battery(pct, Some(chg));
    if let Parsed::Battery(ref mut b) = p {
        b.voltage_mv = Some(mv);
    }
    Some(p)
}

fn parse_chaos_m2(buf: &[u8]) -> Option<Parsed> {
    if buf.len() >= 3 && buf[0] == 0x02 && buf[1] == 0x03 && (1..=100).contains(&buf[2]) {
        return Some(exact_battery(buf[2], Some(false), None));
    }
    None
}

fn parse_crociris_x7(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 9 {
        return None;
    }
    let d = if buf.len() >= 10 && buf[0] == 0x00 && buf[1] == 0x55 && buf[2] == 0x12 { &buf[1..] } else { buf };
    if d.len() < 9 || d[0] != 0x55 || d[1] != 0x12 || d[2] < 5 || usize::from(d[2]) > d.len() - 4 || d[3] != 0x00 {
        return None;
    }
    let mode = d[7] & 0x0f;
    if (mode == 1 && d[8] != 1) || mode > 1 || d[5] == 0 {
        return Some(Parsed::Offline);
    }
    if d[5] > 100 {
        return None;
    }
    Some(exact_battery(d[5], Some(d[4] == 1 && d[6] != 1), None))
}

fn build_delux_m618() -> [u8; 64] {
    let mut out = [0u8; 64];
    out[0] = 0x04;
    out[1] = 0x20;
    out[3] = 0x1a;
    out[4] = 0x06;
    out
}

fn parse_delux_m618(buf: &[u8], pid: u16) -> Option<Parsed> {
    if buf.len() < 10 || buf[0] != 0x04 {
        return None;
    }
    if pid == 0x2260 && buf.len() == 64 && buf[1] == 0 && buf[2] == 0 && buf[3] == 0x50 && buf[4] == 0x06 {
        return Some(Parsed::Offline);
    }
    if buf[3] != 0x1a {
        return None;
    }
    if buf[8] == 0 {
        return Some(Parsed::Offline);
    }
    let pct = buf[8].min(100);
    Some(exact_battery(pct, Some(buf[9] != 0 && pct < 100), None))
}

fn parse_delux_m800(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 20 || buf[0] != 0x0c || buf[2] != 0x20 || !(1..=100).contains(&buf[18]) {
        return None;
    }
    Some(exact_battery(buf[18], Some(buf[19] == 1), None))
}

fn parse_lenovo_m6x_pro(buf: &[u8], is_8k: bool) -> Option<Parsed> {
    let (pct, state) = if is_8k {
        if buf.len() < 14 || buf[0] != 0x04 || buf[3] != 0x1a || buf[7] >= 0xfe {
            return None;
        }
        if buf[8] == 0 && buf[9] == 0 {
            return None;
        }
        (buf[8], buf[9])
    } else {
        if buf.len() < 22 || buf[0] != 0x0c {
            return None;
        }
        if buf[21] == 0 {
            return Some(Parsed::Offline);
        }
        (buf[18], buf[19])
    };
    if pct > 100 || state > 2 {
        return None;
    }
    let final_pct = if state == 2 { 100 } else { pct };
    Some(exact_battery(final_pct, Some(state == 1), None))
}

fn parse_xiaomi_m002(buf: &[u8]) -> Option<Parsed> {
    if buf.len() < 6 {
        return None;
    }
    let pos = (0..4.min(buf.len().saturating_sub(3))).find(|&idx| buf[idx] == 0x16)?;
    let chg = buf[pos + 2];
    let lvl = buf[pos + 3];
    if lvl > 100 || chg > 3 {
        return None;
    }
    Some(exact_battery(lvl, Some(chg != 0 && lvl < 100), None))
}

fn parse_cherry_mw5500(buf: &[u8]) -> Option<Parsed> {
    if buf.len() != 65 || buf[0] != 0 || buf[10] != 1 {
        return None;
    }
    let pct = buf[9] & 0x7f;
    (pct <= 100).then(|| exact_battery(pct, None, None))
}

fn parse_hp_engineer1(buf: &[u8], link_offline: bool) -> Option<Parsed> {
    if buf.len() != 8
        || buf[0] != 0xb5
        || buf[1] != 0x05
        || buf[2] != 0x20
        || buf[3] != 4
        || buf[4] > 100
        || buf[6] > 1
    {
        return None;
    }
    let pct = buf[4];
    let charging = buf[6] == 1;
    if link_offline && !charging && pct == 0 {
        return Some(Parsed::Offline);
    }
    Some(exact_battery(pct, Some(charging && pct < 100), None))
}

fn parse_rawm_json(stream: &[u8]) -> Option<Parsed> {
    let start = stream.iter().position(|&b| b == b'{')?;
    let mut depth = 0usize;
    let mut in_str = false;
    let mut esc = false;
    let mut end = None;
    for (idx, &b) in stream[start..].iter().enumerate() {
        if b == 0 {
            break;
        }
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    end = Some(start + idx + 1);
                    break;
                }
            }
            _ => {}
        }
    }
    let slice = std::str::from_utf8(&stream[start..end?]).ok()?;
    let val: serde_json::Value = serde_json::from_str(slice).ok()?;
    let pct = val.get("battery")?.as_u64()?;
    if pct > 100 {
        return None;
    }
    let chg = val
        .get("charging")
        .and_then(|v| v.as_bool().or_else(|| v.as_u64().map(|n| n != 0)));
    Some(exact_battery(pct as u8, chg, None))
}

fn parse_logi_g325(frame: &[u8]) -> Option<Parsed> {
    if frame.len() < 14
        || frame[0] != 0x50
        || frame[1] != 0x23
        || frame[2] != 0x0b
        || frame[5] != 0x10
        || frame[9] != 0x07
    {
        return None;
    }
    let pct = frame[12];
    if !(1..=100).contains(&pct) {
        return None;
    }
    Some(exact_battery(pct, Some(frame[13] == 0x02), None))
}

fn parse_huawei_cd28s(frame: &[u8]) -> Option<Parsed> {
    if frame.len() != 64 || frame[0] != 0x05 || frame[3] != 0x1a || frame[7] > 0xfd {
        return None;
    }
    let level = frame[8];
    if level == 0 {
        return Some(Parsed::Offline);
    }
    if level > 100 {
        return None;
    }
    let charging = match frame[9] {
        0 => Some(false),
        1 | 2 => Some(true),
        _ => return None,
    };
    Some(exact_battery(level, charging, None))
}

fn strip_unnumbered_65(frame: &[u8]) -> Option<&[u8]> {
    match frame.len() {
        65 if frame[0] == 0x00 => Some(&frame[1..]),
        64 => Some(frame),
        _ => None,
    }
}

fn parse_alienware_aw610m(frame: &[u8]) -> Option<Parsed> {
    let p = strip_unnumbered_65(frame)?;
    if p[0] != 0xc0 || p[1] != 0x0a || p[2] != 0x04 || (p[6] & 0xfe) != 0 {
        return None;
    }
    let pct = p[10];
    if !(1..=100).contains(&pct) {
        return None;
    }
    Some(exact_battery(pct, Some(p[6] == 0x01), None))
}

fn parse_ajazz_hechi_363c(frame: &[u8]) -> Option<Parsed> {
    if frame.len() != 64 || (frame[0] & 0xfe) != 0x0a || frame[1] != 0x13 || frame[3] != 0x00 {
        return None;
    }
    let pct = frame[18];
    if pct == 0 {
        return Some(Parsed::Offline);
    }
    if pct > 100 {
        return None;
    }
    let charging = match frame[20] {
        // 无线接收器侧不携带可靠充电标志，保守留空；有线端 byte[17]==1 为充电中。
        1 => None,
        0 => Some(frame[17] == 0x01),
        _ => return None,
    };
    Some(exact_battery(pct, charging, None))
}

fn parse_skn_ultralink_8k(frame: &[u8]) -> Option<Parsed> {
    if frame.len() >= 21 && frame[0] == 0xb4 && frame[1] == 0x06 {
        let pct = frame[20] & 0x7f;
        if pct == 0 {
            return Some(Parsed::Offline);
        }
        if pct > 100 {
            return None;
        }
        return Some(exact_battery(pct, Some((frame[20] & 0x80) != 0), None));
    }
    if frame.len() >= 6 && frame[0] == 0xb6 && frame[1] == 0xe2 {
        if frame[3] == 0x00 {
            return Some(Parsed::Offline);
        }
        if frame[3] == 0x01 && (1..=100).contains(&frame[5]) {
            return Some(exact_battery(frame[5], Some(frame[4] == 0x01), None));
        }
    }
    None
}

fn parse_aula_x5_link(frame: &[u8]) -> Option<bool> {
    if frame.len() < 5 || frame[0] != 0x0a || frame[1] != 0xd0 || frame[3] != 0x00 {
        return None;
    }
    match frame[4] {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

fn parse_aula_x5_battery(frame: &[u8]) -> Option<Parsed> {
    if frame.len() < 19 || frame[0] != 0x0a || frame[1] != 0x81 || frame[3] != 0x00 || frame[17] > 1 {
        return None;
    }
    let pct = frame[18];
    if !(1..=100).contains(&pct) {
        return None;
    }
    Some(exact_battery(pct, Some(frame[17] == 0x01), None))
}

fn parse_aula_headset_55(frame: &[u8]) -> Option<Parsed> {
    if frame.len() != 64 || frame[0] != 0x55 || frame[1] != 0x65 {
        return None;
    }
    let pct = frame[2];
    match frame[3] {
        0x1a => Some(Parsed::Offline),
        0x02 if (1..=100).contains(&pct) => Some(exact_battery(pct, Some(false), None)),
        0x00 | 0x03 if (1..=100).contains(&pct) => Some(exact_battery(pct, Some(true), None)),
        0x04 if pct == 100 => Some(exact_battery(100, Some(true), None)),
        _ => None,
    }
}

fn parse_rk_mg6(frame: &[u8]) -> Option<Parsed> {
    let p = strip_unnumbered_65(frame)?;
    if (p[0] & 0x1f) != 0x01 || (p[1] & 0x0f) != 0x01 || p[2] != 0x02 {
        return None;
    }
    if (p[3] & 0x10) == 0 {
        return Some(Parsed::Offline);
    }
    if p[7] != 0x00 || !(1..=100).contains(&p[6]) {
        return None;
    }
    Some(exact_battery(p[6], Some(p[10] == 0x01), None))
}

fn parse_leobog_gm5_se(frame: &[u8]) -> Option<Parsed> {
    if frame.len() != 9 || frame[0] != 0x09 {
        return None;
    }
    if frame[1] == 0 {
        return Some(Parsed::Offline);
    }
    if frame[1] > 100 {
        return None;
    }
    Some(exact_battery(frame[1], None, None))
}

fn parse_cherry_m50(frame: &[u8]) -> Option<Parsed> {
    if frame.len() < 23
        || frame[0] != 0xa1
        || frame[1] != 0x02
        || frame[20] != 0x02
        || frame[21] != 0x25
    {
        return None;
    }
    let pct = frame[22];
    if !(1..=100).contains(&pct) {
        return None;
    }
    Some(exact_battery(pct, None, None))
}

fn parse_asus_rog_kb(frame: &[u8], pct_off: usize) -> Option<Parsed> {
    let p = strip_unnumbered_65(frame)?;
    if p[0] != 0x12 || p[1] != 0x01 || pct_off >= p.len() {
        return None;
    }
    let raw = p[pct_off];
    if raw == 0x00 || raw == 0xff {
        return Some(Parsed::Offline);
    }
    if raw > 100 {
        return None;
    }
    Some(exact_battery(raw, Some(p[8] == 0x01), None))
}

fn xor_slice(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |acc, &b| acc ^ b)
}

fn parse_razer_ff14_headset(frame: &[u8], domain: u8, xbox: bool) -> Option<Parsed> {
    if frame.len() != 64 || frame[0] != 0x02 || frame[10] != 0x21 {
        return None;
    }
    // 校验 0..63 XOR 为 0x00 或 0x02（部分固件跳过/包含 report ID 0x02）。
    if !matches!(xor_slice(&frame[..63]), 0x00 | 0x02) {
        return None;
    }
    if (frame[9] & 0x7f) != 0x00 || (domain == 0x80 && frame[9] != 0x80) {
        return None;
    }
    if xbox {
        if frame[1] != 0x02 || frame[2] != 0x60 || !(0x04..=0x34).contains(&frame[6]) {
            return None;
        }
    } else {
        if !matches!(frame[11], 0x01 | 0x02) || !(0x01..=0x31).contains(&frame[12]) {
            return None;
        }
    }
    let pct = frame[13];
    if pct == 0xff || (!xbox && pct == 0x00) {
        return Some(Parsed::Offline);
    }
    if pct > 100 {
        return None;
    }
    Some(exact_battery(pct, None, None))
}

fn parse_razer_bs_v3x(frame: &[u8]) -> Option<Parsed> {
    if frame.len() != 64
        || frame[0] != 0x07
        || frame[1] != 0x02
        || frame[2] != 0x03
        || frame[7] != 0x07
        || frame[8] != 0x80
        || xor_slice(&frame[3..63]) != 0x00
    {
        return None;
    }
    let pct = frame[10];
    if pct == 0x00 || pct == 0xff {
        return Some(Parsed::Offline);
    }
    if pct > 100 {
        return None;
    }
    Some(exact_battery(pct, None, None))
}

fn parse_ff1c_gate_online(frame: &[u8]) -> Option<bool> {
    if frame.len() != 64 || frame[0] != 0x04 || frame[3] != 0xaa || frame[7] != 0x00 {
        return None;
    }
    match frame[8] {
        0xff => Some(true),
        0x00 => Some(false),
        _ => None,
    }
}

fn parse_cherry_ff1c(frame: &[u8], cmd: u8, require_seq20: bool) -> Option<Parsed> {
    if frame.len() != 64 || frame[0] != 0x04 || frame[3] != cmd {
        return None;
    }
    if require_seq20 && (frame[1] != 0x20 || frame[7] != 0x00 || frame[9] > 1) {
        return None;
    }
    if cmd == 0x9a && frame[7] != 0x00 {
        return None;
    }
    let pct = frame[8];
    if pct == 0 {
        return Some(Parsed::Offline);
    }
    if pct > 100 {
        return None;
    }
    Some(exact_battery(pct, Some(frame[9] == 0x01), None))
}

fn parse_xiberia_55(frame: &[u8]) -> Option<Parsed> {
    if frame.len() != 64 || frame[0] != 0x55 || frame[1] != 0x65 {
        return None;
    }
    // 兼容传统 55 65 00 <pct> 与新版 55 65 <pct> <state> 两种格式。
    if frame[2] == 0x00 && (1..=100).contains(&frame[3]) {
        return Some(exact_battery(frame[3], None, None));
    }
    parse_aula_headset_55(frame)
}

fn parse_vgn_ldms(frame: &[u8]) -> Option<Parsed> {
    if !matches!(frame.len(), 33 | 64)
        || !matches!(frame[0], 0xa0 | 0xa1)
        || frame[1] != 0x02
        || frame[2] != 0x25
    {
        return None;
    }
    let pct = frame[3];
    if !(1..=100).contains(&pct) {
        return None;
    }
    Some(exact_battery(pct, None, None))
}

fn parse_savage_sg(frame: &[u8]) -> Option<Parsed> {
    let p = strip_unnumbered_65(frame)?;
    if p[0] != 0x8b || !(1..=100).contains(&p[1]) {
        return None;
    }
    Some(exact_battery(p[1], None, None))
}

fn parse_bytech_uni_gate(frame: &[u8]) -> bool {
    frame.len() >= 14
        && frame[0] == 0x08
        && frame[1] == 0xfd
        && frame[2] == 0x00
        && frame[..14].iter().fold(0u8, |a, &b| a.wrapping_add(b)) == 0xff
}

fn parse_bytech_uni_status(frame: &[u8]) -> Option<Parsed> {
    if frame.len() < 10
        || frame[0] != 0x08
        || frame[1] != 0x02
        || frame[2] != 0x00
        || (frame[3] & 0x10) != 0
        || frame[4] != 0x04
        || frame[..10].iter().fold(0u8, |a, &b| a.wrapping_add(b)) != 0xff
    {
        return None;
    }
    if frame[6] == 0x00 {
        return Some(Parsed::Offline);
    }
    if frame[6] != 0x01 {
        return None;
    }
    let pct = frame[7] & 0x7f;
    if !(1..=100).contains(&pct) {
        return None;
    }
    Some(exact_battery(pct, Some((frame[7] & 0x80) != 0), None))
}

fn parse_langtu_aa55(frame: &[u8]) -> Option<Parsed> {
    let p = strip_unnumbered_65(frame)?;
    if p[0] != 0xaa || p[1] != 0x55 || p[2] != 0xcc || p[3] != 0x33 || !matches!(p[4], 0x0e | 0xfd) {
        return None;
    }
    if p[5] == 0x00 {
        return Some(Parsed::Offline);
    }
    if p[5] > 100 {
        return None;
    }
    Some(exact_battery(p[5], None, None))
}

fn parse_eweadn_beiyin(frame: &[u8]) -> Option<Parsed> {
    let valid_len = frame.len() == 16 || frame.len() == 64;
    if !valid_len
        || frame[0] != 0x03
        || frame[1] != 0x50
        || frame[2] != 0x00
        || !(frame[3] == 0x0b || (frame.len() == 64 && frame[3] == 59))
        || (frame[4] & 0xfd) != 0x00
        || frame[5] != 0x01
    {
        return None;
    }
    if frame[6] == 0x00 {
        return Some(Parsed::Offline);
    }
    let pct = frame[6] & 0x7f;
    if !(1..=100).contains(&pct) {
        return None;
    }
    Some(exact_battery(pct, Some((frame[6] & 0x80) != 0), None))
}

fn parse_machenike_l7_air(frame: &[u8]) -> Option<Parsed> {
    if frame.len() != 64 || frame[0] != 0x04 || frame[3] != 0x1a || frame[7] != 0x00 {
        return None;
    }
    let pct = frame[8];
    if pct > 100 {
        return None;
    }
    let charging = match frame[9] {
        0x01 => Some(true),
        0x00 | 0x02 => None,
        _ => return None,
    };
    Some(exact_battery(pct, charging, None))
}

fn parse_keychron_nape_pro(frame: &[u8]) -> Option<Parsed> {
    let p = match frame.len() {
        33 if frame[0] == 0x00 => &frame[1..],
        32 => frame,
        _ => return None,
    };
    if p[0] != 0xa7 || p[1] != 0x31 {
        return None;
    }
    if p[2] == 0x00 {
        return Some(Parsed::Offline);
    }
    if p[2] > 100 {
        return None;
    }
    Some(exact_battery(p[2], Some(p[3] == 0x01), None))
}

fn parse_raigor_b5(frame: &[u8]) -> Option<Parsed> {
    if frame.len() != 8 || frame[0] != 0xb5 {
        return None;
    }
    if frame[1] == 0x67 && (1..=100).contains(&frame[7]) {
        return Some(exact_battery(frame[7], None, None));
    }
    if frame[1] == 0x05 && frame[2] == 0x94 && (1..=100).contains(&frame[6]) {
        return Some(exact_battery(frame[6], None, None));
    }
    // 英菲克 / 公版 0064 接收器 B5 01 电量应答：`B5 01 01 <pct> ...`
    if frame[1] == 0x01 && frame[2] == 0x01 && frame[3] <= 100 {
        return Some(exact_battery(frame[3], None, None));
    }
    None
}

fn parse_hs6219(frame: &[u8]) -> Option<Parsed> {
    if frame.len() != 32 || frame[0] != 0x0e || frame[1] != 0x20 {
        return None;
    }
    if (frame[9] & 0x80) == 0 {
        return Some(Parsed::Offline);
    }
    let pct = frame[8] & 0x7f;
    if !(1..=100).contains(&pct) {
        return None;
    }
    Some(exact_battery(pct, Some((frame[8] & 0x80) != 0), None))
}

fn parse_durgod_k330w(frame: &[u8]) -> Option<Parsed> {
    let p = strip_unnumbered_65(frame)?;
    if p[0] != 0x83
        || p[1] != 0x07
        || p[2] != 0xe3
        || (p[3] & 0xef) != 0x00
        || p[4] != 0xc1
        || p[5] != 0x01
        || p[6] != 0x00
        || p[7] != 0x01
    {
        return None;
    }
    let pct = p[8];
    if !(1..=100).contains(&pct) {
        return None;
    }
    Some(exact_battery(pct, None, None))
}

fn parse_bytech_916(frame: &[u8], has_charging: bool) -> Option<Parsed> {
    if frame.len() < 10
        || frame[..7] != [0x09, 0x87, 0x00, 0x00, 0x01, 0x00, 0x02]
    {
        return None;
    }
    if frame[8] == 0x00 {
        return Some(Parsed::Offline);
    }
    if frame[8] > 100 {
        return None;
    }
    let charging = if has_charging {
        if frame[7] != 0x00 || (frame[9] & 0xec) != 0x00 {
            return None;
        }
        Some((frame[9] & 0xf0) == 0x10)
    } else {
        None
    };
    Some(exact_battery(frame[8], charging, None))
}

// ── 第三批上游协议解析函数 ───────────────────────────────────

fn strip_unnumbered_33(frame: &[u8]) -> Option<&[u8]> {
    if frame.len() == 33 && frame[0] == 0x00 {
        Some(&frame[1..])
    } else if frame.len() == 32 {
        Some(frame)
    } else {
        None
    }
}

fn parse_sony_inzone_payload(raw: &[u8], expected_idx: u8) -> Option<&[u8]> {
    let p = strip_unnumbered_65(raw)?;
    if p[0] != 0xa0 || p[1] != expected_idx || !(1..=60).contains(&p[3]) {
        return None;
    }
    Some(p)
}

fn parse_sony_inzone_rf(raw: &[u8]) -> Option<bool> {
    let p = parse_sony_inzone_payload(raw, 0x03)?;
    match p[4] {
        0xcc => Some(true),
        0xdd => Some(false),
        _ => None,
    }
}

fn parse_sony_inzone_batt(raw: &[u8]) -> Option<u8> {
    let p = parse_sony_inzone_payload(raw, 0x04)?;
    match p[4] {
        0 => Some(10),
        1 => Some(40),
        2 => Some(70),
        3 => Some(100),
        _ => None,
    }
}

fn parse_sony_inzone_charge(raw: &[u8]) -> Option<bool> {
    let p = parse_sony_inzone_payload(raw, 0x09)?;
    match p[4] {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

fn centurion50_payload(raw: &[u8]) -> Option<&[u8]> {
    if raw.len() < 5 || raw[0] != 0x50 || raw[1] != 0x23 {
        return None;
    }
    let n = usize::from(raw[2]);
    if n <= 1 || 3 + n > raw.len() {
        return None;
    }
    Some(&raw[4..3 + n])
}

fn parse_centurion50_batt(data: &[u8]) -> Option<Parsed> {
    if data.is_empty() || data[0] > 100 {
        return None;
    }
    let chg = (data.len() >= 3 && data[2] <= 2).then(|| matches!(data[2], 1 | 2));
    Some(exact_battery(data[0], chg, None))
}

const LOGI_F2_HEADER: [u8; 16] = [
    0xf2, 0x01, 0x05, 0x1e, 0xfa, 0x82, 0x40, 0xce,
    0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x00,
];

fn parse_logi_f2_reply(raw: &[u8], idx: u8, fn_id: u8) -> Option<Result<&[u8], ()>> {
    if raw.len() < 20 || raw[0] != 0xf2 || raw[1] != 0x00 {
        return None;
    }
    let m = &raw[16..];
    let fnsw = ((fn_id & 0x0f) << 4) | 0x0b;
    if m[0] == idx && m[1] == fnsw {
        return Some(Ok(&m[2..]));
    }
    if m[0] == 0xff && m[1] == idx && m[2] == fnsw {
        return Some(Err(()));
    }
    None
}

fn parse_logi_f2_batt(data: &[u8]) -> Option<Parsed> {
    if data.len() < 3 || !(1..=100).contains(&data[0]) {
        return None;
    }
    let chg = (data[2] <= 2).then(|| data[2] != 0);
    Some(exact_battery(data[0], chg, None))
}

fn mv_table_to_percent(mv: i32, table: &[f64; 11]) -> u8 {
    let f = f64::from(mv);
    if f <= table[0] {
        return 0;
    }
    if f >= table[10] {
        return 100;
    }
    for idx in 0..10 {
        let (lo, hi) = (table[idx], table[idx + 1]);
        if f >= lo && f <= hi {
            let frac = if hi > lo { (f - lo) / (hi - lo) } else { 0.0 };
            let pct = (idx as f64 * 10.0 + frac * 10.0).floor() as i32;
            return pct.clamp(0, 100) as u8;
        }
    }
    100
}

const STINGER_CHG_MV: [f64; 11] = [
    3400.0, 3830.9, 3870.7, 3916.2, 3929.9, 3945.6, 3967.4, 4000.0, 4049.7, 4090.0, 4130.0,
];
const STINGER_DIS_MV: [f64; 11] = [
    3517.4, 3650.8, 3699.8, 3738.1, 3763.3, 3784.7, 3838.1, 3905.2, 3954.2, 4042.3, 4120.5,
];
const STINGER_CONN_PREFIX: [u8; 20] = [
    0xff, 0x07, 0x00, 0xfd, 0x04, 0x00, 0x00, 0x02, 0x82, 0x03,
    0x05, 0x29, 0x0f, 0x00, 0x00, 0x03, 0x68, 0x10, 0x00, 0x00,
];
const STINGER_BATT_PREFIX: [u8; 12] = [
    0xff, 0x07, 0x00, 0xfd, 0x04, 0x0c, 0xf1, 0x02, 0x01, 0x04, 0xf0, 0x0c,
];

fn parse_stinger_conn(raw: &[u8]) -> Option<bool> {
    if raw.len() < 20
        || raw[0] != 0xff
        || !raw[1..].iter().any(|&b| b != 0)
        || raw.starts_with(&STINGER_CONN_PREFIX)
        || (raw[1] == 0x01 && raw[2] == 0x00)
        || (raw[1] == 0x12 && raw[2] == 0x05)
    {
        return None;
    }
    match raw[11] {
        0x01 => Some(true),
        0x00 => Some(false),
        _ => None,
    }
}

fn parse_stinger_batt(raw: &[u8], require_hp_header: bool) -> Option<Parsed> {
    if raw.len() < 13
        || raw[0] != 0xff
        || !raw[1..].iter().any(|&b| b != 0)
        || raw.starts_with(&STINGER_BATT_PREFIX)
        || (require_hp_header && (raw[1] != 0x12 || raw[2] != 0x05))
    {
        return None;
    }
    if raw[9] == 0x06 {
        return Some(exact_battery(100, Some(false), None));
    }
    if !matches!(raw[9], 0x03 | 0x05) {
        return None;
    }
    let mv = i16::from_le_bytes([raw[11], raw[12]]) as i32;
    if !(2500..=5000).contains(&mv) {
        return None;
    }
    let chg = raw[9] == 0x05;
    let pct = mv_table_to_percent(mv, if chg { &STINGER_CHG_MV } else { &STINGER_DIS_MV });
    Some(estimated_battery(pct, Some(chg)))
}

fn parse_cloud_core_batt(raw: &[u8]) -> Option<Parsed> {
    if raw.len() < 13
        || raw[0] != 0xff
        || raw[1] != 0x12
        || raw[3] != 0xfe
        || raw.starts_with(&STINGER_BATT_PREFIX)
    {
        return None;
    }
    let mv = u16::from_le_bytes([raw[11], raw[12]]) as i32;
    if mv == 0 {
        return Some(Parsed::Offline);
    }
    if !(2500..=5000).contains(&mv) {
        return None;
    }
    let pct = mv_table_to_percent(mv, &STINGER_DIS_MV);
    Some(estimated_battery(pct, None))
}

fn parse_atk_nearlink(raw: &[u8], rid: u8, seq: u8, req: &[u8]) -> Option<Parsed> {
    if raw.len() != 64 || raw[0] != rid || raw[1] != seq || raw[2] != 0x00 || raw == req {
        return None;
    }
    if !raw[3..].iter().any(|&b| b != 0) {
        return Some(Parsed::Offline);
    }
    if !matches!(raw[3], 0x00 | 0x1a) || raw[9] > 1 {
        return None;
    }
    let pct = raw[8];
    if pct == 0 {
        return Some(Parsed::Offline);
    }
    if pct > 100 {
        return None;
    }
    Some(exact_battery(pct, Some(raw[9] == 1), None))
}

fn parse_atk_hfd_kb(raw: &[u8]) -> Option<Parsed> {
    let p = strip_unnumbered_33(raw)?;
    if p[0] != 0x02 || p[1] != 0x96 || p[2] != 0x24 || p[4] > 1 {
        return None;
    }
    if !(1..=100).contains(&p[3]) {
        return None;
    }
    Some(exact_battery(p[3], Some(p[4] == 1), None))
}

fn parse_xiaomi_m001(raw: &[u8]) -> Option<Parsed> {
    let p = strip_unnumbered_33(raw)?;
    if p[0] != 0x00 || p[1] != 0x16 || p[2] != 0x02 || p[3] != 0x01 {
        return None;
    }
    if p[4] == 0 {
        return Some(Parsed::Offline);
    }
    if p[4] > 100 {
        return None;
    }
    Some(exact_battery(p[4], None, None))
}

fn parse_dareu_hs(raw: &[u8], rid: u8, target_slot: u8) -> Option<Parsed> {
    if raw.len() != 65 || raw[0] != rid {
        return None;
    }
    let r = &raw[1..];
    if (r[0] & 0x0f) != 0x02 || (r[0] & 0xf0) != target_slot || r[2] != 0x07 || r[3] != 0x80 {
        return None;
    }
    let level = r[7];
    let max = if r[8] == 0 {
        if !(1..=100).contains(&level) {
            return None;
        }
        100
    } else {
        r[8]
    };
    if level > max || max > 100 {
        return None;
    }
    let pct = ((u32::from(level) * 100 + u32::from(max) / 2) / u32::from(max)).min(100) as u8;
    Some(exact_battery(pct, None, None))
}

fn parse_betop_t9(raw: &[u8]) -> Option<Parsed> {
    const TABLE: [u8; 5] = [0, 50, 80, 100, 100];
    if raw.len() < 2 || raw[0] != 0x04 {
        return None;
    }
    let code = usize::from(raw[1] & 0x07);
    let pct = *TABLE.get(code)?;
    Some(estimated_battery(pct, None))
}

fn parse_ninjutso_state(raw: &[u8], cable: bool) -> Option<Parsed> {
    if raw.len() != 32 || raw[0] != 0x05 || raw[1] != 0x15 || raw[12] > 1 {
        return None;
    }
    if !cable && raw[12] != 1 {
        return Some(Parsed::Offline);
    }
    let (level, chg, full) = (raw[9], raw[10], raw[11]);
    if level > 100 || chg > 1 || full > 1 {
        return None;
    }
    if full == 1 {
        return matches!(level, 0 | 100).then(|| exact_battery(100, Some(false), None));
    }
    (level >= 1).then(|| exact_battery(level, Some(chg == 1), None))
}

fn parse_ninjutso_settings(raw: &[u8], compact: bool) -> Option<Parsed> {
    let (expected_len, sum_end, csum_off) = if compact { (74, 71, 72) } else { (704, 701, 702) };
    if raw.len() != expected_len || raw[0] != 0x04 || raw[16] > 100 || raw[17] > 1 {
        return None;
    }
    let sum: u32 = raw[..sum_end].iter().map(|&b| u32::from(b)).sum();
    let expected = u32::from(u16::from_le_bytes([raw[csum_off], raw[csum_off + 1]]));
    if sum != expected {
        return None;
    }
    Some(exact_battery(raw[16], Some(raw[17] == 1), None))
}

fn parse_ajazz_aj179_nlp(raw: &[u8]) -> Option<Parsed> {
    if raw.len() != 64 || raw[0] != 0x06 {
        return None;
    }
    if raw[1] == 0x05 && (raw[9] != 0 || raw[10] != 0) {
        if raw[12] == 0 {
            return Some(Parsed::Offline);
        }
        if raw[13] <= 100 && raw[14] <= 1 {
            return Some(exact_battery(raw[13], Some(raw[14] == 1), None));
        }
    }
    if raw[1] == 0xfa && raw[5] == 0x03 && (1..=100).contains(&raw[6]) && raw[7] <= 1 {
        return Some(exact_battery(raw[6], Some(raw[7] == 1), None));
    }
    None
}

fn parse_langtu_m8led(raw: &[u8], sxs_w910: bool, seq: u8) -> Option<Parsed> {
    if raw.len() != 41 || raw[0] != 0x06 || raw[3] != 0x81 {
        return None;
    }
    if sxs_w910 && (raw[2] != 0x01 || raw[4] != seq || raw[8] != 0x03 || raw[9] != 0x01) {
        return None;
    }
    let level = raw[10] & 0x7f;
    if !(1..=100).contains(&level) {
        return None;
    }
    let chg = sxs_w910.then(|| (raw[10] & 0x80) != 0);
    Some(exact_battery(level, chg, None))
}

fn parse_machenike_l7_mix(raw: &[u8], cable: bool) -> Option<Parsed> {
    if raw.len() < 13
        || raw[0] != 0x51
        || raw[1] != 0x06
        || raw[4..8] != [0x8a, 0x24, 0x4e, 0xff]
    {
        return None;
    }
    let want_transport = if cable { 0 } else { 1 };
    if (raw[10] & 0x07) != want_transport {
        return None;
    }
    if !cable && (raw[10] & 0x08) == 0 {
        return Some(Parsed::Offline);
    }
    if raw[11] > 100 || raw[12] > 1 {
        return None;
    }
    Some(exact_battery(raw[11], Some(raw[12] == 1), None))
}

fn parse_lunafury_xvi(raw: &[u8]) -> Option<Parsed> {
    let p = strip_unnumbered_65(raw)?;
    if p[0] != 0xa1 || p[3] != 0x02 || p[5] != 0x83 || p[6] > 1 || !(1..=100).contains(&p[7]) {
        return None;
    }
    Some(exact_battery(p[7], Some(p[6] == 1), None))
}

fn parse_darmoshark_m3_telink(raw: &[u8]) -> Option<Parsed> {
    if !(21..=33).contains(&raw.len()) || raw[0] != 0x54 || raw[1] != 0xe3 {
        return None;
    }
    if raw[5] == 0 {
        return Some(Parsed::Offline);
    }
    if raw[5] > 100 {
        return None;
    }
    Some(exact_battery(raw[5], None, None))
}

fn parse_ikbc_1a81(raw: &[u8]) -> Option<Parsed> {
    if raw.len() != 8 || !matches!(raw[0], 0x00 | 0x06) || raw[1..7].iter().any(|&b| b != 0) {
        return None;
    }
    if !(1..=127).contains(&raw[7]) {
        return None;
    }
    Some(exact_battery(raw[7].min(100), None, None))
}

fn parse_ikf_linkcodec(raw: &[u8]) -> Option<Parsed> {
    let pkt = if raw.len() >= 64 && raw[0] == 0x03 && raw[1] == 0x55 {
        &raw[1..64]
    } else if raw.len() >= 63 && raw[0] == 0x55 {
        &raw[..63]
    } else {
        return None;
    };
    if (pkt[1] & 0x7f) != 0 || (pkt[1] & 0x80) == 0 {
        return None;
    }
    let total_len = usize::from(u16::from_le_bytes([pkt[3], pkt[4]]));
    let payload = &pkt[5..];
    if !(5..=payload.len()).contains(&total_len) {
        return None;
    }
    let app = &payload[..total_len];
    let mut pos = 0;
    while pos < app.len() {
        if app[pos] != 0xff {
            pos += 1;
            continue;
        }
        if pos + 5 > app.len() {
            break;
        }
        let dlen = usize::from(app[pos + 2]);
        let end = pos + 3 + dlen + 1;
        if end > app.len() {
            break;
        }
        if app[end - 1] != 0xaa {
            pos += 1;
            continue;
        }
        let body = &app[pos + 3..pos + 3 + dlen];
        pos = end;
        let vals = match body.first().copied() {
            Some(0xfa) if body.len() >= 5 && body[1] == 0x0c => &body[2..],
            Some(0x0c) if body.len() >= 4 => &body[1..],
            _ => continue,
        };
        if (1..=100).contains(&vals[0]) {
            return Some(exact_battery(vals[0], None, None));
        }
        if vals[0] == 0 && (1..=100).contains(&vals[1]) {
            return Some(exact_battery(vals[1], None, None));
        }
    }
    None
}

fn parse_akko_yzw_batt(raw: &[u8]) -> Option<Parsed> {
    let p = strip_unnumbered_65(raw)?;
    if p[0] != 0x01 {
        return None;
    }
    if p[2] != 0x00 {
        return Some(Parsed::Offline);
    }
    if !(1..=100).contains(&p[1]) {
        return None;
    }
    Some(exact_battery(p[1], None, None))
}

fn parse_darkrim_shadow(raw: &[u8]) -> Option<Parsed> {
    let f = strip_unnumbered_65(raw)?;
    if f.len() < 13 || f[0] != 0xfe || f[2] != 0x11 {
        return None;
    }
    let length = usize::from(f[7]);
    let end = 9 + length;
    if length < 3 || end + 2 > f.len() {
        return None;
    }
    let expected_crc = u16::from_be_bytes([f[end], f[end + 1]]);
    if crc16_ccitt_false(&f[..end]) != expected_crc || f[9] != 0x01 {
        return None;
    }
    let values = usize::from(f[10]).min(length - 2);
    if values < 1 {
        return None;
    }
    let cells = &f[11..11 + values.min(2)];
    let mut min_lvl: Option<u8> = None;
    let mut any_chg = false;
    for &c in cells {
        let lvl = c & 0x7f;
        if (1..=100).contains(&lvl) {
            min_lvl = Some(min_lvl.map_or(lvl, |m| m.min(lvl)));
            if (c & 0x80) != 0 {
                any_chg = true;
            }
        }
    }
    if let Some(lvl) = min_lvl {
        return Some(exact_battery(lvl, Some(any_chg), None));
    }
    if values > 1 && f[11..11 + values.min(3)].iter().all(|&b| b == 0) {
        return Some(Parsed::Offline);
    }
    None
}

fn parse_vgn_zhou_55(raw: &[u8]) -> Option<Parsed> {
    let (lvl, tail) = if raw.len() >= 3 && raw[0] == 0x55 && raw[1] == 0x65 {
        (raw[2], &raw[3..])
    } else if raw.len() >= 2 && raw[0] == 0x65 {
        (raw[1], &raw[2..])
    } else {
        return None;
    };
    if lvl == 0x01 && tail.iter().all(|&b| b == 0) {
        return None;
    }
    (1..=100).contains(&lvl).then(|| exact_battery(lvl, None, None))
}

fn parse_bloody_r72_direct(raw: &[u8]) -> Option<Parsed> {
    if raw.len() < 2 || raw[0] != 0x8b || raw[1] > 100 {
        return None;
    }
    if raw[1] <= 1 {
        return Some(Parsed::Offline);
    }
    Some(exact_battery(raw[1], None, None))
}

fn build_vgn_v4_req(rid: u8) -> [u8; 64] {
    let mut req = [0u8; 64];
    req[0] = rid;
    req[1] = 0x87;
    req[4] = 0x01;
    let sum = req[..63].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    req[63] = 0xffu8.wrapping_sub(sum);
    req
}

fn parse_vgn_v4_direct(raw: &[u8], rid: u8) -> Option<Parsed> {
    if raw.len() != 64 || raw[0] != rid {
        return None;
    }
    if raw.iter().fold(0u8, |a, &b| a.wrapping_add(b)) != 0xff {
        return None;
    }
    let p = &raw[1..];
    if p[0] != 0x87 || p[1] != 0x00 || p[3] != 0x01 || p[4] != 0x00 || !(2..=56).contains(&p[5]) {
        return None;
    }
    if p[6] == 0 {
        return Some(Parsed::Offline);
    }
    if p[6] > 100 {
        return None;
    }
    Some(exact_battery(p[6], None, None))
}

fn parse_pmo_rdr_reply(raw: &[u8], cmd: u8, payload_len: usize) -> Option<&[u8]> {
    let p = if raw.len() == payload_len + 1 && raw[0] == 0x00 {
        &raw[1..]
    } else if raw.len() == payload_len {
        raw
    } else {
        return None;
    };
    if p.len() < 10 || p[0] != 0xaa || p[1] != cmd || p[2] != 0x00 || p[3] != 0x00 || p[7] != 0x55 {
        return None;
    }
    Some(p)
}

fn parse_pmo_rdr_batt(raw: &[u8], payload_len: usize) -> Option<Parsed> {
    let p = parse_pmo_rdr_reply(raw, 0x30, payload_len)?;
    if !(1..=100).contains(&p[8]) || p[9] > 1 {
        return None;
    }
    Some(exact_battery(p[8], None, None))
}

fn parse_aula_v5_pro(raw: &[u8]) -> Option<Parsed> {
    let p = strip_unnumbered_33(raw)?;
    if p[..4] != [0x0a, 0xaa, 0xff, 0xdd] || !(1..=100).contains(&p[4]) {
        return None;
    }
    Some(exact_battery(p[4], None, None))
}

fn parse_dailing_g4(raw: &[u8]) -> Option<Parsed> {
    let p = if raw.len() == 65 && raw[0] == 0x55 && raw[1] == 0x65 && raw[64] == 0x00 {
        &raw[..64]
    } else {
        strip_unnumbered_65(raw)?
    };
    if p[0] != 0x55 || p[1] != 0x65 || !matches!(p[3], 2..=4) || !(1..=100).contains(&p[2]) {
        return None;
    }
    Some(exact_battery(p[2], Some(p[3] == 3), None))
}

fn parse_savage_tr50(raw: &[u8]) -> Option<Parsed> {
    if raw.len() != 64 || raw[..4] != [0x02, 0x12, 0x01, 0x00] || !(1..=100).contains(&raw[4]) {
        return None;
    }
    Some(exact_battery(raw[4], Some(false), None))
}

fn parse_vgn_king(raw: &[u8]) -> Option<Parsed> {
    if raw.len() != 64 || raw[0] != 0x20 || raw[8] != 0x08 || !(1..=100).contains(&raw[17]) {
        return None;
    }
    Some(exact_battery(raw[17], None, None))
}

fn parse_ajazz_997c(raw: &[u8]) -> Option<Parsed> {
    if raw.len() != 65 || raw[0] != 0x20 {
        return None;
    }
    if raw[8] == 0x08 && (1..=100).contains(&raw[17]) {
        return Some(exact_battery(raw[17], None, None));
    }
    if raw[8] == 0xf0 && !matches!(raw[9], 0x10 | 0x20 | 0x40) && (1..=100).contains(&raw[18]) {
        return Some(exact_battery(raw[18], Some(raw[17] == 1), None));
    }
    None
}

fn parse_scyrox_v12(raw: &[u8]) -> Option<Parsed> {
    if raw.len() != 64 || raw[0] != 0x08 || raw[1] != 0x2e || raw[5] > 1 || raw[6] != 1 || raw[62] != 0 {
        return None;
    }
    let sum = raw[..63].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    if sum != raw[63] || !(1..=100).contains(&raw[4]) {
        return None;
    }
    Some(exact_battery(raw[4], Some(raw[5] == 1), None))
}

fn parse_miclink_aimouse(raw: &[u8]) -> Option<Parsed> {
    if raw.len() != 33 || raw[0] != 0x0c || raw[1] != 0x4d || raw[3] != 0x69 || raw[4] != 0x00 {
        return None;
    }
    (1..=100).contains(&raw[5]).then(|| exact_battery(raw[5], None, None))
}

fn parse_nut108_signalrgb(raw: &[u8]) -> Option<Parsed> {
    let p = strip_unnumbered_33(raw)?;
    let (level, flags) = (p[2], p[6]);
    if p[0] != 0x2e
        || p[1] != 0x00
        || p[3..6] != [0x06, 0x02, 0x02]
        || (flags & 0xc0) != 0
        || p[7..].iter().any(|&b| b != 0)
        || !(1..=100).contains(&level)
        || (level == 100 && (flags & 0x02) == 0)
    {
        return None;
    }
    Some(exact_battery(level, Some((flags & 0x01) != 0), None))
}

fn parse_mchose_k99_usb(raw: &[u8]) -> Option<Parsed> {
    let p = strip_unnumbered_65(raw)?;
    if p[0..3] != [0xaa, 0x05, 0x00] || p[4..8] != [0x38, 0x00, 0x00, 0x00] {
        return None;
    }
    let sum = p[4..].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    if p[3] != sum {
        return None;
    }
    let level = p[40] & 0x7f;
    (1..=100)
        .contains(&level)
        .then(|| exact_battery(level, Some((p[40] & 0x80) != 0), None))
}

fn parse_mchose_feat520(raw: &[u8], is_g87: bool) -> Option<Parsed> {
    if raw.len() < 10 || raw[0] != 0x06 {
        return None;
    }
    if is_g87 {
        if raw[1] != 0x87 || !(1..=100).contains(&raw[8]) {
            return None;
        }
        return Some(exact_battery(raw[8], Some((raw[9] >> 4) == 1 && raw[8] < 100), None));
    }
    if raw[..8] != [0x06, 0x87, 0x00, 0x00, 0x01, 0x00, 0x02, 0x00] || !(1..=100).contains(&raw[8]) {
        return None;
    }
    let chg = (raw[9] == 0x10).then_some(true);
    Some(exact_battery(raw[8], chg, None))
}

const RELOAD_MV: [u16; 21] = [
    3050, 3420, 3480, 3540, 3600, 3660, 3720, 3760, 3800, 3840, 3880,
    3920, 3940, 3960, 3980, 4000, 4020, 4040, 4060, 4080, 4110,
];

fn parse_ulu_reload(raw: &[u8]) -> Option<Parsed> {
    if raw.len() != 17
        || raw[0] != 0x08
        || raw[1] != 0x04
        || raw[2] != 0x00
        || raw[7] > 1
        || raw.iter().fold(0u8, |a, &b| a.wrapping_add(b)) != 0x55
    {
        return None;
    }
    let chg = raw[7] == 1;
    let mv = u16::from_be_bytes([raw[8], raw[9]]);
    if mv == 0 {
        return (1..=100)
            .contains(&raw[6])
            .then(|| exact_battery(raw[6], Some(chg), None));
    }
    if !(RELOAD_MV[0]..=4350).contains(&mv) {
        return None;
    }
    for i in 0..20 {
        let (lo, hi) = (RELOAD_MV[i], RELOAD_MV[i + 1]);
        if mv < hi {
            let level = (i as u32 * 5 + (u32::from(mv - lo) * 5 + u32::from(hi - lo) / 2) / u32::from(hi - lo))
                .clamp(1, 100) as u8;
            return Some(estimated_battery(level, Some(chg)));
        }
    }
    Some(estimated_battery(if chg { 99 } else { 100 }, Some(chg)))
}

fn parse_hecate_max(raw: &[u8], report_id: u8) -> Option<Parsed> {
    if raw.len() < 8
        || raw[0] != report_id
        || raw[1] != 0x35
        || raw[2] != 0xbb
        || raw[3] < 3
        || raw[4] != 0x00
    {
        return None;
    }
    if report_id == 0xd0 && raw[5] != 1 {
        return Some(Parsed::Offline);
    }
    let pct = raw[6];
    if !(1..=100).contains(&pct) {
        return None;
    }
    let chg = (raw[3] >= 4 && matches!(raw[7], 0..=2)).then_some(raw[7] == 1);
    Some(exact_battery(pct, chg, None))
}

fn hecate_first_time(woken: &mut Option<String>, path: &str) -> bool {
    let first = woken.as_deref() != Some(path);
    *woken = Some(path.to_string());
    first
}

fn hecate_take_first_wake(path: &str) -> bool {
    static WOKEN: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    hecate_first_time(
        &mut WOKEN
            .get_or_init(|| Mutex::new(None))
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()),
        path,
    )
}

fn parse_hecate_gx03_tws(raw: &[u8]) -> Option<Parsed> {
    if raw.len() < 8
        || raw[0] != 0xd0
        || raw[1] != 0x35
        || raw[2] != 0xbb
        || raw[3] < 3
        || !matches!(raw[4], 0x00 | 0x01)
    {
        return None;
    }
    let mask = raw[5];
    if (mask & 0x03) == 0 {
        return Some(Parsed::Offline);
    }
    let mut min_pct: Option<u8> = None;
    let mut any_chg = false;
    for (bit, idx) in [(0x01u8, 6usize), (0x02u8, 7usize)] {
        if (mask & bit) != 0 {
            let pct = raw[idx] & 0x7f;
            if pct <= 100 {
                min_pct = Some(min_pct.map_or(pct, |cur| cur.min(pct)));
                any_chg |= (raw[idx] & 0x80) != 0;
            }
        }
    }
    min_pct.map(|pct| exact_battery(pct, Some(any_chg), None))
}

fn build_edifier_ec_req(cmd: u8, out_len: usize) -> Vec<u8> {
    let mut req = vec![0u8; out_len.clamp(7, 512)];
    req[..6].copy_from_slice(&[0x2e, 0xaa, 0xec, cmd, 0x00, 0x00]);
    req[6] = req[1..6].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    req
}

fn parse_edifier_ec_enc_mode(raw: &[u8]) -> Option<u8> {
    if raw.len() < 9 || raw[0] != 0x2f || raw[1] != 0xbb || raw[2] != 0xec || raw[3] != 0x65 {
        return None;
    }
    let plen = usize::from(u16::from_be_bytes([raw[4], raw[5]]));
    if !(2..=57).contains(&plen) || 6 + plen >= raw.len() {
        return None;
    }
    let sum = raw[1..6 + plen].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    if sum != raw[6 + plen] {
        return None;
    }
    matches!(raw[7], 0x00 | 0x10 | 0x30).then_some(raw[7])
}

fn parse_edifier_ec_batt(raw: &[u8], enc_mode: u8) -> Option<Parsed> {
    if raw.len() < 8
        || raw[0] != 0x2f
        || raw[1] != 0xbb
        || raw[2] != 0xec
        || !matches!(raw[3], 0xd0 | 0xf2)
    {
        return None;
    }
    let plen = usize::from(u16::from_be_bytes([raw[4], raw[5]]));
    if !(1..=57).contains(&plen) || 6 + plen >= raw.len() {
        return None;
    }
    let sum = raw[1..6 + plen].iter().fold(0u8, |a, &b| a.wrapping_add(b));
    if sum != raw[6 + plen] {
        return None;
    }
    let payload = &raw[6..6 + plen];
    let decode = |b: u8| -> Option<u8> {
        match enc_mode {
            0x10 => Some(b ^ 0xa5),
            0x30 => Some(!b),
            0x00 => Some(b),
            _ => None,
        }
    };
    if raw[3] == 0xd0 {
        let pct = decode(payload[0])?;
        return (pct <= 100).then(|| exact_battery(pct, None, None));
    }
    if plen < 5 {
        return None;
    }
    let pct = decode(payload[3])?;
    let state = decode(payload[4])?;
    if pct > 100 {
        return None;
    }
    let chg = matches!(state, 0..=2).then_some(state == 1);
    Some(exact_battery(pct, chg, None))
}

fn parse_hyperx_cloud3_batt(raw: &[u8]) -> Option<Result<u8, ()>> {
    if raw.len() < 5 || raw[0] != 0x66 || !matches!(raw[1], 0x89 | 0x0d) {
        return None;
    }
    if raw[2] == 0 && raw[3] == 0 {
        return Some(Err(()));
    }
    (raw[4] <= 100).then_some(Ok(raw[4]))
}

fn parse_hyperx_cloud3_chg(raw: &[u8]) -> Option<bool> {
    if raw.len() < 3 || raw[0] != 0x66 || !matches!(raw[1], 0x8a | 0x0c) {
        return None;
    }
    match raw[2] {
        0 => Some(false),
        1 | 2 => Some(true),
        _ => None,
    }
}

fn parse_hyperx_flight_s(raw: &[u8], cloud2_kingston: bool) -> Option<Parsed> {
    if raw.len() >= 5 && matches!(raw[0], 0x0b | 0x06) && raw[3] == 0x01 && raw[4] == 0x03 {
        return Some(Parsed::Offline);
    }
    if raw.len() < 8 {
        return None;
    }
    if cloud2_kingston {
        if raw[0] != 0x0b || raw[2] != 0xbb || raw[3] != 0x02 || !(1..=100).contains(&raw[7]) {
            return None;
        }
        return Some(exact_battery(raw[7], None, None));
    }
    if !matches!(raw[0], 0x0b | 0x06) || raw[3] != 0x02 || (raw[5] == 0 && raw[6] == 0) {
        return None;
    }
    let mv = u16::from_be_bytes([raw[5], raw[6]]);
    let pct = raw[7];
    if pct > 100 || (pct == 0 && mv >= 3500) {
        return None;
    }
    Some(exact_battery(pct, None, Some(mv)))
}

fn parse_eightbitdo_dinput(raw: &[u8]) -> Option<Parsed> {
    if raw.len() < 15 || !matches!(raw[0], 0x01 | 0x03 | 0x04) {
        return None;
    }
    let pct = raw[14] & 0x7f;
    if !(1..=100).contains(&pct) {
        return None;
    }
    Some(exact_battery(pct, Some(pct < 100 && (raw[14] & 0x80) != 0), None))
}

fn parse_eightbitdo_u2_type(raw: &[u8]) -> Option<u16> {
    if raw.len() < 24 || raw[0] != 0x02 || raw[1] != 0x04 || raw[4] == 0x21 || raw[5] != 0x01 {
        return None;
    }
    Some(u16::from_le_bytes([raw[22], raw[23]]))
}

fn parse_eightbitdo_u2_batt(raw: &[u8]) -> Option<Parsed> {
    if raw.len() < 19 || raw[0] != 0x02 || raw[1] != 0x04 || raw[4] != 0x21 || raw[5] != 0x01 {
        return None;
    }
    let pct = raw[18] & 0x7f;
    if !(1..=100).contains(&pct) {
        return None;
    }
    Some(exact_battery(pct, Some(pct < 100 && (raw[18] & 0x80) != 0), None))
}

fn parse_atk_holtek_f0(raw: &[u8]) -> Option<Parsed> {
    let p = if raw.first() == Some(&0x00) && raw.len() >= 10 {
        &raw[1..]
    } else {
        raw
    };
    if p.len() < 9 || p[0] != 0x82 || p[1..].iter().all(|&b| b == 0) {
        return None;
    }
    if p.len() >= 10 && p[9] == 0 {
        return Some(Parsed::Offline);
    }
    let pct = p[8] & 0x7f;
    if !(1..=100).contains(&pct) {
        return Some(Parsed::Offline);
    }
    Some(exact_battery(pct, Some((p[8] & 0x80) != 0), None))
}

fn parse_astro_a50_gen4_linked(raw: &[u8]) -> Option<bool> {
    if raw.len() != 64 || raw[0] != 0x02 || raw[1] != 0x02 {
        return None;
    }
    Some((raw[3] & 0x02) != 0)
}

fn parse_astro_a50_gen4_batt(raw: &[u8]) -> Option<Parsed> {
    if raw.len() != 64 || raw[0] != 0x02 || raw[1] != 0x02 {
        return None;
    }
    let pct = raw[3] & 0x7f;
    if !(1..=100).contains(&pct) {
        return None;
    }
    Some(exact_battery(pct, Some((raw[3] & 0x80) != 0), None))
}

fn parse_ss_rival_mouse(raw: &[u8], cmd: u8) -> Option<Parsed> {
    let p = if raw.first() == Some(&0x00) && raw.len() > 1 {
        &raw[1..]
    } else {
        raw
    };
    if cmd == 0x92 {
        if p.len() < 3 || p[0] != 0x92 || p[1] != 0x00 || !(1..=100).contains(&p[2]) {
            return None;
        }
        return Some(exact_battery(p[2], Some(false), None));
    }
    if p.len() >= 4 && p[0] == 0xaa {
        return (p[1] <= 100).then(|| exact_battery(p[1], Some(p[3] != 0), None));
    }
    if p.len() >= 3 && p[0] <= 100 && matches!(p[2], 0 | 1) {
        return Some(exact_battery(p[0], Some(p[2] == 1), None));
    }
    None
}

fn parse_rapoo_vt9_feature2a(raw: &[u8]) -> Option<Parsed> {
    if raw.len() < 10 || raw[0] != 0x2a || raw[1..9].iter().all(|&b| b == 0) || raw[9] > 100 {
        return None;
    }
    Some(exact_battery(raw[9], None, None))
}

fn parse_rapoo_vt9_passive(raw: &[u8]) -> Option<Parsed> {
    if raw.len() < 7
        || raw[0] != 0xbb
        || raw[1] != 0xb0
        || !matches!(raw[5], 1 | 2)
        || raw[6] > 100
    {
        return None;
    }
    Some(exact_battery(raw[6], None, None))
}

fn parse_rapoo_v700_passive(raw: &[u8]) -> Option<Parsed> {
    if raw.len() < 9 || raw[8] > 100 {
        return None;
    }
    match raw[0] {
        0xbd if raw[1] == 0x01 && matches!(raw[7], 1 | 2) => {
            Some(exact_battery(raw[8], Some(raw[7] == 2), None))
        }
        0x07 if matches!(raw[7], 1..=3) => {
            Some(exact_battery(raw[8], Some(matches!(raw[7], 2 | 3)), None))
        }
        _ => None,
    }
}

fn build_lenovo_legion_520_req(cmd: u8, sub: u8) -> Vec<u8> {
    let mut req = vec![0u8; 520];
    req[0] = 0x09;
    req[2] = cmd;
    req[3] = sub;
    req[4] = 0x01;
    req[6] = 0x01;
    req[1] = req[2..].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    req
}

fn parse_lenovo_legion_520_online(raw: &[u8]) -> Option<bool> {
    if raw.len() < 9 || raw[0] != 0x09 || raw[2] != 0x07 {
        return None;
    }
    Some(raw[8] != 0)
}

fn parse_lenovo_legion_520_batt(raw: &[u8]) -> Option<Parsed> {
    if raw.len() < 9 || raw[0] != 0x09 || raw[2] != 0x09 {
        return None;
    }
    if raw[8] == 0 {
        return Some(Parsed::Offline);
    }
    if raw[8] > 100 {
        return None;
    }
    Some(exact_battery(raw[8], None, None))
}

fn build_atk_phantom_req(cmd: u8) -> [u8; 64] {
    let mut req = [0u8; 64];
    req[0] = 0x08;
    req[2] = 0x72;
    req[3] = 0x02;
    req[4] = 0x00;
    req[5] = 0x01;
    req[6] = cmd;
    req[7] = 0x01;
    req[1] = req[2..=7].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    req
}

fn parse_atk_phantom_data(raw: &[u8], cmd: u8) -> Option<u8> {
    let d = if raw.len() >= 9 && raw[0] == 0x00 && raw[1] == 0x08 {
        &raw[1..]
    } else {
        raw
    };
    if d.len() < 8 || d[0] != 0x08 || d[1] != 0x72 || d[2] != 0x00 || d[5] != cmd {
        return None;
    }
    let payload_len = usize::from(d[6]);
    if payload_len == 0 || payload_len > d.len() - 7 {
        return None;
    }
    Some(d[7])
}

fn build_rose_first_angel_req(seq: u8) -> [u8; 64] {
    let mut req = [0u8; 64];
    req[0] = 0xff;
    req[1] = seq;
    req[2] = 0x02;
    req[3] = 0xfa;
    req[4] = 0x0c;
    req[5] = req[0..=4].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    req[6] = 0xaa;
    req
}

fn parse_rose_first_angel(raw: &[u8], seq: u8) -> Option<Parsed> {
    if raw.len() != 64 || raw[0] != 0xdd || raw[1] != seq || raw[2] != 0x04 || raw[3] != 0x0c || raw[8] != 0xaa {
        return None;
    }
    let sum = raw[0..=6].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    if raw[7] != sum {
        return None;
    }
    let decode_part = |b: u8| -> Option<(u8, bool)> {
        let pct = b & 0x7f;
        (1..=100).contains(&pct).then_some((pct, (b & 0x80) != 0))
    };
    let left = decode_part(raw[4]);
    let right = decode_part(raw[5]);
    let chosen = match (left, right) {
        (Some(l), Some(r)) => if r.0 < l.0 { r } else { l },
        (Some(l), None) => l,
        (None, Some(r)) => r,
        (None, None) => return None,
    };
    // bit 7 表示入盒状态，无法区分是否在充电，因此入盒时充电态置 None。
    let charging = if chosen.1 { None } else { Some(false) };
    Some(exact_battery(chosen.0, charging, None))
}

fn parse_ilovbee_rongyuan_f7(raw: &[u8]) -> Option<Parsed> {
    if raw.len() != 65
        || raw[0] != 0
        || raw[1] > 1
        || raw[2] > 100
        || raw[3] != 0
        || raw[4] > 1
        || raw[5] != 1
        || raw[6] > 1
        || raw[7] != 1
        || raw[8] != 0
        || raw[9] != 0
        || raw[10] != 1
    {
        return None;
    }
    if raw[4] != 0 {
        return Some(Parsed::Offline);
    }
    (raw[2] >= 1).then(|| exact_battery(raw[2], Some(false), None))
}

fn parse_xiberia_k03s(raw: &[u8], allow_unsolicited: bool) -> Option<Parsed> {
    if allow_unsolicited && raw.len() >= 5 && raw[0] == 0x55 && raw[1] == 0x10 && raw[2] == 0x09 {
        let pct = raw[4] & 0x7f;
        return (1..=100).contains(&pct).then(|| exact_battery(pct, None, None));
    }
    if raw.len() < 15
        || raw[0] != 0x55
        || raw[1] != 0x10
        || raw[2] != 0x01
        || raw[4] > 2
        || raw[13] > 1
        || raw[14] > 0x10
    {
        return None;
    }
    let pct = raw[7] & 0x7f;
    if pct > 100 {
        return None;
    }
    if raw[4] == 0 {
        return Some(Parsed::Offline);
    }
    (pct >= 1).then(|| exact_battery(pct, None, None))
}

fn parse_jbl_hidv3(raw: &[u8]) -> Option<Parsed> {
    if raw.len() < 16
        || raw[0] != 0x86
        || raw[1] != 0x00
        || raw[2] != 0xdd
        || raw[3] != 0x01
        || raw[4] != 0x00
        || raw[5] != 0x01
        || (raw[10] & 0x80) != 0
        || raw[11] != 0x0d
        || raw[12] != 0x00
    {
        return None;
    }
    if u16::from_le_bytes([raw[13], raw[14]]) < 1 {
        return None;
    }
    let pct = raw[15] & 0x7f;
    let charging = (raw[15] & 0x80) != 0;
    (pct <= 100).then(|| exact_battery(pct, Some(charging), None))
}

fn build_gwolves_old_req(cable: bool) -> [u8; 65] {
    let mut req = [0u8; 65];
    req[0] = 0x00;
    req[1] = 0x00;
    req[2] = 0x02;
    req[3] = 0x8f;
    req[4] = u8::from(!cable);
    req
}

fn parse_gwolves_old(raw: &[u8]) -> Option<Parsed> {
    for off in [1usize, 0usize] {
        if raw.len() >= off + 6
            && raw[off] == 0xa1
            && raw[off + 1] == 0x02
            && raw[off + 2] == 0x8f
            && raw[off + 5] <= 100
        {
            return Some(exact_battery(raw[off + 5], Some(raw[off + 4] != 0), None));
        }
    }
    None
}

fn parse_am_infinity_8k(raw: &[u8]) -> Option<Parsed> {
    if raw.len() < 4 {
        return None;
    }
    if raw[0] == 0x05 {
        if raw[1] == 0x00 && raw[2] == 0x00 && (1..=100).contains(&raw[3]) {
            return Some(exact_battery(raw[3], Some(false), None));
        }
        return None;
    }
    if raw[1] == 0x00 && (1..=100).contains(&raw[2]) {
        return Some(exact_battery(raw[2], Some(false), None));
    }
    None
}

fn parse_pressplay_icarus_v2(raw: &[u8]) -> Option<Parsed> {
    let d = if raw.len() >= 15 && raw[0] == 0x00 && raw[1] == 0x06 {
        &raw[1..]
    } else {
        raw
    };
    if d.len() < 14 || d[0] != 0x06 || d[1] != 0x05 || d[2] != 0x26 || d[13] > 100 {
        return None;
    }
    Some(exact_battery(d[13], None, None))
}

fn parse_logitech_g930(raw: &[u8]) -> Option<Parsed> {
    if raw.len() < 14 {
        return None;
    }
    let val = raw[13];
    if val == 0 {
        return None;
    }
    let clamped = val.clamp(44, 91);
    let pct = ((u32::from(clamped - 44) * 100 + 23) / 47).min(100) as u8;
    Some(estimated_battery(pct, None))
}

fn read_passive(i: &HidInterface, mut parse: impl FnMut(&[u8]) -> Option<Parsed>) -> Result<Parsed, String> {
    let mut dev = HidDevice::open_read_only(i)?;
    let deadline = Instant::now() + Duration::from_millis(500);
    for _ in 0..32 {
        let Some(left) = deadline.checked_duration_since(Instant::now()) else { break; };
        let Some(frame) = dev.read_report(left.as_millis().max(1) as u32) else { break; };
        if let Some(parsed) = parse(&frame) {
            return Ok(parsed);
        }
    }
    Err(UNAVAILABLE.into())
}

fn transact_any(
    dev: &mut HidDevice,
    req: &[u8],
    timeout_ms: u32,
    mut matcher: impl FnMut(&[u8]) -> bool,
) -> Option<Vec<u8>> {
    dev.transact_control_output(req, timeout_ms, &mut matcher)
        .or_else(|| dev.transact(req, timeout_ms, matcher))
}

// ── 实时收发调度 ─────────────────────────────────────────────

fn query_entry(i: &HidInterface, entry: &ProtoEntry) -> Result<Parsed, String> {
    match entry.proto {
        ProtoKind::CorsairBragi { route, query_charging } => {
            let mut dev = HidDevice::open(i)?;
            let req = build_corsair_bragi(route, 0x0f, usize::from(i.output_len));
            // HeadsetControl #667：忽略麦克风静音(1)/放电态(2)等 <10 的串台回包，避免偶发 0%。
            let resp = dev
                .transact(&req, QUERY_TIMEOUT_MS, |r| {
                    parse_corsair_bragi_raw(r).is_some_and(|v| (10..=1000).contains(&v))
                })
                .ok_or(UNAVAILABLE)?;
            let raw = parse_corsair_bragi_raw(&resp).ok_or(UNAVAILABLE)?;
            if !(10..=1000).contains(&raw) {
                return Err(UNAVAILABLE.into());
            }
            let pct = ((u32::from(raw) + 5) / 10).min(100) as u8;
            let charging = if query_charging {
                let chg_req = build_corsair_bragi(route, 0x10, usize::from(i.output_len));
                dev.transact(&chg_req, 300, |r| {
                    parse_corsair_bragi_raw(r).is_some_and(|v| matches!(v, 1 | 2))
                })
                .and_then(|r| parse_corsair_bragi_raw(&r))
                .and_then(|v| match v {
                    1 => Some(true),
                    2 => Some(false),
                    _ => None,
                })
            } else {
                None
            };
            Ok(exact_battery(pct, charging, None))
        }
        ProtoKind::CorsairVoidElite => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(2, 65)];
            req[0] = 0xc9;
            req[1] = 0x64;
            let resp = dev
                .transact_control_output(&req, QUERY_TIMEOUT_MS, |r| parse_corsair_void_elite(r).is_some())
                .or_else(|| dev.transact(&req, QUERY_TIMEOUT_MS, |r| parse_corsair_void_elite(r).is_some()))
                .ok_or(UNAVAILABLE)?;
            parse_corsair_void_elite(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::SteelSeriesApexPro => {
            let mut dev = HidDevice::open(i)?;
            let len = usize::from(i.output_len).clamp(64, 65);
            let mut link_req = vec![0u8; len];
            link_req[0] = 0x00;
            link_req[1] = 0xbc;
            let link_resp = dev
                .transact_control_output(&link_req, 300, |r| {
                    let d = if r.len() >= 3 && r[0] == 0x00 && r[1] == 0xbc { &r[1..] } else { r };
                    d.len() >= 2 && d[0] == 0xbc
                })
                .ok_or(UNAVAILABLE)?;
            let ld = if link_resp.len() >= 3 && link_resp[0] == 0x00 && link_resp[1] == 0xbc {
                &link_resp[1..]
            } else {
                &link_resp
            };
            if ld.get(1).copied() != Some(0x01) {
                return Ok(Parsed::Offline);
            }
            let mut req = vec![0u8; len];
            req[0] = 0x00;
            req[1] = 0xd2;
            let resp = dev
                .transact_control_output(&req, QUERY_TIMEOUT_MS, |r| parse_steelseries_aerox(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_steelseries_aerox(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::KeychronKeyboard => {
            let mut ch = feature::FeatureChannel::open(i)?;
            let mut req = vec![0u8; usize::from(i.feature_len).min(65)];
            req[0] = 0xb3;
            req[1] = 0x06;
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(20));
            let resp = ch.receive(0xb4, 300)?;
            parse_keychron_keyboard(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::KeychronTelink => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(21, 65)];
            req[0] = 0x51;
            req[1] = 0x06;
            let resp = dev
                .transact(&req, QUERY_TIMEOUT_MS, |r| parse_keychron_telink(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_keychron_telink(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::NordicMouse { wireless } => {
            let mut dev = HidDevice::open(i)?;
            let req = build_nordic_mouse(wireless, usize::from(i.output_len));
            let resp = dev
                .transact(&req, QUERY_TIMEOUT_MS, |r| parse_nordic_mouse(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_nordic_mouse(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::DualShock4 { dongle } => {
            if i.input_len >= 78 && i.feature_len >= 2 {
                // 只读 GetFeature 激活蓝牙完整 78B Report 0x11，零写入不干扰游戏。
                let _ = feature::FeatureChannel::open_with_length(i, usize::from(i.feature_len))
                    .and_then(|mut ch| ch.receive(0x05, 250).or_else(|_| ch.receive(0x02, 250)));
            }
            let mut dev = HidDevice::open_read_only(i)?;
            let deadline = Instant::now() + Duration::from_millis(500);
            for _ in 0..32 {
                let Some(left) = deadline.checked_duration_since(Instant::now()) else { break; };
                let Some(frame) = dev.read_report(left.as_millis().max(1) as u32) else { break; };
                if let Some(parsed) = parse_dualshock4(&frame, dongle) {
                    return Ok(parsed);
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::SwitchPro => read_passive(i, parse_switch_pro),
        ProtoKind::BeitongKp40 { mode } => {
            let mut dev = HidDevice::open(i)?;
            let modes: &[bool] = match mode {
                1 => &[true],
                2 => &[true, false],
                _ => &[false],
            };
            let out_len = usize::from(i.output_len).clamp(5, 64);
            for &scrambled in modes {
                let mut req = vec![0u8; out_len];
                req[0] = 0x02;
                req[1] = if scrambled { beitong_scramble(0x15) } else { 0x15 };
                if let Some(resp) = dev.transact(&req, QUERY_TIMEOUT_MS, |r| {
                    parse_beitong_kp40_mode(r, scrambled).is_some()
                }) {
                    if let Some(parsed) = parse_beitong_kp40_mode(&resp, scrambled) {
                        return Ok(parsed);
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::CompX17Output => {
            let mut dev = HidDevice::open(i)?;
            let req = build_compx17_battery();
            let resp = dev
                .transact_control_output(&req, QUERY_TIMEOUT_MS, |r| parse_compx17(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_compx17(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::VaxeeFeature => {
            let mut ch = feature::FeatureChannel::open(i)?;
            let mut req = vec![0u8; usize::from(i.feature_len).min(65)];
            req[0] = 0x0e;
            req[1] = 0xa5;
            req[2] = 0x0b;
            req[3] = 0x01;
            req[4] = 0x01;
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(20));
            let resp = ch.receive(0x0e, 300)?;
            parse_vaxee(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::CoolerMasterMm => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(4, 65)];
            let off = usize::from(req.len() >= 65 || req.len() == 4);
            req[off] = 0x46;
            req[off + 1] = 0x81;
            let resp = dev
                .transact(&req, QUERY_TIMEOUT_MS, |r| parse_cooler_master_mm(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_cooler_master_mm(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::RazerBsV2_2020 => {
            let mut ch = feature::FeatureChannel::open(i)?;
            let mut req = vec![0u8; usize::from(i.feature_len).clamp(64, 65)];
            const HDR: [u8; 9] = [0xff, 0x0a, 0x00, 0xfd, 0x04, 0x12, 0xf1, 0x02, 0x05];
            req[..HDR.len()].copy_from_slice(&HDR);
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(20));
            let resp = ch.receive(0xff, 300)?;
            parse_razer_bsv2_2020(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::RazerPaHeadset => {
            let mut dev = HidDevice::open(i)?;
            let olen = usize::from(i.output_len);
            let wake = build_razer_pa(0xe1, 0x02, olen);
            let _ = dev.write_control_output(&wake, 200) || dev.write_output(&wake, 200);
            std::thread::sleep(Duration::from_millis(15));
            let batt_req = build_razer_pa(0x21, 0x03, olen);
            let resp = transact_any(&mut dev, &batt_req, QUERY_TIMEOUT_MS, |r| {
                parse_razer_pa(r, 0x21).is_some_and(|v| v <= 100)
            })
            .ok_or(UNAVAILABLE)?;
            let pct = parse_razer_pa(&resp, 0x21).filter(|&v| v <= 100).ok_or(UNAVAILABLE)?;
            let chg_req = build_razer_pa(0x2a, 0x03, olen);
            let charging = transact_any(&mut dev, &chg_req, 300, |r| parse_razer_pa(r, 0x2a).is_some())
                .and_then(|r| parse_razer_pa(&r, 0x2a))
                .map(|v| v != 0);
            Ok(exact_battery(pct, charging, None))
        }
        ProtoKind::SteelSeriesArctis1 => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(8, 65)];
            req[0] = 0x06;
            req[1] = 0x12;
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_ss_arctis1(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_ss_arctis1(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::SteelSeriesArctis7 { check_link } => {
            let mut dev = HidDevice::open(i)?;
            let len = usize::from(i.output_len).clamp(8, 65);
            if check_link {
                let mut lreq = vec![0u8; len];
                lreq[0] = 0x06;
                lreq[1] = 0x14;
                let lresp = transact_any(&mut dev, &lreq, 300, |r| r.len() >= 3 && r[0] == 0x06 && r[1] == 0x14)
                    .ok_or(UNAVAILABLE)?;
                if lresp[2] != 0x03 {
                    return Ok(Parsed::Offline);
                }
            }
            let mut req = vec![0u8; len];
            req[0] = 0x06;
            req[1] = 0x18;
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_ss_arctis7(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_ss_arctis7(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::SteelSeriesArctis9 => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(8, 65)];
            req[0] = 0x00;
            req[1] = 0x20;
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_ss_arctis9(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_ss_arctis9(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::SteelSeriesProWireless => {
            let mut dev = HidDevice::open(i)?;
            let len = usize::from(i.output_len).clamp(31, 65);
            let mut lreq = vec![0u8; len];
            lreq[0] = 0x41;
            lreq[1] = 0xaa;
            let lresp = transact_any(&mut dev, &lreq, 300, |r| matches!(r.first().copied(), Some(0x02 | 0x04)))
                .ok_or(UNAVAILABLE)?;
            if lresp[0] != 0x04 {
                return Ok(Parsed::Offline);
            }
            let mut req = vec![0u8; len];
            req[0] = 0x40;
            req[1] = 0xaa;
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_ss_pro_wireless(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_ss_pro_wireless(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::SteelSeriesNovaPro => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(64, 65)];
            req[0] = 0x06;
            req[1] = 0xb0;
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_ss_nova_pro(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_ss_nova_pro(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::SteelSeriesNovaElite => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(64, 65)];
            req[0] = 0x01;
            req[1] = 0xb0;
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_ss_nova_elite(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_ss_nova_elite(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::SteelSeriesGameBuds => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(64, 65)];
            req[0] = 0x00;
            req[1] = 0xb0;
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_ss_gamebuds(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_ss_gamebuds(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::HyperXHaste2 => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(52, 65)];
            req[0] = 0x50;
            req[1] = 0x02;
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_hyperx_haste2(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_hyperx_haste2(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::HyperXCloud3S => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(64, 65)];
            req[..6].copy_from_slice(&[0x0c, 0x02, 0x03, 0x01, 0x00, 0x06]);
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| {
                parse_hyperx_cloud3s(r).is_some_and(|(p, _)| p.is_some())
            })
            .ok_or(UNAVAILABLE)?;
            let (pct, mut chg) = parse_hyperx_cloud3s(&resp).ok_or(UNAVAILABLE)?;
            let pct = pct.ok_or(UNAVAILABLE)?;
            req[5] = 0x48;
            if let Some(cr) = transact_any(&mut dev, &req, 250, |r| {
                parse_hyperx_cloud3s(r).is_some_and(|(p, c)| p.is_none() && c.is_some())
            }) {
                if let Some((_, c)) = parse_hyperx_cloud3s(&cr) {
                    chg = c;
                }
            }
            Ok(exact_battery(pct, chg, None))
        }
        ProtoKind::HyperXFlight => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(20, 65)];
            req[0] = 0x21;
            req[1] = 0xff;
            req[2] = 0x05;
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_hyperx_flight(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_hyperx_flight(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::Sinowealth65B => {
            let flen = usize::from(i.feature_len).clamp(64, 65);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let req = build_sinowealth65(flen);
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(90));
            let resp = ch.receive(0x00, 300)?;
            parse_sinowealth65(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::CompX17Feature => {
            let flen = usize::from(i.feature_len).clamp(17, 65);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let mut req = vec![0u8; flen];
            let pkt = build_compx17_battery();
            req[..17].copy_from_slice(&pkt);
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(25));
            let resp = ch.receive(0x08, 300)?;
            parse_compx17(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::SonyPulse3D => read_passive(i, parse_sony_pulse3d),
        ProtoKind::LogiAstro => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(64, 65)];
            req[..6].copy_from_slice(&[0x02, 0x0c, 0x03, 0x00, 0x06, 0x0c]);
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_logi_astro(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_logi_astro(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::AudezeMaxwell => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(64, 65)];
            req[..6].copy_from_slice(&[0x05, 0x5d, 0x04, 0x00, 0xd6, 0x0c]);
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_audeze_maxwell(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_audeze_maxwell(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::JblQ910 => read_passive(i, parse_jbl_q910),
        ProtoKind::AlienwareKb => {
            let flen = usize::from(i.feature_len).clamp(65, 65);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let mut req = vec![0u8; flen];
            req[0] = 0x00;
            req[1] = 0x0e;
            req[2] = 0xa1;
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(25));
            let resp = ch.receive(0x00, 300)?;
            parse_alienware_kb(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::NzxtLiftElite => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(64, 65)];
            req[0] = 0x4e;
            req[1] = 0x02;
            req[2] = 0x81;
            req[4] = 0xb0;
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_nzxt_lift_elite(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_nzxt_lift_elite(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::MsiVersa { pro_mode } => {
            let mut dev = HidDevice::open(i)?;
            let len = usize::from(i.output_len).clamp(64, 65);
            let off = usize::from(len >= 65);
            let mut req = vec![0u8; len];
            if pro_mode {
                req[off..off + 7].copy_from_slice(&[0x0d, 0xb0, 0x01, 0x00, 0x00, 0x00, 0x05]);
            } else {
                req[off] = 0x0f;
                req[off + 1] = 0x20;
            }
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_msi_versa(r, pro_mode).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_msi_versa(&resp, pro_mode).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::FinalmouseUlx => {
            let mut dev = HidDevice::open(i)?;
            let olen = usize::from(i.output_len);
            let link_req = build_finalmouse(36, olen);
            if let Some(lr) = transact_any(&mut dev, &link_req, 250, |r| {
                r.len() >= 5 && r[0] == 0x05 && (r[2] & 0x7f) == 36
            }) {
                if let Some(Parsed::Offline) = parse_finalmouse(&lr, 36) {
                    return Ok(Parsed::Offline);
                }
            }
            let mut result = None;
            for cmd in [38u8, 5u8] {
                let req = build_finalmouse(cmd, olen);
                if let Some(resp) = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_finalmouse(r, cmd).is_some()) {
                    result = parse_finalmouse(&resp, cmd);
                    if result.is_some() {
                        break;
                    }
                }
            }
            let mut parsed = result.ok_or(UNAVAILABLE)?;
            if let Parsed::Battery(ref mut b) = parsed {
                let chg_req = build_finalmouse(37, olen);
                if let Some(cr) = transact_any(&mut dev, &chg_req, 250, |r| {
                    r.len() >= 5 && r[0] == 0x05 && (r[2] & 0x7f) == 37
                }) {
                    if cr[4] == 1 {
                        b.charging = Some(true);
                    }
                }
            }
            Ok(parsed)
        }
        ProtoKind::NvidiaShield => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(33, 65)];
            req[0] = 0x04;
            req[1] = 0x07;
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_nvidia_shield_pct(r).is_some())
                .ok_or(UNAVAILABLE)?;
            let pct = parse_nvidia_shield_pct(&resp).ok_or(UNAVAILABLE)?;
            req[1] = 0x3a;
            let charging = transact_any(&mut dev, &req, 300, |r| parse_nvidia_shield_charge(r).is_some())
                .and_then(|r| parse_nvidia_shield_charge(&r))
                .or(Some(false));
            Ok(exact_battery(pct, charging, None))
        }
        ProtoKind::AmazonLuna => read_passive(i, parse_amazon_luna),
        ProtoKind::Steam2025 => read_passive(i, parse_steam_2025),
        ProtoKind::SInput => read_passive(i, parse_sinput),
        ProtoKind::DarmosharkV2 => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; 64];
            req[0] = 0xb5;
            req[1] = 0x05;
            let resp = dev
                .transact(&req, QUERY_TIMEOUT_MS, |r| parse_darmoshark_v2(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_darmoshark_v2(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::RongYuanF7 => {
            let flen = usize::from(i.feature_len).clamp(64, 65);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let off = usize::from(flen >= 65);
            for rid in [0x00u8, 0x03u8] {
                let mut req = vec![0u8; flen];
                if off == 1 {
                    req[0] = rid;
                }
                req[off] = 0xf7;
                req[off + 7] = 0x08;
                if ch.send(&req, 300).is_err() {
                    continue;
                }
                std::thread::sleep(Duration::from_millis(45));
                if let Ok(resp) = ch.receive(rid, 300) {
                    if let Some(parsed) = parse_rongyuan_f7(&resp) {
                        return Ok(parsed);
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::MachenikeIton { prefer_50 } => {
            let mut dev = HidDevice::open(i)?;
            let olen = usize::from(i.output_len).clamp(3, 65);
            let cmds = if prefer_50 { [0x50u8, 0x02u8] } else { [0x02u8, 0x50u8] };
            for cmd in cmds {
                let mut req = vec![0u8; olen];
                req[0] = 0xa0;
                req[1] = cmd;
                if let Some(resp) = dev.transact(&req, QUERY_TIMEOUT_MS, |r| parse_machenike_iton(r).is_some()) {
                    if let Some(parsed) = parse_machenike_iton(&resp) {
                        return Ok(parsed);
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::Incott09 => {
            let flen = usize::from(i.feature_len).clamp(9, 65);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let mut req = vec![0u8; flen];
            req[0] = 0x09;
            req[1] = 0x89;
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(40));
            let resp = ch.receive(0x09, 300)?;
            parse_incott09(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::LenovoM6x => {
            let mut dev = HidDevice::open(i)?;
            let olen = usize::from(i.output_len);
            let mut req = vec![0u8; olen];
            req[usize::from(olen == 33)] = 0x10;
            let resp = dev
                .transact(&req, QUERY_TIMEOUT_MS, |r| parse_lenovo_m6x(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_lenovo_m6x(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::LenovoVoip => {
            let flen = usize::from(i.feature_len).clamp(61, 65);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let mut req = vec![0u8; flen];
            req[0] = 0x24;
            req[1] = 0x01;
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(30));
            let mut dev = HidDevice::open_read_only(i)?;
            let deadline = Instant::now() + Duration::from_millis(400);
            for _ in 0..8 {
                let Some(left) = deadline.checked_duration_since(Instant::now()) else { break; };
                let Some(frame) = dev.read_report(left.as_millis().max(1) as u32) else { break; };
                if let Some(parsed) = parse_lenovo_voip(&frame) {
                    return Ok(parsed);
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::RedragonM690 => {
            let flen = usize::from(i.feature_len).clamp(8, 65);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let mut req = vec![0u8; flen];
            req[0] = 0x05;
            req[1] = 0x80;
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(30));
            let link = ch.receive(0x05, 300)?;
            if link.len() < 3 || link[0] != 0x05 || link[1] != 0x80 || link[2] != 1 {
                return Ok(Parsed::Offline);
            }
            req[1] = 0x90;
            ch.send(&req, 300)?;
            for _ in 0..3 {
                std::thread::sleep(Duration::from_millis(30));
                if let Ok(resp) = ch.receive(0x05, 300) {
                    if resp.len() >= 4
                        && resp[0] == 0x05
                        && resp[1] == 0x90
                        && resp[2] == 0x11
                        && (1..=100).contains(&resp[3])
                    {
                        return Ok(exact_battery(resp[3], None, None));
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::RogPelta => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; 64];
            req[0] = 0xcc;
            req[1] = 0x12;
            req[2] = 0x07;
            let resp = dev
                .transact(&req, QUERY_TIMEOUT_MS, |r| parse_rog_pelta_batt(r).is_some())
                .ok_or(UNAVAILABLE)?;
            let mut parsed = parse_rog_pelta_batt(&resp).ok_or(UNAVAILABLE)?;
            if let Parsed::Battery(ref mut b) = parsed {
                req[2] = 0x08;
                if let Some(cr) = dev.transact(&req, 250, |r| parse_rog_pelta_charge(r).is_some()) {
                    b.charging = parse_rog_pelta_charge(&cr);
                }
            }
            Ok(parsed)
        }
        ProtoKind::ZebronicsF6 => {
            let flen = usize::from(i.feature_len).clamp(6, 65);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let resp = ch.receive(0x06, 300)?;
            if resp.len() >= 6 && resp[0] == 0x06 && (1..=100).contains(&resp[5]) {
                Ok(exact_battery(resp[5], None, None))
            } else {
                Err(UNAVAILABLE.into())
            }
        }
        ProtoKind::JabraGnp { addr } => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(64, 65)];
            const SEQ: u8 = 0x20;
            req[..7].copy_from_slice(&[0x05, addr, 0x00, SEQ, 0x46, 0x12, 0x02]);
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| {
                parse_jabra_gnp(r, addr, SEQ).is_some()
            })
            .ok_or(UNAVAILABLE)?;
            parse_jabra_gnp(&resp, addr, SEQ).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::EposH3Pro { wired } => {
            let mut dev = HidDevice::open(i)?;
            let req = build_epos_h3pro(wired, usize::from(i.output_len));
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_epos_h3pro(r, wired).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_epos_h3pro(&resp, wired).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::JblFeature => {
            let flen = usize::from(i.feature_len).clamp(2, 65);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let online = ch.receive(0x68, 300)?;
            if online.len() < 2 || online[0] != 0x68 {
                return Err(UNAVAILABLE.into());
            }
            if online[1] != 1 {
                return Ok(Parsed::Offline);
            }
            let batt = ch.receive(0x49, 300)?;
            if batt.len() >= 2 && batt[0] == 0x49 && (1..=100).contains(&batt[1]) {
                Ok(estimated_battery(batt[1], None))
            } else {
                Err(UNAVAILABLE.into())
            }
        }
        ProtoKind::JieliTlv => {
            let mut dev = HidDevice::open(i)?;
            let req = build_jieli_tlv(1, 0x11, 0x01, usize::from(i.output_len));
            let resp = transact_any(&mut dev, &req, QUERY_TIMEOUT_MS, |r| parse_jieli_tlv(r, 1).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_jieli_tlv(&resp, 1).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::RogAvneraHs { pid } => {
            let flen = usize::from(i.feature_len).clamp(64, 65);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let mut req = vec![0u8; flen];
            if pid == 0x1963 {
                req[..9].copy_from_slice(&[0xff, 0x07, 0x00, 0xfd, 0x04, 0x0c, 0xf1, 0x02, 0x01]);
            } else {
                req[..10].copy_from_slice(&[0xff, 0x08, 0x00, 0xfd, 0x04, 0x12, 0xf1, 0x03, 0x52, 0x01]);
            }
            ch.send(&req, 300)?;
            for _ in 0..4 {
                std::thread::sleep(Duration::from_millis(if pid == 0x1963 { 50 } else { 35 }));
                if let Ok(resp) = ch.receive(0xff, 300) {
                    if let Some(parsed) = parse_rog_avnera_hs(&resp, pid) {
                        return Ok(parsed);
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::ChaosM2 { wired } => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(33, 65)];
            req[0] = 0x02;
            req[1] = 0x11;
            req[2] = if wired { 0x01 } else { 0x02 };
            let resp = dev
                .transact(&req, QUERY_TIMEOUT_MS, |r| parse_chaos_m2(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_chaos_m2(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::CrocirisX7 => {
            let mut dev = HidDevice::open(i)?;
            let len = usize::from(i.output_len).clamp(64, 65);
            let off = usize::from(len >= 65);
            let mut req = vec![0u8; len];
            req[off] = 0xaa;
            req[off + 1] = 0x12;
            let resp = dev
                .transact(&req, QUERY_TIMEOUT_MS, |r| parse_crociris_x7(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_crociris_x7(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::DeluxM618 => {
            let mut dev = HidDevice::open(i)?;
            let req = build_delux_m618();
            let resp = dev
                .transact(&req, QUERY_TIMEOUT_MS, |r| parse_delux_m618(r, i.product_id).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_delux_m618(&resp, i.product_id).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::DeluxM800 => {
            let flen = usize::from(i.feature_len).clamp(33, 65);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let mut req = vec![0u8; flen];
            req[0] = 0x0c;
            req[1] = 0x01;
            req[2] = 0x20;
            req[4] = 0x01;
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(50));
            let resp = ch.receive(0x0c, 300)?;
            parse_delux_m800(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::LenovoM6xPro { is_8k } => {
            if is_8k {
                let mut dev = HidDevice::open(i)?;
                let req = build_delux_m618();
                let resp = dev
                    .transact(&req, QUERY_TIMEOUT_MS, |r| parse_lenovo_m6x_pro(r, true).is_some())
                    .ok_or(UNAVAILABLE)?;
                parse_lenovo_m6x_pro(&resp, true).ok_or_else(|| UNAVAILABLE.into())
            } else {
                let mut ch = feature::FeatureChannel::open_with_length(i, 33)?;
                let mut req = [0u8; 33];
                req[0] = 0x0c;
                req[1] = 0x01;
                req[2] = 0x20;
                ch.send(&req, 300)?;
                std::thread::sleep(Duration::from_millis(100));
                let resp = ch.receive(0x0c, 300)?;
                parse_lenovo_m6x_pro(&resp, false).ok_or_else(|| UNAVAILABLE.into())
            }
        }
        ProtoKind::NinjutsoV3 => {
            let flen = usize::from(i.feature_len).clamp(16, 65);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let mut req = vec![0u8; flen];
            req[0] = 0x06;
            req[1] = 0x12;
            req[4] = 0x01;
            ch.send(&req, 300)?;
            for _ in 0..4 {
                std::thread::sleep(Duration::from_millis(30));
                if let Ok(resp) = ch.receive(0x06, 300) {
                    if resp.len() >= 9 && resp[0] == 0x06 && resp[1] == 0x12 && (1..=100).contains(&resp[8]) {
                        return Ok(exact_battery(resp[8], None, None));
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::XiaomiM002 { prefix } => {
            let flen = usize::from(i.feature_len).clamp(6, 64);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let mut req = vec![0u8; flen];
            req[0] = 0x05;
            req[1] = prefix;
            req[2] = 0x16;
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(80));
            let resp = ch.receive(0x05, 300)?;
            parse_xiaomi_m002(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::CherryMw5500 => {
            let mut ch = feature::FeatureChannel::open_with_length(i, 9)?;
            let mut req = [0u8; 9];
            req[1] = 0x82;
            ch.send(&req, 300)?;
            let mut dev = HidDevice::open_read_only(i)?;
            let resp = dev.read_report(300).ok_or(UNAVAILABLE)?;
            parse_cherry_mw5500(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::HpEngineer1 => {
            let mut dev = HidDevice::open(i)?;
            let link_req = [0xb5u8, 0x01, 0, 0, 0, 0, 0, 0];
            let lresp = dev
                .transact(&link_req, 250, |r| {
                    r.len() == 8 && r[0] == 0xb5 && r[1] == 0x01 && r[2] == 0x01 && r[3] == 0x38
                        && matches!(r[4], 0x00 | 0x1f)
                })
                .ok_or(UNAVAILABLE)?;
            let link_offline = lresp[4] == 0x1f;
            let reg_req = [0xb5u8, 0x05, 0x00, 0x60, 0, 0, 0, 0];
            if !dev.write_output(&reg_req, 200) {
                return Err(UNAVAILABLE.into());
            }
            for _ in 0..24 {
                let Some(frame) = dev.read_report(80) else { break; };
                if let Some(parsed) = parse_hp_engineer1(&frame, link_offline) {
                    return Ok(parsed);
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::RawmJson { wired } => {
            let mut dev = HidDevice::open(i)?;
            let olen = usize::from(i.output_len).clamp(64, 65);
            let off0 = usize::from(olen >= 65);
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let stages: &[bool] = if wired { &[false] } else { &[false, true] };
            for &use_c0 in stages {
                let mut req = vec![0u8; olen];
                let mut o = off0;
                if use_c0 {
                    req[o] = 0xc0;
                    o += 1;
                }
                req[o..o + 6].copy_from_slice(&[0x8d, 0x01, 0x0d, 0x03, 0x00, 0x00]);
                req[o + 6..o + 14].copy_from_slice(&ts.to_le_bytes());
                if !(dev.write_output(&req, 200) || dev.write_control_output(&req, 200)) {
                    continue;
                }
                let mut accum = Vec::with_capacity(512);
                let max_polls = if !wired && !use_c0 { 8 } else { 24 };
                for _ in 0..max_polls {
                    let mut poll = vec![0u8; olen];
                    let mut po = off0;
                    if use_c0 {
                        poll[po] = 0xc0;
                        po += 1;
                    }
                    poll[po..po + 3].copy_from_slice(&[0x84, 0x0e, 0x04]);
                    if !(dev.write_output(&poll, 120) || dev.write_control_output(&poll, 120)) {
                        break;
                    }
                    let Some(frame) = dev.read_report(60) else { continue; };
                    accum.extend_from_slice(&frame);
                    if let Some(parsed) = parse_rawm_json(&accum) {
                        return Ok(parsed);
                    }
                    if accum.len() >= 2048 {
                        break;
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::LogiG325 => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 64];
            req[..11].copy_from_slice(&[0x50, 0x23, 0x0b, 0x00, 0x03, 0x1a, 0x00, 0x03, 0x00, 0x07, 0x0a]);
            let resp = transact_any(&mut dev, &req, 500, |r| parse_logi_g325(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_logi_g325(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::HuaweiCd28s => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 64];
            req[..5].copy_from_slice(&[0x05, 0x20, 0x00, 0x1a, 0x06]);
            let resp = transact_any(&mut dev, &req, 1500, |r| parse_huawei_cd28s(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_huawei_cd28s(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::AlienwareAw610m => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 65];
            req[..4].copy_from_slice(&[0x00, 0xc0, 0x0a, 0x00]);
            let resp = transact_any(&mut dev, &req, 800, |r| parse_alienware_aw610m(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_alienware_aw610m(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::AjazzHechi363c => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len)];
            req[..3].copy_from_slice(&[0x0b, 0x13, 0x00]);
            let resp = transact_any(&mut dev, &req, 500, |r| parse_ajazz_hechi_363c(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_ajazz_hechi_363c(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::SknUltraLink8k => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 64];
            req[..2].copy_from_slice(&[0xb3, 0x06]);
            let resp = transact_any(&mut dev, &req, 500, |r| parse_skn_ultralink_8k(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_skn_ultralink_8k(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::AulaX5Mouse => {
            let mut dev = HidDevice::open(i)?;
            let mut gate = [0u8; 64];
            gate[..2].copy_from_slice(&[0x0b, 0xd0]);
            let link_resp = transact_any(&mut dev, &gate, 500, |r| parse_aula_x5_link(r).is_some())
                .ok_or(UNAVAILABLE)?;
            if parse_aula_x5_link(&link_resp) != Some(true) {
                return Ok(Parsed::Offline);
            }
            let mut req = [0u8; 64];
            req[..2].copy_from_slice(&[0x0b, 0x81]);
            let resp = transact_any(&mut dev, &req, 500, |r| parse_aula_x5_battery(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_aula_x5_battery(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::AulaHeadset55 => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 64];
            req[..3].copy_from_slice(&[0x55, 0x65, 0x01]);
            let resp = transact_any(&mut dev, &req, 800, |r| parse_aula_headset_55(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_aula_headset_55(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::RkMg6Mouse => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 65];
            req[..5].copy_from_slice(&[0x00, 0x01, 0x01, 0x02, 0x01]);
            let resp = transact_any(&mut dev, &req, 600, |r| parse_rk_mg6(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_rk_mg6(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::LeobogGm5Se => read_passive(i, parse_leobog_gm5_se),
        ProtoKind::CherryM50 => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 64];
            req[..2].copy_from_slice(&[0xa0, 0x02]);
            let resp = transact_any(&mut dev, &req, 600, |r| parse_cherry_m50(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_cherry_m50(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::AsusRogKb { pct_off } => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 65];
            req[..3].copy_from_slice(&[0x00, 0x12, 0x01]);
            let resp = transact_any(&mut dev, &req, 500, |r| parse_asus_rog_kb(r, pct_off).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_asus_rog_kb(&resp, pct_off).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::RazerFf14Headset { domain, xbox } => {
            // 先短时被动监听 200ms，无回包时再发一次只读 0x21 查询，避免打扰无线音频流。
            if let Ok(mut ro) = HidDevice::open_read_only(i) {
                let deadline = Instant::now() + Duration::from_millis(200);
                for _ in 0..8 {
                    let Some(left) = deadline.checked_duration_since(Instant::now()) else { break; };
                    let Some(frame) = ro.read_report(left.as_millis().max(1) as u32) else { break; };
                    if let Some(parsed) = parse_razer_ff14_headset(&frame, domain, xbox) {
                        return Ok(parsed);
                    }
                }
            }
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 64];
            req[0] = 0x02;
            req[2] = 0x60;
            req[6] = 0x04;
            req[9] = domain;
            req[10] = 0x21;
            req[62] = if domain == 0x80 { 0xc7 } else { 0x47 };
            let resp = transact_any(&mut dev, &req, 600, |r| {
                parse_razer_ff14_headset(r, domain, xbox).is_some()
            })
            .ok_or(UNAVAILABLE)?;
            parse_razer_ff14_headset(&resp, domain, xbox).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::RazerBsV3xFeature => {
            let mut ch = feature::FeatureChannel::open_with_length(i, 64)?;
            let mut req = [0u8; 64];
            req[0] = 0x07;
            req[2] = 0x03;
            req[6] = 0x02;
            req[7] = 0x07;
            req[8] = 0x80;
            req[62] = 0x85;
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(50));
            for _ in 0..4 {
                if let Ok(resp) = ch.receive(0x07, 300) {
                    if let Some(parsed) = parse_razer_bs_v3x(&resp) {
                        return Ok(parsed);
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::CherryFf1cKb { variant } => {
            let mut dev = HidDevice::open(i)?;
            if variant == 0 {
                let mut gate = [0u8; 64];
                gate[..4].copy_from_slice(&[0x04, 0xaa, 0x00, 0xaa]);
                let gresp = transact_any(&mut dev, &gate, 600, |r| parse_ff1c_gate_online(r).is_some())
                    .ok_or(UNAVAILABLE)?;
                if parse_ff1c_gate_online(&gresp) != Some(true) {
                    return Ok(Parsed::Offline);
                }
                let mut req = [0u8; 64];
                req[..5].copy_from_slice(&[0x04, 0xa0, 0x00, 0x9a, 0x06]);
                let resp = transact_any(&mut dev, &req, 600, |r| parse_cherry_ff1c(r, 0x9a, false).is_some())
                    .ok_or(UNAVAILABLE)?;
                return parse_cherry_ff1c(&resp, 0x9a, false).ok_or_else(|| UNAVAILABLE.into());
            }
            if variant == 1 {
                let mut req = [0u8; 64];
                req[..5].copy_from_slice(&[0x04, 0x20, 0x00, 0x1a, 0x06]);
                let resp = transact_any(&mut dev, &req, 600, |r| parse_cherry_ff1c(r, 0x1a, true).is_some())
                    .ok_or(UNAVAILABLE)?;
                return parse_cherry_ff1c(&resp, 0x1a, true).ok_or_else(|| UNAVAILABLE.into());
            }
            if variant == 3 {
                let mut gate = [0u8; 64];
                gate[..4].copy_from_slice(&[0x04, 0xaa, 0x00, 0xaa]);
                let gresp = transact_any(&mut dev, &gate, 600, |r| parse_ff1c_gate_online(r).is_some())
                    .ok_or(UNAVAILABLE)?;
                if parse_ff1c_gate_online(&gresp) != Some(true) {
                    return Ok(Parsed::Offline);
                }
                let mut req = [0u8; 64];
                req[..5].copy_from_slice(&[0x04, 0x20, 0x00, 0x1a, 0x06]);
                let resp = transact_any(&mut dev, &req, 600, |r| parse_cherry_ff1c(r, 0x1a, false).is_some())
                    .ok_or(UNAVAILABLE)?;
                return parse_cherry_ff1c(&resp, 0x1a, false).ok_or_else(|| UNAVAILABLE.into());
            }
            let candidates: &[&[u8]] = &[
                &[0x04, 0x72, 0x00, 0x1a, 0x03, 0x00, 0x00, 0x55],
                &[0x04, 0x20, 0x00, 0x1a, 0x06],
            ];
            for prefix in candidates {
                let mut req = [0u8; 64];
                req[..prefix.len()].copy_from_slice(prefix);
                if let Some(resp) = transact_any(&mut dev, &req, 600, |r| parse_cherry_ff1c(r, 0x1a, false).is_some()) {
                    if let Some(parsed) = parse_cherry_ff1c(&resp, 0x1a, false) {
                        return Ok(parsed);
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::AkkoFf1c1a => {
            let mut dev = HidDevice::open(i)?;
            for prefix in [&[0x04u8, 0x00, 0x00, 0x1a, 0x06], &[0x04u8, 0x20, 0x00, 0x1a, 0x06]] {
                let mut req = [0u8; 64];
                req[..5].copy_from_slice(prefix);
                if let Some(resp) = transact_any(&mut dev, &req, 600, |r| parse_cherry_ff1c(r, 0x1a, false).is_some()) {
                    if let Some(parsed) = parse_cherry_ff1c(&resp, 0x1a, false) {
                        return Ok(parsed);
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::Xiberia55 => {
            let mut dev = HidDevice::open(i)?;
            for prefix in [&[0x55u8, 0x65, 0x01, 0x00], &[0x55u8, 0x65, 0x00, 0x00]] {
                let mut req = [0u8; 64];
                req[..4].copy_from_slice(prefix);
                if let Some(resp) = transact_any(&mut dev, &req, 800, |r| parse_xiberia_55(r).is_some()) {
                    if let Some(parsed) = parse_xiberia_55(&resp) {
                        return Ok(parsed);
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::VgnLdms => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(33, 64)];
            req[..3].copy_from_slice(&[0xa0, 0x02, 0x25]);
            let resp = transact_any(&mut dev, &req, 500, |r| parse_vgn_ldms(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_vgn_ldms(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::SavageSg => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 65];
            req[..9].copy_from_slice(&[0x00, 0x8b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x74]);
            let resp = transact_any(&mut dev, &req, 600, |r| parse_savage_sg(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_savage_sg(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::BytechMouseUni => {
            let mut dev = HidDevice::open(i)?;
            let mut gate = [0u8; 64];
            gate[..4].copy_from_slice(&[0x08, 0xfd, 0x00, 0xfa]);
            let _ = transact_any(&mut dev, &gate, 600, parse_bytech_uni_gate).ok_or(UNAVAILABLE)?;
            let mut req = [0u8; 64];
            req[..6].copy_from_slice(&[0x08, 0x02, 0x00, 0x00, 0x00, 0xf5]);
            let resp = transact_any(&mut dev, &req, 800, |r| parse_bytech_uni_status(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_bytech_uni_status(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::LangtuAa55 => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 65];
            req[..6].copy_from_slice(&[0x00, 0xaa, 0x55, 0xcc, 0x33, 0x0e]);
            let resp = transact_any(&mut dev, &req, 800, |r| parse_langtu_aa55(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_langtu_aa55(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::EweadnBeiyinFeature => {
            let mut ch = feature::FeatureChannel::open_with_length(i, 64)?;
            let mut req = [0u8; 64];
            req[..7].copy_from_slice(&[0x03, 0x22, 0x50, 0x00, 0x02, 0x4f, 0x81]);
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(100));
            let resp = ch.receive(0x03, 300)?;
            parse_eweadn_beiyin(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::MachenikeL7Air => {
            let mut dev = HidDevice::open(i)?;
            let mut gate = [0u8; 64];
            gate[..4].copy_from_slice(&[0x04, 0xaa, 0x00, 0xaa]);
            let gresp = transact_any(&mut dev, &gate, 800, |r| parse_ff1c_gate_online(r).is_some())
                .ok_or(UNAVAILABLE)?;
            if parse_ff1c_gate_online(&gresp) != Some(true) {
                return Ok(Parsed::Offline);
            }
            let mut req = [0u8; 64];
            req[..5].copy_from_slice(&[0x04, 0x1c, 0x00, 0x1a, 0x02]);
            let resp = transact_any(&mut dev, &req, 800, |r| parse_machenike_l7_air(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_machenike_l7_air(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::KeychronNapePro => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 33];
            req[..3].copy_from_slice(&[0x00, 0xa7, 0x31]);
            let resp = transact_any(&mut dev, &req, 500, |r| parse_keychron_nape_pro(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_keychron_nape_pro(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::RaigorB5 => {
            if let Ok(parsed) = read_passive(i, parse_raigor_b5) {
                return Ok(parsed);
            }
            let mut dev = HidDevice::open(i)?;
            if i.product_id == 0x0064 {
                let req_inphic = [0xb5u8, 0x01, 0, 0, 0, 0, 0, 0];
                if let Some(resp) = dev
                    .transact_control_output_armed(&req_inphic, 800, |r| {
                        parse_raigor_b5(r).is_some()
                    })
                    .or_else(|| {
                        dev.transact(&req_inphic, 400, |r| parse_raigor_b5(r).is_some())
                    })
                {
                    if let Some(parsed) = parse_raigor_b5(&resp) {
                        return Ok(parsed);
                    }
                }
            }
            let req = [0xb5u8, 0x05, 0, 0, 0, 0, 0, 0];
            let resp = transact_any(&mut dev, &req, 400, |r| parse_raigor_b5(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_raigor_b5(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::Hs6219 => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 16];
            req[..2].copy_from_slice(&[0x0e, 0x20]);
            let resp = transact_any(&mut dev, &req, 500, |r| parse_hs6219(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_hs6219(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::DurgodK330w => read_passive(i, parse_durgod_k330w),
        ProtoKind::Bytech916Feature { has_charging } => {
            let mut ch = feature::FeatureChannel::open_with_length(i, 520)?;
            let mut req = vec![0u8; 520];
            req[..7].copy_from_slice(&[0x09, 0x87, 0x00, 0x00, 0x01, 0x00, 0x02]);
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(30));
            for _ in 0..3 {
                if let Ok(resp) = ch.receive(0x09, 300) {
                    if let Some(parsed) = parse_bytech_916(&resp, has_charging) {
                        return Ok(parsed);
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::SonyInzoneMouse { dongle } => {
            let mut dev = HidDevice::open(i)?;
            if dongle {
                let mut req = [0u8; 65];
                req[1] = 0xa0;
                req[2] = 0x03;
                let rf = transact_any(&mut dev, &req, 600, |r| parse_sony_inzone_rf(r).is_some())
                    .ok_or(UNAVAILABLE)?;
                if parse_sony_inzone_rf(&rf) == Some(false) {
                    return Ok(Parsed::Offline);
                }
            }
            let mut req = [0u8; 65];
            req[1] = 0xa0;
            req[2] = 0x04;
            let resp = transact_any(&mut dev, &req, 600, |r| parse_sony_inzone_batt(r).is_some())
                .ok_or(UNAVAILABLE)?;
            let pct = parse_sony_inzone_batt(&resp).ok_or(UNAVAILABLE)?;
            req[2] = 0x09;
            let chg = transact_any(&mut dev, &req, 300, |r| parse_sony_inzone_charge(r).is_some())
                .and_then(|r| parse_sony_inzone_charge(&r));
            Ok(estimated_battery(pct, chg))
        }
        ProtoKind::LogiCenturion50 => {
            let mut dev = HidDevice::open(i)?;
            let make_frame = |payload: &[u8]| {
                let mut buf = [0u8; 64];
                buf[0] = 0x50;
                buf[1] = 0x23;
                buf[2] = (payload.len() + 1) as u8;
                buf[4..4 + payload.len()].copy_from_slice(payload);
                buf
            };
            // 1. 查接收器 Root.getFeature(0x0003) 定位 Centurion 桥接索引
            let req_bridge = make_frame(&[0x00, 0x01, 0x00, 0x03]);
            let bresp = transact_any(&mut dev, &req_bridge, 800, |r| {
                centurion50_payload(r).is_some_and(|p| p.len() >= 3 && p[0] == 0x00 && p[1] == 0x01)
            })
            .ok_or(UNAVAILABLE)?;
            let bridge = centurion50_payload(&bresp).and_then(|p| p.get(2).copied()).unwrap_or(0);
            if bridge == 0 {
                return Err(UNAVAILABLE.into());
            }
            // 2. 通过桥接查耳机 Root.getFeature(0x0104)
            let req_bat_id = make_frame(&[bridge, 0x11, 0x00, 0x05, 0x00, 0x00, 0x01, 0x01, 0x04]);
            let id_resp = transact_any(&mut dev, &req_bat_id, 1000, |r| {
                centurion50_payload(r).is_some_and(|p| {
                    p.len() >= 4 && p[0] == bridge
                        && ((p[1] == 0x00 && p[2] == 0x00 && p[3] == 0x00)
                            || ((p[1] >> 4) == 1 && (p[1] & 0x0f) == 0 && p.len() >= 8 && p[4] == 0 && p[5] == 0 && p[6] == 0x01))
                })
            })
            .ok_or(UNAVAILABLE)?;
            let id_p = centurion50_payload(&id_resp).ok_or(UNAVAILABLE)?;
            if id_p[1] == 0x00 && id_p[2] == 0x00 && id_p[3] == 0x00 {
                return Ok(Parsed::Offline);
            }
            let bat_idx = id_p[7];
            if bat_idx == 0 {
                return Err(UNAVAILABLE.into());
            }
            // 3. 通过桥接读耳机电量
            let req_bat = make_frame(&[bridge, 0x11, 0x00, 0x03, 0x00, bat_idx, 0x01]);
            let bat_resp = transact_any(&mut dev, &req_bat, 1000, |r| {
                centurion50_payload(r).is_some_and(|p| {
                    p.len() >= 4 && p[0] == bridge
                        && ((p[1] == 0x00 && p[2] == 0x00 && p[3] == 0x00)
                            || ((p[1] >> 4) == 1 && (p[1] & 0x0f) == 0 && p.len() >= 8 && p[4] == 0 && p[5] == bat_idx && p[6] == 0x01))
                })
            })
            .ok_or(UNAVAILABLE)?;
            let bp = centurion50_payload(&bat_resp).ok_or(UNAVAILABLE)?;
            if bp[1] == 0x00 && bp[2] == 0x00 && bp[3] == 0x00 {
                return Ok(Parsed::Offline);
            }
            parse_centurion50_batt(&bp[7..]).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::LogiF2Headset => {
            let mut dev = HidDevice::open(i)?;
            let len = usize::from(i.output_len).clamp(24, 512);
            let build = |idx: u8, fn_id: u8, params: &[u8]| {
                let mut buf = vec![0u8; len];
                buf[..16].copy_from_slice(&LOGI_F2_HEADER);
                buf[16] = idx;
                buf[17] = ((fn_id & 0x0f) << 4) | 0x0b;
                buf[18..18 + params.len()].copy_from_slice(params);
                buf
            };
            let req1 = build(0x00, 0, &[0x01, 0x04]);
            let r1 = transact_any(&mut dev, &req1, 800, |r| parse_logi_f2_reply(r, 0x00, 0).is_some())
                .ok_or(UNAVAILABLE)?;
            let d1 = parse_logi_f2_reply(&r1, 0x00, 0).and_then(Result::ok).ok_or(UNAVAILABLE)?;
            let batt_idx = *d1.first().ok_or(UNAVAILABLE)?;
            if !(1..=0xfe).contains(&batt_idx) {
                return Err(UNAVAILABLE.into());
            }
            let req2 = build(batt_idx, 0, &[]);
            let r2 = transact_any(&mut dev, &req2, 800, |r| parse_logi_f2_reply(r, batt_idx, 0).is_some())
                .ok_or(UNAVAILABLE)?;
            let d2 = parse_logi_f2_reply(&r2, batt_idx, 0).and_then(Result::ok).ok_or(UNAVAILABLE)?;
            parse_logi_f2_batt(d2).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::HyperxStingerCore { cloud_core, hp_retry } => {
            let flen = usize::from(i.feature_len).clamp(32, 128);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            if cloud_core {
                let mut req = vec![0u8; flen];
                req[..STINGER_BATT_PREFIX.len()].copy_from_slice(&STINGER_BATT_PREFIX);
                ch.send(&req, 300)?;
                for _ in 0..4 {
                    std::thread::sleep(Duration::from_millis(15));
                    if let Ok(resp) = ch.receive(0xff, 200) {
                        if let Some(parsed) = parse_cloud_core_batt(&resp) {
                            return Ok(parsed);
                        }
                    }
                }
                return Err(UNAVAILABLE.into());
            }
            let max_reads = if hp_retry { 10 } else { 6 };
            let mut conn_req = vec![0u8; flen];
            conn_req[..STINGER_CONN_PREFIX.len()].copy_from_slice(&STINGER_CONN_PREFIX);
            ch.send(&conn_req, 300)?;
            let mut connected = None;
            for _ in 0..max_reads {
                std::thread::sleep(Duration::from_millis(20));
                if let Ok(resp) = ch.receive(0xff, 200) {
                    if let Some(c) = parse_stinger_conn(&resp) {
                        connected = Some(c);
                        break;
                    }
                }
            }
            match connected {
                Some(false) => return Ok(Parsed::Offline),
                None => return Err(UNAVAILABLE.into()),
                Some(true) => {}
            }
            let mut batt_req = vec![0u8; flen];
            batt_req[..STINGER_BATT_PREFIX.len()].copy_from_slice(&STINGER_BATT_PREFIX);
            ch.send(&batt_req, 300)?;
            for _ in 0..max_reads {
                std::thread::sleep(Duration::from_millis(20));
                if let Ok(resp) = ch.receive(0xff, 200) {
                    if let Some(parsed) = parse_stinger_batt(&resp, hp_retry) {
                        return Ok(parsed);
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::AtkNearlink { report_id } => {
            let mut dev = HidDevice::open(i)?;
            const SEQ: u8 = 0x01;
            let mut req = [0u8; 64];
            req[0] = report_id;
            req[1] = SEQ;
            req[3] = 0x1a;
            let resp = transact_any(&mut dev, &req, 450, |r| {
                parse_atk_nearlink(r, report_id, SEQ, &req).is_some()
            })
            .ok_or(UNAVAILABLE)?;
            parse_atk_nearlink(&resp, report_id, SEQ, &req).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::AtkHfdKeyboard => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 33];
            req[..4].copy_from_slice(&[0x00, 0x02, 0x96, 0x24]);
            let resp = transact_any(&mut dev, &req, 1000, |r| parse_atk_hfd_kb(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_atk_hfd_kb(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::XiaomiMouseM001 => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 33];
            req[2] = 0x16;
            let resp = transact_any(&mut dev, &req, 600, |r| parse_xiaomi_m001(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_xiaomi_m001(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::DareuHsFeature { rid, target_slot } => {
            let mut ch = feature::FeatureChannel::open_with_length(i, 65)?;
            let mut req = [0u8; 65];
            req[..5].copy_from_slice(&[rid, target_slot, 0x03, 0x07, 0x80]);
            for _ in 0..10 {
                if ch.send(&req, 300).is_err() {
                    std::thread::sleep(Duration::from_millis(50));
                    continue;
                }
                std::thread::sleep(Duration::from_millis(60));
                if let Ok(resp) = ch.receive(rid, 300) {
                    if let Some(parsed) = parse_dareu_hs(&resp, rid, target_slot) {
                        return Ok(parsed);
                    }
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::BetopT9Passive => read_passive(i, parse_betop_t9),
        ProtoKind::NinjutsoLegacy { compact } => {
            let is_sprime = matches!(i.product_id, 0xac11 | 0xac12 | 0xac13 | 0xac1c | 0xad8c);
            let cable = matches!(i.product_id, 0xae11 | 0xac11 | 0xac12 | 0xac13);
            if is_sprime || matches!(i.product_id, 0xae1c | 0xae11) {
                if let Ok(mut ch5) = feature::FeatureChannel::open_with_length(i, 32) {
                    let mut req = [0u8; 32];
                    req[..5].copy_from_slice(&[0x05, 0x15, 0x00, 0x00, 0x01]);
                    if ch5.send(&req, 300).is_ok() {
                        std::thread::sleep(Duration::from_millis(15));
                        if let Ok(resp) = ch5.receive(0x05, 300) {
                            if let Some(parsed) = parse_ninjutso_state(&resp, cable) {
                                return Ok(parsed);
                            }
                        }
                    }
                }
                if is_sprime {
                    return Err(UNAVAILABLE.into());
                }
            }
            let mut ch5 = feature::FeatureChannel::open_with_length(i, 32)?;
            let mut profile = None;
            for _ in 0..2 {
                let mut req = [0u8; 32];
                req[..8].copy_from_slice(&[0x05, 0x0d, 0x00, 0x00, 0x01, 0x00, 0x00, 0x16]);
                ch5.send(&req, 300)?;
                std::thread::sleep(Duration::from_millis(15));
                let resp = ch5.receive(0x05, 300)?;
                if resp.len() == 32 && resp[0] == 0x05 && resp[9] >= 1 {
                    profile = Some(resp[9]);
                    break;
                }
            }
            let profile = profile.ok_or(UNAVAILABLE)?;
            let flen = if compact { 74 } else { 704 };
            let mut ch4 = feature::FeatureChannel::open_with_length(i, flen)?;
            let mut req4 = vec![0u8; flen];
            req4[..7].copy_from_slice(&[0x04, 0x26, 0x00, 0x00, 0x01, 0x00, profile]);
            ch4.send(&req4, 300)?;
            std::thread::sleep(Duration::from_millis(90));
            let resp4 = ch4.receive(0x04, 400)?;
            parse_ninjutso_settings(&resp4, compact).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::AjazzAj179Nlp => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 64];
            req[0] = 0x06;
            req[1] = 0x05;
            let resp = transact_any(&mut dev, &req, 400, |r| parse_ajazz_aj179_nlp(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_ajazz_aj179_nlp(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::LangtuM8Led { sxs_w910 } => {
            let mut ch = feature::FeatureChannel::open_with_length(i, 41)?;
            if !sxs_w910 {
                let _ = ch.receive(0x06, 200);
            }
            const SEQ: u8 = 0x01;
            let mut req = [0u8; 41];
            req[0] = 0x06;
            if sxs_w910 {
                req[2] = 0x01;
                req[3] = 0x81;
                req[4] = SEQ;
                req[8] = 0x03;
            } else {
                req[3] = 0x81;
                req[4] = SEQ;
            }
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(if sxs_w910 { 50 } else { 300 }));
            for _ in 0..(if sxs_w910 { 4 } else { 2 }) {
                if let Ok(resp) = ch.receive(0x06, 250) {
                    if resp.as_slice() != req.as_slice() {
                        if let Some(parsed) = parse_langtu_m8led(&resp, sxs_w910, SEQ) {
                            return Ok(parsed);
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::MachenikeL7Mix { cable } => {
            let flen = usize::from(i.feature_len).clamp(21, 65);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let mut req = vec![0u8; flen];
            req[0] = 0x51;
            req[1] = 0x06;
            ch.send(&req, 300)?;
            for _ in 0..5 {
                std::thread::sleep(Duration::from_millis(40));
                if let Ok(resp) = ch.receive(0x51, 250) {
                    if let Some(parsed) = parse_machenike_l7_mix(&resp, cable) {
                        return Ok(parsed);
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::LunafuryXvi => {
            let mut ch = feature::FeatureChannel::open_with_length(i, 65)?;
            let mut req = [0u8; 65];
            req[..7].copy_from_slice(&[0x00, 0x00, 0x00, 0x02, 0x02, 0x00, 0x83]);
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(50));
            for attempt in 0..8 {
                if let Ok(resp) = ch.receive(0x00, 200) {
                    if let Some(parsed) = parse_lunafury_xvi(&resp) {
                        return Ok(parsed);
                    }
                    let status = if resp.len() == 65 { resp[1] } else { resp.first().copied().unwrap_or(0) };
                    if attempt == 3 && status > 0xa1 {
                        let _ = ch.send(&req, 300);
                        std::thread::sleep(Duration::from_millis(50));
                        continue;
                    }
                }
                std::thread::sleep(Duration::from_millis(35));
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::DarmosharkM3Telink => {
            let mut dev = HidDevice::open_read_only(i)?;
            let mut ch = feature::FeatureChannel::open_with_length(i, 21)?;
            let mut req = [0u8; 21];
            req[..3].copy_from_slice(&[0x51, 0x0c, 0x02]);
            ch.send(&req, 300)?;
            let deadline = Instant::now() + Duration::from_millis(1500);
            for _ in 0..24 {
                let Some(left) = deadline.checked_duration_since(Instant::now()) else { break; };
                let Some(frame) = dev.read_report(left.as_millis().clamp(1, 200) as u32) else { continue; };
                if let Some(parsed) = parse_darmoshark_m3_telink(&frame) {
                    return Ok(parsed);
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::Ikbc1a81 => {
            let mut ch = feature::FeatureChannel::open_with_length(i, 8)?;
            let resp = ch.receive(0x06, 300)?;
            parse_ikbc_1a81(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::IkfLinkCodec => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 64];
            req[..12].copy_from_slice(&[
                0x02, 0x55, 0x80, 0x00, 0x06, 0x00, 0xff, 0x00, 0x02, 0xfa, 0x0c, 0xaa,
            ]);
            let resp = transact_any(&mut dev, &req, 800, |r| parse_ikf_linkcodec(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_ikf_linkcodec(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::AkkoYzw => {
            let mut ch = feature::FeatureChannel::open_with_length(i, 65)?;
            let mut mode_req = [0u8; 65];
            mode_req[1] = 0xfd;
            ch.send(&mode_req, 300)?;
            let mut mode_ok = false;
            for _ in 0..4 {
                std::thread::sleep(Duration::from_millis(20));
                if let Ok(resp) = ch.receive(0x00, 200) {
                    if strip_unnumbered_65(&resp).is_some_and(|p| p[0] == 0xaa && p[1] == 0x55) {
                        mode_ok = true;
                        break;
                    }
                }
            }
            if !mode_ok {
                return Err(UNAVAILABLE.into());
            }
            let mut bat_req = [0u8; 65];
            bat_req[1] = 0xfb;
            ch.send(&bat_req, 300)?;
            for _ in 0..4 {
                std::thread::sleep(Duration::from_millis(20));
                if let Ok(resp) = ch.receive(0x00, 200) {
                    if let Some(parsed) = parse_akko_yzw_batt(&resp) {
                        return Ok(parsed);
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::DarkrimShadow => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 65];
            req[..15].copy_from_slice(&[
                0x00, 0xfe, 0x00, 0x10, 0x00, 0x02, 0x00, 0x00, 0x03, 0x00, 0x09, 0x01, 0x00, 0xe2, 0x3c,
            ]);
            let resp = transact_any(&mut dev, &req, 800, |r| parse_darkrim_shadow(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_darkrim_shadow(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::VgnZhou55 => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 64];
            req[..3].copy_from_slice(&[0x55, 0x65, 0x01]);
            let resp = transact_any(&mut dev, &req, 800, |r| parse_vgn_zhou_55(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_vgn_zhou_55(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::BloodyR72Direct => {
            let mut dev = HidDevice::open_read_only(i)?;
            let mut ch = feature::FeatureChannel::open_with_length(i, 9)?;
            let req = [0x00u8, 0x8b, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x74];
            ch.send(&req, 300)?;
            let deadline = Instant::now() + Duration::from_millis(600);
            for _ in 0..24 {
                let Some(left) = deadline.checked_duration_since(Instant::now()) else { break; };
                let Some(frame) = dev.read_report(left.as_millis().clamp(1, 50) as u32) else { continue; };
                if let Some(parsed) = parse_bloody_r72_direct(&frame) {
                    return Ok(parsed);
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::VgnV4Direct => {
            let mut dev = HidDevice::open(i)?;
            let req = build_vgn_v4_req(0x09);
            let resp = transact_any(&mut dev, &req, 800, |r| parse_vgn_v4_direct(r, 0x09).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_vgn_v4_direct(&resp, 0x09).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::PmoRdrKeyboard => {
            let mut dev = HidDevice::open(i)?;
            let report_len = usize::from(i.output_len);
            let payload_len = report_len - 1;
            let build = |cmd: u8, len: u8| {
                let mut req = vec![0u8; report_len];
                req[1] = 0xaa;
                req[2] = cmd;
                req[5] = if report_len == 33 { len.min(26) } else { len };
                req
            };
            let start_req = build(0x10, 56);
            transact_any(&mut dev, &start_req, 600, |r| parse_pmo_rdr_reply(r, 0x10, payload_len).is_some())
                .ok_or(UNAVAILABLE)?;
            let bat_req = build(0x30, 24);
            let bat_res = transact_any(&mut dev, &bat_req, 600, |r| {
                parse_pmo_rdr_batt(r, payload_len).is_some()
            })
            .and_then(|r| parse_pmo_rdr_batt(&r, payload_len));
            let stop_req = build(0x11, 56);
            let _ = dev.write_output(&stop_req, 100);
            bat_res.ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::AulaV5Pro => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 33];
            req[..5].copy_from_slice(&[0x00, 0x0a, 0xaa, 0xff, 0xdd]);
            req[32] = 0x6f;
            let resp = transact_any(&mut dev, &req, 450, |r| parse_aula_v5_pro(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_aula_v5_pro(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::DailingG4 => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 65];
            req[..4].copy_from_slice(&[0x00, 0x55, 0x65, 0x01]);
            let resp = transact_any(&mut dev, &req, 500, |r| parse_dailing_g4(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_dailing_g4(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::SavageTr50 => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 64];
            req[..3].copy_from_slice(&[0x02, 0x12, 0x01]);
            req[62] = 0x71;
            req[63] = 0x12;
            let resp = transact_any(&mut dev, &req, 500, |r| parse_savage_tr50(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_savage_tr50(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::VgnKing => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 64];
            req[..9].copy_from_slice(&[0x20, 0x11, 0x00, 0x28, 0x01, 0x00, 0x01, 0x00, 0x08]);
            let resp = transact_any(&mut dev, &req, 500, |r| parse_vgn_king(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_vgn_king(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::Ajazz997c => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 65];
            req[..9].copy_from_slice(&[0x20, 0x11, 0x64, 0x29, 0x01, 0x00, 0x01, 0x00, 0x08]);
            let resp = transact_any(&mut dev, &req, 500, |r| parse_ajazz_997c(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_ajazz_997c(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::BytechUni21 => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 21];
            req[..6].copy_from_slice(&[0x08, 0x02, 0x00, 0x00, 0x00, 0xf5]);
            let resp = transact_any(&mut dev, &req, 500, |r| parse_bytech_uni_status(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_bytech_uni_status(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::ScyroxV12 => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 64];
            req[0] = 0x08;
            req[1] = 0x2e;
            req[63] = 0x36;
            let resp = transact_any(&mut dev, &req, 500, |r| parse_scyrox_v12(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_scyrox_v12(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::MicLinkAiMouse => {
            let mut dev = HidDevice::open(i)?;
            let mut req1 = [0u8; 33];
            req1[..5].copy_from_slice(&[0x0c, 0x4d, 0x04, 0x61, 0x4c]);
            transact_any(&mut dev, &req1, 400, |r| {
                r.len() == 33 && r[0] == 0x0c && r[1] == 0x4d && r[3] == 0x61 && r != req1.as_slice()
            })
            .ok_or(UNAVAILABLE)?;
            let mut req2 = [0u8; 33];
            req2[..5].copy_from_slice(&[0x0c, 0x4d, 0x04, 0x69, 0x4c]);
            let resp = transact_any(&mut dev, &req2, 400, |r| parse_miclink_aimouse(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_miclink_aimouse(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::Nut108SignalRgb => {
            let mut dev = HidDevice::open(i)?;
            let mut req1 = [0u8; 33];
            req1[1] = 0x28;
            transact_any(&mut dev, &req1, 400, |r| {
                strip_unnumbered_33(r).is_some_and(|p| p[0] == 0x28 && p[1] == 0x02 && p[2..].iter().all(|&b| b == 0))
            })
            .ok_or(UNAVAILABLE)?;
            let mut req2 = [0u8; 33];
            req2[1] = 0x2e;
            let resp = transact_any(&mut dev, &req2, 400, |r| parse_nut108_signalrgb(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_nut108_signalrgb(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::MchoseK99Usb => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 65];
            req[..6].copy_from_slice(&[0x00, 0x55, 0x05, 0x00, 0x38, 0x38]);
            let resp = transact_any(&mut dev, &req, 450, |r| parse_mchose_k99_usb(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_mchose_k99_usb(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::MchoseFeat520 { is_g87 } => {
            let mut ch = feature::FeatureChannel::open_with_length(i, 520)?;
            let mut req = [0u8; 520];
            req[..7].copy_from_slice(&[0x06, 0x87, 0x00, 0x00, 0x01, 0x00, 0x02]);
            ch.send(&req, 300)?;
            std::thread::sleep(Duration::from_millis(30));
            let resp = ch.receive(0x06, 300)?;
            parse_mchose_feat520(&resp, is_g87).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::UluReload => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 17];
            req[0] = 0x08;
            req[1] = 0x04;
            req[16] = 0x49;
            let resp = transact_any(&mut dev, &req, 450, |r| parse_ulu_reload(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_ulu_reload(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::HecateMax { report_id } => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(5, 512)];
            req[..5].copy_from_slice(&[report_id, 0x35, 0xbb, 0x01, 0x00]);
            let resp = transact_any(&mut dev, &req, 450, |r| parse_hecate_max(r, report_id).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_hecate_max(&resp, report_id).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::HecateGx03Tws => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(5, 512)];
            req[..5].copy_from_slice(&[0xd0, 0x35, 0xbb, 0x01, 0x00]);
            let resp = transact_any(&mut dev, &req, 450, |r| parse_hecate_gx03_tws(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_hecate_gx03_tws(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::EdifierHaloSpaceEc => {
            let mut dev = HidDevice::open(i)?;
            let out_len = usize::from(i.output_len).clamp(64, 512);
            let mode_req = build_edifier_ec_req(0x65, out_len);
            let enc_mode = transact_any(&mut dev, &mode_req, 180, |r| {
                parse_edifier_ec_enc_mode(r).is_some()
            })
            .and_then(|r| parse_edifier_ec_enc_mode(&r))
            .unwrap_or(0x10);
            for cmd in [0xf2u8, 0xd0] {
                let req = build_edifier_ec_req(cmd, out_len);
                if let Some(resp) = transact_any(&mut dev, &req, 450, |r| {
                    parse_edifier_ec_batt(r, enc_mode).is_some()
                }) {
                    if let Some(parsed) = parse_edifier_ec_batt(&resp, enc_mode) {
                        return Ok(parsed);
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::HyperxCloud3 => {
            let mut dev = HidDevice::open(i)?;
            let send_cmd = |dev: &mut HidDevice, cmd: u8| -> bool {
                let mut req = vec![0u8; usize::from(i.output_len).max(62)];
                req[0] = 0x66;
                req[1] = cmd;
                if i.output_len >= 62 && dev.write_output(&req, 300) {
                    return true;
                }
                if i.feature_len >= 62 {
                    let mut freq = vec![0u8; usize::from(i.feature_len).max(62)];
                    freq[0] = 0x66;
                    freq[1] = cmd;
                    if let Ok(mut ch) = feature::FeatureChannel::open_with_length(i, freq.len()) {
                        return ch.send(&freq, 300).is_ok();
                    }
                }
                false
            };
            if !send_cmd(&mut dev, 0x89) {
                return Err(UNAVAILABLE.into());
            }
            std::thread::sleep(Duration::from_millis(100));
            let deadline = Instant::now() + Duration::from_millis(800);
            let mut pct = None;
            let mut saw_offline = false;
            for _ in 0..16 {
                let Some(left) = deadline.checked_duration_since(Instant::now()) else { break; };
                let Some(frame) = dev.read_report(left.as_millis().clamp(1, 200) as u32) else {
                    break;
                };
                match parse_hyperx_cloud3_batt(&frame) {
                    Some(Ok(level)) => {
                        pct = Some(level);
                        break;
                    }
                    Some(Err(())) => saw_offline = true,
                    None => {}
                }
            }
            let Some(level) = pct else {
                return if saw_offline {
                    Ok(Parsed::Offline)
                } else {
                    Err(UNAVAILABLE.into())
                };
            };
            let mut chg = None;
            if send_cmd(&mut dev, 0x8a) {
                std::thread::sleep(Duration::from_millis(100));
                let chg_deadline = Instant::now() + Duration::from_millis(450);
                for _ in 0..8 {
                    let Some(left) = chg_deadline.checked_duration_since(Instant::now()) else {
                        break;
                    };
                    let Some(frame) = dev.read_report(left.as_millis().clamp(1, 150) as u32) else {
                        break;
                    };
                    if let Some(c) = parse_hyperx_cloud3_chg(&frame) {
                        chg = Some(c);
                        break;
                    }
                }
            }
            Ok(exact_battery(level, chg, None))
        }
        ProtoKind::HyperxFlightS { cloud2_kingston } => {
            const PREFIX: [u8; 16] = [
                0x06, 0x00, 0x02, 0x00, 0x9a, 0x00, 0x00, 0x68,
                0x4a, 0x8e, 0x0a, 0x00, 0x00, 0x00, 0xbb, 0x02,
            ];
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(16, 512)];
            req[..PREFIX.len()].copy_from_slice(&PREFIX);
            let resp = transact_any(&mut dev, &req, 900, |r| {
                parse_hyperx_flight_s(r, cloud2_kingston).is_some()
            })
            .ok_or(UNAVAILABLE)?;
            parse_hyperx_flight_s(&resp, cloud2_kingston).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::EightBitDoDinput => read_passive(i, parse_eightbitdo_dinput),
        ProtoKind::EightBitDoUltimate2Dongle => {
            let mut dev = HidDevice::open(i)?;
            let out_len = usize::from(i.output_len).clamp(8, 64);
            let mut type_req = vec![0u8; out_len];
            type_req[..4].copy_from_slice(&[0x81, 0x04, 0x00, 0x01]);
            let type_resp = transact_any(&mut dev, &type_req, 500, |r| {
                parse_eightbitdo_u2_type(r).is_some()
            })
            .ok_or(UNAVAILABLE)?;
            if parse_eightbitdo_u2_type(&type_resp) != Some(0x6013) {
                return Err(UNAVAILABLE.into());
            }
            let mut bat_req = vec![0u8; out_len];
            bat_req[..7].copy_from_slice(&[0x81, 0x04, 0x21, 0x01, 0x00, 0x00, 0x06]);
            let bat_resp = transact_any(&mut dev, &bat_req, 500, |r| {
                parse_eightbitdo_u2_batt(r).is_some()
            })
            .ok_or(UNAVAILABLE)?;
            parse_eightbitdo_u2_batt(&bat_resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::AtkHoltekF0 => {
            let mut dev = HidDevice::open_read_only(i)?;
            let mut ch = feature::FeatureChannel::open_with_length(i, 9)?;
            let req = [0x00, 0x82, 0, 0, 0, 0, 0, 0, 0];
            ch.send(&req, 300)?;
            let deadline = Instant::now() + Duration::from_millis(1000);
            for _ in 0..32 {
                let Some(left) = deadline.checked_duration_since(Instant::now()) else { break; };
                let Some(frame) = dev.read_report(left.as_millis().clamp(1, 200) as u32) else {
                    continue;
                };
                if let Some(parsed) = parse_atk_holtek_f0(&frame) {
                    return Ok(parsed);
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::AstroA50Gen4 => {
            let mut dev = HidDevice::open(i)?;
            let mut st_req = [0u8; 64];
            st_req[0] = 0x02;
            st_req[1] = 0x54;
            let st_resp = transact_any(&mut dev, &st_req, 600, |r| {
                parse_astro_a50_gen4_linked(r).is_some()
            })
            .ok_or(UNAVAILABLE)?;
            if parse_astro_a50_gen4_linked(&st_resp) != Some(true) {
                return Ok(Parsed::Offline);
            }
            let mut bat_req = [0u8; 64];
            bat_req[0] = 0x02;
            bat_req[1] = 0x7c;
            let bat_resp = transact_any(&mut dev, &bat_req, 600, |r| {
                parse_astro_a50_gen4_batt(r).is_some()
            })
            .ok_or(UNAVAILABLE)?;
            parse_astro_a50_gen4_batt(&bat_resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::SteelSeriesRivalMouse { cmd } => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(64, 65)];
            req[1] = cmd;
            if cmd == 0xaa {
                req[2] = 0x01;
            }
            let resp = transact_any(&mut dev, &req, 450, |r| parse_ss_rival_mouse(r, cmd).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_ss_rival_mouse(&resp, cmd).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::RapooVt9Feature2A => {
            let mut ch = feature::FeatureChannel::open_with_length(i, usize::from(i.feature_len))?;
            let resp = ch.receive(0x2a, 300)?;
            parse_rapoo_vt9_feature2a(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::RapooVt9Passive => read_passive(i, parse_rapoo_vt9_passive),
        ProtoKind::RapooV700Passive => read_passive(i, parse_rapoo_v700_passive),
        ProtoKind::LenovoLegion520 { wireless } => {
            let mut ch = feature::FeatureChannel::open_with_length(i, 520)?;
            if wireless {
                let online_req = build_lenovo_legion_520_req(0x07, 0x00);
                for _ in 0..2 {
                    if ch.send(&online_req, 300).is_ok() {
                        std::thread::sleep(Duration::from_millis(20));
                        if let Ok(resp) = ch.receive(0x09, 300) {
                            if let Some(online) = parse_lenovo_legion_520_online(&resp) {
                                if !online {
                                    return Ok(Parsed::Offline);
                                }
                                break;
                            }
                        }
                    }
                    std::thread::sleep(Duration::from_millis(30));
                }
            }
            let bat_req = build_lenovo_legion_520_req(0x09, 0x01);
            for _ in 0..3 {
                if ch.send(&bat_req, 300).is_ok() {
                    std::thread::sleep(Duration::from_millis(20));
                    if let Ok(resp) = ch.receive(0x09, 300) {
                        if let Some(parsed) = parse_lenovo_legion_520_batt(&resp) {
                            return Ok(parsed);
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::AtkPhantom8k => {
            let mut dev = HidDevice::open(i)?;
            let req = build_atk_phantom_req(0x07);
            let resp = transact_any(&mut dev, &req, 600, |r| {
                parse_atk_phantom_data(r, 0x07).is_some_and(|v| v <= 100)
            })
            .ok_or(UNAVAILABLE)?;
            let pct = parse_atk_phantom_data(&resp, 0x07).ok_or(UNAVAILABLE)?;
            if pct > 100 {
                return Err(UNAVAILABLE.into());
            }
            let chg_req = build_atk_phantom_req(0x0f);
            let charging = transact_any(&mut dev, &chg_req, 350, |r| {
                parse_atk_phantom_data(r, 0x0f).is_some()
            })
            .and_then(|r| parse_atk_phantom_data(&r, 0x0f))
            .map(|v| v != 0);
            Ok(exact_battery(pct, charging, None))
        }
        ProtoKind::RoseFirstAngel => {
            let mut dev = HidDevice::open(i)?;
            let seq = 0x01u8;
            let req = build_rose_first_angel_req(seq);
            let resp = transact_any(&mut dev, &req, 500, |r| {
                parse_rose_first_angel(r, seq).is_some()
            })
            .ok_or(UNAVAILABLE)?;
            parse_rose_first_angel(&resp, seq).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::IlovbeeRongyuanF7 => {
            let mut ch = feature::FeatureChannel::open_with_length(i, 65)?;
            let mut req = [0u8; 65];
            req[1] = 0xf7;
            ch.send(&req, 300)?;
            for _ in 0..3 {
                std::thread::sleep(Duration::from_millis(16));
                if let Ok(resp) = ch.receive(0x00, 300) {
                    if let Some(parsed) = parse_ilovbee_rongyuan_f7(&resp) {
                        return Ok(parsed);
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::XiberiaK03s => {
            let mut dev = HidDevice::open(i)?;
            let mut req = [0u8; 64];
            req[..3].copy_from_slice(&[0x55, 0x10, 0x01]);
            let allow_unsolicited = i.vendor_id == 0x36f9;
            let mut unsolicited: Option<Parsed> = None;
            if let Some(resp) = transact_any(&mut dev, &req, 600, |r| {
                if allow_unsolicited && unsolicited.is_none() {
                    if let Some(p) = parse_xiberia_k03s(r, true) {
                        if r.get(2).copied() == Some(0x09) {
                            unsolicited = Some(p);
                            return false;
                        }
                    }
                }
                parse_xiberia_k03s(r, false).is_some()
            }) {
                if let Some(parsed) = parse_xiberia_k03s(&resp, false) {
                    return Ok(parsed);
                }
            }
            if let Some(parsed) = unsolicited {
                return Ok(parsed);
            }
            // 对 36F9:F016 兼容传统 55 65 固件，避免回退。
            if i.vendor_id == 0x36f9 {
                for prefix in [&[0x55u8, 0x65, 0x01, 0x00], &[0x55u8, 0x65, 0x00, 0x00]] {
                    let mut fallback = [0u8; 64];
                    fallback[..4].copy_from_slice(prefix);
                    if let Some(resp) = transact_any(&mut dev, &fallback, 500, |r| {
                        parse_xiberia_55(r).is_some()
                    }) {
                        if let Some(parsed) = parse_xiberia_55(&resp) {
                            return Ok(parsed);
                        }
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::JblHidV3 => {
            let flen = usize::from(i.feature_len).max(11);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let mut dev = HidDevice::open_read_only(i)?;
            let mut req = vec![0u8; flen];
            req[..11].copy_from_slice(&[0x88, 0x00, 0xdd, 0x01, 0x00, 0x01, 0x00, 0x02, 0x00, 0x0d, 0x00]);
            let _ = ch.send(&req, 300);
            let deadline = Instant::now() + Duration::from_millis(800);
            for _ in 0..16 {
                let Some(left) = deadline.checked_duration_since(Instant::now()) else { break; };
                let Some(frame) = dev.read_report(left.as_millis().clamp(1, 250) as u32) else {
                    break;
                };
                if let Some(parsed) = parse_jbl_hidv3(&frame) {
                    return Ok(parsed);
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::JblQuantum350 => {
            let flen = usize::from(i.feature_len).clamp(2, 65);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            for _ in 0..2 {
                if let Ok(link) = ch.receive(0x68, 300) {
                    if link.len() >= 2 && link[0] == 0x68 {
                        if link[1] != 1 {
                            return Ok(Parsed::Offline);
                        }
                        if let Ok(bat) = ch.receive(0x49, 300) {
                            if bat.len() >= 2 && bat[0] == 0x49 && bat[1] <= 100 {
                                return Ok(exact_battery(bat[1], None, None));
                            }
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::GwolvesOld { cable } => {
            let mut ch = feature::FeatureChannel::open_with_length(i, 65)?;
            let req = build_gwolves_old_req(cable);
            ch.send(&req, 300)?;
            for _ in 0..8 {
                std::thread::sleep(Duration::from_millis(50));
                if let Ok(resp) = ch.receive(0x00, 300) {
                    if let Some(parsed) = parse_gwolves_old(&resp) {
                        return Ok(parsed);
                    }
                }
            }
            Err(UNAVAILABLE.into())
        }
        ProtoKind::AmInfinity8k => {
            let flen = usize::from(i.feature_len).clamp(65, 67);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let mut req = vec![0u8; flen];
            req[0] = 0x00;
            req[1] = 0xf7;
            let _ = ch.send(&req, 300);
            std::thread::sleep(Duration::from_millis(30));
            let resp = ch.receive(0x05, 300)?;
            parse_am_infinity_8k(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::PressPlayIcarusV2 => {
            let mut dev = HidDevice::open(i)?;
            let mut req = vec![0u8; usize::from(i.output_len).clamp(2, 64)];
            req[0] = 0x06;
            req[1] = 0x05;
            let resp = transact_any(&mut dev, &req, 500, |r| parse_pressplay_icarus_v2(r).is_some())
                .ok_or(UNAVAILABLE)?;
            parse_pressplay_icarus_v2(&resp).ok_or_else(|| UNAVAILABLE.into())
        }
        ProtoKind::LogitechG930 => {
            let flen = usize::from(i.feature_len).clamp(64, 65);
            let mut ch = feature::FeatureChannel::open_with_length(i, flen)?;
            let mut req = vec![0u8; flen];
            req[..11].copy_from_slice(&[0xff, 0x09, 0x00, 0xfd, 0xf4, 0x10, 0x05, 0xb1, 0xbf, 0xa0, 0x04]);
            ch.send(&req, 300)?;
            let mut last = Vec::new();
            for step in 0..3 {
                if let Ok(resp) = ch.receive(0xff, 300) {
                    last = resp;
                }
                if step < 2 {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            parse_logitech_g930(&last).ok_or_else(|| UNAVAILABLE.into())
        }
    }
}

fn hecate_collection(reference: &HidInterface, candidate: &HidInterface) -> bool {
    candidate.vendor_id == reference.vendor_id
        && candidate.product_id == reference.product_id
        && candidate.usage_page == reference.usage_page
        && candidate.usage == reference.usage
        && candidate.input_len == reference.input_len
        && candidate.output_len == reference.output_len
        && candidate.product.eq_ignore_ascii_case(&reference.product)
}

fn hecate_trace(interface: &HidInterface, started: Instant, result: &Result<Parsed, String>) {
    trace::record(
        interface,
        BackendId::ReadonlyTable,
        "query-battery",
        0,
        0,
        0,
        0,
        started,
        match result {
            Ok(Parsed::Battery(_)) => trace::Outcome::Ok,
            Ok(Parsed::Offline) => trace::Outcome::NoReply,
            Err(_) => trace::Outcome::InvalidData,
        },
    );
}

fn hecate_wake(candidates: &[HidInterface], report_id: u8) -> Option<(usize, Parsed)> {
    const STEPS: [(&[u8], &[u8], u32); 3] = [
        (&[0xed, 0x01], &[0xd0, 0x35, 0xbb, 0x01], 400),
        (&[0xed, 0x35, 0xbb, 0x01], &[0xd0, 0x35, 0xbb, 0x01, 0x02], 400),
        (&[], &[0xd0, 0x35, 0xbb, 0x02, 0x06], 600),
    ];
    for &(broadcast, request, wait) in &STEPS {
        if !broadcast.is_empty() {
            for candidate in candidates {
                let lock = channel::lock(&channel::collection_group(candidate));
                let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                if let Ok(mut device) = HidDevice::open(candidate) {
                    let _ = device.write_output(broadcast, 300);
                }
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        for (index, candidate) in candidates.iter().enumerate() {
            let lock = channel::lock(&channel::collection_group(candidate));
            let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let Ok(mut device) = HidDevice::open(candidate) else { continue; };
            if let Some(reply) = device.transact(request, wait, |raw| {
                parse_hecate_max(raw, report_id)
                    .is_some_and(|parsed| matches!(parsed, Parsed::Battery(_)))
            }) {
                if let Some(parsed) = parse_hecate_max(&reply, report_id) {
                    return Some((index, parsed));
                }
            }
        }
    }
    None
}

fn read_hecate(api: &HidApi, target: &Target, entry: &ProtoEntry, interface: &HidInterface)
    -> Result<Snapshot, String>
{
    let ProtoKind::HecateMax { report_id } = entry.proto else { return Err(UNAVAILABLE.into()); };
    let mut candidates: Vec<HidInterface> = enumeration::scan(api)
        .map(|scan| scan.interfaces.into_iter()
            .filter(|candidate| hecate_collection(interface, candidate))
            .collect())
        .unwrap_or_default();
    if candidates.is_empty() { candidates.push(interface.clone()); }

    let started = Instant::now();
    let mut last_error = None;
    for candidate in &candidates {
        let lock = channel::lock(&channel::collection_group(candidate));
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let result = query_entry(candidate, entry);
        hecate_trace(candidate, started, &result);
        match result {
            Ok(Parsed::Offline) => {
                let mut out_target = target.clone();
                out_target.verified_identity = true;
                return Ok(Snapshot {
                    target: out_target, battery: None, battery_at: None,
                    battery_unavailable: false, connected: false,
                    dpi: Dpi::default(), polling_rate: Default::default(),
                    sensor_mode: Default::default(),
                });
            }
            Ok(parsed) => {
                let Parsed::Battery(battery) = parsed else { unreachable!(); };
                let mut out_target = target.clone();
                out_target.verified_identity = true;
                return Ok(Snapshot {
                    target: out_target, battery: Some(battery), battery_at: Some(Instant::now()),
                    battery_unavailable: false, connected: true,
                    dpi: Dpi::default(), polling_rate: Default::default(),
                    sensor_mode: Default::default(),
                });
            }
            Err(error) => last_error = Some(error),
        }
    }

    if report_id == 0xd0 && hecate_take_first_wake(&interface.path) {
        if let Some((index, parsed)) = hecate_wake(&candidates, report_id) {
            let started = Instant::now();
            hecate_trace(&candidates[index], started, &Ok(parsed.clone()));
            let Parsed::Battery(battery) = parsed else { unreachable!(); };
            let mut out_target = target.clone();
            out_target.verified_identity = true;
            return Ok(Snapshot {
                target: out_target, battery: Some(battery), battery_at: Some(Instant::now()),
                battery_unavailable: false, connected: true,
                dpi: Dpi::default(), polling_rate: Default::default(),
                sensor_mode: Default::default(),
            });
        }
    }
    Err(last_error.unwrap_or_else(|| UNAVAILABLE.into()))
}

impl DeviceBackend for ReadonlyTable {
    fn discover(&self, _: &HidApi, interfaces: &[HidInterface]) -> Result<Vec<Target>, String> {
        let mut seen_groups = std::collections::BTreeSet::new();
        let mut out = Vec::new();
        for i in interfaces {
            let Some(entry) = match_entry(i) else { continue; };
            let group = channel::collection_group(i);
            if !seen_groups.insert(group) {
                continue;
            }
            out.push(target(i, entry));
        }
        Ok(out)
    }

    fn read(&self, api: &HidApi, t: &Target, _: bool) -> Result<Snapshot, String> {
        let i = t.hid()?;
        if t.backend != BackendId::ReadonlyTable || t.address != 0 {
            return Err(UNAVAILABLE.into());
        }
        let entry = match_entry(i).ok_or(UNAVAILABLE)?;
        if matches!(entry.proto, ProtoKind::HecateMax { .. }) {
            return read_hecate(api, t, entry, i);
        }
        let lock = channel::lock(&channel::collection_group(i));
        let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        let started = Instant::now();
        let result = query_entry(i, entry);
        trace::record(
            i,
            BackendId::ReadonlyTable,
            "query-battery",
            0,
            0,
            0,
            0,
            started,
            match &result {
                Ok(Parsed::Battery(_)) => trace::Outcome::Ok,
                Ok(Parsed::Offline) => trace::Outcome::NoReply,
                Err(_) => trace::Outcome::InvalidData,
            },
        );
        let parsed = result?;
        let mut out_target = target(i, entry);
        out_target.verified_identity = true;
        match parsed {
            Parsed::Battery(battery) => Ok(Snapshot {
                target: out_target,
                battery: Some(battery),
                battery_at: Some(Instant::now()),
                battery_unavailable: false,
                connected: true,
                dpi: Dpi::default(),
                polling_rate: Default::default(),
                sensor_mode: Default::default(),
            }),
            Parsed::Offline => Ok(Snapshot {
                target: out_target,
                battery: None,
                battery_at: None,
                battery_unavailable: false,
                connected: false,
                dpi: Dpi::default(),
                polling_rate: Default::default(),
                sensor_mode: Default::default(),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn iface(
        vid: u16,
        pid: u16,
        up: u16,
        u: u16,
        mi: u8,
        lens: (u16, u16, u16),
    ) -> HidInterface {
        HidInterface {
            path: format!(
                r"\\?\hid#vid_{vid:04x}&pid_{pid:04x}&mi_{mi:02x}&col01#8&1234&0000#{{hid}}"
            ),
            vendor_id: vid,
            product_id: pid,
            usage_page: up,
            usage: u,
            input_len: lens.0,
            output_len: lens.1,
            feature_len: lens.2,
            product: String::new(),
            serial: String::new(),
        }
    }

    #[test]
    fn corsair_bragi_and_void_elite_parsers_cover_both_shapes_and_offline() {
        assert_eq!(parse_corsair_bragi_raw(&[0x01, 0x02, 0x00, 0x76, 0x03]), Some(886));
        assert_eq!(parse_corsair_bragi_raw(&[0x00, 0x01, 0x09, 0x02, 0x00, 0xE8, 0x03]), Some(1000));
        assert_eq!(parse_corsair_bragi_raw(&[0x02, 0x02, 0x00, 0x00, 0x00]), None);

        assert_eq!(
            parse_corsair_void_elite(&[0x64, 0x00, 74, 0xb1, 0x01]),
            Some(exact_battery(74, Some(false), None))
        );
        assert_eq!(
            parse_corsair_void_elite(&[0x64, 0x00, 74, 0xb1, 0x04]),
            Some(exact_battery(74, Some(true), None))
        );
        assert_eq!(
            parse_corsair_void_elite(&[0x64, 0x00, 0x00, 0xb1, 0x00]),
            Some(Parsed::Offline)
        );
    }

    #[test]
    fn steelseries_keyboard_parser_handles_steps_and_percentages() {
        assert_eq!(
            parse_steelseries_aerox(&[0x00, 0xd2, 0x80 | 15]),
            Some(estimated_battery(70, Some(true)))
        );
        assert_eq!(
            parse_steelseries_aerox(&[0xd2, 85]),
            Some(exact_battery(85, Some(false), None))
        );
    }

    #[test]
    fn keychron_and_nordic_mouse_parsers_validate_headers_and_checksums() {
        let mut kb = vec![0u8; 64];
        kb[0] = 0xb4;
        kb[1] = 0x06;
        kb[20] = 92;
        assert_eq!(parse_keychron_keyboard(&kb), Some(exact_battery(92, None, None)));

        let mut telink = vec![0u8; 21];
        telink[0] = 0x51;
        telink[1] = 0x06;
        telink[2] = 0x01;
        telink[11] = 77;
        telink[12] = 0x01;
        assert_eq!(parse_keychron_telink(&telink), Some(exact_battery(77, Some(true), None)));

        let req = build_nordic_mouse(true, 64);
        assert_eq!(req[0], 0x41);
        assert_eq!(req[2], 0x81);
        assert_eq!(req[3], 0x01);
        let mut nordic_v2 = vec![0u8; 64];
        nordic_v2[0] = 0x41;
        nordic_v2[3] = 0x01;
        nordic_v2[6] = 0x34;
        nordic_v2[7] = 0x34;
        nordic_v2[10] = 1;
        nordic_v2[11] = 88;
        assert_eq!(parse_nordic_mouse(&nordic_v2), Some(exact_battery(88, Some(true), None)));
    }

    #[test]
    fn dualshock4_switch_and_beitong_gamepad_parsers_work_correctly() {
        let mut ds4_usb = vec![0u8; 64];
        ds4_usb[0] = 0x01;
        ds4_usb[30] = 0x10 | 7; // cable + level 7 => 75% charging
        assert_eq!(parse_dualshock4(&ds4_usb, false), Some(estimated_battery(75, Some(true))));
        ds4_usb[31] = 0x04; // 0BA0 dongle disconnected bit
        assert_eq!(parse_dualshock4(&ds4_usb, true), Some(Parsed::Offline));

        let mut ds4_bt = vec![0u8; 78];
        ds4_bt[0] = 0x11;
        ds4_bt[32] = 8; // battery level 8 => 85% discharging
        assert_eq!(parse_dualshock4(&ds4_bt, false), Some(estimated_battery(85, Some(false))));

        assert_eq!(
            parse_switch_pro(&[0x30, 0x00, (3 << 5) | (1 << 4)]),
            Some(estimated_battery(75, Some(true)))
        );
        assert_eq!(
            parse_beitong_kp40(&[0x02, 0x15, 62, 0x00, 0x51]),
            Some(exact_battery(62, Some(true), None))
        );
        assert_eq!(parse_beitong_kp40(&[0x02, 0x15, 62, 0x00, 0x99]), None);
    }

    #[test]
    fn compx_vaxee_and_coolermaster_parsers_validate_payloads() {
        let mut compx = build_compx17_battery();
        compx[6] = 83;
        compx[7] = 1;
        compx[8] = 0x0f;
        compx[9] = 0xa0; // 4000 mV
        let head: [u8; 16] = compx[..16].try_into().unwrap();
        compx[16] = compx_checksum(&head);
        assert_eq!(
            parse_compx17(&compx),
            Some(exact_battery(83, Some(true), Some(4000)))
        );
        compx[16] ^= 0xff;
        assert_eq!(parse_compx17(&compx), None);

        assert_eq!(parse_vaxee(&[0x0e, 0, 0, 0, 0, 14]), Some(estimated_battery(70, None)));
        assert_eq!(parse_vaxee(&[0x0e, 0, 0, 0, 0, 21]), None);

        let mut cm = vec![0u8; 13];
        cm[0] = 0x00;
        cm[1] = 0x47;
        cm[2] = 0x81;
        cm[11] = 55;
        cm[12] = 0;
        assert_eq!(parse_cooler_master_mm(&cm), Some(exact_battery(55, Some(false), None)));
    }

    #[test]
    fn table_matching_selects_exact_entries_and_excludes_existing_backends() {
        let k65 = iface(0x1b1c, 0x2b07, 0xff42, 0x0001, 1, (65, 65, 0));
        assert_eq!(match_entry(&k65).map(|e| e.name), Some("Corsair K65 PLUS Wireless"));

        let apex = iface(0x1038, 0x1644, 0xffc0, 0x0001, 3, (65, 65, 0));
        assert_eq!(match_entry(&apex).map(|e| e.name), Some("SteelSeries Apex Pro TKL Wireless"));

        // 现有 SteelSeries Nova 耳机（0x2232）绝不能被 readonly_table 误匹配。
        let nova5 = iface(0x1038, 0x2232, 0xffc0, 0x0001, 3, (65, 65, 0));
        assert!(match_entry(&nova5).is_none());

        // 已升级为完整读写后端的赛睿/海盗船无线鼠标不再由 readonly_table 重复认领。
        let aerox3 = iface(0x1038, 0x1838, 0xffc0, 0x0001, 3, (65, 65, 0));
        assert!(match_entry(&aerox3).is_none());
        let dark_core = iface(0x1b1c, 0x1b7f, 0xff42, 0x0001, 1, (65, 65, 0));
        assert!(match_entry(&dark_core).is_none());

        let kp40 = iface(0x20bc, 0x515c, 0x00ff, 0x0003, 1, (64, 64, 0));
        assert_eq!(match_entry(&kp40).map(|e| e.name), Some("Beitong KP40D"));

        // 现有 Razer Kraken V4 (056C)、HyperX Alpha 2 (08BE)、Logitech G PRO X 2 (0AF7) 绝不冲突。
        assert!(match_entry(&iface(0x1532, 0x056c, 0xff14, 0x0001, 3, (64, 64, 0))).is_none());
        assert!(match_entry(&iface(0x03f0, 0x08be, 0xff13, 0xff00, 3, (64, 64, 0))).is_none());
        assert!(match_entry(&iface(0x046d, 0x0af7, 0xffa0, 0x0001, 3, (64, 64, 0))).is_none());
        // WE's query and reply use different collections; no same-Feature fallback.
        assert!(match_entry(&iface(0x3367, 0x1961, 0xff02, 2, 1, (0, 0, 17))).is_none());

        // 新增品牌与通配门禁精确命中。
        assert_eq!(
            match_entry(&iface(0x1532, 0x0555, 0xff00, 0x0001, 3, (64, 64, 0))).map(|e| e.name),
            Some("Razer BlackShark V2 Pro (2023)")
        );
        assert_eq!(
            match_entry(&iface(0x373e, 0x001c, 0xffa0, 0x0001, 2, (0, 0, 65))).map(|e| e.name),
            Some("LAMZU Maya X")
        );
        // 非 vendor usage page 绝不能命中 0xFFFF 通配表项。
        assert!(match_entry(&iface(0x373e, 0x001c, 0x0001, 0x0002, 2, (0, 0, 65))).is_none());
        assert_eq!(
            match_entry(&iface(0x054c, 0x0d5e, 0xff01, 0x0020, 3, (64, 64, 0))).map(|e| e.name),
            Some("Sony PULSE 3D")
        );
    }

    #[test]
    fn razer_steelseries_and_hyperx_headset_parsers_work_accurately() {
        let mut bs2020 = [0u8; 16];
        bs2020[..9].copy_from_slice(&[0xff, 0x0f, 0x05, 0xfe, 0x12, 0x04, 0x1f, 0x08, 0x05]);
        bs2020[11] = 0x09;
        bs2020[12..14].copy_from_slice(&4050u16.to_be_bytes());
        bs2020[14] = 84;
        let parsed = parse_razer_bsv2_2020(&bs2020).unwrap();
        match parsed {
            Parsed::Battery(b) => {
                assert_eq!(b.estimated_percent, Some(84));
                assert_eq!(b.charging, Some(true));
                assert_eq!(b.voltage_mv, Some(4050));
            }
            Parsed::Offline => panic!("expected battery"),
        }

        let mut pa = [0u8; 20];
        pa[0] = 0x02;
        pa[12] = 0x21;
        pa[13] = 0x01;
        pa[15] = 73;
        assert_eq!(parse_razer_pa(&pa, 0x21), Some(73));
        assert_eq!(build_razer_pa(0x21, 0x03, 64)[5..7], [b'P', b'A']);

        assert_eq!(parse_ss_arctis1(&[0x06, 0x12, 0x01, 0x00]), Some(Parsed::Offline));
        assert_eq!(parse_ss_arctis1(&[0x06, 0x12, 0x03, 64]), Some(exact_battery(64, Some(false), None)));
        assert_eq!(parse_ss_arctis7(&[0x06, 0x18, 91, 0x00]), Some(exact_battery(91, Some(false), None)));
        assert_eq!(parse_ss_arctis9(&[0x00, 0xaa, 0x01, 0x00, 0x7f, 0x01]), Some(exact_battery(50, Some(true), None)));
        assert_eq!(parse_ss_pro_wireless(&[0x00, 3]), Some(estimated_battery(75, Some(false))));

        let mut np = [0u8; 16];
        np[0] = 0x06;
        np[6] = 6;
        np[15] = 0x02;
        assert_eq!(parse_ss_nova_pro(&np), Some(estimated_battery(75, Some(true))));
        np[15] = 0x01;
        assert_eq!(parse_ss_nova_pro(&np), None);

        let mut ne = [0u8; 16];
        ne[0] = 0x01;
        ne[1] = 0xb0;
        ne[6] = 88;
        ne[15] = 0x02;
        assert_eq!(parse_ss_nova_elite(&ne), Some(exact_battery(88, Some(true), None)));

        assert_eq!(
            parse_ss_gamebuds(&[0x00, 0xb0, 0x00, 0x00, 0x03, 0x03, 82, 65]),
            Some(exact_battery(65, Some(false), None))
        );
        assert_eq!(parse_ss_gamebuds(&[0x00, 0xb0, 0x00, 0x00, 0x00, 0x00, 82, 65]), Some(Parsed::Offline));

        assert_eq!(
            parse_hyperx_haste2(&[0x51, 0x02, 79, 1, 0, 0, 0x88, 0x0f]),
            Some(exact_battery(79, Some(true), Some(3976)))
        );
        assert_eq!(parse_hyperx_cloud3s(&[0x0c, 0, 0, 0, 0, 0x06, 54]), Some((Some(54), Some(false))));
        assert_eq!(parse_hyperx_cloud3s(&[0x0c, 0, 0, 0, 0, 0x48, 1]), Some((None, Some(true))));

        let mut fl = [0u8; 20];
        fl[0] = 0x21;
        fl[3..5].copy_from_slice(&3800u16.to_be_bytes());
        match parse_hyperx_flight(&fl).unwrap() {
            Parsed::Battery(b) => {
                assert_eq!(b.estimated_percent, Some(50));
                assert_eq!(b.charging, Some(false));
                assert_eq!(b.voltage_mv, Some(3800));
            }
            Parsed::Offline => panic!("expected battery"),
        }
    }

    #[test]
    fn sinowealth_international_brands_and_controllers_parse_cleanly() {
        assert_eq!(parse_sinowealth65(&[0x03, 0x00, 68, 0x01]), Some(exact_battery(68, Some(true), None)));
        assert_eq!(
            parse_sinowealth65(&[0xa1, 0x00, 0x00, 0x02, 0x00, 0x83, 0x00, 92]),
            Some(exact_battery(92, Some(false), None))
        );
        assert_eq!(build_sinowealth65(65)[3..7], [0x02, 0x02, 0x00, 0x83]);

        assert_eq!(parse_sony_pulse3d(&[0xb0, 0, 0, 77, 0x08]), Some(exact_battery(77, Some(false), None)));
        assert_eq!(parse_sony_pulse3d(&[0xb0, 0, 0, 0x80, 0x08]), Some(estimated_battery(100, Some(true))));
        assert_eq!(parse_sony_pulse3d(&[0xb0, 0, 0, 77, 0x00]), Some(Parsed::Offline));

        assert_eq!(
            parse_logi_astro(&[0x02, 0x0c, 0, 0, 0x06, 0, 81, 0, 1]),
            Some(exact_battery(81, Some(true), None))
        );
        assert_eq!(
            parse_audeze_maxwell(&[0x05, 0x5d, 0, 0, 0xd6, 0x0c, 66]),
            Some(exact_battery(66, Some(false), None))
        );
        assert_eq!(parse_jbl_q910(&[0x08, 49]), Some(exact_battery(49, Some(false), None)));
        assert_eq!(
            parse_alienware_kb(&[0x00, 0x0e, 0xa1, 93, 0x04]),
            Some(exact_battery(93, Some(true), None))
        );

        let mut nzxt = [0u8; 23];
        nzxt[0..3].copy_from_slice(&[0x4e, 0x02, 0x97]);
        nzxt[8..10].copy_from_slice(&4020u16.to_le_bytes());
        nzxt[17..19].copy_from_slice(&74u16.to_le_bytes());
        nzxt[22] = 0x01;
        assert_eq!(parse_nzxt_lift_elite(&nzxt), Some(exact_battery(74, Some(true), Some(4020))));

        let mut msi = [0u8; 16];
        msi[1] = 0x0f;
        msi[2] = 0x20;
        msi[15] = 0x80 | 62;
        assert_eq!(parse_msi_versa(&msi, false), Some(exact_battery(62, Some(true), None)));
        assert_eq!(
            parse_msi_versa(&[0x00, 0, 0, 0, 0, 0, 0, 0x05, 0, 44, 1], true),
            Some(exact_battery(44, Some(true), None))
        );

        assert_eq!(parse_finalmouse(&[0x05, 0, 36, 1, 0], 36), Some(Parsed::Offline));
        assert_eq!(
            parse_finalmouse(&[0x05, 0, 38, 3, 87, 0xd0, 0x0f], 38),
            Some(exact_battery(87, Some(false), Some(4048)))
        );

        let mut shield = [0u8; 15];
        shield[0..3].copy_from_slice(&[0x03, 0x07, 0x00]);
        shield[14] = 58;
        assert_eq!(parse_nvidia_shield_pct(&shield), Some(58));
        shield[1] = 0x3a;
        shield[3..6].copy_from_slice(&[1, 1, 2]);
        assert_eq!(parse_nvidia_shield_charge(&shield), Some(true));

        assert_eq!(parse_amazon_luna(&[0x04, 128]), Some(exact_battery(50, Some(false), None)));
        assert_eq!(parse_steam_2025(&[0x43, 2, 71]), Some(exact_battery(71, Some(true), None)));
        assert_eq!(parse_sinput(&[0x01, 2, 42]), Some(exact_battery(42, Some(true), None)));
        assert_eq!(parse_sinput(&[0x01, 3, 0]), Some(exact_battery(100, Some(false), None)));
    }

    #[test]
    fn batch4_domestic_and_audio_parsers_and_conflict_gates_work() {
        let mut dv2 = [0u8; 22];
        dv2[0] = 0xb6;
        dv2[1] = 0x05;
        dv2[20] = 0x80 | 63;
        assert_eq!(parse_darmoshark_v2(&dv2), Some(exact_battery(63, Some(true), None)));

        assert_eq!(
            parse_rongyuan_f7(&[0x00, 0x00, 77, 0x00, 0x01, 0x01, 0x00, 0x01]),
            Some(exact_battery(77, Some(true), None))
        );
        assert_eq!(
            parse_rongyuan_f7(&[0x01, 0x00, 88, 0x00, 0x00, 0x01, 0x02]),
            Some(exact_battery(88, Some(false), None))
        );

        assert_eq!(
            parse_machenike_iton(&[0xa1, 0x50, 0x01, 0x03, 0x05, 0x02, 0x04, 0x25, 83]),
            Some(exact_battery(83, Some(false), None))
        );
        assert_eq!(parse_machenike_iton(&[0xa1, 0x50, 0x00]), Some(Parsed::Offline));
        assert_eq!(parse_machenike_iton(&[0xa1, 0x02, 0x25, 0xbc]), Some(estimated_battery(100, Some(true))));

        assert_eq!(
            parse_incott09(&[0x09, 0x89, 71, 0, 0, 0, 0, 0, 0x5a]),
            Some(exact_battery(71, Some(false), None))
        );
        assert_eq!(parse_lenovo_m6x(&[0xc0, 1, 64, 1, 0, 0]), Some(exact_battery(64, Some(true), None)));
        assert_eq!(parse_lenovo_m6x(&[0xc0, 0, 0, 0, 0, 0]), Some(Parsed::Offline));
        assert_eq!(parse_lenovo_voip(&[0x27, 0x01, 0, 0, 0, 0, 0, 52]), Some(exact_battery(52, Some(false), None)));

        let mut pelta = [0u8; 64];
        pelta[..7].copy_from_slice(&[0xcc, 0x12, 0x07, 0, 0, 0, 91]);
        assert_eq!(parse_rog_pelta_batt(&pelta), Some(exact_battery(91, None, None)));
        pelta[2] = 0x08;
        pelta[5] = 1;
        assert_eq!(parse_rog_pelta_charge(&pelta), Some(true));

        assert_eq!(
            parse_jabra_gnp(&[0x05, 0x00, 0x04, 0x20, 0xc8, 0x12, 0x02, 0x01, 86], 0x04, 0x20),
            Some(exact_battery(86, Some(true), None))
        );

        let epos_req = build_epos_h3pro(false, 107);
        assert_eq!(epos_req[11], crc8_epos(&epos_req[13..17]));
        let mut epos_rep = [0u8; 19];
        epos_rep[..18].copy_from_slice(&[
            0x01, 0xeb, 0xfe, 0, 0, 0x04, 0x00, 0x04, 0x00, 0x06, 0x00, 0, 0, 0x12, 0x00, 0x03, 0x00, 69,
        ]);
        assert_eq!(parse_epos_h3pro(&epos_rep, false), Some(exact_battery(69, Some(false), None)));

        let mut jl = vec![0u8; 16];
        jl[1] = 0xfe;
        jl[2] = 1;
        jl[8] = 3; // plen = 3 (T=0x01, L=0x01, V=74)
        jl[10] = 0x01;
        jl[11] = 0x01;
        jl[12] = 74;
        let crc = crc16_ccitt_false(&jl[1..13]);
        jl[13] = (crc >> 8) as u8;
        jl[14] = (crc & 0xff) as u8;
        assert_eq!(parse_jieli_tlv(&jl, 1), Some(exact_battery(74, Some(false), None)));
        jl[14] ^= 0xff;
        assert_eq!(parse_jieli_tlv(&jl, 1), None);

        // 零冲突防回归：gearhub 3151:4026、thunderobot 369B:0234、rog FF01/FF02 均不能被误认领。
        assert!(match_entry(&iface(0x3151, 0x4026, 0xffff, 0x0002, 2, (0, 0, 65))).is_none());
        assert!(match_entry(&iface(0x369b, 0x0234, 0xffa0, 0x0002, 1, (64, 64, 0))).is_none());
        assert_eq!(
            match_entry(&iface(0x0b05, 0x1b84, 0xff00, 0x0001, 3, (64, 64, 0))).map(|e| e.name),
            Some("ASUS ROG Pelta")
        );
        assert_eq!(
            match_entry(&iface(0x38ee, 0x9999, 0xffff, 0x0002, 2, (0, 0, 65))).map(|e| e.name),
            Some("Akko / MonsGeek Wireless")
        );
    }

    #[test]
    fn batch5_longtail_parsers_and_priority_gates_work() {
        let mut h3 = [0u8; 16];
        h3[0] = 0xff;
        h3[1] = 0x12;
        h3[3] = 0xfe;
        h3[9] = 0x05;
        h3[11..13].copy_from_slice(&3800u16.to_le_bytes());
        match parse_rog_avnera_hs(&h3, 0x1963).unwrap() {
            Parsed::Battery(b) => {
                assert_eq!(b.estimated_percent, Some(75));
                assert_eq!(b.charging, Some(true));
                assert_eq!(b.voltage_mv, Some(3800));
            }
            Parsed::Offline => panic!("expected battery"),
        }

        assert_eq!(parse_chaos_m2(&[0x02, 0x03, 76]), Some(exact_battery(76, Some(false), None)));

        let mut x7 = [0u8; 10];
        x7[..9].copy_from_slice(&[0x55, 0x12, 0x05, 0x00, 0x01, 61, 0x00, 0x01, 0x01]);
        assert_eq!(parse_crociris_x7(&x7), Some(exact_battery(61, Some(true), None)));
        x7[8] = 0;
        assert_eq!(parse_crociris_x7(&x7), Some(Parsed::Offline));

        let mut m618 = [0u8; 10];
        m618[0] = 0x04;
        m618[3] = 0x1a;
        m618[8] = 84;
        m618[9] = 1;
        assert_eq!(parse_delux_m618(&m618, 0x221d), Some(exact_battery(84, Some(true), None)));

        let mut m800 = [0u8; 20];
        m800[0] = 0x0c;
        m800[2] = 0x20;
        m800[18] = 55;
        m800[19] = 1;
        assert_eq!(parse_delux_m800(&m800), Some(exact_battery(55, Some(true), None)));

        let mut m6x_pro = [0u8; 22];
        m6x_pro[0] = 0x0c;
        m6x_pro[18] = 73;
        m6x_pro[19] = 0;
        m6x_pro[21] = 1;
        assert_eq!(parse_lenovo_m6x_pro(&m6x_pro, false), Some(exact_battery(73, Some(false), None)));

        assert_eq!(
            parse_xiaomi_m002(&[0x05, 0x00, 0x16, 0x00, 0x01, 47]),
            Some(exact_battery(47, Some(true), None))
        );

        let mut mw = [0u8; 65];
        mw[9] = 89;
        mw[10] = 1;
        assert_eq!(parse_cherry_mw5500(&mw), Some(exact_battery(89, None, None)));

        assert_eq!(
            parse_hp_engineer1(&[0xb5, 0x05, 0x20, 4, 67, 0, 1, 0], false),
            Some(exact_battery(67, Some(true), None))
        );
        assert_eq!(parse_hp_engineer1(&[0xb5, 0x05, 0x20, 4, 0, 0, 0, 0], true), Some(Parsed::Offline));

        let rawm_stream = b"\x00\x84{\"battery\":92,\"charging\":true}\x00";
        assert_eq!(parse_rawm_json(rawm_stream), Some(exact_battery(92, Some(true), None)));

        // CHAOS 精确 PID 必须优先于 1915 Darmoshark 通配；248A:5B2F 由 inphic_in9 保留不冲突。
        assert_eq!(
            match_entry(&iface(0x1915, 0x540c, 0xff0a, 0x0001, 1, (64, 64, 0))).map(|e| e.name),
            Some("CHAOS M2 PRO")
        );
        assert!(match_entry(&iface(0x248a, 0x5b2f, 0xff00, 0x0001, 1, (0, 0, 33))).is_none());
        // VID=0x3554 的 FF02:0002 17B CompX 鼠标（如 EWEADN 8K 3554:F517）由 CompX 后端独占，不得重复认领。
        for pid in [0xf5f4, 0xf5f7, 0xf517, 0xf5f6, 0xf515] {
            assert!(match_entry(&iface(0x3554, pid, 0xff02, 0x0002, 1, (17, 17, 0))).is_none());
        }

        // Keychron Telink 11 字节短帧与 12 字节 0x51 前缀短帧不得越界 panic。
        let mut telink_11 = [0u8; 11];
        telink_11[0] = 0x06;
        telink_11[1] = 0x01;
        telink_11[10] = 84;
        assert_eq!(parse_keychron_telink(&telink_11), Some(exact_battery(84, None, None)));

        let mut telink_prefixed_12 = [0u8; 12];
        telink_prefixed_12[0] = 0x51;
        telink_prefixed_12[1] = 0x06;
        telink_prefixed_12[2] = 0x01;
        telink_prefixed_12[11] = 63;
        assert_eq!(parse_keychron_telink(&telink_prefixed_12), Some(exact_battery(63, None, None)));

        let mut telink_12 = [0u8; 12];
        telink_12[0] = 0x06;
        telink_12[1] = 0x01;
        telink_12[10] = 88;
        telink_12[11] = 0x01;
        assert_eq!(parse_keychron_telink(&telink_12), Some(exact_battery(88, Some(true), None)));
    }

    #[test]
    fn incremental_readonly_families_parse_strictly_and_keep_existing_backends_isolated() {
        // 1. Logitech G325 LIGHTSPEED
        let mut g325 = [0u8; 64];
        g325[0] = 0x50; g325[1] = 0x23; g325[2] = 0x0b; g325[5] = 0x10; g325[9] = 0x07;
        g325[12] = 78; g325[13] = 0x02;
        assert_eq!(parse_logi_g325(&g325), Some(exact_battery(78, Some(true), None)));
        g325[13] = 0x01;
        assert_eq!(parse_logi_g325(&g325), Some(exact_battery(78, Some(false), None)));
        g325[12] = 0;
        assert!(parse_logi_g325(&g325).is_none());

        // 2. 华为星跃鼠标 GT 竞技版（CD28S）
        let mut cd28s = [0u8; 64];
        cd28s[0] = 0x05; cd28s[3] = 0x1a; cd28s[7] = 0x00; cd28s[8] = 84; cd28s[9] = 0x00;
        assert_eq!(parse_huawei_cd28s(&cd28s), Some(exact_battery(84, Some(false), None)));
        cd28s[9] = 0x01;
        assert_eq!(parse_huawei_cd28s(&cd28s), Some(exact_battery(84, Some(true), None)));
        cd28s[8] = 0;
        assert_eq!(parse_huawei_cd28s(&cd28s), Some(Parsed::Offline));
        cd28s[7] = 0xfe; cd28s[8] = 50;
        assert!(parse_huawei_cd28s(&cd28s).is_none());

        // 3. Alienware AW610M
        let mut aw = [0u8; 65];
        aw[1] = 0xc0; aw[2] = 0x0a; aw[3] = 0x04; aw[7] = 0x01; aw[11] = 65;
        assert_eq!(parse_alienware_aw610m(&aw), Some(exact_battery(65, Some(true), None)));
        aw[7] = 0x02;
        assert!(parse_alienware_aw610m(&aw).is_none());

        // 4. AJAZZ AJ200 / AUSDOM 363C
        let mut aj = [0u8; 64];
        aj[0] = 0x0a; aj[1] = 0x13; aj[3] = 0x00; aj[17] = 0x01; aj[18] = 91; aj[20] = 0x01;
        assert_eq!(parse_ajazz_hechi_363c(&aj), Some(exact_battery(91, None, None)));
        aj[20] = 0x00;
        assert_eq!(parse_ajazz_hechi_363c(&aj), Some(exact_battery(91, Some(true), None)));
        aj[18] = 0x00;
        assert_eq!(parse_ajazz_hechi_363c(&aj), Some(Parsed::Offline));

        // 5. SKN Ultra-Link 8K / VGN 蜻蜓 3 Turbo
        let mut skn_b4 = [0u8; 64];
        skn_b4[0] = 0xb4; skn_b4[1] = 0x06; skn_b4[20] = 0x80 | 64;
        assert_eq!(parse_skn_ultralink_8k(&skn_b4), Some(exact_battery(64, Some(true), None)));
        let mut skn_b6 = [0u8; 64];
        skn_b6[0] = 0xb6; skn_b6[1] = 0xe2; skn_b6[3] = 0x01; skn_b6[4] = 0x00; skn_b6[5] = 43;
        assert_eq!(parse_skn_ultralink_8k(&skn_b6), Some(exact_battery(43, Some(false), None)));
        skn_b6[3] = 0x00;
        assert_eq!(parse_skn_ultralink_8k(&skn_b6), Some(Parsed::Offline));

        // 6. 狼蛛 AULA X5 / 昆仑 L5（确保 38A6:28FD 仍归 aula_l9 独占）
        let mut x5_link = [0u8; 64];
        x5_link[0] = 0x0a; x5_link[1] = 0xd0; x5_link[4] = 0x01;
        assert_eq!(parse_aula_x5_link(&x5_link), Some(true));
        let mut x5_bat = [0u8; 64];
        x5_bat[0] = 0x0a; x5_bat[1] = 0x81; x5_bat[17] = 0x00; x5_bat[18] = 55;
        assert_eq!(parse_aula_x5_battery(&x5_bat), Some(exact_battery(55, Some(false), None)));
        assert!(match_entry(&iface(0x38a6, 0x28fd, 0xffa8, 0x0002, 1, (64, 64, 0))).is_none());
        assert_eq!(
            match_entry(&iface(0x38a6, 0x28f9, 0xffa8, 0x0002, 1, (64, 64, 0))).map(|e| e.name),
            Some("AULA X5")
        );

        // 7. 狼蛛 38A6 无线耳机家族
        let mut hs = [0u8; 64];
        hs[0] = 0x55; hs[1] = 0x65; hs[2] = 72; hs[3] = 0x02;
        assert_eq!(parse_aula_headset_55(&hs), Some(exact_battery(72, Some(false), None)));
        hs[3] = 0x03;
        assert_eq!(parse_aula_headset_55(&hs), Some(exact_battery(72, Some(true), None)));
        hs[2] = 100; hs[3] = 0x04;
        assert_eq!(parse_aula_headset_55(&hs), Some(exact_battery(100, Some(true), None)));
        hs[3] = 0x1a;
        assert_eq!(parse_aula_headset_55(&hs), Some(Parsed::Offline));

        // 8. Royal Kludge MG6 Pro
        let mut mg6 = [0u8; 65];
        mg6[1] = 0x01; mg6[2] = 0x01; mg6[3] = 0x02; mg6[4] = 0x10; mg6[7] = 88; mg6[8] = 0x00; mg6[11] = 0x01;
        assert_eq!(parse_rk_mg6(&mg6), Some(exact_battery(88, Some(true), None)));
        mg6[4] = 0x00;
        assert_eq!(parse_rk_mg6(&mg6), Some(Parsed::Offline));

        // 9. LEOBOG GM5 SE（被动监听）
        assert_eq!(parse_leobog_gm5_se(&[0x09, 67, 0, 0, 0, 0, 0, 0, 0]), Some(exact_battery(67, None, None)));
        assert_eq!(parse_leobog_gm5_se(&[0x09, 0, 0, 0, 0, 0, 0, 0, 0]), Some(Parsed::Offline));
        assert!(parse_leobog_gm5_se(&[0x09, 67, 0]).is_none());

        // 10. CHERRY XTRFY M50 Wireless
        let mut m50 = [0u8; 64];
        m50[0] = 0xa1; m50[1] = 0x02; m50[20] = 0x02; m50[21] = 0x25; m50[22] = 52;
        assert_eq!(parse_cherry_m50(&m50), Some(exact_battery(52, None, None)));
        assert_eq!(
            match_entry(&iface(0x046a, 0x01d3, 0xffa0, 0x0002, 1, (64, 64, 0))).map(|e| e.name),
            Some("CHERRY XTRFY M50 Wireless")
        );
        // 362D:D028 FFC1 归 SKN，不与 362D FF0A Darmoshark 冲突。
        assert_eq!(
            match_entry(&iface(0x362d, 0xd028, 0xffc1, 0x0001, 1, (64, 64, 0))).map(|e| e.name),
            Some("SKN Ultra-Link 8K")
        );
        assert_eq!(
            match_entry(&iface(0x362d, 0xd028, 0xff0a, 0x0001, 1, (64, 64, 0))).map(|e| e.name),
            Some("Darmoshark Wireless Mouse")
        );
    }

    #[test]
    fn batch2_upstream_families_parse_strictly_and_do_not_collide_with_dedicated_backends() {
        // 1. ASUS ROG 无线键盘（Falchion offset=10；Azoth/Scope offset=5；0x1A85 仍由 rog_keyboard 独占）
        let mut rog_f = [0u8; 65];
        rog_f[1] = 0x12; rog_f[2] = 0x01; rog_f[9] = 0x01; rog_f[11] = 74;
        assert_eq!(parse_asus_rog_kb(&rog_f, 10), Some(exact_battery(74, Some(true), None)));
        let mut rog_a = [0u8; 65];
        rog_a[1] = 0x12; rog_a[2] = 0x01; rog_a[6] = 88; rog_a[9] = 0x00;
        assert_eq!(parse_asus_rog_kb(&rog_a, 5), Some(exact_battery(88, Some(false), None)));
        rog_a[6] = 0xff;
        assert_eq!(parse_asus_rog_kb(&rog_a, 5), Some(Parsed::Offline));
        assert!(match_entry(&iface(0x0b05, 0x1a85, 0xff00, 0x0001, 1, (65, 65, 0))).is_none());

        // 2. 雷蛇 FF14 耳机（PC / Xbox）与 BlackShark V3 X Feature
        let mut rz = [0u8; 64];
        rz[0] = 0x02; rz[1] = 0x02; rz[2] = 0x60; rz[9] = 0x80; rz[10] = 0x21; rz[11] = 0x01; rz[12] = 0x01; rz[13] = 74;
        rz[62] = xor_slice(&rz[..62]);
        assert_eq!(parse_razer_ff14_headset(&rz, 0x80, false), Some(exact_battery(74, None, None)));
        let mut rz_xb = [0u8; 64];
        rz_xb[0] = 0x02; rz_xb[1] = 0x02; rz_xb[2] = 0x60; rz_xb[6] = 0x04; rz_xb[9] = 0x80; rz_xb[10] = 0x21; rz_xb[13] = 63;
        rz_xb[62] = xor_slice(&rz_xb[..62]);
        assert_eq!(parse_razer_ff14_headset(&rz_xb, 0x80, true), Some(exact_battery(63, None, None)));
        let mut v3x = [0u8; 64];
        v3x[0] = 0x07; v3x[1] = 0x02; v3x[2] = 0x03; v3x[7] = 0x07; v3x[8] = 0x80; v3x[10] = 81;
        v3x[62] = xor_slice(&v3x[3..62]);
        assert_eq!(parse_razer_bs_v3x(&v3x), Some(exact_battery(81, None, None)));
        assert!(match_entry(&iface(0x1532, 0x056c, 0xff14, 0x0001, 3, (64, 64, 0))).is_none());

        // 3. CHERRY FF1C（01E0 仍归 cherry 后端独占）
        let mut gate = [0u8; 64];
        gate[0] = 0x04; gate[3] = 0xaa; gate[8] = 0xff;
        assert_eq!(parse_ff1c_gate_online(&gate), Some(true));
        let mut ch = [0u8; 64];
        ch[0] = 0x04; ch[1] = 0x20; ch[3] = 0x1a; ch[8] = 92; ch[9] = 0x01;
        assert_eq!(parse_cherry_ff1c(&ch, 0x1a, true), Some(exact_battery(92, Some(true), None)));
        assert!(match_entry(&iface(0x046a, 0x01e0, 0xff1c, 0x0092, 1, (64, 64, 0))).is_none());

        // 4. 西伯利亚 36F9（F002 仍归 xiberia 后端独占）
        let mut xb = [0u8; 64];
        xb[0] = 0x55; xb[1] = 0x65; xb[2] = 0x00; xb[3] = 79;
        assert_eq!(parse_xiberia_55(&xb), Some(exact_battery(79, None, None)));
        assert!(match_entry(&iface(0x36f9, 0xf002, 0xff90, 0x0001, 1, (64, 64, 0))).is_none());

        // 5. VGN LDMS（33B + 64B）
        let mut ld33 = [0u8; 33];
        ld33[..4].copy_from_slice(&[0xa0, 0x02, 0x25, 85]);
        assert_eq!(parse_vgn_ldms(&ld33), Some(exact_battery(85, None, None)));
        let mut ld64 = [0u8; 64];
        ld64[..4].copy_from_slice(&[0xa1, 0x02, 0x25, 100]);
        assert_eq!(parse_vgn_ldms(&ld64), Some(exact_battery(100, None, None)));

        // 6. SAVAGE SG / IPI 雾 / 攻击鲨 X98 / EWEADN Beiyin
        let mut sg = [0u8; 65];
        sg[1] = 0x8b; sg[2] = 66;
        assert_eq!(parse_savage_sg(&sg), Some(exact_battery(66, None, None)));
        let mut uni = [0u8; 64];
        uni[..10].copy_from_slice(&[0x08, 0x02, 0x00, 0x00, 0x04, 0x01, 0x01, 0x1f, 0x00, 0xd0]);
        assert_eq!(parse_bytech_uni_status(&uni), Some(exact_battery(31, Some(false), None)));
        let mut lt = [0u8; 65];
        lt[1..7].copy_from_slice(&[0xaa, 0x55, 0xcc, 0x33, 0x0e, 77]);
        assert_eq!(parse_langtu_aa55(&lt), Some(exact_battery(77, None, None)));
        assert!(match_entry(&iface(0x1a2c, 0x8fff, 0xff02, 0x0002, 1, (65, 65, 0))).is_none());
        let mut ew = [0u8; 64];
        ew[..7].copy_from_slice(&[0x03, 0x50, 0x00, 0x0b, 0x02, 0x01, 0x80 | 73]);
        assert_eq!(parse_eweadn_beiyin(&ew), Some(exact_battery(73, Some(true), None)));
        assert!(match_entry(&iface(0x372e, 0x1026, 0xff00, 0x0001, 1, (0, 0, 64))).is_none());

        // 7. 机械师 L7 Air / Keychron Nape Pro / Raigor B5 / HS6219 / 杜伽 K330W / Bytech 916
        let mut l7 = [0u8; 64];
        l7[0] = 0x04; l7[3] = 0x1a; l7[8] = 61; l7[9] = 0x01;
        assert_eq!(parse_machenike_l7_air(&l7), Some(exact_battery(61, Some(true), None)));
        let mut nape = [0u8; 33];
        nape[1..5].copy_from_slice(&[0xa7, 0x31, 58, 0x01]);
        assert_eq!(parse_keychron_nape_pro(&nape), Some(exact_battery(58, Some(true), None)));
        assert_eq!(parse_raigor_b5(&[0xb5, 0x67, 0, 0, 0, 0, 0, 49]), Some(exact_battery(49, None, None)));
        assert_eq!(parse_raigor_b5(&[0xb5, 0x05, 0x94, 0x04, 0, 0, 52, 0]), Some(exact_battery(52, None, None)));
        let mut hs = [0u8; 32];
        hs[0] = 0x0e; hs[1] = 0x20; hs[8] = 0x80 | 44; hs[9] = 0x80;
        assert_eq!(parse_hs6219(&hs), Some(exact_battery(44, Some(true), None)));
        let mut k330 = [0u8; 65];
        k330[1..10].copy_from_slice(&[0x83, 0x07, 0xe3, 0x10, 0xc1, 0x01, 0x00, 0x01, 90]);
        assert_eq!(parse_durgod_k330w(&k330), Some(exact_battery(90, None, None)));
        let mut b916 = [0u8; 520];
        b916[..10].copy_from_slice(&[0x09, 0x87, 0x00, 0x00, 0x01, 0x00, 0x02, 0x00, 100, 0x11]);
        assert_eq!(parse_bytech_916(&b916, true), Some(exact_battery(100, Some(true), None)));
        assert_eq!(parse_bytech_916(&b916, false), Some(exact_battery(100, None, None)));
        assert_eq!(
            match_entry(&iface(0x12ba, 0x0035, 0xff01, 0x0020, 1, (8, 0, 0))).map(|e| e.name),
            Some("Sony Wireless Stereo Headset (Gold)")
        );
    }

    #[test]
    fn batch3_upstream_providers_parse_strictly_and_do_not_collide() {
        // 1. 复用模板与 Jabra addr=0x08 / Nova Pro Omni 离线态
        assert_eq!(
            parse_jabra_gnp(&[0x05, 0x00, 0x08, 0x20, 0xc8, 0x12, 0x02, 0x00, 91], 0x08, 0x20),
            Some(exact_battery(91, Some(false), None))
        );
        let mut omni_off = [0u8; 64];
        omni_off[0] = 0x01; omni_off[1] = 0xb0; omni_off[6] = 50; omni_off[15] = 0x01;
        assert_eq!(parse_ss_nova_elite(&omni_off), Some(Parsed::Offline));
        assert_eq!(
            match_entry(&iface(0x3329, 0x4b29, 0xff13, 0x0001, 5, (64, 64, 0))).map(|e| e.name),
            Some("Audeze Maxwell 2")
        );
        assert_eq!(
            match_entry(&iface(0x0b05, 0x1afa, 0xff00, 0x0001, 3, (64, 64, 0))).map(|e| e.name),
            Some("ASUS ROG Delta II")
        );
        assert_eq!(
            match_entry(&iface(0x373b, 0x1196, 0xffa0, 0x0002, 1, (64, 64, 0))).map(|e| e.name),
            Some("ATK A9 PRO MAX 8K")
        );
        assert_eq!(
            match_entry(&iface(0x391d, 0x1a20, 0xffc1, 0x0001, 1, (64, 64, 0))).map(|e| e.name),
            Some("VGN 蜻蜓 3 Turbo")
        );
        // 避开已有独立后端（ATK A87 PRO 373B:111F / Lunafury 373E:0032 & 0054）
        assert!(match_entry(&iface(0x373b, 0x111f, 0xff60, 0x0061, 1, (33, 33, 0))).is_none());
        assert!(match_entry(&iface(0x373e, 0x0032, 0xffa0, 0x0001, 1, (0, 0, 65))).is_none());
        assert!(match_entry(&iface(0x373e, 0x0054, 0xffa0, 0x0001, 1, (0, 0, 65))).is_none());

        // 2. Sony INZONE Mouse-A / Logitech Centurion 0x50 / F2 / HyperX Stinger Core
        let mut sz = [0u8; 65];
        sz[1..6].copy_from_slice(&[0xa0, 0x03, 0x00, 0x01, 0xcc]);
        assert_eq!(parse_sony_inzone_rf(&sz), Some(true));
        sz[2] = 0x04; sz[5] = 0x02;
        assert_eq!(parse_sony_inzone_batt(&sz), Some(70));
        sz[2] = 0x09; sz[5] = 0x01;
        assert_eq!(parse_sony_inzone_charge(&sz), Some(true));
        assert_eq!(parse_centurion50_batt(&[78, 0, 1]), Some(exact_battery(78, Some(true), None)));
        let mut f2 = [0u8; 24];
        f2[0] = 0xf2; f2[16] = 0x04; f2[17] = 0x0b; f2[18] = 66; f2[20] = 0x02;
        assert_eq!(
            parse_logi_f2_reply(&f2, 0x04, 0).and_then(Result::ok).and_then(parse_logi_f2_batt),
            Some(exact_battery(66, Some(true), None))
        );
        let mut st = [0u8; 64];
        st[0] = 0xff; st[1] = 0x12; st[2] = 0x05; st[9] = 0x03;
        st[11..13].copy_from_slice(&3839i16.to_le_bytes());
        assert_eq!(parse_stinger_batt(&st, true), Some(estimated_battery(60, Some(false))));
        let mut cc = [0u8; 64];
        cc[0] = 0xff; cc[1] = 0x12; cc[3] = 0xfe;
        assert_eq!(parse_cloud_core_batt(&cc), Some(Parsed::Offline));

        // 3. ATK NearLink / ATK HFD / 小米 4 Pro / 达尔优 HS / 北通宙斯 2 / Ninjutso Legacy
        let mut nl_req = [0u8; 64];
        nl_req[0] = 0x05; nl_req[1] = 0x01; nl_req[3] = 0x1a;
        let mut nl_resp = nl_req;
        nl_resp[8] = 84; nl_resp[9] = 1;
        assert_eq!(parse_atk_nearlink(&nl_resp, 0x05, 0x01, &nl_req), Some(exact_battery(84, Some(true), None)));
        let mut hfd = [0u8; 32];
        hfd[..5].copy_from_slice(&[0x02, 0x96, 0x24, 72, 0x00]);
        assert_eq!(parse_atk_hfd_kb(&hfd), Some(exact_battery(72, Some(false), None)));
        let mut xm = [0u8; 32];
        xm[..5].copy_from_slice(&[0x00, 0x16, 0x02, 0x01, 88]);
        assert_eq!(parse_xiaomi_m001(&xm), Some(exact_battery(88, None, None)));
        let mut dhs = [0u8; 65];
        dhs[0] = 0x0a; dhs[1] = 0x12; dhs[3] = 0x07; dhs[4] = 0x80; dhs[8] = 90; dhs[9] = 100;
        assert_eq!(parse_dareu_hs(&dhs, 0x0a, 0x10), Some(exact_battery(90, None, None)));
        assert_eq!(parse_betop_t9(&[0x04, 0x02]), Some(estimated_battery(80, None)));
        let mut ninj = [0u8; 74];
        ninj[0] = 0x04; ninj[16] = 65; ninj[17] = 1;
        let s: u16 = ninj[..71].iter().map(|&b| u16::from(b)).sum();
        ninj[72..74].copy_from_slice(&s.to_le_bytes());
        assert_eq!(parse_ninjutso_settings(&ninj, true), Some(exact_battery(65, Some(true), None)));

        // 4. AJ179 NLP / 狼途 M8LED / 机械师 L7 Mix / Lunafury / 达摩鲨 M3 / iKBC / iKF / Akko YZW / DARKRIM / VGN 周听 / R72
        let mut aj = [0u8; 64];
        aj[0] = 0x06; aj[1] = 0x05; aj[9] = 1; aj[12] = 1; aj[13] = 55; aj[14] = 0;
        assert_eq!(parse_ajazz_aj179_nlp(&aj), Some(exact_battery(55, Some(false), None)));
        let mut m8 = [0u8; 41];
        m8[0] = 0x06; m8[3] = 0x81; m8[10] = 75;
        assert_eq!(parse_langtu_m8led(&m8, false, 1), Some(exact_battery(75, None, None)));
        let mut l7 = [0u8; 21];
        l7[0] = 0x51; l7[1] = 0x06; l7[4..8].copy_from_slice(&[0x8a, 0x24, 0x4e, 0xff]); l7[10] = 0x09; l7[11] = 83; l7[12] = 1;
        assert_eq!(parse_machenike_l7_mix(&l7, false), Some(exact_battery(83, Some(true), None)));
        let mut lf = [0u8; 65];
        lf[1] = 0xa1; lf[4] = 0x02; lf[6] = 0x83; lf[7] = 1; lf[8] = 62;
        assert_eq!(parse_lunafury_xvi(&lf), Some(exact_battery(62, Some(true), None)));
        let mut dm = [0u8; 33];
        dm[0] = 0x54; dm[1] = 0xe3; dm[5] = 82;
        assert_eq!(parse_darmoshark_m3_telink(&dm), Some(exact_battery(82, None, None)));
        assert_eq!(parse_ikbc_1a81(&[0x00, 0, 0, 0, 0, 0, 0, 105]), Some(exact_battery(100, None, None)));
        let mut ikf = [0u8; 64];
        ikf[..14].copy_from_slice(&[0x03, 0x55, 0x80, 0x00, 0x08, 0x00, 0xff, 0x00, 0x04, 0x0c, 77, 0, 0, 0xaa]);
        assert_eq!(parse_ikf_linkcodec(&ikf), Some(exact_battery(77, None, None)));
        let mut yzw = [0u8; 65];
        yzw[1] = 0x01; yzw[2] = 69; yzw[3] = 0x00;
        assert_eq!(parse_akko_yzw_batt(&yzw), Some(exact_battery(69, None, None)));
        let mut dr = [0u8; 64];
        dr[..14].copy_from_slice(&[0xfe, 0x00, 0x11, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x01, 0x01, 0x5a, 0x98, 0xb4]);
        assert_eq!(parse_darkrim_shadow(&dr), Some(exact_battery(90, Some(false), None)));
        assert_eq!(parse_vgn_zhou_55(&[0x55, 0x65, 81, 0]), Some(exact_battery(81, None, None)));
        assert_eq!(parse_vgn_zhou_55(&[0x55, 0x65, 0x01, 0]), None);
        assert_eq!(parse_bloody_r72_direct(&[0x8b, 80]), Some(exact_battery(80, None, None)));
        assert_eq!(parse_bloody_r72_direct(&[0x8b, 1]), Some(Parsed::Offline));

        // 5. VGN V4 Direct / PMO RDR / 定向单品协议
        let mut v4 = [0u8; 64];
        v4[0] = 0x09; v4[1] = 0x87; v4[4] = 0x01; v4[6] = 0x02; v4[7] = 93;
        v4[63] = 0xffu8.wrapping_sub(v4[..63].iter().fold(0u8, |a, &b| a.wrapping_add(b)));
        assert_eq!(parse_vgn_v4_direct(&v4, 0x09), Some(exact_battery(93, None, None)));
        let mut pmo = [0u8; 64];
        pmo[0] = 0xaa; pmo[1] = 0x30; pmo[7] = 0x55; pmo[8] = 89; pmo[9] = 0;
        assert_eq!(parse_pmo_rdr_batt(&pmo, 64), Some(exact_battery(89, None, None)));
        let mut v5 = [0u8; 32];
        v5[..5].copy_from_slice(&[0x0a, 0xaa, 0xff, 0xdd, 64]);
        assert_eq!(parse_aula_v5_pro(&v5), Some(exact_battery(64, None, None)));
        let mut g4 = [0u8; 65];
        g4[1..5].copy_from_slice(&[0x55, 0x65, 88, 0x03]);
        assert_eq!(parse_dailing_g4(&g4), Some(exact_battery(88, Some(true), None)));
        let mut tr50 = [0u8; 64];
        tr50[..5].copy_from_slice(&[0x02, 0x12, 0x01, 0x00, 67]);
        assert_eq!(parse_savage_tr50(&tr50), Some(exact_battery(67, Some(false), None)));
        let mut vk = [0u8; 64];
        vk[0] = 0x20; vk[8] = 0x08; vk[17] = 59;
        assert_eq!(parse_vgn_king(&vk), Some(exact_battery(59, None, None)));
        let mut sc = [0u8; 64];
        sc[0] = 0x08; sc[1] = 0x2e; sc[4] = 95; sc[5] = 1; sc[6] = 1;
        sc[63] = sc[..63].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert_eq!(parse_scyrox_v12(&sc), Some(exact_battery(95, Some(true), None)));
        let mut nut = [0u8; 32];
        nut[..7].copy_from_slice(&[0x2e, 0x00, 80, 0x06, 0x02, 0x02, 0x01]);
        assert_eq!(parse_nut108_signalrgb(&nut), Some(exact_battery(80, Some(true), None)));
        let mut k99 = [0u8; 64];
        k99[..8].copy_from_slice(&[0xaa, 0x05, 0x00, 0x00, 0x38, 0x00, 0x00, 0x00]);
        k99[40] = 0x80 | 76;
        k99[3] = k99[4..].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert_eq!(parse_mchose_k99_usb(&k99), Some(exact_battery(76, Some(true), None)));
        let mut g87 = [0u8; 16];
        g87[0] = 0x06; g87[1] = 0x87; g87[8] = 54; g87[9] = 0x10;
        assert_eq!(parse_mchose_feat520(&g87, true), Some(exact_battery(54, Some(true), None)));
        let mut rl = [0u8; 17];
        rl[0] = 0x08; rl[1] = 0x04; rl[7] = 0; rl[8..10].copy_from_slice(&3920u16.to_be_bytes());
        rl[16] = 0x55u8.wrapping_sub(rl[..16].iter().fold(0u8, |a, &b| a.wrapping_add(b)));
        assert_eq!(parse_ulu_reload(&rl), Some(estimated_battery(55, Some(false))));
    }

    #[test]
    fn batch4_upstream_brand_extensions_parse_and_do_not_collide() {
        // 1. 北通鲲鹏半字节混淆双射与明文/混淆解析 + 排除需 XInput 门禁的 511C/5191
        for v in 0u8..=255 {
            assert_eq!(beitong_unscramble(beitong_scramble(v)), v);
        }
        let scr = [
            0x02,
            beitong_scramble(0x15),
            beitong_scramble(77),
            beitong_scramble(0x00),
            beitong_scramble(0x51),
        ];
        assert_eq!(parse_beitong_kp40_mode(&scr, true), Some(exact_battery(77, Some(true), None)));
        assert_eq!(
            match_entry(&iface(0x20dd, 0x5126, 0xff00, 0x0003, 1, (64, 64, 0))).map(|e| e.name),
            Some("BETOP Kunpeng 20")
        );
        assert!(match_entry(&iface(0x20bc, 0x5191, 0x00ff, 0x0003, 1, (64, 64, 0))).is_none());
        assert!(match_entry(&iface(0x20bc, 0x511c, 0x00ff, 0x0003, 1, (64, 64, 0))).is_none());

        // 2. 瓦尔基里 16B Feature 回复解析，并与既有 usage=0x0002 RongYuanF7 零冲突
        let vk16 = [
            0x03, 0x50, 0x00, 0x0b, 0x02, 0x01, 0xe4, 0x21,
            0x07, 0x02, 0x30, 0x75, 0x04, 0xa5, 0x5a, 0x00,
        ];
        assert_eq!(parse_eweadn_beiyin(&vk16), Some(exact_battery(100, Some(true), None)));
        assert_eq!(
            match_entry(&iface(0x374a, 0xa308, 0xff06, 0x0001, 1, (0, 0, 64))).map(|e| e.name),
            Some("Valkyrie M2 Pro")
        );
        assert_eq!(
            match_entry(&iface(0x374a, 0xa308, 0xff00, 0x0002, 2, (0, 0, 64))).map(|e| e.name),
            Some("Valkyrie Wireless")
        );

        // 3. CompX 复用（Pulsar / VGN / Hitscan）
        assert_eq!(
            match_entry(&iface(0x3710, 0x5501, 0xff02, 0x0002, 1, (17, 17, 0))).map(|e| e.name),
            Some("Pulsar Link 8K Dongle")
        );
        assert_eq!(
            match_entry(&iface(0x391d, 0x1a1a, 0xff02, 0x0002, 1, (17, 17, 0))).map(|e| e.name),
            Some("VGN Dragonfly 3 MasterGT")
        );
        assert_eq!(
            match_entry(&iface(0x3770, 0x0300, 0xff02, 0x0002, 1, (17, 17, 0))).map(|e| e.name),
            Some("Hitscan Hyperlight")
        );

        // 4. HECATE G5 Max / GX03 Ultra TWS / 花再 Halo Space EC（避开 edifier.rs 专属 E049）
        assert_eq!(
            parse_hecate_max(&[0xd0, 0x35, 0xbb, 0x0a, 0x00, 0x01, 82, 0x01], 0xd0),
            Some(exact_battery(82, Some(true), None))
        );
        assert_eq!(
            parse_hecate_max(&[0xd0, 0x35, 0xbb, 0x0a, 0x00, 0x00, 82, 0x00], 0xd0),
            Some(Parsed::Offline)
        );
        assert_eq!(parse_hecate_max(&[0xd0, 0x35, 0xbb, 0x01, 0x00, 0x01, 82, 0x00], 0xd0), None);
        let mut woken = None;
        assert!(hecate_first_time(&mut woken, "receiver-a"));
        assert!(!hecate_first_time(&mut woken, "receiver-a"));
        assert!(hecate_first_time(&mut woken, "receiver-b"));
        let receiver = iface(0x35bb, 0xa00b, 0xff02, 2, 0, (64, 64, 0));
        let mut sibling = receiver.clone();
        sibling.path = sibling.path.replace("col01", "col02");
        let mut other = receiver.clone();
        other.product = "another".into();
        assert!(hecate_collection(&receiver, &sibling));
        assert!(!hecate_collection(&receiver, &other));
        assert_eq!(
            parse_hecate_gx03_tws(&[0xd0, 0x35, 0xbb, 0x04, 0x00, 0x03, 90, 0x80 | 64]),
            Some(exact_battery(64, Some(true), None))
        );
        let mut ec_f2 = [0u8; 64];
        ec_f2[..6].copy_from_slice(&[0x2f, 0xbb, 0xec, 0xf2, 0x00, 0x05]);
        for (idx, b) in [0x00u8, 0x00, 0x00, 88, 1].iter().enumerate() {
            ec_f2[6 + idx] = b ^ 0xa5;
        }
        ec_f2[11] = ec_f2[1..11].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert_eq!(parse_edifier_ec_batt(&ec_f2, 0x10), Some(exact_battery(88, Some(true), None)));
        assert!(match_entry(&iface(0x2d99, 0xe049, 0xff14, 0x0001, 1, (64, 64, 0))).is_none());

        // 5. HyperX Cloud III / Cloud Flight S / Cloud II Kingston
        assert_eq!(parse_hyperx_cloud3_batt(&[0x66, 0x89, 0x0e, 0xd7, 48]), Some(Ok(48)));
        assert_eq!(parse_hyperx_cloud3_batt(&[0x66, 0x89, 0x00, 0x00, 0]), Some(Err(())));
        assert_eq!(parse_hyperx_cloud3_chg(&[0x66, 0x8a, 1]), Some(true));
        let mut fs = [0u8; 16];
        fs[0] = 0x0b; fs[3] = 0x02; fs[5..7].copy_from_slice(&3980u16.to_be_bytes()); fs[7] = 74;
        assert_eq!(parse_hyperx_flight_s(&fs, false), Some(exact_battery(74, None, Some(3980))));
        fs[7] = 0; // 开机毛刺：0% 但 >= 3500mV 拒绝
        assert_eq!(parse_hyperx_flight_s(&fs, false), None);
        let c2 = [0x0b, 0x00, 0xbb, 0x02, 0, 0, 0, 68];
        assert_eq!(parse_hyperx_flight_s(&c2, true), Some(exact_battery(68, None, None)));

        // 6. 8BitDo D-Input & Ultimate 2 2.4G Dongle（避开 eightbitdo.rs 专属 6009）
        let mut bd = [0u8; 16];
        bd[0] = 0x04; bd[14] = 0x80 | 63;
        assert_eq!(parse_eightbitdo_dinput(&bd), Some(exact_battery(63, Some(true), None)));
        assert!(match_entry(&iface(0x2dc8, 0x6009, 0x0001, 0x0005, 0, (34, 0, 0))).is_none());
        let mut u2t = [0u8; 24];
        u2t[0] = 0x02; u2t[1] = 0x04; u2t[5] = 0x01;
        u2t[22..24].copy_from_slice(&0x6013u16.to_le_bytes());
        assert_eq!(parse_eightbitdo_u2_type(&u2t), Some(0x6013));
        let mut u2b = [0u8; 24];
        u2b[0] = 0x02; u2b[1] = 0x04; u2b[4] = 0x21; u2b[5] = 0x01; u2b[18] = 100 | 0x80;
        assert_eq!(parse_eightbitdo_u2_batt(&u2b), Some(exact_battery(100, Some(false), None)));

        // 7. 原生 ROG / Inphic 零冲突门禁 + ATK Holtek / Astro A50 Gen 4 / 赛睿 / 雷柏
        let mut omni_if = iface(0x0b05, 0x1ace, 0xff01, 0x0001, 2, (64, 64, 0));
        omni_if.path = omni_if.path.replace("&col01#", "&col03#");
        assert!(match_entry(&omni_if).is_none());
        assert!(match_entry(&iface(0x0b05, 0x1ad0, 0xff01, 0x0001, 2, (64, 64, 0))).is_none());
        assert!(match_entry(&iface(0x0b05, 0x1db0, 0xff01, 0x0001, 2, (65, 65, 0))).is_none());
        assert!(match_entry(&iface(0x0b05, 0x1dbf, 0xff01, 0x0001, 3, (64, 64, 0))).is_none());
        assert!(match_entry(&iface(0x0b05, 0x1a83, 0xff00, 0x0001, 1, (65, 65, 0))).is_none());
        assert!(match_entry(&iface(0x1ea7, 0x0064, 0xffb5, 0x0001, 1, (8, 8, 0))).is_none());
        assert_eq!(
            match_entry(&iface(0x0b05, 0x193c, 0xff00, 0x0001, 1, (65, 65, 0))).map(|e| e.name),
            Some("ROG Falchion")
        );

        let mut hk = [0u8; 16];
        hk[0] = 0x82; hk[8] = 0x80 | 51; hk[9] = 1;
        assert_eq!(parse_atk_holtek_f0(&hk), Some(exact_battery(51, Some(true), None)));
        hk[9] = 0;
        assert_eq!(parse_atk_holtek_f0(&hk), Some(Parsed::Offline));
        assert!(match_entry(&iface(0x373b, 0x1178, 0xff10, 0x0001, 1, (65, 65, 9))).is_none());

        let mut a50 = [0u8; 64];
        a50[0] = 0x02; a50[1] = 0x02; a50[3] = 0x02;
        assert_eq!(parse_astro_a50_gen4_linked(&a50), Some(true));
        a50[3] = 79 | 0x80;
        assert_eq!(parse_astro_a50_gen4_batt(&a50), Some(exact_battery(79, Some(true), None)));

        assert_eq!(parse_ss_rival_mouse(&[0xaa, 67, 0x00, 0x01], 0xaa), Some(exact_battery(67, Some(true), None)));
        assert_eq!(parse_ss_rival_mouse(&[0x92, 0x00, 91], 0x92), Some(exact_battery(91, Some(false), None)));

        assert_eq!(
            parse_rapoo_vt9_feature2a(&[0x2a, 0x01, 0, 0, 0, 0, 0, 0, 0, 86]),
            Some(exact_battery(86, None, None))
        );
        assert_eq!(
            parse_rapoo_vt9_passive(&[0xbb, 0xb0, 0, 0, 0, 1, 73]),
            Some(exact_battery(73, None, None))
        );
        assert_eq!(
            parse_rapoo_v700_passive(&[0xbd, 0x01, 0, 7, 0, 0x46, 0, 2, 84]),
            Some(exact_battery(84, Some(true), None))
        );
        assert!(match_entry(&iface(0x24ae, 0x1205, 0xff00, 0x0002, 1, (7, 0, 0))).is_none());
        assert!(match_entry(&iface(0x24ae, 0x1851, 0xff00, 0x0002, 1, (7, 0, 0))).is_none());

        // 8. 精确 PID 优先级与议题 #110 / #106 / #101 回归验证
        let mut darkrim_65 = iface(0x3654, 0x6901, 0xff02, 0x0002, 3, (65, 65, 0));
        darkrim_65.product = "USB Composite Device".into();
        let dr_entry = match_entry(&darkrim_65).expect("3654:6901 65B 应命中 DarkrimShadow");
        assert_eq!(dr_entry.name, "DARKRIM SHADOW");
        assert_eq!(target(&darkrim_65, dr_entry).name, "DARKRIM SHADOW");
        // 同设备的 64B 辅助接口不得再落入 JieliTlv 通配条目生成重复卡片
        assert!(match_entry(&iface(0x3654, 0x6901, 0xff02, 0x0002, 3, (64, 64, 0))).is_none());
        // 同 VID 下其他精确条目也不得被 pid=0 通配条目屏蔽
        assert_eq!(
            match_entry(&iface(0x3654, 0x4255, 0xff02, 0x0002, 3, (65, 65, 0))).map(|e| e.name),
            Some("DaiLing G4")
        );
        let mut l7_mix = iface(0x248a, 0xff4c, 0x008c, 0x0001, 1, (64, 64, 64));
        l7_mix.product = "Machenike L7 Mix".into();
        assert_eq!(match_entry(&l7_mix).map(|e| e.name), Some("Machenike L7 Mix"));
        // 未知 3654 耳机仍可正常落入 JieliTlv 通配条目
        assert_eq!(
            match_entry(&iface(0x3654, 0x9999, 0xff02, 0x0002, 3, (64, 64, 0))).map(|e| e.name),
            Some("Jieli Wireless Headset")
        );
        // #108 阿斯盾 G03 Ultra 8K Dongle (363C:FF9F, FFA0:0002, input=64 output=256)
        assert_eq!(
            match_entry(&iface(0x363c, 0xff9f, 0xffa0, 0x0002, 2, (64, 256, 0))).map(|e| e.name),
            Some("AUSDOM G03 Ultra")
        );
        // #106 赛洛斯 V12M (395A:0006)
        assert_eq!(
            match_entry(&iface(0x395a, 0x0006, 0xff00, 0x0002, 1, (64, 64, 0))).map(|e| e.name),
            Some("Scyrox V12M")
        );
        // #101 英菲克 32C2:0064 (FFB5:0001 8B) 与 B5 01 应答解析
        assert_eq!(
            match_entry(&iface(0x32c2, 0x0064, 0xffb5, 0x0001, 1, (8, 8, 0))).map(|e| e.name),
            Some("Inphic 2.4G Mouse")
        );
        assert_eq!(
            parse_raigor_b5(&[0xb5, 0x01, 0x01, 78, 0, 0, 0, 0]),
            Some(exact_battery(78, None, None))
        );
        assert_eq!(parse_raigor_b5(&[0xb5, 0x01, 0x00, 0, 0, 0, 0, 0]), None);

        // 9. #114 联想拯救者 Legion M7 / M5 / M5 Pro（520B Feature 0x09）
        let on_req = build_lenovo_legion_520_req(0x07, 0x00);
        assert_eq!(on_req.len(), 520);
        assert_eq!(&on_req[..8], &[0x09, 0x09, 0x07, 0x00, 0x01, 0x00, 0x01, 0x00]);
        let bat_req = build_lenovo_legion_520_req(0x09, 0x01);
        assert_eq!(&bat_req[..8], &[0x09, 0x0c, 0x09, 0x01, 0x01, 0x00, 0x01, 0x00]);
        assert_eq!(
            parse_lenovo_legion_520_online(&[0x09, 0x00, 0x07, 0, 1, 0, 1, 0, 1]),
            Some(true)
        );
        assert_eq!(
            parse_lenovo_legion_520_online(&[0x09, 0x00, 0x07, 0, 1, 0, 1, 0, 0]),
            Some(false)
        );
        assert_eq!(
            parse_lenovo_legion_520_batt(&[0x09, 0x00, 0x09, 1, 1, 0, 1, 0, 84]),
            Some(exact_battery(84, None, None))
        );
        assert_eq!(
            parse_lenovo_legion_520_batt(&[0x09, 0x00, 0x09, 1, 1, 0, 1, 0, 0]),
            Some(Parsed::Offline)
        );
        assert_eq!(
            match_entry(&iface(0x17ef, 0x6166, 0xff02, 0x0002, 2, (8, 0, 520))).map(|e| e.name),
            Some("Lenovo Legion M7")
        );

        // 10. 第六批上游增量：Octans v2.1.16–v2.1.19 + HaloBattery v2.0 + HeadsetControl
        let atk_req = build_atk_phantom_req(0x07);
        assert_eq!(&atk_req[..8], &[0x08, 0x7d, 0x72, 0x02, 0x00, 0x01, 0x07, 0x01]);
        let atk_chg = build_atk_phantom_req(0x0f);
        assert_eq!(&atk_chg[..8], &[0x08, 0x85, 0x72, 0x02, 0x00, 0x01, 0x0f, 0x01]);
        assert_eq!(
            parse_atk_phantom_data(&[0x08, 0x72, 0x00, 0x00, 0x00, 0x07, 0x01, 88], 0x07),
            Some(88)
        );
        assert_eq!(
            match_entry(&iface(0x373b, 0x124f, 0xff05, 0x0001, 3, (64, 64, 0))).map(|e| e.name),
            Some("ATK 8K L0")
        );
        assert_eq!(
            match_entry(&iface(0x373b, 0x12f5, 0xff05, 0x0001, 1, (64, 64, 32))).map(|e| e.name),
            Some("ATK 8K M1")
        );
        assert_eq!(
            match_entry(&iface(0x373b, 0x12f5, 0xff05, 0x0001, 3, (64, 64, 0))).map(|e| e.name),
            Some("ATK PHANTOM")
        );
        assert!(match_entry(&iface(0x373b, 0x12f5, 0xff05, 0x0001, 3, (64, 64, 16))).is_none());
        assert_eq!(
            match_entry(&iface(0x395a, 0x000e, 0xff00, 0x0002, 2, (64, 64, 0))).map(|e| e.name),
            Some("Scyrox V8s")
        );

        let rose_req = build_rose_first_angel_req(0x01);
        assert_eq!(&rose_req[..7], &[0xff, 0x01, 0x02, 0xfa, 0x0c, 0x08, 0xaa]);
        let mut rose_resp = [0u8; 64];
        rose_resp[..9].copy_from_slice(&[0xdd, 0x01, 0x04, 0x0c, 85, 70, 90, 0, 0xaa]);
        rose_resp[7] = rose_resp[0..=6].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert_eq!(parse_rose_first_angel(&rose_resp, 0x01), Some(exact_battery(70, Some(false), None)));
        let mut rose_if = iface(0x38ff, 0x0001, 0xff66, 0x0001, 3, (64, 64, 0));
        rose_if.product = "ROSE FIRST ANGEL".into();
        assert_eq!(match_entry(&rose_if).map(|e| e.name), Some("ROSE FIRST ANGEL"));

        let mut ilovbee = [0u8; 65];
        ilovbee[..11].copy_from_slice(&[0, 0, 64, 0, 0, 1, 0, 1, 0, 0, 1]);
        assert_eq!(parse_ilovbee_rongyuan_f7(&ilovbee), Some(exact_battery(64, Some(false), None)));
        ilovbee[4] = 1;
        assert_eq!(parse_ilovbee_rongyuan_f7(&ilovbee), Some(Parsed::Offline));
        assert_eq!(
            match_entry(&iface(0x3151, 0x504e, 0xffff, 0x0002, 2, (0, 0, 65))).map(|e| e.name),
            Some("ilovbee B75pro / VK87")
        );

        let mut k03s = [0u8; 64];
        k03s[..8].copy_from_slice(&[0x55, 0x10, 0x01, 0x00, 0x01, 0x00, 0x00, 76]);
        assert_eq!(parse_xiberia_k03s(&k03s, false), Some(exact_battery(76, None, None)));
        k03s[4] = 0;
        assert_eq!(parse_xiberia_k03s(&k03s, false), Some(Parsed::Offline));
        assert_eq!(
            parse_xiberia_k03s(&[0x55, 0x10, 0x09, 0x00, 62], true),
            Some(exact_battery(62, None, None))
        );
        assert_eq!(
            match_entry(&iface(0x10d6, 0x4801, 0xff90, 0x0001, 0, (64, 64, 0))).map(|e| e.name),
            Some("XIBERIA K03S")
        );

        let jbl_v3 = [0x86, 0x00, 0xdd, 0x01, 0x00, 0x01, 0, 0, 0, 0, 0x00, 0x0d, 0x00, 0x01, 0x00, 0x80 | 68];
        assert_eq!(parse_jbl_hidv3(&jbl_v3), Some(exact_battery(68, Some(true), None)));
        assert_eq!(
            match_entry(&iface(0x0ecb, 0x2127, 0xff12, 0x0001, 3, (64, 0, 64))).map(|e| e.name),
            Some("JBL Quantum 950 Wireless")
        );
        assert_eq!(
            match_entry(&iface(0x0ecb, 0x206b, 0x0001, 0x0000, 3, (0, 0, 2))).map(|e| e.name),
            Some("JBL Quantum 350 Wireless")
        );

        let gw_rx = build_gwolves_old_req(false);
        assert_eq!(&gw_rx[..5], &[0x00, 0x00, 0x02, 0x8f, 0x01]);
        let gw_usb = build_gwolves_old_req(true);
        assert_eq!(&gw_usb[..5], &[0x00, 0x00, 0x02, 0x8f, 0x00]);
        assert_eq!(
            parse_gwolves_old(&[0x00, 0xa1, 0x02, 0x8f, 0x00, 0x01, 83]),
            Some(exact_battery(83, Some(true), None))
        );
        assert_eq!(
            match_entry(&iface(0x33e4, 0x2717, 0xff00, 0x0001, 1, (0, 0, 65))).map(|e| e.name),
            Some("G-Wolves HTX Mini")
        );
        assert_eq!(
            match_entry(&iface(0x33e4, 0x3617, 0xff00, 0x0001, 1, (0, 0, 65))).map(|e| e.name),
            Some("G-Wolves Fenrir Pro")
        );

        assert_eq!(parse_am_infinity_8k(&[0x05, 0x00, 0x00, 77]), Some(exact_battery(77, Some(false), None)));
        assert_eq!(
            match_entry(&iface(0x3151, 0x5007, 0xffff, 0x0002, 2, (0, 0, 65))).map(|e| e.name),
            Some("AM Infinity 8K Mouse")
        );
        assert_eq!(
            parse_pressplay_icarus_v2(&[0x06, 0x05, 0x26, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 91]),
            Some(exact_battery(91, None, None))
        );
        assert_eq!(
            match_entry(&iface(0x7768, 0x6434, 0xffb2, 0x0001, 1, (64, 64, 0))).map(|e| e.name),
            Some("Press Play ICARUS V2 Nearlink")
        );
        assert_eq!(
            match_entry(&iface(0x1915, 0xac1c, 0xffa0, 0x0001, 1, (0, 0, 32))).map(|e| e.name),
            Some("Sprime PM1")
        );
        assert_eq!(
            match_entry(&iface(0x1e71, 0x2129, 0xffca, 0x0001, 1, (64, 64, 0))).map(|e| e.name),
            Some("NZXT Lift Elite (USB)")
        );
        assert_eq!(
            match_entry(&iface(0x3057, 0x1001, 0xff05, 0x0001, 1, (0, 0, 64))).map(|e| e.name),
            Some("VAXEE 4K Receiver")
        );
        assert_eq!(
            parse_logitech_g930(&[0xff, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 91]),
            Some(estimated_battery(100, None))
        );
        assert_eq!(
            match_entry(&iface(0x046d, 0x0a1f, 0xff00, 0x0001, 3, (0, 0, 64))).map(|e| e.name),
            Some("Logitech G930")
        );
    }
}
