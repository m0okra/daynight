# daynight

日出时把桌面壁纸换成一张，日落时换成另一张。常驻托盘，无窗口，无控制台。

```
托盘图标 = 当前相位（太阳 / 月亮）
悬停气泡:
    夜间 · 偶玛记忆大厅.png
    下次切换 06:55
```

## 构建与运行

```powershell
cargo build --release
# 产物在 target/release/daynight.exe，可任意放置
dist\daynight.exe
```

要求 Rust 1.85+ 与 Windows SDK（`build.rs` 用其中的 `rc.exe` 编译图标和版本资源）。
产物静态链接 CRT，单文件分发，不依赖 VC++ 运行时。

配置和日志都放在 **exe 所在目录**，首次运行自动生成 `config.toml`。
注意不是进程的工作目录：通过 `Run` 键自启时，子进程继承 `explorer.exe` 的工作目录
（实测为 `C:\WINDOWS\system32`），所以用 exe 自身目录才是「配置跟着程序走」。

## 配置

`config.toml`，与 exe 同目录：

```toml
[location]
latitude = 32.0
longitude = 119.0

[wallpaper]
day = 'C:\Users\m0okra\Pictures\桌面\玛丽记忆大厅.png'
night = 'C:\Users\m0okra\Pictures\桌面\偶玛记忆大厅.png'

[state]
auto_switch = true
```

- 路径用单引号字面量，反斜杠不需要转义。
- `(0, 0)` 视为「未配置」，启动时会自动定位一次。
- **没有热重载**：手改配置后需要重启程序。托盘菜单写入配置时是整体重写，
  如果程序运行期间手改过文件又点了菜单，以内存里的状态为准（日志会记一条警告）。

## 托盘菜单

```
关闭自动切换 / 开启自动切换
设为日间壁纸
设为夜间壁纸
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
| 随 Windows 启动 | 写 / 删 `HKCU\...\CurrentVersion\Run` 的 `DayNightWallpaper`；启动时绝不自动注册 |
| 刷新经纬度配置 | 用系统定位覆盖经纬度并写回配置文件；自动切换开启时立即重新对账 |

新装的托盘图标默认会落在「显示隐藏的图标」里，要常驻显示请在
**设置 → 个性化 → 任务栏 → 其他系统托盘图标** 里打开。

## 机制

**壁纸**：`SystemParametersInfoW(SPI_SETDESKWALLPAPER, …, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE)`，
注册表由系统自己写，程序不碰 `HKCU\Control Panel\Desktop`。填充方式保持系统当前设置。
应用后用 `SPI_GETDESKWALLPAPER` 读回，不一致记日志。

**调度**：无状态对账。每次唤醒都重新判定「现在应该是白天还是夜晚」，只有相位翻转、
启动、开启自动切换、刷新经纬度这四类事件才真正写壁纸，所以用户手动换的壁纸不会被抢回去。
定时器间隔取「距下次切换的时间」，夹在 5 秒到 10 分钟之间；睡眠恢复（`WM_POWERBROADCAST`）、
改系统时间或时区（`WM_TIMECHANGE`）也会重新对账。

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

## 测试

```powershell
cargo test                                    # 64 个单元测试
cargo clippy --all-targets
pwsh -File scripts/e2e/wallpaper-switch.ps1   # 端到端
```

端到端脚本用**独立实现**的 PowerShell 日出日落公式推算期望相位，与 Rust 实现交叉验证；
它会在临时目录里跑真实 exe，检查壁纸确实被切换、配置和日志生成在 exe 旁边、
第二个实例会自行退出、`taskkill` 能触发干净退出。桌面壁纸在 `finally` 里恢复原值。
脚本不发送任何合成键鼠输入，不会干扰当前焦点窗口。

## 未做的

- 切换气泡通知（按需求省略）。
- 淡入淡出过渡（需要改 `TranscodedWallpaper`，属偏门做法）。
- 多显示器分别设置。
- 托盘菜单的自动化测试：它需要合成鼠标事件才能点到，会打到当前焦点窗口，故只做人工验证。
