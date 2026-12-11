# LullNudge

可贴在屏幕四边的小胶囊：左键单击开始休息，按住拖动调整位置，右键打开菜单。

## 日常使用

- 拖动后松手，胶囊会吸附到所在屏幕工作区最近的边缘；左右竖置，上下横置，避开任务栏。位置会在下次启动时恢复。
- 右键“重置位置”回到主屏右侧中间，并记住这个位置；不会重置计时或积分。
- 液态玻璃胶囊保留三色语义并支持平滑渐变：蓝色表示专注计时；第 17～23 分钟显示金色，期间开始休息可获双倍积分；超过 23 分钟显示红色。
- 鼠标悬停胶囊时，侧边丝滑滑出极简状态卡片，显示已专注时间、当前阶段、提醒模式、轮次进度与积分。
- 右键菜单内置三态提醒模式切换（自动 / 声音 / 静音），默认“自动”模式会实时检测 Windows 音频静音状态并在有声/静音视觉模式间自动切换，设置保存在 `HKCU\Software\LullNudge`。
- 第 17、20 分钟及最后 1 分钟（22:00 / 22:30）与 23 分钟在有声模式下播放区分节奏的提示音；视觉层提供慢呼吸光晕、无文字纯动态探头与鼠标穿透的屏幕边缘柔光涟漪（静音视觉模式下视觉补偿更明显）。
- 双倍窗口最后 1 分钟（22:00～23:00）进入尾声冲刺：色调由金渐暖至琥珀橙，呼吸频率由 4 秒平滑加快至 1.35 秒；停靠边亮起导火索式收缩光带与两端微光火花并随剩余时间向胶囊收敛，同时胶囊内部同步显示收缩能量丝并微微探出边缘（鼠标靠近即定身方便点击），最后 30 秒飘散少量金色微光粒子并在 22:45 补一次纯视觉脉冲；悬停卡片实时显示双倍剩余时间。
- 超时后不锁屏、不抢焦点、光效全程鼠标穿透，但存在感分三阶段递进：23～30 分钟轻叹呼吸与间歇探头；30～40 分钟微探出边缘、双拍心跳光晕并飘散少量微光粒子；40 分钟以上进一步探头、沿停靠边缓慢游走踱步（鼠标靠近立即定身方便点击）并伴随流动边缘红晕与光点。
- 内置自动就寝提醒（默认 23:00，右键菜单可一键开关或按 15 分钟步进调节，晚间窗口内可选择「今晚跳过就寝」且次日自动恢复，设置保存在 `HKCU\Software\LullNudge`）：睡前 30 分钟进入星夜靛紫收尾期，最后 5 分钟亮起月光收缩导火索；到点后自动淡入全屏就寝幕布，提供「立即关机」（点击后进入 3 秒可取消倒计时，再次点击或按 `Esc` 取消，倒计时结束后发起原生完全关机而非休眠）与「按住延后」（需按住 1.5 秒，首次 10 分钟、后续每次 5 分钟），延后期间胶囊转为深紫梅色并随剩余延后时间流逝，同时全屏叠加鼠标穿透的渐暗夜幕暗角随晚睡时长逐步加深。
- 内置离开检测，右键菜单可在「自动 / 仅锁屏 / 关闭」三态间持久切换（默认「自动」，设置保存在 `HKCU\Software\LullNudge`）：
  - **自动**：锁屏、显示器熄屏或系统睡眠时立即暂停计时，离开满 3 分钟回来静默重置本轮计时，满 10 分钟同步将休息轮次归零；亮屏未锁屏且非独占全屏下，无键鼠操作满 3 分钟进入浅雾灰蓝暂离态并回扣这 3 分钟，持续亮屏闲置时在第 10、20 分钟（若此前已在双倍/超时阶段则提前至第 5、15 分钟）发出温和唤醒提示（静音视觉模式下自动加强为三拍宽幅边缘光波与胶囊探头），重新操作电脑时在胶囊旁无焦点弹出「归来确认」卡片，可选择「刚才离开了」或「没离开」（选「没离开」会将闲置时长合并计入连续用眼时间；30 秒未操作自动按已离开结算）。
  - **仅锁屏**：忽略键鼠无操作与普通熄屏，仅在锁屏或睡眠时判定离开，适合长时间在桌前看书或记笔记。
  - 休息结束时若人仍未回到电脑前，不会立刻开始下一轮计时，直到回来操作后再从 `00:00` 启动；离开期间不播放就寝提示音，也不对空屏幕弹出就寝幕布。
- 前两次休息各 30 秒，第三次休息 10 分钟，基础积分分别为 10、10、50；全屏休息遮罩带柔和淡入淡出与环形倒计时进度。
- 点击休息界面的“×”提前结束，照常获得本轮积分并进入下一轮。空格或 Alt＋F4 按同样方式结束休息。
- “重置计时”保留积分和休息轮次。退出后再启动，积分和轮次归零。
- 计时使用电脑的实际唤醒时长，睡眠期间暂停。系统繁忙时不会因漏掉定时回调而少计时间。

## 自动检查更新

- 程序启动约 10 秒后会在后台静默检查一次 GitHub Releases（之后每 12 小时检查一次），全程通过 Windows 原生 WinHTTP 走系统代理，不弹窗打扰。
- 右键菜单内提供「检查更新」（并显示当前版本号）；发现新版本时变为高亮的「更新到 vX.Y.Z」，点击后自动下载、校验 SHA-256、原地替换程序并无缝重启，个人设置与开机自启均会保留。

