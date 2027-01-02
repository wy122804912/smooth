# AI 灵动岛增强设计（AGY 实时任务态 + Codex 双端/WSL 支持）

本文档记录 Smooth 个人增强分支（基于 `0.7.2`）中对 AI 灵动岛与 AI 面板的扩展设计，聚焦以下两类高频 Agent：
1. **Google Antigravity (AGY)**：实时任务态上岛（运行中 / 等待回答或确认 / 最近完成）。
2. **Codex（Windows + WSL 双端）**：升级任务信息展示（项目名、标题/来源、环境标记）、支持 WSL 会话监听与 WSL Codex 额度合并。

---

## 1. 设计目标与约束

1. **零唤醒省电原则**：严格遵守原版 Smooth 原则，绝不主动唤醒未运行的 WSL 发行版。通过 `wsl.exe --list --running --quiet` 判定目标发行版正在运行时，才访问 WSL 侧 AGY / Codex 数据。
2. **纯只读与隐私边界**：
   - 仅读取会话元数据（状态、项目名、标题、来源、时间）与生命周期事件；绝不读取密钥/Token，绝不在 UI 或无障碍树中展示 Prompt 正文或命令内容。
   - 灵动岛折叠态保持精简；展开 AI 面板展示项目名、标题、来源（Win/WSL）和已运行时长。
3. **复用现有开关、最小侵入上游**：
   - 开启 `ai.pill` 后：
     - `ai.agy != Agy::Off` 时自动开启 AGY 任务监听（遵循 `Agy::Windows` / `Agy::Wsl` 选择）。
     - `ai.codex == true` 时自动开启 Windows + 运行中 WSL 的 Codex 任务监听与额度合并。
   - 不改动上游 `core::agents::Maker::ALL`、不改动通知设置页和 40 个语言文件主干（仅按需补充极少量 `zh-cn.txt` 词条），降低后续同步上游 `0.7.x` 冲突。

---

## 2. 模块划分与核心改动点

### 2.1 `crates/core/src/ai_tasks.rs`（新增，纯逻辑 + 单元测试）

负责所有与 Windows API 无关的数据结构、解析器、状态演进与窗口匹配逻辑：

- **数据模型**：
  - `TaskSource`：`Agy` / `Codex`
  - `TaskEnv`：`Windows` / `Wsl`
  - `TaskPhase`：`Working` / `Waiting` / `Done` / `Aborted`
  - `AiTask`：
    - `key: String`（稳定唯一标识，如 `agy:<conversation_id>` / `codex:<env>:<session_id_or_path>`）
    - `source: TaskSource`
    - `env: TaskEnv`
    - `project: String`（从 `workspace_uris` 或 `cwd` 提取的项目目录名）
    - `title: String`（AGY 会话标题；Codex 若无标题则展示项目名或 `Codex`）
    - `origin: String`（可选来源标识，如 `Codex Desktop` / `CLI`）
    - `phase: TaskPhase`
    - `started_at: i64`（Unix 秒，用于计算稳定耗时）
    - `updated_at: i64`
  - `RecentDone`：
    - 保留最近 **5 分钟（300 秒）内最多 5 条**从 `Working`/`Waiting` 转为 `Done`/`Aborted` 的任务。
    - 提供 `push`、`prune(now)`、`dismiss(key)`、`clear()` 方法。
- **解析逻辑**：
  - **AGY 摘要解析**：解析 `conversation_summaries` 行（`conversation_id`、`title`、`workspace_uris`、`status`、`parent_conversation_id`、`killed`、`last_modified_time`、`waiting` 标记）；过滤已 `killed` 或子会话（子会话若处于等待态则沿父链冒泡到根会话）。
  - **AGY `transcript.jsonl` 等待态识别**：仅分析末尾有限字节，若最后一条有效模型步骤调用了 `ask_question` 且后续尚无对应 `USER_INPUT` 或完成结果，判定为 `TaskPhase::Waiting`。
  - **Codex 会话解析**：
    - 首行 `session_meta` 提取 `cwd` → `project`、`originator`/`source` → `origin`、`id` → 稳定会话键。
    - 增量解析 `event_msg`：`task_started` → `Working`，`task_complete` → `Done`，`turn_aborted` → `Aborted`；兼容常见提问/审批类事件名映射为 `Waiting`。
- **智能窗口匹配算法 `match_window`**：
  - 输入目标 `AiTask` 与当前窗口列表 `(hwnd, exe_name, title)`，按优先级打分：
    1. 进程属于目标应用生态（AGY：`Antigravity` / 常见 IDE；Codex：`Codex.exe` / `WindowsTerminal` / `Code` / `Antigravity` 等）且窗口标题包含任务标题或项目名；
    2. 窗口标题包含任务标题或项目名；
    3. 进程名兜底（AGY → Antigravity；Codex 优先 `Codex.exe`，WSL 来源或找不到时兜底终端窗口）。
  - 全部未命中返回 `None`，由 Shell 退回展开 AI 面板。

### 2.2 `crates/platform/src/wsl.rs`（新增）& `crates/platform/src/agents.rs`（复用/导出）

