<div align="center">

<img src="assets/app-icon-1024.png" width="88" alt="X-Battery" />

<h1>X-Battery</h1>

<p><strong>所有无线外设的电量，一眼就好。</strong></p>

<p>
  专为 Windows 打造的轻量多品牌外设电量监控与快捷控制工具<br />
  单文件绿色运行 · 无需管理员权限 · 无独立后台服务 · 日常离线无遥测
</p>

<p>
  <a href="https://github.com/youmikk/X-Battery/releases/latest">
    <img src="https://img.shields.io/github/v/release/youmikk/X-Battery?style=for-the-badge&color=4F772D&label=Release" alt="Release" />
  </a>
  <a href="https://apps.microsoft.com/detail/9nrc8hcd4bz7?hl=zh-CN">
    <img src="https://img.shields.io/badge/Microsoft%20Store-获取应用-0078D4?style=for-the-badge&logo=microsoft&logoColor=white" alt="Microsoft Store" />
  </a>
  <a href="#系统要求">
    <img src="https://img.shields.io/badge/Windows-10%20%2F%2011%20x64-1E293B?style=for-the-badge" alt="Windows 10 / 11 x64" />
  </a>
  <a href="LICENSE">
    <img src="https://img.shields.io/badge/License-GPL--3.0-3B82F6?style=for-the-badge" alt="GPL-3.0" />
  </a>
</p>

<p>
  <a href="https://github.com/youmikk/X-Battery/releases/latest"><strong>下载绿色版</strong></a>
  &nbsp;·&nbsp;
  <a href="https://apps.microsoft.com/detail/9nrc8hcd4bz7?hl=zh-CN"><strong>Microsoft Store</strong></a>
  &nbsp;·&nbsp;
  <a href="docs/COMPATIBILITY.md">设备兼容表</a>
  &nbsp;·&nbsp;
  <a href="CHANGELOG.md">更新日志</a>
  &nbsp;·&nbsp;
  <a href="docs/README.en.md">English</a>
</p>

<br />

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/home-dark.png" />
  <source media="(prefers-color-scheme: light)" srcset="docs/images/home-light.png" />
  <img src="docs/images/home-light.png" alt="X-Battery 多设备电量总览" width="90%" />
</picture>

<p><sub>多品牌鼠标、键盘、耳机与手柄集中监控，支持浅色 / 深色及跟随系统主题</sub></p>

</div>

---

## 为什么选择 X-Battery

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>告别臃肿全家桶</h3>
      鼠标、键盘、耳机、手柄来自不同品牌，不必为了查看电量同时安装四五套大型厂商驱动。X-Battery 单个原生可执行文件启动即用，不常驻额外后台服务。
    </td>
    <td width="50%" valign="top">
      <h3>任务栏常驻，抬眼即见</h3>
      任务栏支持紧凑电量条（可选左侧或右侧显示，带悬停反馈，且可按单台设备自由开关显示），直接展示多台设备图标、实时电量与充电状态；全屏应用或自动隐藏任务栏时自动退让，单击展开快速面板。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>不只看电量，顺手调外设</h3>
      托盘面板和详情页按设备能力提供 DPI 档位切换、软件预设（1～4 档）、回报率调节以及 Windows 音量/麦克风静音控制；部分支持型号还提供按键去抖、休眠、灯光及配置备份。
    </td>
    <td width="50%" valign="top">
      <h3>48 小时曲线与纯净隐私</h3>
      每台设备独立记录近 48 小时充放电曲线，根据真实有效采样估算剩余续航或充满时间。日常读取与设置完全离线完成，零遥测、无广告、不偷偷联网。
    </td>
  </tr>
</table>

---

## 界面一览

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/images/detail-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/images/detail-light.png" />
        <img src="docs/images/detail-light.png" alt="设备详情与 48 小时电量曲线" width="100%" />
      </picture>
      <br />
      <strong>设备详情与 48 小时电量曲线</strong><br />
      <sub>独立记录充放电区间，自动估算剩余可用时间与耗电速率</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/images/performance-dark.png" />
        <source media="(prefers-color-scheme: light)" srcset="docs/images/performance-light.png" />
        <img src="docs/images/performance-light.png" alt="鼠标 DPI 与性能控制" width="100%" />
      </picture>
      <br />
      <strong>DPI 档位、回报率与性能设置</strong><br />
      <sub>按设备能力调节 DPI 档位、回报率、按键去抖与灯光配置</sub>
    </td>
  </tr>
