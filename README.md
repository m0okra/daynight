<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/logo-dark.svg">
  <img alt="daynight" src="docs/logo-light.svg" width="120">
</picture>

<h1>daynight</h1>

日出而作，日落而息。

让电脑主题与你现实中的日月交替对齐。

<img alt="platform" src="https://img.shields.io/badge/Windows-0078D4?style=flat-square">
<img alt="rust" src="https://img.shields.io/badge/Rust%201.85%2B-24292f?style=flat-square&logo=rust&logoColor=white">
<img alt="tests" src="https://img.shields.io/badge/87%20tests-24292f?style=flat-square">
<img alt="license" src="https://img.shields.io/badge/MIT-24292f?style=flat-square">

</div>

<div align="center">
  <img alt="日间浅色主题与夜间深色主题" src="docs/hero.svg" width="100%">
</div>

## 这是什么

一个单文件的 Windows 托盘程序。它按你所在经纬度算出当天的日出日落，到点把桌面壁纸在「日间」「夜间」两张图之间切换；可选地让系统主题与应用主题也跟着在浅色与深色之间切换，两者可以分别开启。

<div align="center">
  <img alt="托盘图标与悬停气泡" src="docs/tray.svg" width="560">
</div>

```
托盘图标 = 当前相位（太阳 / 月亮）
悬停气泡:
    夜间 · night.png
    下次切换 06:55
```

| 特性 | 说明 |
| --- | --- |
| **跟随太阳** | 按经纬度算日出日落，天顶角 90.833°，与 PowerToys Light Switch 逐分钟一致 |
| **不抢壁纸** | 无状态对账：只有相位翻转、启动、开启自动切换、刷新经纬度这四类事件才写壁纸 |
| **主题可选** | 系统 / 应用两路主题各自独立开关，默认全关，老配置照常工作 |
| **单文件** | 静态链接 CRT，不依赖 VC++ 运行时；配置和日志都在 exe 旁边 |
| **不联网** | 定位走 Windows 自身的 WinRT 接口，不请求任何在线服务，不读 IP 库 |
| **单实例** | 第二个实例自行退出，不打断已经在跑的那个 |

## 构建与运行

```powershell
cargo build --release
target\release\daynight.exe
```

要求 Rust 1.85+ 与 Windows SDK（`build.rs` 用其中的 `rc.exe` 编译图标和版本资源）。
产物静态链接 CRT，单文件分发，可以任意放置。

配置和日志都放在 **exe 所在目录**，首次运行自动生成 `config.toml`。
首次运行还会把**当前桌面壁纸**复制成 `day.<扩展名>` 与 `night.<扩展名>` 放在同一个目录，
并写进配置的 `[wallpaper]` 两项——所以开箱就是一个能用的配置，你只需要把其中一张换成
自己想要的图。扩展名沿用原图；源文件是「幻灯片」缓存那种没有扩展名的 
`TranscodedWallpaper` 时，按文件头判定格式（PNG / JPEG / BMP / GIF / TIFF / WebP）。
已经存在 `day.*` / `night.*` 就直接复用，不覆盖；桌面是纯色背景（没有图片文件）时两项留空。
注意不是进程的工作目录：通过 `Run` 键自启时，子进程继承 `explorer.exe` 的工作目录
（实测为 `C:\WINDOWS\system32`），所以用 exe 自身目录才是「配置跟着程序走」。

新装的托盘图标默认会落在「显示隐藏的图标」里，要常驻显示请在
**设置 → 个性化 → 任务栏 → 其他系统托盘图标** 里打开。

## 配置

`config.toml`，与 exe 同目录：

```toml
[location]
latitude = 39.9
longitude = 116.4

[wallpaper]
day = 'C:\Files\daynight\day.png'
night = 'C:\Files\daynight\night.png'

[state]
auto_switch = true

[theme]
system = false
apps = false
clear_color_prevalence = false
```

- 路径用单引号字面量，反斜杠不需要转义。
- `[wallpaper]` 的两项由首次运行填充成 `day.*` / `night.*`，之后想用自己的图直接改这两行即可。
- 首次运行会向 Windows 要一次定位，成功后写回这两行；超时或被拒绝就保留兜底值 `39.9` / `116.4`。
  除此之外不对经纬度做任何校验，手改成什么就按什么算。
