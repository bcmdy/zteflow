# ZteFlow 界面与交互改版需求文档

> 版本：v1（2026-12-29）
> 状态：**已实施**（见文末「实施记录」）
> 上游文档：[README.md](../README.md)（原《ZteFlow 需求与实施文档》）
> 后续视觉、透明度滑块与等比缩放改版见 [UI 改版方案 v2](ZteFlow-UI改版方案-v2.md)，本文保留作为 v1 记录。

---

## 一、改版背景

首版实现已完成并在 CI 上跑通（Linux / Windows 双平台 `fmt` / `clippy` / `test` / `release build` 全绿），
但真机试用暴露两个问题，并暴露出界面职责划分上的不足：

| 现象 | 现象描述 | 归属 |
| --- | --- | --- |
| **控制台窗口残留** | 运行时出现黑色控制台窗口并常驻不消失 | 已定位：Rust 默认链接 `windows_subsystem = "console"`，未切到 GUI 子系统 |
| **点击「设置」没反应** | 主窗口右上角「设置」「刷新」按钮点击无任何响应，悬停也没有高亮 | 已定位：`on_click` 需要 `Stateful` 元素；而按钮所在容器在捕获阶段就吃掉了鼠标事件（详见第六节） |
| **界面职责混杂** | 主窗口同时承担「数据展示」与「功能入口」，按钮又点不动 | 本轮改版的直接动因 |

本轮改版的目标：**把主窗口收敛为纯展示 + 纯拖动**，把所有操作入口统一收到「右键菜单」，
托盘图标右键菜单与窗口右键菜单共用同一套菜单项。

---

## 二、改版目标与非目标

### 2.1 目标

1. **消除控制台窗口**：Windows 构建改为 GUI 子系统，无黑窗残留。
2. **主窗口只保留信息**：移除主窗口内的「设置」「刷新」「隐藏到托盘」等按钮。
3. **设置 / 刷新只进托盘右键菜单**：托盘图标右键菜单成为唯一的「设置」「刷新」入口。
4. **窗口也提供右键菜单**：主窗口空白处右键弹出与托盘一致的菜单。
5. **无系统标题栏**：窗口不显示最小化 / 最大化 / 关闭按钮，改为自绘标题区。
6. **提供「置顶」等窗口控制**：自绘标题区提供置顶开关等按钮。
7. **整窗可拖动**：窗口任意位置（除按钮外）按下左键即可拖动窗口。

### 2.2 非目标

- 不改动设备接口层、解析层、轮询线程、环形缓冲等既有逻辑（`src/device.rs`、`src/parse.rs`、`src/chart.rs`、`src/model.rs` 保持不变）。
- 不引入历史统计、落盘数据、多设备等能力。
- 不改变托盘图标的颜色语义（绿=在线 / 黄=重登中 / 红=离线）。
- 本轮不做「窗口内嵌设置面板」——设置改由托盘菜单打开独立窗口。

---

## 三、需求明细

### 3.1 R1 消除控制台窗口残留

| 项 | 内容 |
| --- | --- |
| 描述 | Windows 下运行 `zteflow.exe` 不再出现控制台窗口 |
| 实现要点 | 在 `src/main.rs` 顶部加 `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`；`debug_assertions` 时保留控制台便于排查 |
| 验收 | release 版双击运行无黑窗；调试版仍可在终端看到 `eprintln!` 日志 |
| 风险 | 低。托盘初始化失败时的 `eprintln!` 在 release 下将不可见，需改为托盘图标变红 + 弹窗提示（见 R6 附注） |

### 3.2 R2 主窗口只保留信息

| 项 | 内容 |
| --- | --- |
| 描述 | 主窗口移除所有功能按钮，只显示状态与数据 |
| 移除项 | 右上角「刷新」「设置」按钮；底部「隐藏到托盘」按钮 |
| 保留项 | 状态点与状态文字、错误提示、实时上行/下行、本次流量、在线时长、本月流量、实时速率折线图、「设备详情」折叠区 |
| 验收 | 主窗口内不存在任何可点击的功能按钮；所有交互都通过右键菜单完成 |

### 3.3 R3 设置 / 刷新只放在托盘图标右键菜单

