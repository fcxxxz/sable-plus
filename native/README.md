# Sable Plus Native

Rust 和 GPUI 编写的独立桌面开发版。直接链接仓库中的 `sable-core` 和 `sable-model`，使用单独的 Cargo 工作区。功能对照见 [桌面验收清单](parity.md)。完整桌面版仍由仓库原有的 Electron 工作流构建。

## 本地运行

在本目录运行下列命令，Rustup 会读取上级目录的工具链配置。macOS 需要 Xcode，Windows 原生构建使用 Visual Studio 的 C++ 工具链、Windows SDK、Perl 和 NASM。

```sh
cargo run --locked
```

服务器支持域名和 HTTPS 地址。使用完整 Matrix ID 可以留空，手填地址优先。明文 HTTP 仅供回环测试。登录以新设备进行，请保留可用的已验证设备。新设备需要先恢复加密密钥才能读取旧消息，未曾备份的密钥无法通过服务器找回。

应用标识和系统凭据服务名是 `io.github.fcxxxz.sable-plus-native`，本地数据由 `directories::ProjectDirs` 定位。不要复制在用的凭据或数据库到开发目录。退出程序保留会话，在客户端退出账号会注销该设备。

## 账号与加密

- 点击左下角账号名添加、切换或移除账号。登录失效时可从列表选中对应账号重新认证。切换时保留各个账号的内存草稿，退出程序后草稿不会保留。
- 在「桌面设置 → 设备与加密恢复」查看设备、修改设备名称、选择其他设备撤销登录。当前设备通过左下角的退出按钮注销。退出前会检查验证和密钥备份状态。
- 在设备列表选择要验证的设备，在另一端接受请求。可以核对表情或数字，也可以让另一端扫码，或从 PNG、JPEG 图片读取本次验证二维码。只有两端都完成后才会显示验证成功。遇到不一致时请选择「不一致」，不要继续确认。
- 首次设置恢复时请把恢复密钥保存到安全的位置。换设备后输入已有恢复密钥或口令，再下载备份。现有备份不会自动覆盖。
- 密钥文件支持导出全部房间或当前加密房间。两次输入相同口令后保存到新文件。在目标设备导入时选择文件并输入该口令。不要把口令与文件放在一起。

## 会话与搜索

- ⌘K 或 Ctrl+K 聚焦会话过滤框。Enter 发送，Shift+Enter 换行。
- ⌘F 或 Ctrl+F 打开消息搜索。选房间范围、发送者或排序，再按 Enter。⌘Enter 或 Ctrl+Enter 打开首条结果的上下文，Esc 收起搜索面板。
- 普通关键词使用本地索引。全中文标点及含中文句读的查询片段按原文匹配，例如 `，。` 只匹配相邻符号。大范围搜索罕见标点时需要检查更多已索引的正文。
- 非加密单房间可选择服务器搜索。首屏为空会补查本地，后续翻页保留该来源。离线或未完成索引时，结果仅覆盖设备已有的可检索消息。

## 房间设置

房间顶部的设置按钮可修改名称、主题、加入方式、历史可见范围和个人私聊标记。操作取决于服务器策略与账号在对应房间的权限。未加密房间可确认开启端到端加密，旧消息不会追溯加密。状态未知时请刷新确认。

## 消息操作

- 将指针移到消息上可以回复、回应和复制。右键或点「…」可以编辑自己的消息、多选、转发或撤回。编辑时按 Esc 取消，原草稿会恢复。点击「已编辑」查看各版本，剧透要逐个展开。无法保留原格式时会阻止编辑。
- Markdown 和代码块在本机渲染。代码块可以切换行号、换行、展开或复制全文。Tab 可聚焦剧透和行内图片，按回车或空格操作。普通行内图片交给系统默认看图程序，带链接的图片先显示目标地址。
- 转发可跨筛选选择多个会话。来源可能加密而接收方无法确认加密时，先核对风险列表。内容修订或目标变化会使旧确认失效。若只有部分转发成功，请按失败明细单独处理。
- 搜索换页时保留已有结果，索引变化后可手动刷新。首次打开实时会话且可见消息不足 20 条时，后台补取一页，不自动连续翻页。

## 桌面偏好

会话列表左下角的设置按钮可开关成员 Matrix ID、恢复侧面板宽度和管理唤窗快捷键。拖动搜索或成员面板分隔线，松开后保存。用 Tab 选中分隔线后，左右方向键可调整宽度，回车恢复默认。

为与在用的 Electron 客户端共存，Native 初次启动不占用全局快捷键。开启后，macOS 使用 ⌘⇧S，Windows 使用 Ctrl+Shift+S。再次按键隐藏前台窗口，关闭开关或退出应用会释放快捷键。注册失败时可以在设置中重试。偏好只保存在 Native 的本地配置目录。

## 验证和打包

界面回归使用 GPUI 的 TestAppContext。每个用例在进程内创建虚拟窗口，使用内存中的焦点、输入和剪贴板以及独立的临时配置目录。测试不会注册系统快捷键，图片打开动作只检查发给核心的请求。涉及系统唤窗、系统看图、输入法和真实显卡的验收要在独立桌面环境进行。

```sh
cargo fmt --check
cargo clippy --locked --features ui-tests --all-targets --no-deps -- -D warnings
cargo test --locked --features ui-tests
cargo test --locked --features ui-tests --bin sable-plus-native ui::headless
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
