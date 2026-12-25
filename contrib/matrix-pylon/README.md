# Matrix Pylon 合并转发补丁

该补丁用于部署 Matrix Pylon 的服务器。Sable Plus 客户端无需安装此补丁。上游为 [duo/matrix-pylon](https://github.com/duo/matrix-pylon)，基准提交为 `077829f112379e1a28ed7924f91c5496481dc09a`，遵循上游 AGPL-3.0 许可。修改日期为 2026 年 12 月 25 日。

## 适用范围

原始程序将 OneBot 的 forward 消息段转换成固定文本。补丁在收到单个 forward 消息段时，优先解析 NapCat 随附的 content。缺少可用内容时通过当前 OneBot 连接请求 get_forward_msg。桥接成功时，Matrix 房间中的成员可以看到原记录的显示名和文字。这些内容将按照该房间的可见范围、保留和加密设置处理。请先在单独的测试群中确认预期的可见范围。

图片、音频、附件和嵌套合并转发仅显示类型，不访问其中的外部地址。最多处理 100 条记录，正文限制约 7200 UTF-8 字节。原始卡片与其他消息段混排、没有内嵌内容且缺少 ID、客户端不支持获取合并转发或请求失败时保留上游行为。部署前已发往 Matrix 的占位文字不含原记录 ID，无法由这份补丁补回。

## 在桥接源码目录中验证

将下方命令中的路径替换为 [matrix-pylon-chat-history.patch](matrix-pylon-chat-history.patch) 的本地路径。

```sh
git rev-parse HEAD
git apply --check /path/to/matrix-pylon-chat-history.patch
git apply /path/to/matrix-pylon-chat-history.patch
go test -tags goolm ./...
```

用现有桥接服务的构建流程生成新版本，保留原来的配置、密钥和数据库。部署前请保留可回退的旧版本。测试时在测试群发送一条合并转发，检查昵称、正文、中文和图片标记，并确认历史中的提及不会给其他人发送提醒。若未生效，请检查该桥接连接是否提供 get_forward_msg 接口以及响应字段是否与测试样本一致。