- 抽离或复用 WSL 探测能力：
  - `default_distro() -> Option<String>`：读取注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss`。
  - `is_running(distro: &str) -> bool`：调用 `wsl.exe --list --running --quiet`（带短期缓存，绝不拉起未运行的发行版）。
  - `home_unc(distro: &str) -> Option<PathBuf>`：仅在 `is_running(distro)` 为真时，查询并缓存默认用户的 Linux `$HOME`（一次 `wsl.exe -d <distro> --cd ~ --exec pwd`），拼装 `\\wsl.localhost\<distro>\<home_rel>`。
- **AGY 本地任务读取**（`crates/platform/src/agy_tasks.rs` 或并入 `wsl.rs`）：
  - **Windows 模式**：检查 `%USERPROFILE%\.gemini\antigravity\conversation_summaries.db-wal` / `.db` 的 `(len, mtime)`，变动时通过 `sqlite::Db` 只读查询最近活跃会话，并直接读 `brain/<id>/.system_generated/logs/transcript.jsonl` 末尾识别等待态。
  - **WSL 模式**：仅当默认发行版运行中时，先通过 UNC 路径 `\\wsl.localhost\<distro>\<home>\.gemini\antigravity\conversation_summaries.db-wal`（fallback `.db`）做廉价 `metadata()` 变更检测；仅在有变动或周期兜底时通过只读单次命令读取活跃会话摘要与运行中会话的末尾等待态（避免 Windows 9P 直接 mmap 打开 Linux WAL 导致锁冲突）。
- **WSL Codex 目录发现**：
  - 当默认发行版运行中时，直接返回 `\\wsl.localhost\<distro>\<home>\.codex`，由 `jobs.rs` 与 Windows `%USERPROFILE%\.codex` 统一通过普通只读文件 I/O 扫描，零子进程开销。

### 2.3 `crates/shell/src/` 集成

- **`jobs.rs`**：
  - 升级 `CodexActivity`：同时追踪 Windows 与运行中 WSL 的 Codex 会话（记录 `TaskEnv`、项目名、标题、来源、状态与起始时间），并在 `read_limits` 中将运行中 WSL 的 Codex `token_count` 读数纳入 `usage::newest_codex` / `usage::merge`（按最新 `seen` 自然合并）。
  - 新增 `AgyActivity` 与 `jobs::agy_activity`：按 stamp 增量轮询，产生当前活跃 AGY 任务及刚完成/中止的事件。
- **`state.rs` & `app.rs`**：
  - 在 `State` 中统一维护 `ai_tasks: Vec<AiTask>`（含 AGY + Codex 活跃任务）和 `ai_recent_done: RecentDone`（最近 5 分钟最多 5 条）。
  - 在 `App` 中调度 `Tick::Codex` / `Tick::AgyTasks`（复用 4 秒轮询与 stamp 跳过），处理状态跃迁：
    - `Working/Waiting -> Done/Aborted`：写入 `ai_recent_done`，并按 `alerts.in_pill` 与免打扰规则弹出灵动岛完成 Toast（点击绑定对应任务键）。
    - 新进入 `Waiting`：立即刷新灵动岛（优先提醒，并按需弹提示）。
  - 升级 `Pill` 优先级：等待操作的 AGY/Codex/T3 任务始终高于普通运行中任务；折叠态显示精简状态（如等待确认优先、单任务显示 `AGY · smooth` / `Codex · smooth` + 耗时、多任务显示总数与待处理数）。
- **`acts.rs`**：
  - 新增 `Act::AiTask(String)`（点击活跃或最近完成任务：智能匹配切窗；若是最近完成项则同时从最近完成列表标为已读移除）、`Act::AiDoneClear`（清空最近完成记录）。
  - `To::AiTask(String)` 替代或扩展原 `To::Codex`，点击完成 Toast 直接走智能切窗。
- **`views/bar.rs` & `views/widgets.rs`**：
  - `bar.rs`：更新 `Pill::Codex`（或统一 `Pill::AiTasks`）及 `whole()`、`task_summary()`、`brief()`，折叠态精简展示。
  - `widgets.rs`：
    - 活跃任务区：等待操作置顶，每行展示图标（铃铛/代码）、`AGY` / `Codex` + 项目名 + 会话标题、`Win`/`WSL` 标签、状态与耗时。
    - 最近完成区：紧随活跃任务区（或独立小节，带“清除”按钮），展示最近 5 分钟最多 5 条完成/中止记录，点击跳窗并移除。
- **`render.rs`**：
  - 更新现有 `pill-codex` / `pill-approval` 并新增 `ai-tasks` 离屏预览场景，验证暗色/亮色中文界面排版。
- **`docs/ZH_CUSTOM_ENHANCEMENTS.md`**：
  - 实现完成后同步更新个人增强说明文档。

---

## 3. 验证计划

1. **核心单测**：`cargo.exe test --workspace --locked`，覆盖：
   - AGY 摘要解析、子会话等待冒泡、`transcript.jsonl` `ask_question` 等待态判定；
   - Codex `session_meta` 项目名提取、Windows/WSL 双端去重与状态跃迁；
   - `RecentDone` 5 分钟过期、最多 5 条上限与点击移除；
   - `match_window` 标题/项目名/进程兜底打分逻辑。
2. **构建验证**：`cargo.exe build --release --locked`（或 `cargo.exe build --locked`）。
3. **离屏渲染预览**：运行 `smooth.exe --render ai-tasks ... zh-cn` 与 `pill-codex` 等场景，肉眼检查渲染 PNG，确认排版无截断、无重叠。
