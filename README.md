# EyeGuard

可贴在屏幕四边的小胶囊：左键单击开始休息，按住拖动调整位置，右键打开菜单。

## 日常使用

- 拖动后松手，胶囊会吸附到所在屏幕工作区最近的边缘；左右竖置，上下横置，避开任务栏。位置会在下次启动时恢复。
- 右键“重置位置”回到主屏右侧中间，并记住这个位置；不会重置计时或积分。
- 蓝色表示工作计时；第 17～23 分钟显示金色，期间开始休息可获双倍积分；超过 23 分钟显示红色。
- 第 17、20、23 分钟播放原来的提示音，到点后点击进入休息。
- 前两次休息各 30 秒，第三次休息 10 分钟，基础积分分别为 10、10、50。
- 点击休息界面的“×”提前结束，照常获得本轮积分并进入下一轮。Alt＋F4 按同样方式结束休息。
- “重置计时”保留积分和休息轮次。退出后再启动，积分和轮次归零。
- 计时使用电脑的实际唤醒时长，睡眠期间暂停。系统繁忙时不会因漏掉定时回调而少计时间。

## 开机自启动

右键菜单中的“开机自启动”带勾表示已开启，再点一次关闭。设置在下次登录 Windows 时生效，退出当前程序不改变这项设置。

程序直接调用 Windows 自带的 WMI 注册表服务配置当前用户自启，切换后在系统侧核对结果；设置失败会弹窗说明。

程序安装在 `%LOCALAPPDATA%\Programs\EyeGuard\EyeGuard.exe`，桌面是快捷方式。可以移动、重命名桌面快捷方式。

换电脑时，把 `EyeGuard.exe` 放到固定文件夹运行，再从右键菜单开启自启即可。移动程序本体后，也在新位置运行并重新开启自启。

## 实现与构建

Rust＋Win32／GDI+，Windows x64 独立可执行文件，运行依赖为 Windows 系统 DLL。源码使用微软官方的 `windows-sys` 和 `windows` API 绑定。

- `src/model.rs`：原有休息轮次和积分规则。
- `src/native.rs`：窗口、绘制、计时、提示音、位置设置。
- `src/autostart.rs`：通过系统服务读写自启项并检查生效结果。
- 原 Python 版归档在 Git 标签 `python-original` 中。

构建工具链放在项目的 `.tools` 目录，使用 `scripts/build.ps1` 构建，输出 `release/EyeGuard.exe`。构建还需将 GNU `windres`（随 MinGW-w64 或 w64devkit 提供）加入 `PATH`。

`assets/eyeguard.ico` 在构建时嵌入 EXE，供文件资源管理器和程序窗口使用；发布时无需携带 `assets` 目录。更换图标后重新构建即可。

首次克隆后，在项目根目录的 PowerShell 中准备工具链并构建：

```powershell
New-Item -ItemType Directory -Force .tools | Out-Null
$env:RUSTUP_HOME = Join-Path $PWD '.tools\rustup'
$env:CARGO_HOME = Join-Path $PWD '.tools\cargo'
Invoke-WebRequest 'https://static.rust-lang.org/rustup/dist/x86_64-pc-windows-gnu/rustup-init.exe' -OutFile '.tools\rustup-init.exe' -TimeoutSec 90
& '.\.tools\rustup-init.exe' -y --no-modify-path --profile minimal --default-host x86_64-pc-windows-gnu --default-toolchain stable
.\scripts\build.ps1
```

之后直接运行 `scripts/build.ps1`。积分与吸附位置检查可运行 `.tools/cargo/bin/cargo.exe test`。调试构建在任务栏显示检查窗口，发布构建保持悬浮窗形态。

部署后，分别从工具环境和文件资源管理器启动程序，切换右键菜单中的自启开关，并核对 Windows 启动项清单是否同步增删：

```powershell
Get-CimInstance Win32_StartupCommand |
    Where-Object Name -eq 'EyeGuard' |
    Select-Object Name, Command, Location
```

在下次登录时确认程序自动出现。

位置保存在当前用户的 `HKCU\Software\EyeGuard\Position`。运行错误会弹窗，并写入 `%LOCALAPPDATA%\EyeGuard\error.log`。