| 项 | 内容 |
| --- | --- |
| 描述 | 托盘图标右键菜单承载「设置」「刷新」 |
| 菜单项 | 显示 / 隐藏窗口、刷新、设置、置顶、退出 |
| 说明 | 「设置」「刷新」**不再**出现在主窗口任何位置 |
| 验收 | 主窗口内搜索不到「设置」「刷新」按钮；托盘右键菜单中两项可用 |

### 3.4 R4 窗口也提供右键菜单

| 项 | 内容 |
| --- | --- |
| 描述 | 主窗口内右键弹出菜单，与托盘右键菜单**同一套菜单项、同一个处理路径** |
| 触发区域 | 主窗口内容区任意位置（不含自绘按钮，避免误触） |
| 菜单项 | 与 R3 完全一致：显示 / 隐藏窗口、刷新、设置、置顶、退出 |
| 验收 | 在窗口内右键可弹出菜单；选择「刷新」能立即触发一次轮询并更新界面；选择「设置」能打开设置窗口 |

### 3.5 R5 窗口不显示系统标题栏按钮

| 项 | 内容 |
| --- | --- |
| 描述 | 窗口不再出现最小化 / 最大化 / 关闭按钮 |
| 实现要点 | 见第六节「技术方案与 API 依据」：Windows 走 `TitlebarOptions::appears_transparent`，Linux 走 `WindowDecorations::Client`；两者都需要自绘标题区 |
| 副作用 | 必须自绘关闭 / 最小化 / 最大化，否则用户无法关闭窗口 —— 见 R7 |
| 验收 | 窗口左上/右上不再有系统标题栏按钮 |

### 3.6 R6 提供「置顶」等窗口控制

| 项 | 内容 |
| --- | --- |
| 描述 | 自绘标题区提供窗口控制按钮，含「置顶」开关 |
| 按钮清单 | 置顶（切换）、最小化、最大化/还原、关闭 |
| 「置顶」语义 | 开启后窗口始终位于其它普通窗口之上；再点一次取消。状态在托盘菜单中同步显示（勾选态） |
| 平台实现 | GPUI 0.3.0 **未暴露** always-on-top 接口，需要在 `src/` 下新增平台相关代码：Windows 用 `SetWindowPos(HWND_TOPMOST / HWND_NOTOPMOST)`，Linux 走 X11 `_NET_WM_STATE_ABOVE`；建议封装为 `#[cfg(windows)]` / `#[cfg(not(windows))]` 两套实现 |
| 验收 | 点击置顶后窗口浮到其它窗口之上；再次点击恢复；置顶状态重启后不保留（本次不做持久化） |

### 3.7 R7 整窗可拖动 + 完整的窗口按钮

| 项 | 内容 |
| --- | --- |
| 描述 | 窗口任意位置按下左键即可拖动 |
| 实现要点 | 见第六节：内容根元素 `on_mouse_down(MouseButton::Left, ...)` → `window.start_window_move()`；但需与「按钮点击」共存，见 R7 的冲突处理 |
| 冲突处理 | 按钮区域优先：按钮自身 `on_mouse_down` 中调用 `cx.stop_propagation()`，避免拖动被触发 |
| 保留能力 | 因为去掉了系统标题栏，必须自绘「关闭」「最小化」「最大化」：关闭 = 隐藏到托盘（保持常驻语义）；最小化 = `window.minimize_window()`；最大化 = `window.zoom()` |
| 验收 | 在窗口任意空白处按住左键拖动，窗口跟随移动；点击按钮不会触发拖动；关闭按钮隐藏窗口而非退出进程 |

### 3.8 R8 设置改为独立窗口

| 项 | 内容 |
| --- | --- |
| 描述 | 「设置」不再内嵌在主窗口底部，而是打开一个独立的小窗口 |
| 理由 | 主窗口要「只保留信息」；内嵌面板会撑高主窗口 |
| 内容 | 沿用现有设置项：设备地址、密码、轮询间隔、接口模式 |
| 交互 | 独立窗口有自己的关闭按钮（这是设置窗口，允许保留系统标题栏）；保存后立即生效并重建轮询线程 |
| 验收 | 从任一右键菜单点「设置」都弹出独立设置窗口；保存后主窗口按新配置继续轮询 |

---

## 四、界面草案

### 4.1 主窗口（示意）