- `[theme]` 三个键**默认全是 `false`**，缺这一段的老配置照常工作，行为与旧版本完全一致。
  `system` / `apps` 分别对应任务栏、开始菜单、通知中心与现代应用（设置、资源管理器…），
  两者互不影响，可以只开一个。
- `clear_color_prevalence` 是**可选功能，默认关闭**：打开后，每次切到浅色会把
  `ColorPrevalence` 写 0，即关掉「在任务栏和开始菜单上显示强调色」。
  这会**覆盖你在 Windows 里的设置且不会恢复**，所以只在配置文件里提供，托盘菜单里没有。
- **没有热重载**：手改配置后需要重启程序。托盘菜单写入配置时是整体重写，
  如果程序运行期间手改过文件又点了菜单，以内存里的状态为准（日志会记一条警告）。

运行日志写在同目录的 `runtime.log`，超过 256 KiB 轮转为 `runtime.previous.log`。

## 托盘菜单

```
关闭自动切换 / 开启自动切换
设为日间壁纸
设为夜间壁纸
──────────────
☐ 切换系统主题
☐ 切换应用主题
立即应用浅色主题
立即应用深色主题
──────────────
✓ 随 Windows 启动
刷新经纬度配置
──────────────
退出
```

| 操作 | 行为 |
| --- | --- |
| 开启自动切换 | 立即按当前时间对账，需要切换就切换（与启动时一致） |
| 关闭自动切换 | 停止调度，保留当前壁纸不动 |
| 设为日间 / 夜间壁纸 | 应用对应壁纸，**并把自动切换改为关闭** |
| 切换系统 / 应用主题 | 勾选后该目标跟随相位（日出浅色、日落深色）；自动切换开启时立即对账。取消勾选只是不再管它，**不会把已应用的主题改回去** |
| 立即应用浅色 / 深色主题 | 写入已勾选的目标，**并把自动切换改为关闭**；两个目标都没勾选时该菜单项置灰 |
| 随 Windows 启动 | 写 / 删 `HKCU\...\CurrentVersion\Run` 的 `DayNightWallpaper`；启动时绝不自动注册 |
| 刷新经纬度配置 | 用系统定位覆盖经纬度并写回配置文件；自动切换开启时立即重新对账 |

<details>
<summary><b>工作原理</b>（壁纸、调度、主题、日出日落、定位）</summary>

<br>

**壁纸**：`SystemParametersInfoW(SPI_SETDESKWALLPAPER, …, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE)`，
注册表由系统自己写，程序不碰 `HKCU\Control Panel\Desktop`。填充方式保持系统当前设置。
应用后用 `SPI_GETDESKWALLPAPER` 读回，不一致记日志。

**调度**：无状态对账。每次唤醒都重新判定「现在应该是白天还是夜晚」，只有相位翻转、
启动、开启自动切换、刷新经纬度这四类事件才真正写壁纸，所以用户手动换的壁纸不会被抢回去。
定时器间隔取「距下次切换的时间」，夹在 5 秒到 10 分钟之间；睡眠恢复（`WM_POWERBROADCAST`）、
改系统时间或时区（`WM_TIMECHANGE`）也会重新对账。

**主题**：Windows 没有公开 API 做整机深浅色切换，只能和 PowerToys Light Switch 一样，
写 `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize` 下的两个 DWORD
（`SystemUsesLightTheme` 管任务栏、开始菜单、通知中心、窗口边框，`AppsUseLightTheme` 管设置、
资源管理器等现代应用；1 = 浅色，0 = 深色），再向所有顶层窗口广播
`WM_SETTINGCHANGE("ImmersiveColorSet")` 与 `WM_THEMECHANGED`。
广播用 `SendMessageTimeoutW(HWND_BROADCAST, …, SMTO_ABORTIFHUNG, 5000, NULL)`，
否则一个卡死的窗口就能把消息循环挂住。
写入是**读-改-验证**：先读，已经符合就不写；写完再读回核对，不符则记日志并在下一轮对账重试。
**什么都没变就一次广播都不发**，这是每轮对账的常态路径。
未启用的目标全程不读不写，用户故意保留的那一路不会被碰。
主题与壁纸互相独立：壁纸文件缺失不会挡住主题，主题写失败也不会挡住壁纸。
广播后 UWP / 资源管理器 / 多数浏览器立即跟随；经典 Win32 应用大多只由 DWM 更新标题栏，
正文不跟随，部分自绘 UI 的程序需要重启才生效。

