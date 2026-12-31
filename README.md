# ZteFlow — 中兴随身 WiFi 低占用系统托盘流量监控

> 常驻系统托盘的流量小工具：自己维持登录态，轮询中兴微随身 WiFi 的 Web 接口，
> 显示实时速率、本次/本月流量、在线时长，并用内存环形缓冲绘制实时折线图。
> 纯 Rust + GPUI（极简档），单文件静态二进制，无 tokio / reqwest / Electron。

[![CI](https://github.com/bcmdy/zteflow/actions/workflows/ci.yml/badge.svg)](https://github.com/bcmdy/zteflow/actions/workflows/ci.yml)

## 功能

| 能力 | 说明 |
| --- | --- |
| 系统托盘常驻 | 托盘图标绿=在线 / 黄=重登中 / 红=离线，隐藏主窗口后继续后台运行 |
| 托盘交互 | 左键切换窗口显示/隐藏；右键菜单「显示 / 隐藏窗口 / 刷新 / 设置 / 置顶 / 退出」 |
| 窗口右键菜单 | 主窗口内右键弹出与托盘一致的菜单，所有操作入口都在这里 |
| 无独立顶栏 | 主窗口取消独立标题栏目，图钉置顶与眼睛隐藏图标融入正文状态行；图钉开启高亮、悬停显示操作说明 |
| 任务栏隐藏 | Windows 主窗口、设置窗口、详情窗口不显示独立任务栏入口，通过系统托盘操作；其他平台暂未实现 |
| 整窗可拖动 | 内容空白处按住左键即可拖动窗口；图标按钮不触发拖动（Windows 走 `WindowControlArea::Drag` 原生拖动） |
| 关闭窗口 | 眼睛图标与 Alt+F4 均只隐藏到托盘，进程继续运行；只有菜单「退出」才结束进程 |
| 窗口位置与缩放 | 主窗口右上角定位，基准 380×310；Windows 锁定客户区宽高比，边缘拖动等比缩放整体 UI（通常 85%–160%，受工作区限制） |
| 完整设置编辑框 | 地址、密码、间隔支持鼠标拖选、Ctrl+A/C/X/V、方向键与 Shift 选区、Home/End、删除/替换、长文本水平滚动与输入法；Tab/Shift+Tab 切换字段 |
| 不透明度滑块 | 在「设置」里拖动 20%–100% 滑块，1% 步长、即时预览、方向键/Home/End 微调；保存确认，取消/Esc/系统关闭恢复初值；仅 Windows 支持整体透明度 |
| 自动维持登录 | 会话过期自动重新登录，最多 2 次；密码错误立即停止重试（防设备端 5 次锁定） |
| 两种接口模式 | 自动先试 `reqproc`（F32 Pro / U10L），失败再试 `goform`（U15），成功后记住 |
| 实时折线图 | 内存内 60 点环形缓冲（默认 3 秒一采 ≈ 最近 3 分钟），不落盘 |
| 独立设备详情 | 右键菜单打开详情窗，分组显示频段、信道号 ARFCN、PCI、QCI、CPU/运存、Wi-Fi 与二维码；关闭后停止详情采集，主窗隐藏不影响仍打开的详情窗 |
| 紧凑监控界面 | 蓝色下载／青色上传大数字、双列流量摘要、本月限额进度、60 点速率图；主窗口下沿到图表，不为详情预留空白 |
| 低占用 | 1 条后台轮询线程 + GPUI 主线程；核心轮询 3 秒；隐藏到托盘时降频到 ≥10 秒 |

## 使用

1. 在 Actions 页下载 `zteflow-windows`（`zteflow.exe`）或 `zteflow-linux`（`zteflow`）构件。
2. 运行后从系统托盘图标右键 →「设置」。
3. 检查设备地址（默认 `http://192.168.0.1`）与登录密码（默认 `admin`），有需要时修改并保存。
4. 左键托盘图标打开主窗口查看流量。
5. 主窗口内右键（或托盘图标右键）可打开设备详情、刷新、设置、切换置顶或退出；不透明度在「设置」中调节。

> UI 改版方案与验证记录见 [UI 改版方案 v2](docs/ZteFlow-UI改版方案-v2.md)。ARFCN 是信道号，不等于 MHz 频率；PCI 是物理小区标识，不等于完整小区 ID。当前没有可靠频率字段，详情中明确显示“未获取”。

> 密码仅保存在进程内存中，不写入磁盘。

## 从源码构建

```sh
git clone https://github.com/bcmdy/zteflow.git
cd zteflow
cargo build --release
# Linux 需要 GPUI 的系统依赖：
#   sudo apt install build-essential pkg-config libfontconfig-dev #     libwayland-dev libxkbcommon-dev libxcb1-dev libxkbcommon-x11-dev libvulkan1
```

## 开发与测试

```sh
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

测试覆盖：字段解析与单位换算、限额百分比、频段/QCI/WiFi 密码解析、60 点环形缓冲、
退避时序、菜单定义的一致性与 ID 往返映射，以及用本地 mock HTTP server 验证两种接口模式、
会话过期自动重登与防锁保护。

## 项目结构

```text
src/
├── lib.rs        # 库目标（供集成测试引用）
├── main.rs       # GUI 组装：主窗口、正文图标按钮、右键菜单、设置窗口
├── ui.rs         # 统一配色、速率数字组件与独立设备详情窗口
├── input.rs      # 标准文本输入处理、选区/光标、剪贴板与密码遮罩
├── menu.rs       # 统一菜单定义：托盘与窗口共用同一套条目与动作
├── platform.rs   # 平台能力：置顶、显示/隐藏（Windows 实现，其它平台降级）
├── device.rs     # ureq 客户端：两种接口模式、登录/重登、折叠区按需字段
├── parse.rs      # 纯函数：JSON 解析、单位换算、频段/QCI/系统状态
├── chart.rs      # 内存环形缓冲 + GPUI 自绘折线图
├── model.rs      # 状态模型、后台轮询线程与退避策略
└── tray.rs       # tray-icon 封装：状态色图标、tooltip、原生右键菜单
```

---

<details>
<summary>原始需求与实施文档（存档）</summary>

# ZteFlow — 中兴随身 WiFi 流量监控小工具 需求与实施文档

> 英文项目名：**ZteFlow**（二进制 / 仓库名建议 `zteflow`）
> 目标读者：接手实施的独立会话 / 开发者
> 本文自包含：包含实测的同系列机型差异、真实接口、字段、登录与会话机制、GPUI / GPUI Kit 版本、低占用设计、GitHub Actions CI。
> **实施环境不含 Rust / GPUI，不在本地编译，一切通过 GitHub Actions CI 验证。**

---

## 一、背景与目标

中兴随身 WiFi（中兴微方案）的 Web 后台 `#home` 首页显示实时上下行速率、当前流量、在线时长等。

**痛点**：浏览器后台登录会话会在一段时间后自动过期，页面弹「需要重新登录」并跳回 `index.html`，无法长时间挂着看流量。

**要做的事**：写一个**常驻系统托盘的小工具**，直接轮询设备接口显示流量，自己维持登录态，替代长时间开浏览器。

### 适用设备系列

经本地固件源码核实，中兴微同平台系列设备**共用同一套流量字段与登录语义**：

| 机型 | 固件 `DEVICE` | 接口路径族 | 登录差异 | 已核实 |
|---|---|---|---|---|
| **F32 Pro 双口** | `ufi/mf93d` | `/reqproc/proc_get` + `/reqproc/proc_post`（`com.js`），同时兼容 `/goform/goform_get_cmd_process`（`service.js`）| `goformId=LOGIN`, `password=Base64(pwd)` | ✅ 设备真实备份 |
| **U10L** | `ufi/mf93d` | 与 F32 Pro **完全一致**（`com.js` md5 相同 `e70bc343a64f`）| 同 F32 Pro | ✅ `zxic-smsims-kit/U10L` |
| **U15** | `ufi` | `/goform/goform_get_cmd_process` + `/goform/goform_set_cmd_process`（`service.js`）| 同 F32 Pro，另多传 `username=Base64(user)`（可空）；还有 `ESIM_LOGIN` | ✅ `zxic-smsims-kit/U15` |

**共同点**（三机型一致，已核实）：

- 登录：`goformId=LOGIN`、`password=Base64(明文)`、`PASSWORD_ENCODE: true`、`MAX_LOGIN_COUNT: 5`
- 登录成功：`result == "0"` 或 `"4"`
- 流量字段：`realtime_tx_thrpt` / `realtime_rx_thrpt` / `realtime_tx_bytes` / `realtime_rx_bytes` / `realtime_time` / `monthly_tx_bytes` / `monthly_rx_bytes` / `monthly_time` / `date_month`
- 会话判定：`loginfo == "ok"`
- 协议：纯 HTTP 局域网，无 TLS

### 机型识别（保持简单）

**不要做复杂指纹识别**。用两级即可：

1. 用户可在设置里选「接口模式：自动 / reqproc / goform」。
2. 自动模式：先试 A（`/reqproc/proc_post` 登录 + `/reqproc/proc_get` 取数），失败再试 B（`/goform/goform_set_cmd_process` + `/goform/goform_get_cmd_process`）。成功后记住模式，后续沿用。

> 实质只有「两种接口模式」，不需要按型号建表或解析 `model_name`。

### GitHub 同类项目调研（2026-12-28 实查）

搜了 GitHub 上 `zte mifi`、`/reqproc/proc_get`、`realtime_tx_thrpt`、`goform_get_cmd_process` 等关键词，结论：

**没有可直接拿来用的「桌面流量监控小工具」**，但有几个值得参考的现成实现：

| 项目 | 语言 | 说明 | 对本项目的价值 |
|---|---|---|---|
| [LeeNut-Code/plery-cli](https://github.com/LeeNut-Code/plery-cli) | Python 3.13（单文件、零依赖） | 针对中兴风格 `/reqproc` API 的 CLI，含 `login`（Base64 密码）、`status`、`traffic`（月流量 + 在线时长）、`raw` 透传 | **最有参考价值**：证实 `/reqproc/proc_get` + Base64 登录 + 流量字段在同系列设备通用 |
| [matlesz/mf971v-dashboard](https://github.com/matlesz/mf971v-dashboard) | Go | ZTE MF971V 设备端只读状态面板（静态 Go 二进制 + 内嵌 UI，ARMv7） | 低占用静态二进制思路可参考；但跑在设备端，不是 PC 桌面工具 |
| [riuzenn/zte-4g-portable-wifi-advanced-webui](https://github.com/riuzenn/zte-4g-portable-wifi-advanced-webui) | HTML | 中兴 4G 随身 WiFi 全功能 WebUI | 侧面印证同系列设备共享中兴 Web API |
| [tonyrav3n/mifi-sms-manager](https://github.com/tonyrav3n/mifi-sms-manager) | Python | ZTE MF935 短信管理 | 同系列 API 参考，非流量监控 |

**结论**：现有项目都是 CLI 或设备端 Web 面板，没有「PC 系统托盘常驻 + 自动维持登录 + 低占用」的现成实现 → **ZteFlow 有明确空白可填**。

语言不强制 Rust；当前需求仍以 Rust + GPUI 为主，理由是单文件静态二进制、无解释器、常驻内存最低。**严禁 Electron / WebView 类重型栈**。若 GPUI 在 CI 上难以通过，实施者可说明并给出替代方案，但不得擅自改重型框架。

### 核心约束（按优先级）

| 优先级 | 约束 |
|---|---|
| **1（最高）** | **低占用**：常驻系统托盘，内存 / CPU / 网络都要极省 |
| 2 | 简单：默认只显示核心流量，更多设备信息折叠按需展开 |
| 3 | 适配一个系列（F32 Pro / U10L / U15 及同平台中兴微设备），机型识别简单 |
| 4 | 能自己维持登录态，长时间运行不因会话过期中断 |
| 5 | 用 Rust + GPUI（可用 GPUI Kit），仅 GitHub Actions CI 验证 |

---

## 二、设备接口规格（已核实）

### 2.1 设备与网络

| 项目 | 值 |
|---|---|
| 默认地址 | `http://192.168.0.1`（允许用户改） |
| 首页路由 | `#home`；流量统计页 `#traffic_statistics` |
| 协议 | 纯 HTTP，无 TLS |
| 登录开关 | `config.js`: `HAS_LOGIN: true`, `PASSWORD_ENCODE: true`, `MAX_LOGIN_COUNT: 5`, `defaultRoute: "#login"`, `WIFI_SUPPORT_QR_CODE: true` |

### 2.2 两种接口模式（系列适配的关键）

**模式 A — `reqproc`（F32 Pro / U10L 主链路，推荐默认）**

```
登录：POST /reqproc/proc_post
      isTest=false&goformId=LOGIN&password=<Base64(明文密码)>

数据：GET  /reqproc/proc_get?multi_data=1&cmd=<逗号分隔字段>
```

**模式 B — `goform`（U15 主链路；F32 Pro / U10L 美化版 `f32_home.js` 也用）**

```
登录：POST /goform/goform_set_cmd_process
      isTest=false&goformId=LOGIN&password=<Base64(明文密码)>
      （U15 还带 username=<Base64(用户名)>，可留空字符串）

数据：GET  /goform/goform_get_cmd_process?multi_data=1&cmd=<逗号分隔字段>
```

自动模式先试 A，失败再试 B；成功后记住模式。两种模式的数据字段名**完全相同**。

### 2.3 接口字段清单

#### 2.3.1 流量与状态（核心轮询，精简 11 字段）

```
ppp_status,loginfo,realtime_tx_thrpt,realtime_rx_thrpt,
realtime_tx_bytes,realtime_rx_bytes,realtime_time,
monthly_tx_bytes,monthly_rx_bytes,monthly_time,date_month
```

| 接口原始字段 | `#home` / `#traffic_statistics` 展示 | 说明 |
|---|---|---|
| `realtime_tx_thrpt` | 实时上行 | 字节/秒（原厂网页先 ×8 后按比特速率显示） |
| `realtime_rx_thrpt` | 实时下行 | 字节/秒（原厂网页先 ×8 后按比特速率显示） |
| `realtime_tx_bytes` | 本次上传 | 字节 |
| `realtime_rx_bytes` | 本次下载 | 字节 |
| `realtime_time` | 本次在线时长 | 秒 |
| `monthly_tx_bytes` | 本月上传 | 字节 |
| `monthly_rx_bytes` | 本月下载 | 字节 |
| `monthly_time` | 本月在线时长 | 秒 |
| `date_month` | 月份 | — |
| `ppp_status` | 连接状态 | `ppp_connected` 等 |
| `loginfo` | 会话判定 | `"ok"` = 已登录，其它 = 会话过期 |

计算规则（与 `home.js` / `traffic_statistics.js` 一致）：

```text
本次总流量 = currentReceived + currentSent
本月总流量 = monthlyReceived + monthlySent
在线时长   = currentConnectedTime
```

空字符串按 `0` 处理。累计流量按 1024 进制 B / KB / MB / GB 显示（与网页一致）；**实时速率按原厂网页算法显示**：

```text
固件 realtime_tx_thrpt / realtime_rx_thrpt = 字节/秒
原厂 transUnit(rate, true) → getDisplayVolume1(v, true)：
    v = v × 8                         // 先换算成比特/秒
    依次尝试 Tb/s、Gb/s、Mb/s、Kb/s（1024 进制），当前单位数值 < 0.5 则退回更小单位
    四舍五入保留最多两位小数，单位 b/s、Kb/s、Mb/s、Gb/s、Tb/s
例：固件上报 1024（字节/秒）→ 8192 bit/s → 网页显示 8 Kb/s
```

ZteFlow 的速率数字、托盘 tooltip 与折线图纵轴统一使用上述比特速率（`parse::to_bits_per_sec` / `format_rate`），
所以界面数值与网页显示一致；`tx_bytes` / `rx_bytes` / `monthly_*_bytes` 等累计流量仍是原始字节值，不做换算。
折线图纵轴用 `chart::nice_rate_axis_max` 按同样的比特单位取整洁刻度（如上限 `20 Kb/s`、中点 `10 Kb/s`），
不再使用旧的十进制取整，避免出现 `19.53 Kb/s` 这类刻度。

**`#traffic_statistics` 流量统计部分可参考的额外字段**（限额提示，可选）：

```
data_volume_limit_switch, data_volume_limit_unit, data_volume_limit_size,
data_volume_alert_percent, limitVolumeType, limitVolumePercent, limitDataMonth
```

用于显示「本月已用 xx / 上限 xx（xx%）」和剩余流量/时长；若设备未开启限额则隐藏。`traffic_statistics.js` 里 `dataUsed` / `dataLeft` / `dataMonthly` 的计算逻辑照搬即可。

#### 2.3.2 折叠区字段（仅展开时请求，按需拉取）

| 展示项 | 来源 | 说明 |
|---|---|---|
| **网络名称（SSID）** | `SSID1`（与流量字段同接口一起取，零额外成本）| `#home` `hm_ssid` |
| **CPU 占用** | `GET /sysstat.json` → `cpu`（%）| `f32_home.js` `loadSys()`，5 秒一次 |
| **运存占用** | `GET /sysstat.json` → `mem`（%）| 同上，`memtotal`/`memavail` 可选 |
| **当前驻网频段** | `:9090` atweb `bridge.get('GET_LOCK_CELL')` → 正则 `"band"\s*:\s*"?([0-9]+)"?` → `B<n>` | `f32_home.js` `pollBand()`，12 秒一次；ARFCN/PCI 可选 |
| **QCI** | `:9090` atweb，依次尝试 `AT+CGEQOSRDP=1`、`AT+CGEQOSRDP?`、`AT+ZQCI?`、`AT+CGEQREQ=1`、`AT+CGEQOS=1` → 解析 `qci` | `f32_home.js` `pollQos()`，60 秒一次；失败时退避 5 分钟 |
| **WiFi 密码** | `WPAPSK1_encode`（`PASSWORD_ENCODE: true` 时 Base64 解码）或 `WPAPSK1` | `com.js` `fM()`；需要额外请求 `WPAPSK1_encode` 字段 |
| **二维码** | `GET /pic/qrcode_ssid_wifikey.png` | `#home` `qrcode_ssid1`，携带 `?_=<timestamp>` 防缓存；显示条件 `WIFI_SUPPORT_QR_CODE: true` |

**重要设计约束**：

- **折叠区默认不请求**：CPU / 频段 / QCI / WiFi 密码 / 二维码只在用户点击展开时才开始拉取，折叠后停止轮询。这是低占用的关键。
- **AT 桥（`:9090`）只用于频段/QCI**：与主接口 `:80` 不同，需要 iframe + postMessage 或HTTP 直调 `atweb`。
  - 若实现成本过高，可**降级显示 `--`**，不影响核心流量功能。实施者应优先尝试直接 HTTP：
    `GET http://<host>:9090/goform/goform_get_cmd_process?cmd=GET_LOCK_CELL`（或 `EXECUTE_AT_COMMAND&at_cmd=...`），
    具体以设备实测为准；**设备离线期间无法验证，CI 只测解析纯函数**。
- **二维码图片**：仅需在展开时按需 `GET /pic/qrcode_ssid_wifikey.png`，用 `image` crate 解码为 RGBA 后交给 GPUI 渲染；也可先在折叠区放一个「打开后台二维码页」链接作为降级。

### 2.4 会话过期机制（本工具要解决的问题）

来自 `login.js` `gotoLogin()`：

```js
function a() {
  if (window.location.hash != f.defaultRoute && ... ) {
    if (!manualLogout && lastLoginStatus == "1") {
      manualLogout = false;
      lastLoginStatus = "UNREAL";
      showAlert("need_login_again", function () { window.location = "index.html" });
    } else { window.location = "index.html"; }
  }
}
```

- 前端轮询 `loginfo`；一旦不是 `"ok"` 就认为会话失效，弹「需要重新登录」并跳登录页。
- **工具对策**：每次请求都带 `loginfo`；发现 `loginfo != "ok"`（或 HTTP 401/返回空）时，自动重新执行一次 `LOGIN`，然后重试数据请求一次。
- **防锁保护**：`MAX_LOGIN_COUNT = 5`，连续失败 5 次会锁定 300 秒（`login_lock_time`）。
  → 登录失败立即停止自动重登并提示用户，**绝不循环重试**。
- Cookie 处理：HTTP 客户端启用 cookie jar；同时按 `loginfo` 判定，两种都兼容。

### 2.5 参考实现（原厂 `#home` 与 `#traffic_statistics`）

- `home.js` 每秒 `addInterval(b(q), 1000)` 刷新流量数字
- `traffic_statistics.js` 每秒刷新，展示「本次 / 本月」的上传、下载、总流量、在线时长，以及限额百分比
- `f32_home.js` 里 CPU/内存 5 秒、频段 12 秒、QoS 60 秒

> **本工具核心轮询默认 3 秒即可**，这是低占用的关键。

---

## 三、功能需求

### 3.1 系统托盘（必需）

| 行为 | 说明 |
|---|---|
| 启动后 | 常驻系统托盘，**默认不弹主窗口** |
| 托盘图标 | 显示简洁状态色（绿=在线 / 黄=重登中 / 红=离线或认证失败），可选 tooltip 显示一行摘要（↑/↓ 速率 + 本次流量）|
| 左键点击托盘 | 切换主窗口显示 / 隐藏 |
| 右键菜单 | 「显示/隐藏窗口」「刷新」「设置」「退出」 |
| 关闭窗口 | 仅隐藏到托盘，**不退出进程**；只有「退出」才真正结束 |
| 跨平台 | Windows（推荐 `tray-icon` crate）、Linux（StatusNotifier / AppIndicator，是否需要支持由实施者视 CI 依赖决定；若 Linux 依赖过重，可仅保证 Windows 托盘 + Linux 编译通过）|

> **低占用提示**：托盘图标用静态小图标 + 状态色变化，不要动态重绘速率数字到图标上（避免每秒贴图开销）。

### 3.2 主窗口（简单）

默认窗口约 `360 × 260`，**默认展开只显示核心流量 + 折线图**：

```text
┌──────────────────────────────────────┐
│  ZteFlow                    ● 在线   │
├──────────────────────────────────────┤
│  ↑ 实时上行       1.2 Kb/s           │
│  ↓ 实时下行       8.4 Mb/s           │
│  本次流量         1.23 GB            │
│  在线时长         02:34:11           │
│  本月流量         18.7 GB (36%)      │  ← 限额开启时显示百分比
├──────────────────────────────────────┤
│  ┌──────────── 折线图 ────────────┐  │  ← 实时速率折线（见 3.3）
│  │  ╱╲    ╱╲                     │  │
│  │ ╱  ╲╱    ╲___                 │  │
│  └──────────────────────────────┘  │
├──────────────────────────────────────┤
│  ▸ 设备详情                         │  ← 折叠区，点击展开
│  [设置]  间隔 3s   自动              │
└──────────────────────────────────────┘
```

展开「设备详情」后显示（**全部为折叠内容**）：

```text
  当前驻网频段    B3 · ARFCN 1650 · PCI 123
  QCI             9
  CPU 占用        12%
  运存占用        46%
  网络名称        MyWiFi_5G
  WiFi 密码       ********   [显示/隐藏]
  二维码          [图片]
```

- 折叠区展开时才开始轮询这些字段；折叠后停止轮询。
- WiFi 密码默认打码，点击「显示」才明文展示。
- 状态色点：绿色 = 在线且登录正常；黄色 = 会话重登中；红色 = 离线 / 认证失败。

### 3.3 折线图（不是历史曲线）

**明确区分**：

| 概念 | 是否做 |
|---|---|
| **实时速率折线图**（最近 N 秒的上行/下行速率走势，内存环形缓冲，窗口关闭即清空）| ✅ **做** |
| 历史曲线 / 历史记录 / 落盘统计 / 按天按月图表 | ❌ **不做** |

实现约束：

- 只保留**内存中的最近 60 个采样点**（默认 3 秒一采样 ≈ 最近 3 分钟），不写磁盘、不建数据库。
- 两条线：上行、下行，颜色区分（如蓝=下行、橙=上行）。
- 用 GPUI 自绘（`paint` / `Canvas` 或 `Svg` 路径），**不引入图表库 / eCharts / plotters 等重依赖**。
- 纵轴自动按当前最大值缩放，横轴固定窗口；可不显示刻度，只显示简单网格线。
- 采样值与纵轴刻度统一使用原厂比特速率单位（b/s、Kb/s、Mb/s、Gb/s、Tb/s）；纵轴上限按 `1/2/4/5/8 × 10ᵏ` 取整，保证上限与中点标签都是整洁值（空图为 `1 Kb/s`）。
- 窗口隐藏或折叠时不推进采样（省 CPU）。

### 3.4 其它必需功能

1. 启动后自动登录设备（地址 + 密码由用户提供；可选「接口模式：自动 / reqproc / goform」）。
2. 会话过期自动重登（带防锁保护，见 2.4）。
3. 可配置：设备地址（默认 `http://192.168.0.1`）、密码、轮询间隔（默认 3 秒，范围 1–30 秒）、接口模式。
4. 密码处理：推荐仅在启动时输入，仅存内存，不落盘；若需要记住密码，存用户配置文件（mode 0600）并在 UI 注明风险。

### 3.5 明确不做（控制复杂度与占用）

- ❌ 历史曲线 / 历史数据落盘 / 数据库 / 统计报表
- ❌ 多设备管理
- ❌ 断网/连接按钮、改 WiFi 密码、拉黑设备等写操作（除 LOGIN 外全部只读）
- ❌ 复杂机型指纹识别（只做两种接口模式自动探测）
- ❌ 图表库、tokio、reqwest、Electron / WebView

---

## 四、低占用设计（最重要的需求）

### 4.1 依赖选型

| 用途 | 选型 | 理由 |
|---|---|---|
| UI | **`gpui` + `gpui_platform`**（极简档，推荐） | 不拉 GPUI Kit 的 component / assets / tree-sitter，编译产物与内存最小 |
| UI（可选） | `gpui-kit = { version = "1", default-features = false, features = ["gpui-pre", "x11"] }` | 若需要现成控件；**不要开 `component` / `assets` 默认 feature** |
| 系统托盘 | `tray-icon`（跨平台，Windows/Linux/macOS） | 轻量，仅托盘图标与菜单 |
| HTTP | **`ureq`**（阻塞式，无 tokio） | 无 async runtime，单线程同步请求，无额外线程池 |
| 序列化 | `serde_json`（可选）或手写小解析 | 只需解析十几个字段 |
| Base64 | `base64` crate（或 20 行手写） | 仅登录 / WiFi 密码解码用 |
| 二维码图片（可选） | `image`（仅展开时解码 PNG） | 若降级为打开链接则不需要 |

**不要引入**：`tokio`、`reqwest`、`gpui-component`、`gpui-kit-assets`、`tree-sitter-*`、`inspector`、`hot-reload`、`profiler`、`plotters`、图表库、Electron / WebView。

### 4.2 轮询策略

| 项 | 值 |
|---|---|
| 核心轮询间隔 | **3 秒**（可配 1–30 秒） |
| 折线图采样 | 与核心轮询同步，内存环形缓冲 60 点 |
| 折叠区（SSID / CPU / 频段 / QCI / WiFi 密码 / 二维码） | 仅展开时拉取；CPU 5 秒、频段 12 秒、QCI 60 秒（与 `f32_home.js` 对齐）；折叠后停止 |
| 窗口隐藏到托盘 | 核心轮询降频到 10 秒或暂停（推荐降频，托盘 tooltip 仍可更新摘要；实现成本过高可直接沿用 3 秒）|
| HTTP 超时 | 连接 2s、读 3s（局域网，不要用默认 30s） |
| 失败退避 | 连续失败 1→2→4→8→最大15 秒，成功后恢复 |
| 重登限制 | 会话过期后最多自动重登 2 次；返回密码错误/锁定则停止并提示 |

### 4.3 编译配置（release 体积与内存）

```toml
# Cargo.toml
[profile.release]
opt-level = "z"      # 优化体积
lto = true           # 链接期优化
codegen-units = 1
strip = true         # 去符号
panic = "abort"      # 去掉 unwind 表
```

### 4.4 量化目标（CI 无法测运行时，作为设计约束）

| 指标 | 目标 |
|---|---|
| 常驻内存（RSS） | < 25 MB（含托盘 + 折线图） |
| 空闲 CPU | < 0.5% |
| 轮询网络流量 | 核心每次请求 < 300 B，3 秒一次 ≈ 100 B/s |
| Release 二进制 | < 4 MB（Windows / Linux） |
| 后台线程 | 尽量 1–2 条（GPUI 主线程 + 轮询线程） |

### 4.5 轮询实现方式

用**一个独立后台线程**做阻塞式 `ureq` 请求，通过 channel 把采样结果发回 GPUI UI 线程，再用 `cx.notify()` 触发重绘。

- 不要在 `render()` 里发网络请求
- 不要在 UI 线程做阻塞 I/O
- 折线图数据用固定长度数组 `[Option<Sample>; 60]`（无堆增长）
- 轮询线程在「退出」时干净退出（用 `AtomicBool` 或 channel 断开信号）

---

## 五、GPUI / GPUI Kit 版本信息（2026-12-28 实查）

### 5.1 crates.io 现状

| crate | 最新版本 | 发布时间 | Edition | 说明 |
|---|---|---|---|---|
| `gpui` | **0.3.0** | 2026-12-09 | 2024 | Zed 官方独立版，Apache-2.0 |
| `gpui-kit` | **1.2.0** | 2026-12-28 | 2024 | 一站式封装（GPUI + platform + base + component + assets）|

> GPUI 是 pre-1.0，API 可能破坏性变更；**锁定具体版本**，不要写 `gpui = "*"`。
> GPUI 无 MSRV 保证，跟踪最新 stable Rust；CI 用 `dtolnay/rust-toolchain@stable`。

### 5.2 极简档依赖（推荐，最低占用）

```toml
[dependencies]
gpui = "=0.3.0"
gpui_platform = { version = "=0.3.0", features = ["x11"] }  # Linux CI 用；Windows 无需额外 feature
tray-icon = "0.20"
ureq = { version = "2", default-features = false, features = ["tls"] }  # 若只 http 可再精简
base64 = "0.22"
serde_json = "1"
```

> 注：`gpui_platform` 版本号请以 crates.io 上与 `gpui` 的对应关系为准；若 `gpui-kit 1.2.0` 的 `gpui-pre` 已统一拉齐版本，直接用 `gpui-kit` 更省事，见 5.3。

### 5.3 GPUI Kit 档（可选，代码更简洁）

```toml
[dependencies]
gpui-kit = { version = "=1.2.0", default-features = false, features = ["gpui-pre", "x11"] }
tray-icon = "0.20"
ureq = "2"
base64 = "0.22"
```

`gpui-kit` 的 `gpui-pre` feature 会自动带上匹配版本的 `gpui` / `gpui_platform` / `gpui-base`；`use gpui_kit::*;` 即包含 GPUI 全部类型。

启动模板（来自官方 README）：

```rust
use gpui_kit::*;

struct TrafficApp { /* ... */ }

impl Render for TrafficApp {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child("...")
    }
}

fn main() {
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| TrafficApp {}))
            .detach_and_log_err(cx);
    });
}
```

**若追求最低占用，优先 5.2 极简档**；5.3 仅作为编译困难时的备选。

### 5.4 官方参考链接

- GPUI 文档：https://gpui.rs/docs/
- 安装与系统依赖：https://gpui.rs/docs/installation/
- Linux 系统依赖：https://gpui.rs/docs/platforms/linux/
- 示例 `hello_world.rs`：https://github.com/zed-industries/gpui/tree/main/crates/gpui/examples
- GPUI Kit README：https://gpui-kit.com / https://github.com/longbridge/gpui-kit
- tray-icon：https://crates.io/crates/tray-icon

---

## 六、GitHub Actions CI（唯一验证途径）

### 6.1 CI 约束

| 项 | 说明 |
|---|---|
| Runner | `ubuntu-latest` |
| 系统依赖 | 必须先 apt 安装 GPUI Linux 依赖（见 6.2） |
| 可运行内容 | `cargo fmt --check`、`cargo clippy -- -D warnings`、`cargo test`、`cargo build --release` |
| **不可运行** | `cargo run`（无显示服务器，无法开窗 / 托盘；不要试图在 CI 启动 GUI） |
| 测试策略 | 把「字段解析 / 单位换算 / 登录参数构造 / 两种接口模式选择 / 折线图环形缓冲」做成纯函数，写单元测试；HTTP 交互用本地 mock server 做集成测试（可选） |

### 6.2 `.github/workflows/ci.yml` 参考

```yaml
name: CI

on:
  push:
  pull_request:
  workflow_dispatch:

jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4

      - name: Install Linux system dependencies for GPUI / tray
        run: |
          sudo apt-get update
          sudo apt-get install -y \
            build-essential pkg-config libfontconfig-dev \
            libwayland-dev libxkbcommon-dev libxcb1-dev \
            libxkbcommon-x11-dev libvulkan1 \
            libayatana-appindicator3-dev libgtk-3-dev

      - name: Install Rust stable
        uses: dtolnay/rust-toolchain@stable
        with:
          components: rustfmt, clippy

      - uses: Swatinem/rust-cache@v2

      - name: Check format
        run: cargo fmt --all -- --check

      - name: Clippy
        run: cargo clippy --all-targets -- -D warnings

      - name: Unit tests
        run: cargo test --all-targets

      - name: Release build
        run: cargo build --release

      - name: Upload artifact
        uses: actions/upload-artifact@v4
        with:
          name: zteflow-linux
          path: target/release/zteflow
          retention-days: 14
```

> 若使用 GPUI 0.3.0 README 中提到的 Linux 补丁（`calloop` / `khronos-egl`），按需在根 `Cargo.toml` 加 `[patch.crates-io]`；先不加，CI 报对应错误再加。

### 6.3 Windows 构建（可选）

另加一个 `windows-latest` job，只跑 `cargo build --release`（GitHub runner 已自带 MSVC C++ build tools）。不强制。

---

## 七、建议代码结构

```text
zteflow/
├── Cargo.toml
├── .github/workflows/ci.yml
├── src/
│   ├── main.rs          # GPUI 启动、托盘初始化、窗口显示/隐藏
│   ├── device.rs        # HTTP 客户端：两种接口模式、login()、fetch_status()、折叠区按需字段、会话过期重登
│   ├── parse.rs         # 纯函数：解析 JSON、单位换算、字段映射、频段/QCI/CPU 解析（重点单测）
│   ├── chart.rs         # 内存环形缓冲 [Option<Sample>; 60] + GPUI 折线绘制
│   ├── tray.rs          # tray-icon 封装：状态色、tooltip、右键菜单
│   └── model.rs         # 状态结构、轮询线程与 channel、折叠区开关
└── tests/
    ├── parse_tests.rs   # 单元测试 + mock 响应
    └── chart_tests.rs   # 环形缓冲单测
```

### 7.1 `parse.rs` 单测应覆盖

| 用例 | 输入 | 期望 |
|---|---|---|
| 正常响应 | `realtime_tx_thrpt:"1024", realtime_rx_thrpt:"2048", ...` | 上行 8 Kb/s、下行 16 Kb/s（原厂 transUnit 按比特速率显示） |
| 空字符串字段 | `realtime_tx_bytes:""` | 按 0 处理，不 panic |
| 本次总流量 | `currentReceived:1000, currentSent:500` | 1500 B |
| 本月总流量 | `monthlyReceived:..., monthlySent:...` | 两者相加 |
| 在线时长 | `realtime_time:"3661"` | `01:01:01` |
| 会话过期 | `loginfo:""` 或缺失 | 返回 `SessionExpired` |
| 离线 | `ppp_status:"ppp_disconnected"` | 显示离线，速率归零 |
| 模式 A/B 解析一致 | 同一份 JSON 走两种路径的解析器 | 结果完全一致 |
| 频段解析 | `GET_LOCK_CELL` 返回含 `"band":3` | `B3` |
| QCI 解析 | `AT+CGEQOSRDP=1` 返回含 `+CGEQOS: ... ,9,...` | `QCI=9` |
| CPU/内存解析 | `/sysstat.json` `{"cpu":12,"mem":46}` | `12%` / `46%` |
| WiFi 密码解码 | `WPAPSK1_encode` = Base64("mypassword") | `mypassword` |
| 限额百分比 | `monthlyTraffic / limitDataMonth` | 正确百分比文本 |

### 7.2 图表环形缓冲单测

| 用例 | 期望 |
|---|---|
| 空缓冲 | 不 panic，绘制空白网格 |
| 推入 1~60 个点 | 按序保留 |
| 推入 61~100 个点 | 自动丢弃最旧，长度恒为 60 |
| 全 0 速率 | 纵轴上限至少 `1 Kb/s`，避免除零且标签整洁 |
| 比特速率刻度 | 固件 1024 B/s → 采样 8192 bit/s；实测 16384 bit/s → 纵轴上限 `20 Kb/s`、中点 `10 Kb/s` |

### 7.3 `device.rs` 请求封装要点

```text
const DEFAULT_BASE: &str = "http://192.168.0.1";

enum ApiMode { Auto, Reqproc, Goform }

fn login(base: &str, mode: ApiMode, password: &str) -> Result<LoginOk, DeviceError> {
    // Auto: 先试 A（/reqproc/proc_post），失败再试 B（/goform/goform_set_cmd_process）
    // A/B 参数：isTest=false&goformId=LOGIN&password=<base64(password)>
    //   模式 B（U15）可额外带 username=<base64("")>，不带也兼容
    // result in {"0","4"} => ok，否则 => error（不自动重试）
}

fn fetch_core(base: &str, mode: ApiMode) -> Result<Status, DeviceError> {
    // A: GET {base}/reqproc/proc_get?multi_data=1&cmd=<2.3.1 精简字段>
    // B: GET {base}/goform/goform_get_cmd_process?multi_data=1&cmd=<同上>
    // 检查 loginfo=="ok"，否则 SessionExpired
}

fn fetch_details(base: &str, mode: ApiMode) -> Details {
    // 仅折叠区展开时调用
    // SSID1: 与主字段合并或单独一次请求
    // WPAPSK1_encode: Base64 解码
    // /sysstat.json: cpu, mem
    // :9090 atweb: GET_LOCK_CELL / QCI（失败降级为 "--"）
    // /pic/qrcode_ssid_wifikey.png: 图片字节
}

fn poll_once(...) -> Result<Status, DeviceError> {
    match fetch_core(...) {
        Err(SessionExpired) => { login(...)?; fetch_core(...) }
        other => other,
    }
}
```

---

## 八、验收标准

| # | 标准 |
|---|---|
| 1 | GitHub Actions `ubuntu-latest` 上 `cargo fmt --check` / `clippy -D warnings` / `cargo test` / `cargo build --release` 全部通过 |
| 2 | Release 二进制体积 < 4 MB，依赖树中**不含** tokio、reqwest、tree-sitter、gpui-component、plotters、Electron |
| 3 | 单元测试覆盖 7.1 与 7.2 全部用例，且两种接口模式（reqproc / goform）均有 mock 测试 |
| 4 | 代码中核心轮询默认间隔 3 秒，HTTP 超时 ≤ 3 秒；折线图仅内存 60 点，不落盘 |
| 5 | 会话过期自动重登，且登录失败不无限重试（防 5 次锁定） |
| 6 | 请求字段严格限定为 2.3 的精简列表；折叠区字段仅展开时请求 |
| 7 | 系统托盘常驻，关闭窗口只隐藏不退出；托盘左键切换窗口、右键含「退出」 |
| 8 | 不修改设备任何配置，不写设备文件（只读接口 + LOGIN） |
| 9 | 编译产物 `zteflow` 作为 Artifact 上传 |

---

## 九、给实施会话的注意事项

1. **不要在本地尝试编译**（本机无 Rust / GPUI）；所有验证交给 GitHub Actions。
2. GPUI 0.3.0 与 gpui-kit 1.2.0 都很新，API 以 docs.rs / crate README 为准；若 `gpui_platform` 单独版本对不上，直接用 `gpui-kit 1.2.0` 的 `gpui-pre` feature 统一拉齐。
3. 设备当前离线，**无法实测真机**；所有接口契约以本文档第二节为准（均来自设备真实备份与三机型固件源码）。
4. 最小可用优先：先把「登录 + 拉核心数据 + 托盘 + 折线图 + CI 通过」跑通，再补自动重登、折叠区与设置面板。
5. 若 CI 因 GPUI / tray-icon 的 Linux 系统库缺失而失败，对照第六节 apt 列表补齐；若仍失败，按 GPUI README 添加 `[patch.crates-io]` 的 `calloop` / `khronos-egl`。
6. 系列适配的关键只有两点：**接口模式 A/B** 与 **共享的流量字段**；不要为具体机型写 if-else，用模式枚举解决。
7. 折叠区的 AT 桥（频段/QCI）与二维码渲染若实现成本过高，可先降级显示 `--` 或打开链接，不阻塞核心功能交付。
8. 提交前确认 `.gitignore` 忽略 `target/`。

---

## 附：信息溯源（供需要复核时查证）

| 内容 | 本地文件 |
|---|---|
| `#home` 路由 | `D:\WIFI\F32Pro美化后台短信转发改造\payload\etc_ro\web\js\config\ufi\mf93d\menu.js` |
| `#home` 页面绑定 | `...\payload\etc_ro\web\tmpl\home.html` |
| `#traffic_statistics` 页面与统计逻辑 | `D:\WIFI\zxic-smsims-kit\F32pro\stock\web\tmpl\status\traffic_statistics.html` / `js\status\traffic_statistics.js` |
| F32 Pro / U10L `#home` viewmodel 与流量字段映射 | `D:\WIFI\zxic-smsims-kit\{F32pro,U10L}\stock\web\js\{home,com}.js` |
| 折叠区 CPU/频段/QCI/SSID/二维码实现 | `D:\WIFI\F32Pro美化后台短信转发改造\payload\etc_ro\web\js\ext\f32_home.js` |
| WiFi 密码 `WPAPSK1_encode` | `...\F32pro\stock\web\js\com.js` `fM()` |
| U15 接口路径与登录 | `D:\WIFI\zxic-smsims-kit\U15\stock\web\js\service.js` |
| 会话过期跳登录 | `...\F32pro\stock\web\js\login.js` `gotoLogin()` |
| `HAS_LOGIN` / `PASSWORD_ENCODE` / `MAX_LOGIN_COUNT` / `WIFI_SUPPORT_QR_CODE` | `...\{F32pro,U10L,U15}\stock\web\js\config\config.js` |

</details>