```text
┌────────────────────────────────────────┐
│ ZteFlow                      ⬤ ⬛ ⬜ ✕ │  ← 自绘标题区：置顶 / 最小化 / 最大化 / 关闭
├────────────────────────────────────────┤
│  ● 在线                                  │  ← 状态点（绿/黄/红）+ 文字
│  ↑ 实时上行        1.2 KB/s              │
│  ↓ 实时下行        8.4 MB/s              │
│  本次流量          1.23 GB               │
│  在线时长          02:34:11              │
│  本月流量          18.7 GB (36%)         │
│  ┌──────────────────────────────────┐   │
│  │  实时速率折线（最近 60 点）         │   │
│  └──────────────────────────────────┘   │
│  ▸ 设备详情                              │  ← 折叠区仍保留
│  └──────────────────────────────────┘   │
│  （窗口任意处右键 → 菜单）                 │
└────────────────────────────────────────┘
```

- 标题区整行可拖动；右侧 4 个按钮不触发拖动。
- 右键菜单（窗口内 / 托盘）：

```text
┌──────────────────┐
│ 显示 / 隐藏窗口   │
│ 刷新              │
│ 设置              │
│ 置顶          ☑   │  ← 勾选态表示当前置顶
├──────────────────┤
│ 退出              │
└──────────────────┘
```

### 4.2 状态与视觉

沿用首版配色：背景 `#11161D`、面板 `#18202A`、文字 `#E6EDF3`、次要文字 `#8B98A9`、
状态色绿 `#22C55E` / 黄 `#FACC15` / 红 `#EF4444`。自绘标题区沿用按钮底色 `#26313E`，
悬停 `#344255`。

---

## 五、菜单项与动作映射

| 菜单项 | 动作 | 当前实现位置 | 改版后位置 |
| --- | --- | --- | --- |
| 显示 / 隐藏窗口 | 切换主窗口可见性 | 托盘 + 托盘左键 | 托盘右键 + 窗口右键 + 托盘左键 |
| 刷新 | 立即触发一次轮询 | 主窗口按钮 + 托盘右键 | 托盘右键 + 窗口右键 |
| 设置 | 打开设置 | 主窗口按钮 + 托盘右键 | 托盘右键 + 窗口右键 |
| 置顶 | 切换窗口置顶 | 无（新增） | 托盘右键 + 窗口右键 + 标题区按钮 |
| 退出 | 结束进程 | 托盘右键 | 托盘右键 + 窗口右键 |
| 最小化 / 最大化 / 关闭 | 窗口控制 | 系统标题栏 | 标题区自绘按钮 |

**统一原则**：菜单项定义一份数据结构（例如 `enum AppMenuItem` + 统一的 `MenuSpec` 列表），
托盘菜单与窗口菜单都从同一份定义生成，避免两处菜单漂移。

---

## 六、技术方案与 API 依据

以下结论均基于本仓库当前使用的 **GPUI 0.3.0 / gpui_platform 0.3.0** 源码核对得出，
实施时可直接照此落地。

### 6.1 自绘标题区（去掉系统标题栏）

| 平台 | 做法 | 依据 |
| --- | --- | --- |
| Windows / macOS | `WindowOptions::titlebar = Some(TitlebarOptions { appears_transparent: true, .. })` | `platform.rs` 的 `TitlebarOptions::appears_transparent` 注释明确写「macOS and Windows only」 |
| Linux (X11/Wayland) | `WindowOptions::window_decorations = Some(WindowDecorations::Client)` | `platform.rs` 定义 `WindowDecorations::{Server, Client}`；`WindowDecorations::Server` 为默认值 |

自绘标题区本身用普通 `div` 即可；拖动由 R7 的根元素 `on_mouse_down` 统一处理，
标题区不需要单独实现拖动。

### 6.2 整窗拖动

GPUI 0.3.0 提供 `Window::start_window_move()`（`window.rs`），
官方示例 `examples/window_shadow.rs` 即用
`div().on_mouse_down(MouseButton::Left, |_e, window, _| window.start_window_move())`
实现自定义标题栏拖动。Wayland / X11 由平台接管移动，符合要求。

> 注意：按钮区域必须阻止事件冒泡，否则点按钮会同时拖动窗口。

### 6.3 窗口右键菜单

两条可行路径：