</table>

---

<a id="支持的型号"></a>

## 支持品牌与设备范围

> [!IMPORTANT]
> 下表按品类汇总已接入适配的品牌与协议。**仅覆盖部分具体型号与连接方式，不代表品牌全系兼容，部分新增协议尚未完成全型号实机验收。** 精确型号、充电状态语义与可写能力请查看 [多品牌兼容性说明](docs/COMPATIBILITY.md)。

| 品类 | 已接入的品牌与协议 |
| :--- | :--- |
| **鼠标** | Logitech 罗技、Razer 雷蛇、BenQ ZOWIE 卓威、Rapoo 雷柏、ASUS / ROG、Corsair 海盗船、SteelSeries 赛睿、HyperX、Keychron 渴创、Glorious、WLmouse、G-Wolves、LAMZU、Ninjutso、Hitscan、Endgame Gear、Finalmouse、NZXT、MSI 微星、VAXEE、Cooler Master 酷冷至尊、CHERRY、HP、Xiaomi 小米、Redragon 红龙、Zebronics、i-Rocks、Darmoshark 达摩鲨、Waizowl、CHAOS、RAWM、CROCIRIS、INCOTT、WOB、Valkyrie 瓦尔基里、Machenike 机械师、Lenovo 联想拯救者、VGN、VXE、ATK、MCHOSE 迈从、AULA 狼蛛、AJAZZ 黑爵、Dareu 达尔优、EWEADN 前行者、DELUX 多彩、灵豹、HECATE、Pulsar、Scyrox 赛洛斯、ThundeRobot 雷神、英菲克 Inphic、NDIY-狂牙 |
| **键盘** | Logitech HID++、Corsair 海盗船、SteelSeries 赛睿、Alienware 外星人、Keychron 渴创、Akko / MonsGeek、VGN / VXE、MCHOSE 迈从、AULA 狼蛛、AJAZZ 黑爵、ASUS / ROG、EWEADN 前行者、XINMENG 新盟、Veekos、CHERRY、Lofree 洛斐、GANSS 高斯、LANGTU 狼途、NuPhy、WOBKEY，以及支持电池扩展的 VIA / QMK 通用无线键盘 |
| **耳机** | Logitech 罗技 / Astro、Razer 雷蛇、Corsair 海盗船、HyperX、SteelSeries Arctis / Nova / GameBuds、Sony INZONE / PULSE 3D、ASUS ROG Pelta / Strix Go 2.4 / TUF H3、Audeze、JBL、Jabra、EPOS、Lenovo 联想、AKG、EDIFIER 漫步者、MOONDROP 水月雨、ATK、MCHOSE 迈从、AULA 狼蛛、XIBERIA 西伯利亚、FIFINE、杰理方案 2.4G 耳机 |
| **手柄** | Sony DualSense / DualSense Edge / DualShock 4、Nintendo Switch Pro / Joy-Con、Valve Steam Controller 2025、NVIDIA SHIELD、Amazon Luna、SInput 开源手柄、Beitong 北通鲲鹏、8BitDo 八位堂、Flydigi 飞智、GameSir 盖世小鸡、MOJHON 墨将、ASUS / ROG，以及支持 Windows XInput 电池上报的手柄 |
| **标准 HID** | HID 描述符包含标准 Battery Strength 电量能力的设备（仅电量，不提供通用 DPI） |
| **通用蓝牙** | Windows 系统设置已显示电量的经典蓝牙、双模及纯 BLE / GATT 设备（实时校验连接态并读取系统属性，不主动发包） |

> **详细资料**：[多品牌兼容性说明](docs/COMPATIBILITY.md) · [协议研究笔记](docs/PROTOCOLS.md) · [雷柏 nRF54L 型号表](docs/RAPOO_MODELS.md) · [ASUS / ROG 型号目录](docs/ROG_MODELS.md)

---

## 获取与快速上手

### 选择适合你的版本

