# Smooth 本地增强维护说明

基于 fursonek/smooth 0.7.2（ab01cff）。翻译、中文日期和快速添加、输入法合成绘制、显示桌面组件均使用上游实现。不再维护外部词典与热重载入口。

- `core/src/config.rs` 将旧语言代码 zh 映射到 zh-cn，提供百度选项。新配置默认检查 [个人版 Release](https://github.com/wy122804912/smooth/releases/latest)，已有配置保留原开关。可在「设置 → 关于」中开启。点击更新后校验下载大小、SHA-256 和程序版本，启动失败时尝试回滚。
- `core/src/pinyin.rs` 和 `core/src/search.rs` 实现离线拼音、首字母和搜索快捷词。文件查询仍由 Windows 索引处理。拼音数据来自 [mozillazg/pinyin-data](https://github.com/mozillazg/pinyin-data)，见 [MIT 许可](PINYIN-DATA-LICENSE.txt)。
- `platform/src/wins.rs` 读写输入状态，Shell 每 400 ms 轮询，点击后提前刷新。输入法提示词条随上游各语言文件编译。
- `core/src/feeds.rs` 和 `shell/src/jobs.rs` 保留中文地名拆分与 Photon 查询，未命中时使用原版 Open-Meteo 查询。

以上源码路径均相对于 crates。

## 窄屏任务栏

屏幕空间不足时，Smooth 优先保留应用图标和“更多应用”入口，依次收起次要组件、精简状态区和灵动岛。空间恢复后自动展开。每块屏幕单独计算，不修改保存的布局。

应用栏溢出时，当前应用和运行中的应用排在未启动的固定应用前面。触摸可沿应用栏翻页，逻辑长度不超过 1100 的任务栏也接受远程鼠标拖动翻页。解锁后按住 Shift 拖动仍可排序。切换前台应用时回到第一页。

## 快捷面板

底部键盘按钮打开快捷键面板。可先选 Ctrl、Alt 或 Shift，再点目标键。组合键只发送一次，若焦点未回到原窗口则取消发送。触摸键盘不可用时尝试启动 Windows 屏幕键盘。

托盘刷新间隔为 3 秒。图标管理页区分用户隐藏、应用隐藏、空白图标和未返回的固定项。没有注册过且未固定的图标无法从现有列表判定。蓝牙置顶保存在 `quick.bluetooth_pins`，取消配对须在同一设备上再次确认。

## 构建与验证

升级时运行 `cargo test --workspace --locked` 和 `cargo build --release --locked`，并用 `smooth.exe --try` 手动检查输入状态、多屏任务栏和中文搜索。

## 与 Tools3000 共存

`general.tools3000` 默认关闭。Smooth 查找 Tools3000_MessageWindow 并校验进程名，将托盘搜索命令 WM_COMMAND 1005 投递给现有窗口。以后升级 Tools3000 时核对 TrayMenuId::Search 和 MessageWindowProc。命令投递成功并不保证搜索窗口实际出现。不会修改 Tools3000 文件或模拟键盘。

## AI 胶囊

`ai.pill` 默认关闭。额度复用 Plan、Seat 和原版面板。

- **Codex（Windows + WSL）**：开启 `ai.codex` 后同时扫描 Windows `%USERPROFILE%\.codex\sessions` 与运行中 WSL 默认发行版的 `~/.codex\sessions`（绝不唤醒未运行的 WSL），单目录最多检查最近 12 份文件、每次读取末尾最多 256 KiB。从 `session_meta` 提取项目名与来源，从 `event_msg` 更新运行中、等待确认、已完成和已中止状态，并将运行中 WSL 的 Codex 额度按最新时间与 Windows 侧合并。
- **Google Antigravity (AGY) 实时任务**：开启 `ai.agy`（Windows 或 WSL）后自动监听对应端 `conversation_summaries.db`（WSL 侧仅在默认发行版已运行时读取，优先通过 `-wal` 变更跳过无变化轮询），并结合 `transcript.jsonl` 末尾识别提问/等待操作态。子会话等待状态会冒泡到根会话。
- **展示、留存与跳窗**：灵动岛折叠态精简展示等待态或项目名与耗时；AI 面板按“等待操作优先”列出项目名、会话标题、来源（Win/WSL）与耗时，并保留最近 5 分钟内最多 5 条“最近完成”记录（点击跳窗并自动移除，支持一键清除）。点击任务或提醒按标题、项目名与应用进程智能匹配并切换目标窗口。额度恢复提醒沿用 `ai.warn`。

离屏预览使用 `smooth.exe --render ai-tasks ai-tasks.png zh-cn`，另支持 `pill-limits`、`pill-codex`、`pill-approval`、`settings-general` 和 `settings-ai`。

## Google Antigravity 额度

在「设置 → AI 额度 → 数据来源 → Antigravity (agy)」选择 WSL 或 Windows。默认关闭，配置项为 [ai] 下的 agy，允许 off、wsl 和 windows。

- WSL 通过默认发行版的默认用户运行 `wsl.exe --cd ~ --exec ./.gemini/bin/agy usage --json`，不依赖交互式 PATH。第一次使用时先在对应的 WSL 终端运行 `~/.gemini/bin/agy` 并按提示登录。桌面应用与 CLI 的登录状态可能不同。启用后定时检查可能会启动 WSL。
- Windows 先查找 %LOCALAPPDATA%\agy\bin\agy.exe，再查找 PATH 中的绝对目录。仅安装桌面应用不会自动提供 agy.exe。
- 由[官方 CLI](https://antigravity.google/docs/cli/commands/usage)联网查询，每次完成后间隔 5 分钟，未登录时隔 1 分钟重试，15 秒超时。Smooth 不读取登录令牌，不保存命令输出。
- Gemini 和 Claude/GPT 按实际返回的模型组分别展示百分比。没有返回重置时间时省略倒计时。若要在灵动岛轮换某一组，请在「账户」中将该组设为「任务栏」，并打开 AI 灵动岛增强。
- 执行 `smooth.exe --render agy agy.png zh-cn` 可离屏查看模拟额度界面。