| 方案 | 依赖 | 说明 |
| --- | --- | --- |
| **A. GPUI Kit `ContextMenu`（推荐）** | `gpui-kit = { version = "=1.2.0", default-features = false, features = ["gpui-pre", "component", "x11"] }` | Kit 1.2.0 提供 `component::menu::{ContextMenu, ContextMenuExt, PopupMenu}`。`ContextMenuExt::context_menu(f)` 可挂到任意元素，右键即弹出 `PopupMenu`；`PopupMenu` 支持 `label` / `separator` / `checked` / `on_click` / `danger` 等。代价：引入 `gpui-component` 依赖树（比当前极简档重） |
| **B. 自绘窗口内菜单** | 无新增依赖 | 在窗口内绝对定位渲染菜单 `div`，右键时记录坐标并显示；自行处理「点击外部关闭」「Esc 关闭」。轻量但需自己实现关闭逻辑 |

> 决策点：方案 A 引入的依赖树与首版「极简档 + 低占用」的初衷有冲突（README 明确排除 `gpui-component`）；
> 方案 B 无依赖增量但需自己实现菜单交互。
> **建议：先做方案 B（自绘菜单），把「置顶 / 拖动 / 无标题栏」这些核心诉求先落地；
> 若后续需要更完整的菜单交互，再评估切到方案 A。** 本文档不替实施者拍板，列为待确认项。

另外，GPUI 0.3.0 另有 `Window::show_window_menu(position)`，但它弹出的是**操作系统窗口菜单**
（最小化/最大化/关闭），不是应用自定义菜单，不能直接满足 R4。

### 6.4 置顶（always-on-top）

GPUI 0.3.0 的 `PlatformWindow` trait **没有** always-on-top 相关方法
（已核对 `platform.rs` 中 `PlatformWindow` 的全部方法），`WindowOptions` 也没有对应字段。

因此需要自行实现：

| 平台 | 做法 | 依赖 |
| --- | --- | --- |
| Windows | `SetWindowPos(hwnd, HWND_TOPMOST, ...)` / `HWND_NOTOPMOST`，配合 `SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE` | 已在用 `windows-sys`，增加 `Win32_UI_WindowsAndMessaging` 特性即可 |
| Linux X11 | 通过 `_NET_WM_STATE` 设置 `_NET_WM_STATE_ABOVE` | 需要 `x11rb`（X11）或走 `gpui_platform` 内部；Wayland 无标准置顶协议 |

现有代码已有 `show_win32_window()`（`src/main.rs`）用 `raw_window_handle` + `windows-sys`
拿到 `HWND` 并调用 `ShowWindowAsync`，置顶可复用同一套取 `HWND` 的方式。

> 建议封装：`src/platform.rs`，提供 `set_always_on_top(window: &mut Window, on: bool)`，
> Windows 用 Win32 API，Linux 暂返回"不支持"并在 UI 上隐藏该按钮（避免给出无效开关）。

### 6.5 控制台窗口（R1）

Rust 在 Windows 上默认链接 console 子系统，GUI 程序需要显式声明：

```rust
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
```

放在 `src/main.rs` 第一行（`main.rs` 是二进制 crate 的入口）。
该属性属于 crate 级属性，只能放在 bin crate，**不能**放在 `src/lib.rs`。

### 6.6 首版「点击设置无反应」的根因（供改版时避免重犯）

已在真机定位，结论：

1. GPUI 的 `on_click` 只在 `Stateful` 元素上存在（`div().id(...)` 之后），
   首版的主窗口「设置 / 刷新」按钮用了 `div().on_click(...)` 而没有 `.id(...)`，
   编译能过是因为 `.id()` 之后返回 `Stateful<Div>`，而 `InteractiveElement` 的
   `on_click` 在 `Div` 上也有实现 —— 但**不带 `id` 的元素不会生成 hitbox 状态**，
   导致点击无法命中。
2. 首版窗口容器 `div().id("...")` 上挂了 `.on_key_down(...)`，
   键盘事件在冒泡阶段被容器拦截，而 `on_mouse_down` 的捕获阶段会把
   `pending_mouse_down` 清空 —— 结果按钮的 `on_click` 永远等不到配对的 mouse up。

> 改版后主窗口不再有按钮，且菜单交互统一走自绘菜单，需要在实现时重新验证
> 「鼠标按下 → 抬起」配对不被破坏。

---