## 开机自启动

右键菜单中的“开机自启动”带勾表示已开启，再点一次关闭。设置在下次登录 Windows 时生效，退出当前程序不改变这项设置。

程序直接调用 Windows 自带的 WMI 注册表服务配置当前用户自启，切换后在系统侧核对结果；设置失败会弹窗说明。

程序安装在 `%LOCALAPPDATA%\Programs\LullNudge\LullNudge.exe`，桌面是快捷方式。可以移动、重命名桌面快捷方式。

换电脑时，把 `LullNudge.exe` 放到固定文件夹运行，再从右键菜单开启自启即可。移动程序本体后，也在新位置运行并重新开启自启。

## 实现与构建

Rust＋Win32／GDI+，Windows x64 独立可执行文件，运行依赖为 Windows 系统 DLL。源码使用微软官方的 `windows-sys` 和 `windows` API 绑定。

- `src/model.rs`：原有休息轮次和积分规则。
- `src/bedtime.rs`：本地时钟就寝窗口计算、跨午夜周期标识、渐暗夜幕强度与注册表配置读写。
- `src/audio.rs`：Windows Core Audio 系统静音检测、提醒模式注册表读写，以及基于内存 PCM WAV 合成与 `PlaySoundA` 的柔声提示音引擎。
- `src/anim.rs`：光影动画引擎、色彩平滑过渡、探头/涟漪/粒子物理与超时三阶段状态机。
- `src/presence.rs`：离开检测三态持久化配置、纯逻辑离开/归来状态机，以及会话锁屏、显示器电源、全屏占用与键鼠闲置信号封装。
- `src/native/`：原生界面与消息循环模块（`mod.rs` 窗口与事件分发、`gdi.rs` GDI+ 与资源封装、`geometry.rs` 显示器与停靠几何、`widget.rs` 液态玻璃胶囊/光效层/悬停卡片、`prompt.rs` 无焦点归来确认卡片、`overlay.rs` 全屏休息遮罩/就寝幕布/夜幕、`menu.rs` 右键菜单）。
- `src/power.rs`：通过 Win32 令牌特权与 `ExitWindowsEx` 发起原生优雅完全关机。
- `src/autostart.rs`：通过系统服务读写自启项并检查生效结果。
- `src/updater.rs`：基于 WinHTTP 的 GitHub Releases 自动检查、SHA-256 校验与原地替换重启。
- 原 Python 版归档在 Git 标签 `python-original` 中。

构建工具链放在项目的 `.tools` 目录，使用 `scripts/build.ps1` 构建，输出 `release/LullNudge.exe`。构建还需将 GNU `windres`（随 MinGW-w64 或 w64devkit 提供）加入 `PATH`。

`assets/lullnudge.ico` 与 `assets/lullnudge.manifest` 以及版本元数据在构建时自动嵌入 EXE，供文件资源管理器、系统兼容性声明与程序窗口使用；发布时无需携带 `assets` 目录。更换图标后重新构建即可。GitHub Actions 云端发布使用微软官方 `x86_64-pc-windows-msvc`（静态链接 CRT）构建，同时发布 `LullNudge.exe`（供应用内自动更新）与压缩包 `LullNudge-vX.Y.Z-windows-x64.zip`（方便浏览器下载）。

首次克隆后，在项目根目录的 PowerShell 中准备工具链并构建：

```powershell
New-Item -ItemType Directory -Force .tools | Out-Null
$env:RUSTUP_HOME = Join-Path $PWD '.tools\rustup'
$env:CARGO_HOME = Join-Path $PWD '.tools\cargo'
Invoke-WebRequest 'https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-gnu/rustup-init.exe' -OutFile '.tools\rustup-init.exe' -TimeoutSec 90
& '.\.tools\rustup-init.exe' -y --no-modify-path --profile minimal --default-host x86_64-pc-windows-gnu --default-toolchain stable
.\scripts\build.ps1
```

之后直接运行 `scripts/build.ps1`。如需在本机一键编译、替换已安装程序并立即重启，直接运行：

```powershell
.\scripts\install.ps1
```

发布新版本到 GitHub Releases（可先在 `CHANGELOG.md` 写好 `## vX.Y.Z` 更新说明，未写时自动回退为提交记录；脚本会自动递增 `Cargo.toml` / `Cargo.lock` 版本号、运行测试、打 `vX.Y.Z` 标签并推送，触发 GitHub Actions 云端打包发布）：

```powershell
.\scripts\release.ps1 1.0.1
```

积分与吸附位置检查可运行 `.tools/cargo/bin/cargo.exe test`。调试构建在任务栏显示检查窗口，发布构建保持悬浮窗形态。

部署后，分别从工具环境和文件资源管理器启动程序，切换右键菜单中的自启开关，并核对 Windows 启动项清单是否同步增删：

```powershell
Get-CimInstance Win32_StartupCommand |
    Where-Object Name -eq 'LullNudge' |
    Select-Object Name, Command, Location
```

在下次登录时确认程序自动出现。

位置保存在当前用户的 `HKCU\Software\LullNudge\Position`。运行错误会弹窗，并写入 `%LOCALAPPDATA%\LullNudge\error.log`。