**日出日落**：移植 PowerToys Light Switch 的 `SunCalc.cs`（MIT，Copyright (c) Microsoft Corporation），
即 Almanac for Computers 的经典日出方程，天顶角固定 `90.833°`（90° + 34′ 折射 + 16′ 视半径）。
时间按分钟**截断**而非四舍五入，与参考实现逐分钟一致。

与 PowerToys 的两处有意差异：

| PowerToys | 本项目 |
| --- | --- |
| C++ 版用 `GetTimeZoneInformation` 的**当前** bias，跨夏令时边界会差 1 小时 | `GetDynamicTimeZoneInformation` + `SystemTimeToTzSpecificLocalTimeEx`，按**目标时刻**的规则换算（等价于 C# 版的 `TimeZoneInfo.ConvertTimeFromUtc`） |
| C++ 版把极昼/极夜的哨兵 `-1` 继续送进本地时间换算，得出假时刻 | 返回 `Option`，算不出就明确报「无日出日落」，不伪造时间 |

**定位**：WinRT `Windows.Devices.Geolocation`，与 PowerToys 的 `DetectGeoLocationAsync` 同流程 ——
`RequestAccessAsync()` 必须为 `Allowed`，`DesiredAccuracy = Default`，10 秒超时，
校验 `is_finite`，最后**四舍五入到整度**。不走 IP 定位数据库，也不请求任何在线服务。
定位在独立线程的 MTA 里进行，不阻塞消息循环。

</details>

## 测试

```powershell
cargo test                                    # 87 个单元测试
cargo clippy --all-targets
pwsh -File scripts/e2e/wallpaper-switch.ps1   # 端到端
pwsh -File scripts/e2e/theme-switch.ps1       # 端到端（会短暂改动真实主题）
```

端到端脚本用**独立实现**的 PowerShell 日出日落公式推算期望相位，与 Rust 实现交叉验证；
它会在临时目录里跑真实 exe，检查壁纸确实被切换、配置和日志生成在 exe 旁边、
第二个实例会自行退出、`taskkill` 能触发干净退出。桌面壁纸在 `finally` 里恢复原值。
脚本不发送任何合成键鼠输入，不会干扰当前焦点窗口。

`theme-switch.ps1` 额外检查主题：没有 `[theme]` 段时三个注册表值一个字节都不动、
两个目标都开时跟随相位、只开系统目标时应用目标不被碰、值已经正确时不重写也不广播、
默认生成的配置带 `[theme]` 且两个目标为 `false`。它会在开头快照
`SystemUsesLightTheme` / `AppsUseLightTheme` / `ColorPrevalence`（包括「原本不存在」的情形）
并在 `finally` 里原样恢复，运行期间屏幕会闪一下。

## 未做的

- 切换气泡通知（按需求省略）。
- 淡入淡出过渡（需要改 `TranscodedWallpaper`，属偏门做法）。
- 多显示器分别设置。
- 托盘菜单的自动化测试：它需要合成鼠标事件才能点到，会打到当前焦点窗口，故只做人工验证。
- 不检测用户手动改主题（没有 PowerToys 式的 manual override）：在 Windows 设置里手改的主题会一直保留，
  直到下一次相位翻转、启动、开启自动切换或刷新经纬度时才被覆盖。
- 不跟随 Windows 夜间模式（PowerToys 的 `FollowNightLight`）。
- 不恢复 `ColorPrevalence`：打开 `clear_color_prevalence` 后被清掉的强调色设置不会自动还原。
- 主题只跟随日出日落，没有独立的固定时间表。

## 许可

[MIT](LICENSE) © Mystery Okra

日出日落算法移植自 [PowerToys](https://github.com/microsoft/PowerToys) Light Switch 的 `SunCalc.cs`（MIT）。