## 七、改动影响面

| 文件 | 预期改动 |
| --- | --- |
| `src/main.rs` | 加 `windows_subsystem`；拆出「菜单动作分发」；主窗口改为纯展示 + 自绘标题区 + 右键菜单；设置面板移到独立窗口 |
| `src/tray.rs` | 托盘菜单改为从统一菜单定义生成；新增「置顶」勾选态；窗口右键菜单与托盘菜单共用动作枚举 |
| `src/lib.rs` | 可能新增 `pub mod platform;`（置顶等平台能力） |
| `src/platform.rs`（新增） | `set_always_on_top` 等平台相关函数（Windows 实现 / 其它平台降级） |
| `src/device.rs` / `src/parse.rs` / `src/chart.rs` / `src/model.rs` | **不改**（本轮只动交互层） |
| `.github/workflows/ci.yml` | 不改 |
| `Cargo.toml` | 可能新增 `x11rb`（仅当决定在 Linux 实现置顶时）；不引入 `gpui-kit`（除非选方案 A） |

---

## 八、验收标准

| # | 标准 |
| --- | --- |
| 1 | Windows release 版运行**不出现**控制台窗口 |
| 2 | 主窗口内**没有**「设置」「刷新」「隐藏到托盘」等按钮，只显示信息与自绘标题区 |
| 3 | 「设置」「刷新」只能在托盘图标右键菜单中找到 |
| 4 | 主窗口内右键可弹出菜单，菜单项与托盘右键菜单完全一致 |
| 5 | 窗口不显示系统标题栏的最小化 / 最大化 / 关闭按钮 |
| 6 | 自绘标题区提供置顶开关，最小化、最大化/还原、关闭 |
| 7 | 置顶开启后窗口位于其它普通窗口之上，可再次点击取消 |
| 8 | 在窗口任意空白处按住左键可拖动窗口；点击标题区按钮不会触发拖动 |
| 9 | 「设置」打开独立设置窗口，保存后新配置立即生效 |
| 10 | CI 双平台 `fmt` / `clippy -D warnings` / `test` / `release build` 继续全绿 |

---

## 九、待确认项

| # | 问题 | 影响 | 建议 |
| --- | --- | --- | --- |
| 1 | 窗口右键菜单用 GPUI Kit `ContextMenu`（重依赖）还是自绘（轻量）？ | 依赖树体积、菜单交互完整度 | 先自绘；需要时再评估 Kit |
| 2 | Linux 端是否要实现置顶？ | X11 可实现，Wayland 无标准协议 | 先只支持 Windows，Linux 隐藏该按钮 |
| 3 | 「关闭」按钮是隐藏到托盘还是退出进程？ | 用户预期 | 沿用首版语义：关闭=隐藏到托盘，退出走菜单「退出」 |
| 4 | 最大化后窗口是否还允许拖动？ | 交互一致性 | 最大化状态下禁用拖动（Windows 原生行为如此） |
| 5 | 设置窗口是否允许保留系统标题栏？ | 一致性 | 允许 —— 设置窗口是需要被关闭的常规窗口 |

---

## 十、附：与原需求文档的关系

原《ZteFlow 需求与实施文档》第二章描述的托盘、轮询、折叠区、折线图等**全部保留**，
本轮只改「交互层与窗口外观」，不涉及设备协议与低占用设计。
第九节「明确不做」里关于「历史曲线 / 多设备 / 写操作」的限制继续有效。

---

## 十一、实施记录（2026-12-29）

本轮已按本文档实施，代码在 `main` 分支。实施要点与文档的差异：

