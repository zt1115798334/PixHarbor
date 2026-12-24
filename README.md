# PixHarbor

PixHarbor 是 [GitNest](../../PyCharm/GitNest) 的 **Rust 1:1 复刻版**：一个桌面图片仓库管理工具，把本地图片上传到 GitHub / Gitee 仓库，并把仓库里的图片当作云相册浏览、搜索、预览、下载与同步。它只依赖代码托管平台自带的仓库能力，不需要额外的图床服务。

界面采用与 GitNest 一致的小米 HyperOS 车机风格：橙色主色、大圆角卡片、胶囊按钮和统一的图标体系。技术栈由 Python + Flet 替换为纯 Rust + egui/eframe。

视觉层按 `gitnest/theme.py` 逐项复刻：色板（`#FF6900` / `#F4F5F7` / `#FFF1E6` 等）、圆角（卡片 22、控件 12、胶囊 999）、组件工厂（主按钮/次按钮/文字按钮/圆形图标按钮/卡片）、侧边 NavigationRail 的橙色指示块、184px 侧栏 + 28px 正文内边距，以及字段标签与控件宽度。

图标使用 `egui_material_icons`（Material Symbols Rounded Filled，与 Flet 的 `ft.Icons.*_ROUNDED` 一一对应），字体内嵌从系统 `msyh.ttc` 提取的 Microsoft YaHei 子集
（`assets/MicrosoftYaHei.ttf`，覆盖 ASCII、GB2312 全部 7445 个常用汉字与中英文标点，共 7828 字形，6.2 MB），
与 Windows 上的 Flet 版保持一致的中文与图标渲染。界面之外的生僻汉字（如个别文件名用字）会显示为方框。

---

## 一、功能对照（与 GitNest 一致）

| 功能 | GitNest (Python) | PixHarbor (Rust) |
|---|---|---|
| 平台 | GitHub / Gitee Contents API | `providers/github.rs` / `providers/gitee.rs` |
| 凭据 | keyring（系统凭据库） | `security.rs`（keyring crate） |
| 持久化 | SQLite（仓库 / 日志 / 任务 / 设置） | `database.rs`（rusqlite，WAL） |
| 图片校验 | Pillow + 扩展名核对 | `images.rs`（image crate + MIME 核对） |
| 缩略图缓存 | `image_cache.py` | `image_cache.rs`（含截断 JPEG 容错） |
| 上传 | 有界线程池、断点续传、暂停/继续/取消 | `services.rs::upload_paths`（std 线程池 + `UploadControl`） |
| 下载 | 原子写入、跳过/重命名/覆盖 | `services.rs::download_one` / `download_all` |
| 同步 | SHA-256 内容比对 | `services.rs::compare_folders` |
| 重试 | 429/5xx、连接重置、重建连接 | `providers/base.rs::request_with_retry` |
| 界面 | Flet 三页 + 四个工作台分区 | `ui/`（egui 三页 + 四个工作台分区） |

工作台分区：**本地上传 / 任务中心 / 远程图片库 / 同步差异**；左侧导航：**图片工作台 / 仓库配置 / 操作记录**。

---

## 二、模块结构

```
PixHarbor/
├── Cargo.toml
├── src/
│   ├── main.rs              # 入口：初始化数据库、启动 eframe
│   ├── config.rs            # 常量、数据/缓存目录、100 MB 上限
│   ├── security.rs          # OS 凭据库读写令牌
│   ├── database.rs          # SQLite 表与查询
│   ├── images.rs            # 扩展名/MIME 校验、路径安全、SHA-256、目录扫描
│   ├── image_cache.rs       # 原图与缩略图缓存、截断 JPEG 容错
│   ├── providers/
│   │   ├── base.rs          # 重试、引用计数请求、GitProvider trait
│   │   ├── github.rs        # GitHub Contents API
│   │   ├── gitee.rs         # Gitee v5 API
│   │   └── factory.rs       # 平台工厂
│   ├── services.rs          # 上传/下载/同步/缩略图/任务控制
│   ├── theme.rs             # 配色、圆角、组件工厂
│   └── ui/
│       ├── app.rs           # 应用状态、导航、事件泵
│       ├── local.rs         # 本地上传与任务执行
│       ├── tasks.rs         # 任务中心
│       ├── remote.rs        # 远程图片库
│       ├── repo.rs          # 仓库配置与操作记录
│       └── sync.rs          # 同步差异
```

后台线程通过 `mpsc` 通道把进度事件送回 UI 线程（对应 Python 版的 `loop.call_soon_threadsafe`），因此网络操作不会阻塞界面。

