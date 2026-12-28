# Sable Plus Native Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal** — 从 5b4507f 的桌面版逐项移植可操作流程，在 macOS 和 Windows 上通过功能与性能验收。任何未验证的流程保持未勾选。

**Architecture** — `native/` 独立构建，直接链接同一仓库的 `sable-core` 与 `sable-model`。GPUI 只持有视图状态。Tokio 管理核心和带订阅编号的事件，使用独立系统凭据、数据目录和应用标识。现用 Electron 的代码、预编译模块与发布工作流保持可用。

**Tech Stack** — Rust 1.100.1、GPUI 0.2.2、GPUI Component 0.5.1、Tokio、临时 Synapse、GitHub Actions。

---

下列命令从仓库根目录执行。功能范围及逐项验收以 [桌面功能清单](../../../native/parity.md) 为准。

### 1. 共享核心与存储

- [x] 在 `native/tests/session.rs` 使用临时目录与文件密钥，先验证空目录无账号、关闭后同目录能重开、事件能读出且失效实例拒绝请求。
- [x] 在 `native/Cargo.toml` 设置独立锁文件和核心优化级别。用 `cargo tree --manifest-path native/Cargo.toml -i matrix-sdk --locked` 确认只有上游固定版本。
- [x] 在 `native/src/client.rs` 通过 `Core::new`、`ExclusiveFileSessionStore` 和 `Core::run` 包装会话、房间、消息调用。桌面启动时安装独立系统密钥，退出时调用 `shutdown`。
- [x] 在 `native/src/bridge.rs` 应用快照与增量，拒收旧订阅。运行 `cargo test --locked --manifest-path native/Cargo.toml --lib --test session`，所有测试应通过。

### 2. 可用会话与加密回归

- [ ] 在 `native/src/main.rs` 与 `native/src/ui/` 接入可编辑的服务器、账号和密码，覆盖完整 MXID、域名、委派、错误重试。登录后测试选房间、草稿、收发、向前分页、重启恢复及退出。
- [x] 用 `native/tests/loopback.py` 创建仅本地可达、关闭联邦的临时 Synapse。由 `native/tests/loopback.rs` 调用相同客户端，验证两账号加密文字及图片、服务端密文与重新打开设备后的历史。运行 `python3 native/tests/loopback.py`，不读取真实用户资料。
- [ ] Mac 实机启动 `cargo run --manifest-path native/Cargo.toml --locked`。使用临时测试配置验证输入法、窗口焦点、切换房间与错误后恢复。

### 3. 聊天与 Plus 增强

- [ ] 对照清单，用同一批含中文、代码和图片的加密与普通房间，校验最新、最旧、相关、分页与跳转，空搜索不得吞掉本地结果。
- [ ] 验证格式化与高亮、回复、编辑、撤回、表情、转发、聊天记录、附件和系统看图。加密转出须确认，临时媒体限制权限并清理。
- [ ] 测试成员昵称与 MXID、未知在线状态、桥接和普通房间角色差异、可调侧栏与快捷键冲突。

### 4. 全量验收

- [ ] 逐条执行 `native/parity.md`，补齐多账号、设备验证和恢复、空间、管理、通话、设置、通知及无障碍。清单须区分复用的核心能力与已接入界面的能力。
- [ ] 与基线并行启动，验证应用标识、系统凭据、文件、回调和快捷键互不覆盖。错误路径和数据边界也纳入回归。

### 5. 交付与性能

- [ ] 新增独立 `.github/workflows/native.yml`，分别在 macOS 与 Windows 从源码执行格式、测试、发布构建和归档校验。在两个系统上运行并核对安装和卸载。
- [ ] 使用同机同数据、同样网络缓存条件与发布构建，交替运行基线和原生版。至少十轮测量进程启动至可操作房间、进程树稳定内存、空闲一分钟 CPU、搜索至结果可见的中位数和尾延迟。保留样本与环境，未改善项继续分析。
- [ ] 完整功能、双平台及性能证据齐备后再评估切换主力版本。不自动替换应用或迁移账户。