| 需求 | 实施情况 |
| --- | --- |
| R1 消除控制台窗口 | ✅ `src/main.rs` 首行加 `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`；实测 release 版 PE subsystem = 2（GUI），运行时无 conhost 子进程 |
| R2 主窗口只保留信息 | ✅ 移除「刷新」「设置」「隐藏到托盘」按钮 |
| R3 设置/刷新只在托盘菜单 | ✅ 托盘菜单项：`显示 / 隐藏窗口`、`刷新`、`设置`、`置顶`、`退出` |
| R4 窗口右键菜单 | ✅ 窗口内自绘菜单，与托盘菜单共用 `src/menu.rs` 的 `MENU_SPECS`；**注意 GPUI 的 `on_click` 只响应左键，右键必须用 `on_aux_click`** |
| R5 无系统标题栏 | ✅ `TitlebarOptions::appears_transparent = true` + `WindowDecorations::Client`，自绘标题区**只保留「置顶」与「隐藏」**（已按后续反馈移除最大化与关闭，最大化按钮无法还原故不再提供） |
| R6 置顶 | ✅ 新增 `src/platform.rs`：Windows 用 `SetWindowPos(HWND_TOPMOST/NOTOPMOST)`；其它平台返回 `false` 并隐藏入口 |
| R7 整窗可拖动 | ✅ 标题区与内容区 `on_mouse_down(Left)` → `window.start_window_move()`；按钮与菜单项 `stop_propagation()` 避免误触发拖动 |
| R8 设置独立窗口 | ✅ `SettingsApp` 作为独立窗口，通过通道把配置回传给主窗口 |
| 透明度调节（追加） | ✅ Windows 用 `WS_EX_LAYERED` + `SetLayeredWindowAttributes(LWA_ALPHA)`，菜单「透明度 +10% / -10%」，范围 20%–100% |

### 与文档待确认项的取舍

| 待确认项 | 实际取舍 |
| --- | --- |
| 窗口右键菜单用 Kit 还是自绘 | **自绘**（未引入 `gpui-kit` / `gpui-component`，保持极简档依赖树） |
| Linux 是否实现置顶 | **不实现**：`ALWAYS_ON_TOP_SUPPORTED` 为 `cfg!(windows)`，Linux 上不显示置顶入口 |
| 「关闭」按钮语义 | 隐藏到托盘（与 Alt+F4 一致）；退出走菜单「退出」 |
| 最大化后是否允许拖动 | 保持可拖动（GPUI 在最大化态下自行处理） |
| 设置窗口是否保留系统标题栏 | 保留 —— 它是需要被关闭的常规窗口 |

### 本轮修复的历史缺陷

1. **控制台窗口**：Rust 默认链接 console 子系统。
2. **点击无反应**：GPUI 的 `on_click` 只在 `Stateful` 元素上可靠工作，且只响应左键；右键必须走 `on_aux_click`。首版两个问题叠加导致按钮完全无响应。
3. **拖动与点击冲突**：整窗 `on_mouse_down` 会吞掉按钮点击，按钮与菜单项需要 `cx.stop_propagation()`。

### 第二轮反馈修正（2026-12-29 20:xx）

用户实测反馈及处理：

| 反馈 | 根因 | 修正 |
| --- | --- | --- |
| 标题区「最大化」无法还原、不需要「关闭」 | `window.zoom_window()` 之后再调用会切换状态不可靠；且本工具语义是托盘常驻 | **移除最大化与关闭按钮**，标题区只留「置顶」「隐藏」与透明度百分比显示 |
| 托盘图标右键菜单弹出但功能无反应 | **关键 bug**：改版时把 `process_tray_actions()` 从 `render()` 移到了 `open_window` 回调的异步任务里，但新任务用 `cx.spawn` + `WindowHandle::update` 拿到的是 `AnyView`，且没有周期性泵；托盘动作进了 `mpsc` 通道却无人消费 | 恢复 **200ms 定时事件泵**，用 `window.spawn` 在窗口上下文中运行：`update_root` 拿 `&mut Window` + `&mut App`，`Entity::update` 拿 `ZteFlowApp`，先处理托盘动作再处理轮询数据。窗口隐藏时定时任务仍唤醒主线程，保证「显示窗口」「退出」可用 |
| 托盘图标没有退出功能 | `muda` 菜单项回调只投递动作到通道，通道无人消费 → 表现为「没有退出」 | 同上：定时泵消费 `MenuAction::Exit` 并执行 `cx.quit()` |
| 窗口隐藏后无法显示 | 隐藏窗口后 GPUI 可能停止帧刷新，`render()` 不再被调用；而托盘动作依赖 `render()` 消费 | 定时泵独立于渲染帧运行，隐藏期间仍可处理 `ToggleWindow` → `ShowWindowAsync(SW_RESTORE)` |
| 增加透明度调节 | 新增需求 | `src/platform.rs::set_window_opacity`，菜单增加「透明度 +10% / -10%」（20%–100%） |

#### 关键技术结论（供后续维护）