---

## 三、构建与运行

需要 Rust 1.77+（推荐 rustup 稳定版），Windows 需 MSVC 构建工具。

```powershell
cd D:\zt\workspace\RustRover\PixHarbor
cargo build --release
.\target\release\pixharbor.exe
```

开发模式与测试：

```powershell
cargo run
cargo test
```

已验证：`cargo build`（零警告）、`cargo test`（18 项测试全部通过，含 2 项对本地模拟
GitHub Contents API 的端到端上传测试、2 项凭据库往返测试）与 GUI 启动冒烟测试。

API 端点可用环境变量覆盖（GitHub Enterprise / 自托管 Gitee / 测试）：
`PIXHARBOR_GITHUB_API`、`PIXHARBOR_GITEE_API`。

> 首次构建会下载并编译 eframe / reqwest / rusqlite 等依赖，耗时较长。
> `keyring` 使用操作系统凭据后端（Windows 凭据管理器 / macOS 钥匙串 / Linux Secret Service）；
> 在 Linux 无桌面环境的服务器上可能无法保存令牌，此时会给出明确错误提示。

### 在 RustRover 中构建报 `dlltool.exe: program not found`

Windows 上 `windows-gnu` 工具链需要 MSYS2 MinGW 的 `gcc` / `dlltool`。用户 PATH 已配置，
但若 RustRover 是从“开始菜单/任务栏”启动的，Windows Explorer 可能仍缓存着旧的环境变量，
导致 IDE 进程看不到 `C:\msys64\mingw64\bin`。用下面的方式从新终端启动即可（无需注销）：

```powershell
$env:Path = [Environment]::GetEnvironmentVariable('Path','User') + ';' + [Environment]::GetEnvironmentVariable('Path','Machine')
& 'C:\Program Files\JetBrains\RustRover 2026.3.3\bin\rustrover64.exe'
```

或者重启资源管理器 / 注销后重新登录。项目内 `.cargo/config.toml` 已显式指定 gcc 路径，
`dlltool.exe` 及其依赖也已放入 `%USERPROFILE%\.cargo\bin`，可作为额外兜底。

---

## 四、使用流程

与原版一致：

1. **仓库配置**：选平台、填 Owner / 仓库名 / 分支（留空自动检测）/ 图片根目录 / 显示名称，粘贴令牌后保存并测试连接。

   **账号登录（可选）**：也可以不逐仓库填令牌，直接登录平台账号——
   - **GitHub**：填 OAuth App 的 Client ID（Settings → Developer settings → OAuth Apps 创建，设备码授权不需要 secret），
     点「开始登录」即可——应用会**自动打开浏览器并预填一次性代码**（同时复制到剪贴板兜底），
     在网页上用账号密码（+两步验证）登录并点「Authorize」完成授权。若浏览器没有自动打开，
     可在应用内点「重新打开浏览器」，或手动访问提示的网址。
     GitHub 已于 2020 年移除 API 的密码直连，设备码是官方为桌面应用提供的账号密码登录方式。
   - **Gitee**：填用户名、密码与个人授权应用的 Client ID / Client Secret（Gitee 设置 → 安全设置 → 个人授权应用），
     通过 OAuth2 password 模式直接换取令牌。
   - 登录后该平台的所有仓库自动使用账户令牌；仓库单独保存的 Token 优先级更高。支持退出登录。
2. **本地上传**：选择图片或目录，预览确认后用「上传所选图片」/「上传整个目录」；可设置远程子目录、同名策略、提交说明和并发数。
3. **任务中心**：实时队列、暂停/继续/取消、失败重试（支持单张重试）、历史任务恢复。
4. **远程图片库**：读取远程图片、搜索/筛选/排序、大图预览、单张与批量下载。
5. **同步差异**：按 SHA-256 比较，勾选「仅本地」上传或「仅远程」下载；内容不同/出错的文件不自动同步。
6. **操作记录**：查看每次上传/下载的执行结果。

令牌只保存在系统凭据库，不写入数据库、配置或日志。keyring 3.x 的凭据后端是按 feature 开关的，
`Cargo.toml` 已按平台启用 `windows-native` / `apple-native` / `sync-secret-service`；
`save_token` 会在写入后立即回读校验，避免“显示保存成功但实际没存进去”。
凭据键为「平台:用户名/仓库:分支」，修改分支后需重新保存令牌。程序没有远程删除功能，所有覆盖操作都需要显式勾选确认。

---

## 五、安全与实现要点

