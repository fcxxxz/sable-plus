# <img src="src/lib/assets/res/svg/logo.svg" alt="" width="32" height="32"> Sable Plus

面向 macOS、Windows 和 Linux 的 Matrix 桌面客户端。基于 [Sable v26.12.3](https://git.sable.moe/SableClient/sable-next/src/tag/v26.12.3) 独立维护，沿用 Svelte 界面、Electron 桌面运行时和 Rust Matrix 核心。

Sable Plus is an independent community fork of Sable, maintained separately from SableClient. See the [desktop build guide](SABLE-PLUS.md) and the [original project documentation](README.upstream.md).

## 下载和自动打包

- [GitHub Releases](https://github.com/fcxxxz/sable-plus/releases) 提供已发布的版本。每个 Release 附五个平台的包、对应源码和 SHA-256 校验文件。
- [Sable Plus Desktop Release](https://github.com/fcxxxz/sable-plus/actions/workflows/desktop-release.yml) 支持手动试构建。维护者选择 **Run workflow** 后，构建产物会保留 7 天，不创建标签或发布版本。

| 系统 | 架构 | 文件 |
| --- | --- | --- |
| macOS | Apple Silicon、Intel | `macOS-arm64.zip`、`macOS-x64.zip` |
| Windows | x64 | `Windows-x64.zip` |
| Linux | x64、ARM64 | `Linux-x64.tar.gz`、`Linux-arm64.tar.gz` |

macOS 版本使用本地签名，未经过 Apple 公证。Windows 便携包未签名，解压后运行 `Sable Plus.exe`。Linux 解压后运行 `sable-plus`，需安装 Electron 运行所需的系统库。

维护者推送形如 `v1.2.3` 的标签会自动发布正式版。推送 `v1.2.3-rc.1` 等带后缀的标签会发布预发行版。测试、打包和校验全部通过后才会创建 Release。详见 [打包说明](SABLE-PLUS.md)。

## 日常使用

| 功能 | Sable Plus 的改动 |
| --- | --- |
| 唤出窗口 | 应用运行时，Mac 按 `⌘ Shift S`，Windows 按 `Ctrl Shift S`。窗口在前台时再按一次可隐藏。在「设置 → 桌面 → 窗口」中可以关闭。 |
| 登录 | 可以直接填写 Matrix 服务器域名或完整地址。手动指定的地址优先于 MXID 中的域名。 |
| 消息搜索 | 可切换当前房间和全部房间。服务器在单个房间返回空的第一页时，会按原排序查询本地索引。 |
| 群成员 | 同时显示昵称与 MXID，支持按任一字段搜索。Pylon 桥接群单独显示群主和管理员。 |
| 多任务 | 讨论串、成员和搜索面板可调宽度，缩放窗口时保留筛选状态。 |
| 消息和媒体 | 支持离线代码高亮，点击图片可用系统默认应用打开原图。从加密房间转到未加密或状态未知的房间前需要确认。 |

客户端使用独立的 `local.sable.plus` 数据目录和密钥存储。首次使用需单独登录。查看加密历史消息时仍需该设备拥有对应的解密密钥。系统看图工具可能保留自己的最近打开记录。

## 从源码开始

桌面版的构建和测试以 Node.js 26、pnpm 12.26.0 为基准。下列命令适用于 macOS 或兼容的 shell。

```sh
git clone https://github.com/fcxxxz/sable-plus.git
cd sable-plus
pnpm install --frozen-lockfile --ignore-scripts
export SABLE_DESKTOP_ONLY=1 SABLE_BUILD_FLAVOR=stable SABLE_FOSS=1
export VITE_APP_VERSION=26.12.3 VITE_SENTRY_DSN="" SENTRY_AUTH_TOKEN=""
node_modules/.bin/vitest run --project node --project happy-dom --testTimeout=20000
VITE_SABLE_PLUS=1 node_modules/.bin/vite build
```

这些命令生成桌面端界面资源。打包完整应用还需匹配的 Electron 和原生模块，详见 [SABLE-PLUS.md](SABLE-PLUS.md)。仓库附带与 26.12.3 匹配的 WASM 模型和绑定，模型源码位于 [crates/sable-model](crates/sable-model) 和 [crates/sable-model-wasm](crates/sable-model-wasm)。

macOS Apple Silicon 版本已在真机运行。其他平台完成了交叉打包和架构检查，仍需验证真机运行。当前版本采用手动更新。

## 可选的 Pylon 桥接补丁

[合并转发补丁和说明](contrib/matrix-pylon/README.md) 供 Matrix Pylon 服务维护者使用。补丁在新消息进入 Matrix 前解析合并转发中的昵称和文字。仅收到 `[Chat History]` 占位文字的旧消息缺少原始记录 ID，无法靠安装客户端恢复。

## 来源与许可

- 上游基准为 [SableClient/sable-next 的 f707103](https://git.sable.moe/SableClient/sable-next/commit/f707103f1fa9357d946a8e1463277c4b37948dab)。本仓库从该版本的源码快照开始，保留上游版权和许可声明。
- 桌面客户端遵循 [AGPL-3.0-or-later](LICENSE)。音效及品牌分别见 [LICENSE.sound](LICENSE.sound) 与 [TRADEMARKS.md](TRADEMARKS.md)。
- 本项目的[发布流程](.github/workflows/desktop-release.yml)只向当前仓库发布。上游自动发布流程归档在 [.github/upstream-workflows](.github/upstream-workflows)。