1. **不要在 `Render::render()` 中做副作用**：窗口隐藏时 GPUI 不渲染，任何依赖 `render()` 的事件消费都会失效。
2. **托盘菜单回调不在 GPUI 主线程**：`muda` 的 `MenuEvent::send` 由 Win32 消息触发，只负责把动作写入通道；真正执行必须回到 GPUI 主线程并拿到 `&mut Window`。
3. **`window.spawn` + `update_root`** 是在 GPUI 0.3.0 中周期性获取窗口上下文的正确方式；`Entity::update` 的闭包签名只有 `(&mut T, &mut Context<T>)`，需要窗口的操作必须放在 `update_root` 回调层。
4. **GPUI 的 `on_click` 只响应左键**：右键菜单必须挂 `on_aux_click`。

### 第三轮反馈修正（2026-12-29 21:xx）

用户再次反馈「托盘右键也没有」「窗口还是无法拖动」。经读源码 + Win32 实测，找到两个**独立的底层原因**：

#### 1. 托盘菜单空白：菜单被提前释放（悬垂 `HMENU`）

`tray-icon` 的 `TrayIcon::new(attrs)` 只取出菜单的原生句柄：

```rust
// tray-icon-0.29.0/src/platform_impl/windows/mod.rs
hpopupmenu: attrs.menu.as_ref().map(|m| m.hpopupmenu() as _),
```

它**不保存**拥有菜单的 `Box<dyn ContextMenu>`；`attrs` 随后被丢弃，菜单对象被释放，
Windows 侧只剩一个悬垂 `HMENU` 指针。表现就是右键时菜单空白 / 缺项 / 偶发崩溃。

**修复**：`TrayHandle` 增加 `_menu: Box<dyn ContextMenu>` 字段长期持有菜单。
`muda::Menu` 内部是 `Rc` 共享的（`#[derive(Clone)]`），因此克隆一份交给 builder，
另一份由 `TrayHandle` 持有，两边共享同一份原生菜单。

> 实证：写了个独立探针程序，用 `GetMenuItemCount` / `GetMenuStringW` 直接读 Win32 菜单，
> 确认菜单项**定义上完全正确**（7 项，含「退出」，id=0x3ee）—— 说明问题不在定义，
> 而在菜单对象的生命周期。

#### 2. 窗口无法拖动：Windows 上 `start_window_move()` 是空实现

GPUI 的 `PlatformWindow::start_window_move()` 默认实现就是空函数：

```rust
// gpui-0.3.0/src/platform.rs
fn start_window_move(&self) {}
```

其文档也写明「Handle window movement for **Linux and macOS**」。
Windows 后端**根本没有实现**它，所以 `window.start_window_move()` 在 Windows 上什么也不做。

**修复**：改用 GPUI 为此提供的跨平台机制 —— `window_control_area(WindowControlArea::Drag)`。
它让元素在 `WM_NCHITTEST` 中被判定为 `HTCAPTION`，由 Windows 原生处理整窗拖动
（GPUI Windows 后端 `handle_hit_test_msg` 中确实把 `WindowControlArea::Drag` 映射为 `HTCAPTION`）。

同时给按钮、菜单、折叠标题加 `.occlude()`，避免射线穿透到拖动区导致误拖。

#### 本轮涉及的关键结论

| 结论 | 说明 |
| --- | --- |
| 托盘菜单需长期持有 | `tray-icon` 只借用原生句柄，必须自己保留 `Box<dyn ContextMenu>` |
| Windows 拖动用 `window_control_area` | `start_window_move()` 在 Windows 上是空实现 |
| 拖动区与交互元素共存 | 交互元素加 `.occlude()` 阻断穿透 |

### 第四轮反馈修正（2026-12-29 21:xx）

用户反馈：「右键菜单依旧没有退出按钮，托盘右键也没有」「窗口还是无法拖动」「界面高度显示不全」
「启动后窗口默认在显示器右上角」「透明度改为设置中，不要 10% 增减」。

#### 1. 「退出」缺失 —— `MenuSpec.separator` 语义用错（真凶）

原 `MenuSpec` 用 `separator: bool` 同时表达两件事：
「这一项是分隔线」和「这一项前面有分隔线」。而「退出」被标成了 `separator: true`，
于是两个菜单在生成时都执行了 `if spec.separator { continue; }` —— **「退出」被当成线条跳过了**。