| 版本 | 获取方式 | 特点 |
| :--- | :--- | :--- |
| **Microsoft Store 版（推荐）** | [前往微软商店安装](https://apps.microsoft.com/detail/9nrc8hcd4bz7?hl=zh-CN) | 支持每日首次启动静默检查更新、实时进度条一键升级、Windows 低电量/充满电系统通知与干净卸载 |
| **绿色便携版** | [前往 GitHub Releases 下载](https://github.com/youmikk/X-Battery/releases/latest) | 单文件免安装，支持 GitHub Releases 检查更新与 SHA-256 校验一键替换升级、Windows 低电量/充满电/更新与反馈系统通知 |

### 三步开始使用

1. **接入设备并启动**：按 [兼容性说明](docs/COMPATIBILITY.md) 的连接方式接入设备，打开 X-Battery 即自动扫描并逐台刷新电量与配置。
2. **随手查看与控制**：单击任务栏电量条或托盘图标展开快速面板，双击打开主窗口；左键点击任意设备可原地展开快捷控制或详情抽屉，右键设备行直达详情页。
3. **按喜好微调**：在设备详情页自定义名称、图标类型、任务栏显隐与单设备低电量阈值；在右上角 **设置** 中调整任务栏左右位置、全局低电量阈值、充满电提醒、明暗主题、语言（跟随系统 / 简体中文 / English）、刷新间隔与自启行为。

### 一个托盘图标显示两台设备

打开 **设置 → 电量与托盘 → 托盘显示样式**，选择 **双层电池** 或 **同心圆环**。切换样式会保留原有的任务栏设置。如果只想显示一个托盘图标，可在同一页关闭「在任务栏显示电量」。

- **上层 / 外环** 和 **下层 / 内环** 共用两台常驻设备。通过下拉框指定设备，选中另一个位置的设备即可交换。设备断开时保留灰色占位。
- 常驻设备低电量时对应图形变红，充电时变绿。其余设备低电量时，双层电池右侧或圆环中心会出现红点。提醒沿用各设备的低电量阈值。
- 悬停查看设备名称和电量，单击查看全部设备。展开快速面板中的设备即可调整常驻位置，右键可进入设备详情。

<details>
<summary>查看两种托盘样式和常驻设备设置示例</summary>

![鼠标和键盘常驻时，两种托盘样式对比及耳机低电量红点提示](docs/images/tray-dual.png)

![在设置中选择常驻设备，在快速面板中调整常驻位置](docs/images/tray-settings.png)

</details>

### 最新版本 `v1.5.21`

- 新增塔塔次方 EVO80 2.4G 接收器电量读取，支持 VIA 查询及 PMO 会话读取回退。
- 为狼蛛 S99、狼途 GK65 反馈中的 `1A2C:7FFF` 接收器加入试验性 Semico 电量查询。
- 新增路径包含查询限频、失败退避与旧读数过期处理，充电状态保持未知；仍需反馈设备实测确认。完整记录见 [更新日志](CHANGELOG.md)。

<a id="系统要求"></a>

> [!NOTE]
> **系统要求**：Windows 10 1809（17763）及以上（x64）；Windows 动态光效入口需受支持的 Windows 11 版本与兼容硬件。

---

## 常见问题与进阶说明

<details>
<summary>设备没有显示电量怎么办？</summary>

1. 核对 [兼容性说明](docs/COMPATIBILITY.md) 中对应型号支持的连接模式（2.4 GHz / 有线 / 蓝牙），唤醒处于休眠的设备后等待后台轮询或手动刷新。
2. 部分厂商官方驱动会独占 HID 控制接口，可先退出对应驱动软件再重试。
3. 同品牌不同系列或共用公版接收器不一定使用相同协议；若仍无法识别，请在 **设置 → 关于 → 反馈设备** 中提交设备信息与可选诊断。

</details>

<details>
<summary>功能细则：DPI 预设、续航估算与任务栏行为</summary>

- **DPI 与回报率边界**：设备硬件档位与软件预设分开展示，软件预设（1～4 档自动升序）仅适用于支持数值写入的连接，不会将只读设备变为可写；Logitech 板载配置保留实际硬件档位（含第 5 档）。
- **续航估算口径**：缓存读数与重复上报不会写入伪采样；断连、长时间缺口或充放电状态切换后会重新累计连续样本。粗略档位换算的电量带 `≈` 标识，续航以整小时或整天近似显示。
- **任务栏与最小化**：电量条空间不足时优先显示完整条目，其余设备可在快速查看面板中访问；关闭主窗口选择最小化后，只要标准托盘或电量条任一启用即后台常驻。
- **商店版更新机制**：仅在首页设备列表提示可用更新，不在托盘或后台弹窗；也可在 **设置 → 关于 → 检查更新** 手动触发。详见 [商店更新说明](docs/store-updates.md)。

</details>

<details>
<summary>隐私承诺、内置反馈与本地数据路径</summary>

- **离线优先**：电量读取、曲线记录与设备配置全程在本地完成，无后台遥测或自动崩溃上报。
- **应用内免账号反馈**：官方发布版已接入反馈服务，可在 **设置 → 关于 → 反馈设备** 中直接提交问题、附带最多 3 张截图与 [设备通信采集](docs/guided-capture.md)，并接收维护者回复；可选诊断不包含序列号、本地路径或个人设置，本地反馈记录与回复密钥经 Windows DPAPI 加密。完整说明见 [隐私政策](PRIVACY.md) 与 [反馈服务部署说明](services/feedback-relay/README.md)。

| 本地数据 | 默认存储位置 |
| :--- | :--- |
| 应用设置 | `%APPDATA%/rog-mouse-ctl/settings.ini` |
| 电量历史 | `%LOCALAPPDATA%/rog-battery/history.tsv` |
| 快照缓存 | `%LOCALAPPDATA%/rog-mouse-ctl/snapshot.cache` |
| 商店更新记录 | `%LOCALAPPDATA%/rog-mouse-ctl/store-updates.json` |
| 配置备份 | `%USERPROFILE%/Documents/rog-mouse-ctl/backups/` |

> 数据目录沿用旧名称以兼容已有安装配置；设置与历史存储路径均可在应用内自定义。

</details>

---

## 开发者

<details>
<summary>从源码构建、回归测试与发版流程</summary>

安装 Rust GNU 工具链与 MinGW-w64 GCC（确保 `gcc` 在 `PATH` 中）：

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu
cargo +stable-x86_64-pc-windows-gnu build --release --locked
```

运行本地单线程回归测试、构建与版本校验：

```powershell
powershell -File tools/build-release.ps1
```

- 构建产物为 `target/release/x-battery.exe` 与 `target/release/x-battery-startup.exe`（后者仅用于 MSIX `--autostart` 自启）。
- 更新图标或版本资源时运行：`windres -O coff -I assets -i assets/app.rc -o assets/app.o`。
- `Cargo.toml`、`msix/package.props.psd1`、Git 标签与二进制自报版本必须一致；推送 `v*` 标签自动触发绿色版构建与发布，MSIX 打包与商店提交由独立工作流手动触发并复用同提交 Release 产物。

</details>

<details>
<summary>界面多语言（i18n）开发规范</summary>

- `settings.ini` 的 `language` 支持 `system`、`zh-CN`、`en`（`system` 通过 `GetUserDefaultUILanguage` 读取 Windows 显示语言）。
- 双语文案集中定义于 `src/i18n/catalog.rs`，静态文案用 `tr!`，带参数句式用 `trf!`（编译期校验参数一致），新增文案需同步补齐中英文，避免字符串拼接。
- `translate` 仅用于已知协议标签与缓存提示，不转换设备名、路径或用户输入。

</details>

---

## 社区与致谢

感谢 [LINUX DO](https://linux.do/) 社区与各位用户的热心反馈、实机测试和建议支持！

- **[LINUX DO](https://linux.do/)**：分享使用体验、提交问题反馈与功能建议。
- **[GitHub Issues](https://github.com/youmikk/X-Battery/issues)**：反馈问题、提交新外设适配需求或跟踪开发进度。

---

## 许可

- **源代码**：本项目源代码基于 [GNU General Public License v3.0 (GPL-3.0-only)](LICENSE) 协议开源。任何基于本项目的修改或再分发均须遵守 GPL-3.0 协议并公开对应源代码。
- **品牌资产**：`X-Battery` 名称及 `assets/` 目录下的应用图标、品牌视觉资产保留作者所有权利；二次分发或衍生作品请替换为独立的名称与图标。
