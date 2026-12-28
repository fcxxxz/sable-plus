# Sable Plus Native

Rust 和 GPUI 编写的独立桌面开发版。直接链接仓库中的 `sable-core` 和 `sable-model`，使用单独的 Cargo 工作区。功能对照见 [桌面验收清单](parity.md)。完整桌面版仍由仓库原有的 Electron 工作流构建。

## 本地运行

在本目录运行下列命令，Rustup 会读取上级目录的工具链配置。macOS 需要 Xcode，Windows 原生构建使用 Visual Studio 的 C++ 工具链、Windows SDK、Perl 和 NASM。

```sh
cargo run --locked
```

服务器支持域名和 HTTPS 地址。使用完整 Matrix ID 可以留空，手填地址优先。明文 HTTP 仅供回环测试。登录以新设备进行，请保留可用的已验证设备。本开发版尚未完成密钥备份恢复流程，不能保证新设备可读以前的加密消息。

应用标识和系统凭据服务名是 `io.github.fcxxxz.sable-plus-native`，本地数据由 `directories::ProjectDirs` 定位。不要复制在用的凭据或数据库到开发目录。退出程序保留会话，在客户端退出账号会注销该设备。

## 会话与搜索

- ⌘K 或 Ctrl+K 聚焦会话过滤框。Enter 发送，Shift+Enter 换行。
- ⌘F 或 Ctrl+F 打开消息搜索。选房间范围、发送者或排序，再按 Enter。⌘Enter 或 Ctrl+Enter 打开首条结果的上下文，Esc 收起搜索面板。
- 普通关键词使用本地索引。全中文标点及含中文句读的查询片段按原文匹配，例如 `，。` 只匹配相邻符号。大范围搜索罕见标点时需要检查更多已索引的正文。
- 非加密单房间可选择服务器搜索。首屏为空会补查本地，后续翻页保留该来源。离线或未完成索引时，结果仅覆盖设备已有的可检索消息。

## 验证和打包

```sh
cargo fmt --check
cargo clippy --locked --all-targets --no-deps -- -D warnings
cargo test --locked
```

双账号加密测试需要独立的 Python 3.12 环境，临时 Synapse 只监听回环地址。以下命令适用于 macOS，脚本会在退出时清理测试目录。

```sh
python3.12 -m venv target/loopback
target/loopback/bin/python -m pip install --only-binary=:all: matrix-synapse==1.143.0 prometheus-client==0.21.1
target/loopback/bin/python tests/loopback.py
```

在目标系统执行 `cargo build --release --locked`。选择对应的打包命令，产物位于 `target/artifacts`。macOS 使用本机临时签名，Windows 包没有发行商签名。

```sh
python3 package.py macos-arm64 target/release/sable-plus-native
python package.py windows-x64 target/release/sable-plus-native.exe
```

[独立工作流](../.github/workflows/native.yml) 生成开发包、SHA-256 校验文件和对应源码，不发布正式 Release。保留上游 Sable 的 [AGPL 许可](../LICENSE)。