- **路径安全**：远程子目录与下载目标都禁止绝对路径与 `..` 穿越。
- **上传校验**：校验扩展名与实际编码格式是否一致、文件完整性、100 MB 上限；加入队列后文件发生变化会被拒绝。
- **可靠下载**：先写临时文件再原子替换，中断不会留下半截的最终文件。
- **TLS**：reqwest 使用 `rustls-tls-native-roots`（操作系统根证书），证书校验保持开启，同时信任公司代理 / Clash / Fiddler 装入系统根证书的 CA。
- **重试**：429 / 500 / 502 / 503 / 504 与传输层错误按指数退避重试 4 次，4xx 不重试；重试时使用全新连接。
- **账号登录**：`accounts.rs` 实现 GitHub Device Flow 与 Gitee OAuth2 password grant，
  令牌同样写入系统凭据库（键 `account:平台:账号名`），当前账号记录在 SQLite `app_settings`；
  端点可用 `PIXHARBOR_GITHUB_WEB` / `PIXHARBOR_GITEE_WEB` / `PIXHARBOR_GITEE_API` 覆盖（测试用）。
- **网络代理**：本地上传页“上传设置”卡片中的“网络代理”栏，填 `http://127.0.0.1:7890` 之类的地址
  即可覆盖系统代理，修改立即生效；留空跟随系统/环境变量代理。socks5 暂不支持。
- **运行日志**：`%APPDATA%\PixHarbor\logs\pixharbor.log`（5 MB 自动轮转为 `.log.old`），
  记录启动、上传结果、重试与登录事件；凭据形状的字符串在写入前自动脱敏。
  日志级别可用环境变量 `RUST_LOG`（error/warn/info/debug/trace）调整，默认 info。
- **图片校验**：`validate_image` 按头信息解析 + 结束标记嗅探（与原版 PIL `Image.verify()` 语义一致），
  拒绝损坏/截断文件；29 MB JPEG 校验约 12 ms，无需全量像素解码。
- **提交方式**：本地上传页“上传设置”可选择“逐张提交”（原版行为，一张图一个 commit，支持断点续传）
  或“合并为一个提交”（Git Data API：并行创建 Blob → 一个 Tree → 一个 Commit → 更新引用，
  N 张图只产生 1 个 commit；分支被并发推送时自动从最新 HEAD 重试，已创建的 Blob 复用）。
- **拖拽导入**：把目录或图片文件直接拖进窗口即可加入上传队列（任务运行中忽略）。
- **同名冲突提示**：跳过策略下比较 Git Blob SHA——远程同名文件内容相同时提示“内容相同”，
  不同时提示“内容不同，已保留远程版本”，避免误以为内容一致。
- **缓存管理**：缩略图（每张仅几 KB）与原图（20-30 MB）分开管理——
  缩略图缓存优先长期保留（90 天 / 上限 100 MB），原图缓存 90 天 / 上限 4 GB，
  且近 10 分钟内活跃写入的文件不会被清理。这样远程图库首次下载原图生成缩略图后，
  之后打开即可秒开，不必每次重复下载 GB 级原图。仓库配置页显示各项大小与「立即清理缓存」按钮；
  若清理了原图，点击单张预览时会自动按需重下。内存中的解码纹理上限 300 张（约 60 MB）。
- **单实例保护**：Windows 命名 Mutex 防止同时启动两个实例争用同一 SQLite/缓存目录。
- **速率限制提示**：识别 GitHub `X-RateLimit-Remaining: 0` / HTTP 429，直接显示中文等待时间，
  不做无意义的四连重试。
- **大文件内存优化**：Blob/Contents 上传直接拼装 JSON 字节与 base64，避免中间 String/Value 二次拷贝。
- **版本更新提示**：启动时静默检查 GitHub Releases，发现新版本显示横幅（可忽略或一键前往下载）。
  传输层失败（`error sending request for url`）会在错误信息中带上底层原因（超时 / 代理拒绝 / 连接重置）
  与对应建议，便于区分网络抖动与配置问题。
- **超时**：连接 15s；普通请求总超时 60s；PUT 上传（含 base64 后的大图）放宽到 900s，
  以兼容慢速代理链路。
- **缩略图**：以完整仓库路径的 SHA-256 / 本地文件的路径+大小+mtime 作为缓存键；保持宽高比缩放（480×360 边界内）、应用 EXIF 方向、透明通道合成到白底；本地卡片用 `BoxFit.COVER` 裁剪显示，远程卡片与预览弹窗用 `BoxFit.CONTAIN`；最多 6 个线程并行生成；轻微截断的 JPEG 会尝试补齐 EOI 后解码，严重截断的给出明确提示。