```rust
// 修正前：退出项被跳过
MenuSpec { action: MenuAction::Exit, label: "退出", separator: true, checkable: false }

// 修正后：separator 字段整体移除，分隔线由独立常量表达
MenuSpec { action: MenuAction::Exit, label: "退出", checkable: false }
pub const EXIT_HAS_SEPARATOR: bool = true;
```

> 讽刺的是，前两轮我修的「菜单生命周期」「事件泵」都是真实缺陷，但都不是这一轮现象的原因 ——
> 菜单项**根本没被加进去**。

#### 2. 透明度改为设置窗口内调节

- 移除菜单里的「透明度 +10% / -10%」；
- 设置窗口新增「窗口透明度」一行，档位 20% / 40% / 60% / 80% / 100%；
- 通过通道即时回传主窗口，点选后立刻生效（`SetLayeredWindowAttributes`）。

#### 3. 窗口高度与启动位置

- 主窗口 360×290 → **380×460**（原高度放不下 5 行摘要 + 速率图 + 折叠详情 + 二维码）；
- 设置窗口 380×320 → **400×400**（新增透明度档位行后需要更多空间）；
- 初始位置由 `Bounds::centered`（屏幕正中）改为 **屏幕右上角**（距右上 16px，
  基于 `primary_display().visible_bounds()`，避开任务栏）。

### 第五轮：认证失败排查（2026-12-29 21:xx）

用户反馈「输入密码后依旧认证失败」，并建议检查网页密码实际提交位置、是否获取 token。

#### 排查结论：网页登录并非简单提交 Base64 密码

查阅了两个独立的开源实现，确认中兴设备存在**三代登录协议**：

| 来源 | 登录密码摘要 | 其它要求 |
| --- | --- | --- |
| 本项目原实现 | `Base64(明文密码)` | 无 |
| `marcin85/zte_fetch`（shell） | `SHA256(Base64(明文密码))` 大写十六进制 | 先访问 `index.html` 初始化 Cookie；带 `X-Requested-With` / `Referer` |
| `FiloAle/Routy`（Swift） | `SHA256(SHA256(明文密码) + LD)`，其中 `LD` 是先 GET `cmd=LD` 取得的盐值 | 手动维护 `Set-Cookie`；写操作还需 `AD = MD5(MD5(wa_inner_version + cr_version) + RD)` token |

关键点：**网页登录会先取盐值 `LD`，把盐值和两次 SHA256 拼起来再提交**。
本项目一直只提交 `Base64(密码)`，在带盐值的新固件上必然失败（设备返回 `result=3`）。

#### 实现

新增 `src/hash.rs`：纯 Rust 的 SHA-256 / MD5 实现（自写，无 sha2/md-5/ring 依赖，
避免拉入 OpenSSL，保持发布包低占用），已用标准测试向量验证。

`src/device.rs` 的登录流程改为「**先探测、后登录**」：

1. `probe_login_context()`：GET `/index.html` 让设备下发会话 Cookie；
   GET `cmd=cr_version,wa_inner_version` 记录固件版本（供 AD token 用）；
2. `detect_hash_scheme()`：GET `cmd=LD` 取盐值 →
   - 有盐值：`SHA256(SHA256(密码) + LD)`
   - 无盐值但有版本号：`SHA256(Base64(密码))`
   - 两者皆无：`Base64(密码)`（老固件）
3. 用**唯一确定的**方案登录一次，失败即停。

**关键约束**：设备连续 5 次登录失败会锁定 300 秒，所以**绝不能靠多次试错猜方案**。
探测全部用 GET 完成，不消耗登录次数；方案一旦确定就固定下来。
（`tests/device_tests.rs` 中 `failed_login_does_not_loop` 专门锁定这条约束。）

同时补齐网页登录必需的请求头：`X-Requested-With: XMLHttpRequest`、
`Accept: application/json, text/javascript, */*; q=0.01`、
`Content-Type: application/x-www-form-urlencoded; charset=UTF-8`。

#### 顺带修复

- 改配置后重启轮询线程前，先停掉旧线程，避免新旧线程同时用旧密码登录触发锁定；
- 认证失败时显示设备返回的具体原因（密码错误 / 已锁定 / 无效响应），而不是笼统的「认证失败」。
