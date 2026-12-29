# Sable Plus Native 桌面功能验收矩阵

对照同仓库 `5b4507f` 的 Sable Plus 桌面包。行尾是该提交下相对仓库根目录的入口，可用 `git show 5b4507f:路径` 查阅。编号用于关联测试，箭头左侧是操作，右侧是可观察结果。空框表示尚未通过原生端验收。只有在 GPUI 窗口完成流程并核对结果后才勾选，编译成功、静态界面或核心接口可用均不足以通过。

使用独立测试环境。准备普通用户 A、管理员 B，给 A 登录两台设备，建立同名成员、私聊、明文房间、加密房间和含子房间的空间。用另一端核对收发和权限，重启复核持久化。删除账号、重置身份、升级房间等只用可丢弃的数据。平台、服务器或权限有条件的项目分别验证可用和受限情形，缺少环境时保留空框。

## Plus 分叉行为

- [ ] **P01** 输入域名或完整服务器地址，再填不同域名的 MXID → 手填服务器优先，清空后可重新发现，错误地址可修正。 `src/lib/features/auth/login/LoginForm.svelte`
- [ ] **P02** 在 macOS 按 ⌘⇧S、Windows 按 Ctrl+Shift+S → 后台唤起、最小化恢复、前台隐藏。关闭「桌面 → 窗口」开关或退出后释放组合键，Linux 无此开关。 `electron/src/window-hotkey.ts`
- [ ] **P03** 消息搜索切换本房间和全部房间，保留关键词与发送者条件 → 结果范围对应，按相关度、最新、最早均可重排。 `src/lib/features/search/SearchView.svelte`
- [ ] **P04** 允许服务器搜索，在单房间为同一关键词建立超过 30 条本地索引记录，让服务器首屏成功返回空 → 最新或相关度排序只补查本地一次，翻页沿用来源和顺序。最早排序、仅本地、服务器已有结果后翻到末页均不重复补查。 `src/lib/features/search/message-search.svelte.ts`
- [x] **P05** 按昵称及 MXID 搜同名成员，复制其中一人的 ID，关闭显示 ID 后重开 → 默认同时显示昵称和 MXID，复制不打开资料卡，显示偏好保留，匹配数与总数分开。 `src/lib/features/room/members/MembersDrawer.svelte`
- [ ] **P06** 在大群滚动、过滤、切换在线分组 → 未知状态不误判离线，每次只为可见成员补查至多 20 人，状态返回引起的重排不连续触发请求。 `src/lib/features/room/members/visible-member-presence.ts`
- [ ] **P07** 比较 Pylon 和普通房间中权力等级 75、50、100 的成员 → Pylon 分别显示群主、管理员、Matrix 房管，自定义标签优先，实际授权不变。 `src/lib/features/room/members/power-tags.ts`
- [ ] **P08** 分别拖动成员、讨论串和搜索面板，缩窄再放宽窗口 → 输入区可用，成员筛选、搜索条件和排序仍在，重开恢复已提交的宽度。 `src/lib/features/room/room-panel-size.svelte.ts`
- [ ] **P09** 断网打开 Rust、Python、JSON 和未知语言的多行代码，开关行号与自动换行，切换明暗主题并复制 → 内置语法有高亮，无法高亮时保留原文，复制内容不含行号。 `src/lib/ui/code-highlight.ts`
- [ ] **P10** 点击加密房间内已解密的 PNG 原图，再测伪装位图的文件、SVG 和超过 100 MiB 的图片 → 系统看图程序只接收合规原图，失败有提示，私有临时副本 15 分钟后或退出时清理。 `electron/src/system-image.ts`
- [ ] **P11** 按房名、房间 ID、别名及私聊对象搜索转发目标，跨筛选多选 → 仅已加入的非空间房间可收件，保留选择，可按消息限制选择是否附带来源。 `src/lib/features/room/messages/MessageForwardDialog.svelte`
- [ ] **P12** 从加密或加密状态未知的房间单条及批量转发到混合目标 → 逐一列出明文和状态未知的目标，明确确认前拦截发送，更改选择后须重确认，取消时对端无消息。 `src/lib/features/room/messages/MessageForwardDialog.svelte`
- [x] **P13** 对比 Pylon 用户发送的纯文本「[Chat History]」、同名链接和其他用户发送的同名文本 → 只对桥接占位消息解释记录缺失，保留真实链接及普通文本。 `src/lib/features/room/timeline/TimelineMessage.svelte`
- [ ] **P14** 用鼠标和键盘打开富文本中的行内图片，再试受剧透保护、带链接的图片和自定义表情 → 普通图片可查看，剧透先揭示，链接和表情保留原行为。 `src/lib/features/room/messages/FormattedBody.svelte`
- [ ] **P15** 折叠侧栏并缩窄窗口，从图标打开搜索、成员和房间设置，展开再收起编辑器 → 图标有对应提示，工具栏可换行，选中状态和读屏动作名随操作更新。 `src/lib/features/sidebar/RoomNavActions.svelte`、`src/lib/features/room/RoomHeader.svelte`、`src/lib/features/composer/ComposerField.svelte`

## 登录、账户与启动

- [ ] **A01** 用用户名及完整 MXID 分别登录，先输错密码再纠正 → 服务器支持的方法可选，错误能重试，成功后进入对应账号。 `src/lib/features/auth/login/login-controller.svelte.ts`
- [ ] **A02** 分别走 SSO、OIDC，在浏览器取消、重试并完成回调 → 正确请求回到发起窗口，过期或不匹配的回调不建立会话。 `src/lib/auth/redirect.ts`、`electron/src/auth-loopback.ts`
- [ ] **A03** 支持二维码登录时用已登录设备授权新设备，再取消一次 → 只有确认的设备建立会话，拒绝或过期后可重新发起。 `src/lib/features/qr-login/QrLinkDialog.svelte`
- [ ] **A04** 测试开放注册、浏览器注册及忘记密码 → 按服务器能力进入对应流程，验证后可登录，关闭注册时有明确反馈。 `src/lib/features/auth/registration/RegistrationCard.svelte`、`src/lib/features/auth/reset-password/ResetPasswordPage.svelte`
- [ ] **A05** 首次登录设置资料、设备验证或恢复、外观、聊天布局、同步和通知，中途重启 → 按账号和设备继续待办步骤，完成后回到目标页面。 `src/lib/features/auth/setup/SetupFlow.svelte`
- [ ] **A06** 添加第二账号、切换、重启、让其中一个会话失效并重新认证 → 房间、草稿、通知和密钥不串号，另一账号仍可用。 `src/lib/features/sidebar/AccountManager.svelte`
- [ ] **A07** 未验证或未备份时请求退出，取消后再确认 → 提示恢复风险并可进入安全设置，取消保留会话，确认只退出所选账号。 `src/lib/features/sidebar/SignOutWarningDialog.svelte`
- [ ] **A08** 修改头像、昵称、简介、联系方式与屏蔽列表，尝试改密或注销 → 保存后重新加载一致，敏感操作按服务端要求验证，取消不改变账号。 `src/lib/features/settings/AccountSettings.svelte`
- [ ] **A09** 模拟启动失败、会话恢复失败和运行时断线，再恢复服务 → 能区分错误、重试并继续同步，已有会话不被静默清空。 `src/lib/ui/SessionRestoreError.svelte`、`src/lib/ui/CoreHealthBanner.svelte`

## 身份验证与加密

- [ ] **K01** 查看已登录设备，重命名、单选及批量撤销其他会话 → 当前设备可辨认，取消不撤销，确认并完成认证后列表与另一端一致。 `src/lib/features/settings/DevicesSettings.svelte`
- [ ] **K02** 两端发起和接受验证，分别比较表情、扫码，测试不匹配及超时 → 仅双方完成确认后标记可信，取消能重试。 `src/lib/features/settings/DeviceVerificationDialog.svelte`
- [ ] **K03** 设置恢复密钥，在新设备先输错再解锁并下载备份 → 错误明确，显示进度和失败数，已备份历史恢复可读，无密钥消息给出无法解密提示。 `src/lib/features/settings/KeyBackupSettings.svelte`、`src/lib/features/room/timeline/UndecryptableNotice.svelte`
- [ ] **K04** 用口令导出单房间和全部密钥，换设备用错误及正确口令导入 → 拒绝错误口令，导入结果与解密范围匹配。 `src/lib/features/settings/RoomKeyFile.svelte`、`src/lib/features/room/settings/RoomKeyExportDialog.svelte`
- [ ] **K05** 在支持的服务器开关「离线时接收密钥」，再取消和确认身份重置 → 缺恢复密钥时有提示，重置有风险说明，确认后信任状态更新。 `src/lib/features/settings/DehydratedDeviceSettings.svelte`、`src/lib/features/settings/ResetIdentityDialog.svelte`
- [ ] **K06** 从成员卡查看并屏蔽或解除屏蔽设备，让已验证联系人变更身份后再发消息 → 显示身份变化、受影响成员和发送阻断原因，未经选择不绕过验证。 `src/lib/features/room/members/UserSecurityDialog.svelte`、`src/lib/features/room/timeline/TimelineSendFailure.svelte`
- [ ] **K07** 对照私密、公开、未知状态房间，在测试房间取消再确认开启端到端加密 → 标题栏不误报，开启后消息和附件能由可信端解密，界面不提供关闭加密操作。 `src/lib/features/room/RoomHeader.svelte`、`src/lib/features/room/settings/RoomEncryptionSettings.svelte`

## 导航、搜索与收件箱

- [ ] **N01** 在首页、私聊、房间和空间间切换，收藏、标为未读、按最近活动或名称排序，再重启 → 当前选择、排序、预览和未读标记符合侧栏偏好。 `src/lib/features/sidebar/RoomNav.svelte`、`src/lib/features/sidebar/RoomOptionsMenu.svelte`
- [ ] **N02** 在侧栏固定空间、调整顺序、更换图标、重命名文件夹并移出空间 → 组织方式保留，移出文件夹不退出空间。 `src/lib/features/sidebar/NavigationRail.svelte`、`src/lib/features/sidebar/RailFolderMenu.svelte`
- [ ] **N03** 从目录、地址或 Matrix 链接寻找房间和用户，试着加入、敲门、发起私聊以及打开已加入房间 → 预览、目标和申请状态正确，不重复创建已有会话。 `src/lib/features/room/discovery/FindOrJoinDialog.svelte`、`src/lib/features/direct/CreateChatForm.svelte`
- [ ] **N04** 从收件箱切换通知、邀请、入群申请和书签，接受或拒绝，点消息跳转 → 选中正确房间及事件，列表和未读数同步更新。 `src/lib/features/inbox/InboxView.svelte`
- [ ] **N05** 组合短语、发送者、房间、空间及日期过滤，删除筛选并快速改词 → 结果有上下文、能跳原文，无法解析的条件和空空间不扩大搜索，迟到结果不覆盖新词。 `src/lib/features/search/SearchView.svelte`
- [ ] **N06** 制造重复命中、下一页失败和索引更新，随后重试及刷新 → 保留已加载页，重试原偏移量，重复事件只显示一次，刷新提示可用。 `src/lib/features/search/message-search.svelte.ts`
- [ ] **N07** 改变索引抓取、容量、共享及服务器搜索开关，查看索引状态 → 后续查询遵循设置，共享和索引进度可核对。 `src/lib/settings/registry/search.ts`、`src/lib/features/settings/SearchSharingStatus.svelte`
- [ ] **N08** 为私聊、群聊、空间和单房间分别设通知规则，发送普通消息、提及和关键词 → 继承、覆盖和静音可区分，角标、横幅及声音按规则触发。 `src/lib/features/notifications/NotificationDefaults.svelte`、`src/lib/features/room/RoomNotificationSubmenu.svelte`
- [ ] **N09** 先拒绝再允许系统通知，隐藏加密消息内容，点通知、读消息并运行排障 → 不泄露正文，能定位正确消息，按设置清除已读提醒，排障显示权限状态。 `src/lib/settings/registry/notifications.ts`、`src/lib/features/notifications/NotificationTroubleshooter.svelte`
- [ ] **N10** 添加公开目录服务器，分别搜索房间和空间、加载更多、打开已加入的条目，再移除服务器 → 范围、数量和分页与所选服务器一致，地址无效时可纠正。 `src/lib/features/room/discovery/RoomDirectory.svelte`

## 时间线、输入与消息操作

- [ ] **M01** 打开有未读的长历史，上滚加载旧页，同时接收新消息，再跳指定时间和最新消息 → 阅读位置稳定、事件无重复，日期、未读线和跳转目标正确。 `src/lib/features/room/timeline/TimelineList.svelte`、`src/lib/features/room/timeline/JumpToTimeDialog.svelte`
- [ ] **M02** 让 B 输入、发送、阅读并更改房间状态 → 输入提示消退，回执可展开到具体人员与时间，入退群等事件按偏好分组或隐藏。 `src/lib/features/room/timeline/TypingIndicator.svelte`、`src/lib/features/room/timeline/ReceiptsDialog.svelte`
- [ ] **M03** 用中文输入法选词、跨行粘贴、撤销重做、切换回车行为和展开编辑器 → 选词不误发，换行保留，发送一次只生成一条消息。 `src/lib/features/composer/editor/ComposerEditor.svelte`
- [ ] **M04** 在两个房间和各自讨论串写不同草稿，进入编辑旧消息后取消再切换 → 分账号、房间和讨论串恢复原草稿，发送仅清空当前草稿。 `src/lib/features/composer/RoomComposer.svelte`
- [ ] **M05** 组合粗体、引用、链接、行内代码、剧透、用户及房间提及，切换富文本设置 → 对端格式和真实提及对象正确，剧透须主动揭示。 `src/lib/features/composer/ComposerFormatting.svelte`、`src/lib/features/room/messages/FormattedBody.svelte`
- [ ] **M06** 从自动补全运行斜杠命令和机器人命令，缺参数或权限时重试 → 显示用法或错误，成功操作只影响目标房间。 `src/lib/features/composer/slash-commands.ts`、`src/lib/features/composer/BotCommandForm.svelte`
- [ ] **M07** 断网发送两条，恢复后对失败消息分别重试和删除 → 本地待发、失败及成功可区分，对端只收到一份重试成功的消息。 `src/lib/features/room/timeline/TimelineSendFailure.svelte`
- [ ] **M08** 回复、跳转原文、编辑自己的消息、查看历史差异、撤回并填写原因 → 两端引用及修订一致，普通用户不能修改他人消息。 `src/lib/features/room/messages/MessageActions.svelte`、`src/lib/features/room/messages/EditHistoryDialog.svelte`
- [ ] **M09** 添加及撤销反应、查看参与人、复制文本和链接、收藏与置顶再取消 → 反应计数正确，个人书签与房间共享置顶分离。 `src/lib/features/room/messages/MessageContextMenu.svelte`、`src/lib/features/room/RoomPinList.svelte`
- [ ] **M10** 多选己方和他人消息，复制、收藏、举报、删除并模拟部分失败 → 按权限限制操作，显示处理进度，部分失败时只保留失败项选中，取消不误删。 `src/lib/features/room/messages/MessageSelectionBar.svelte`
- [ ] **M11** 从一条消息建讨论串，另一端回复，再从未读讨论串列表打开、置顶、从侧栏移除并恢复 → 根消息、回复数、最新摘要和已读状态更新，发送落在指定串。 `src/lib/features/room/conversation/ThreadView.svelte`、`src/lib/features/room/RoomThreadsPanel.svelte`
- [ ] **M12** 定时发送，编辑计划、立即发送、删除并撤销，再测服务器不支持定时的情形 → 列表、时间及发送次数正确，不支持时不误报成功。 `src/lib/features/composer/ScheduledMessages.svelte`
- [ ] **M13** 创建单选、多选及隐藏结果的投票，投票、查看参与人并结束 → 遵守可选数量与公开时机，结束后禁止继续投票。 `src/lib/features/composer/PollComposer.svelte`、`src/lib/features/room/timeline/TimelinePoll.svelte`
- [ ] **M14** 新增和选择多个消息身份，测试简写触发、改用其他身份、导入与恢复备份 → 发送者展示、适用范围和恢复内容一致，取消恢复不覆盖现有身份。 `src/lib/features/settings/PersonaSettings.svelte`、`src/lib/features/room/messages/MessageReproxyDialog.svelte`

## 附件与媒体

- [ ] **F01** 粘贴、拖入和选择多文件，预览移除一项，设置说明、剧透、元数据和相册发送 → 上传进度可见，对端文件、顺序和说明准确，无已移除附件。 `src/lib/features/composer/ComposerAttachments.svelte`、`src/lib/features/composer/StagedMediaViewer.svelte`
- [ ] **F02** 打开附件侧栏的媒体、文件、链接，跳转原文，下载加密附件，预览 PDF 与文本 → 分类和原事件对应，已解密文件可打开，取消下载不显示完成。 `src/lib/features/room/RoomAttachmentsPanel.svelte`、`electron/src/downloads.ts`
- [ ] **F03** 播放音视频及语音，暂停、拖动并调音量。拒绝录音权限后再授权，录制、取消及发送 → 进度正确，取消不发送，录音结束释放麦克风。 `src/lib/ui/VideoPlayer.svelte`、`src/lib/features/composer/VoiceRecorder.svelte`
- [ ] **F04** 编辑个人和房间表情包，插入表情、贴纸与 GIF，收藏他人表情 → 对端可见对应资源，缺权限时不能改共享包。 `src/lib/features/emotes/ImagePackEditor.svelte`、`src/lib/gif/GifGrid.svelte`
- [ ] **F05** 手选位置发送，拒绝定位权限，打开收到的静态和实时位置 → 仅发送选定坐标，实时位置能区分有效和过期状态。 `src/lib/features/composer/LocationComposer.svelte`、`src/lib/features/room/timeline/TimelineLiveLocation.svelte`
- [ ] **F06** 分别关闭明文和加密房间链接预览、媒体自动加载及第三方嵌入，打开外链并取消 → 遵循各自隐私开关，未确认时不打开需确认的外链。 `src/lib/settings/registry/media.ts`、`src/lib/ui/ExternalLinkConfirm.svelte`

## 房间、空间与管理

- [ ] **R01** 新建私密和公开房间、空间及子空间，指定父空间、别名、邀请人、版本和联邦选项 → 创建结果与选项一致，冲突别名、无效成员和不支持的选项有反馈。 `src/lib/features/room/discovery/CreateRoomForm.svelte`
- [ ] **R02** 在空间大厅添加已有房间、重排、移到子空间、标为推荐及批量加入 → 层级和顺序更新，部分失败可辨，移除关联不删除房间。 `src/lib/features/room/spaces/SpaceLobby.svelte`
- [ ] **R03** 修改名称、主题、头像、横幅、加入规则和历史可见性，来回转换私聊标记 → 另一端可见共享变更，受限用户只读，房间分类正确。 `src/lib/features/room/settings/RoomGeneralSettings.svelte`
- [ ] **R04** 新建别名、设置主地址、在目录发布并撤下，查看桥接网络和机器人 → 新地址可解析，目录跟随发布状态，桥信息与目标房间一致。 `src/lib/features/room/settings/RoomAddressSettings.svelte`、`src/lib/features/room/settings/RoomBridgesSettings.svelte`
- [ ] **R05** 邀请、撤邀、审批敲门申请，按成员状态筛选，打开成员资料、共同房间及私聊 → 操作只针对选中 MXID，变更后分类和人数更新。 `src/lib/features/room/settings/RoomMembersSettings.svelte`、`src/lib/features/room/members/MentionProfileCard.svelte`
- [ ] **R06** 编辑角色名称、颜色和权限等级，限制发言或邀请，从父空间同步、向子房间应用 → 对应操作即时受限，禁止越权授权，批量操作确认后才生效。 `src/lib/features/room/settings/RoomPermissionsSettings.svelte`、`src/lib/features/room/settings/SpaceApplySettings.svelte`
- [ ] **R07** 踢出、封禁、解封测试用户，填写原因并切换是否删除其消息 → 取消后成员状态不变，确认后仅处理授权的成员与消息，普通用户无管理权限。 `src/lib/features/room/members/ModerationDialog.svelte`
- [ ] **R08** 在带管理服务的房间添加保护房间、订阅规则列表、调整优先级及移除 → 保护范围和列表顺序可复核，服务不可用时明确提示。 `src/lib/features/room/settings/RoomModerationSettings.svelte`
- [ ] **R09** 设置需接受的规则、改为继承空间规则，添加重复缩写 → 规则来源和接受状态正确，未接受时按规则限制发送，重复词条提示冲突。 `src/lib/features/room/settings/RoomRulesSettings.svelte`、`src/lib/features/room/settings/RoomAbbreviationsSettings.svelte`
- [ ] **R10** 为单个房间修改个人昵称、头像、代词、颜色和聊天背景，再将空间昵称和头像应用到下级房间 → 下级房间只继承此次应用的昵称和头像，全局资料不变，可重置覆盖值。 `src/lib/features/room/settings/RoomCosmeticsSettings.svelte`
- [ ] **R11** 在可丢弃房间升级或指向替代房间，沿新旧提示来回跳转，再离开空间 → 跳转对应正确房间，单独退出与连同子房间退出的范围明确。 `src/lib/features/room/settings/RoomUpgradeSettings.svelte`、`src/lib/features/room/LeaveRoomDialog.svelte`
- [ ] **R12** 在论坛发带标题的帖子，回复、搜索、置顶、编辑和删除 → 帖子列表、讨论内容、未读和权限状态对应。 `src/lib/features/forum/ForumPage.svelte`
- [ ] **R13** 在日历房间创建重复及全天活动，切换月历和日程，另一端回应，再编辑删除 → 时间、重复范围、回应人数在两视图一致。 `src/lib/features/calendar/CalendarPage.svelte`
- [ ] **R14** 添加并打开房间小组件，逐项拒绝或批准权限并重开 → 敏感能力可辨，未授权的读写不执行，只有勾选记住的决定保留。 `src/lib/features/widgets/WidgetsPanel.svelte`、`src/lib/features/widgets/WidgetCapabilitiesDialog.svelte`

## 语音、视频与屏幕共享

- [ ] **C01** 进入语音房大厅，选择麦克风、扬声器和摄像头，测试电平，拒绝或重新授权 → 预览和音量随所选设备变化，拒绝时有提示，未加入前对端收不到音视频。 `src/lib/features/call/VoiceLobby.svelte`、`src/lib/features/call/CallDeviceSettings.svelte`
- [ ] **C02** 由另一端发起私聊和群组通话，分别接听、拒接、挂断 → 来电人和房间正确，按设置响铃，接听后双向可听可见，结束后释放设备。 `src/lib/features/call/IncomingCallDialog.svelte`、`src/lib/features/call/CallControls.svelte`
- [ ] **C03** 多人入会，切换布局、固定画面、调单人音量，切回聊天再返回 → 参会者和加密状态正确，单人音量只影响本地，通话栏可返回原会话。 `src/lib/features/call/CallView.svelte`、`src/lib/features/call/ActiveCallBar.svelte`
- [ ] **C04** 测试麦克风静音、关闭声音、摄像头、按键说话和后台全局快捷键 → 对端收音与按下、松开一致，快捷键冲突有提示，离会后不再响应。 `src/lib/features/call/CallControls.svelte`、`electron/src/call-shortcuts.ts`
- [ ] **C05** 选择单窗口和整屏，切换预览，在受支持系统选择无声、系统或应用音频，取消及停止 → 对端仅收到所选画面与音源，停止后不再采集。 `src/lib/features/call/ScreenSharePickerDialog.svelte`、`src/lib/features/call/ScreenShareAudioDialog.svelte`
- [ ] **C06** 通话中加入另一房间，先留在原通话再确认切换，模拟服务不可达后恢复 → 取消保持原通话，确认只加入目标通话，失败时可重试并查看诊断。 `src/lib/features/call/CallSwitchDialog.svelte`、`src/lib/features/call/CallView.svelte`
- [ ] **C07** 修改降噪、回声消除、输入增益、摄像头及共享质量、通话模式和服务地址 → 重新入会沿用配置，无效地址可纠正，兼容性和统计信息可查看。 `src/lib/settings/registry/calls.ts`、`src/lib/features/call/CallServiceSettings.svelte`

## 偏好、隐私与诊断

- [ ] **S01** 按中文关键词搜索设置、跳转具体控件并返回，再切换语言、时区、时制、日期和每周起始日 → 字段定位正确，时间线和日历随设置变化。 `src/lib/features/settings/SettingsNavigator.svelte`、`src/lib/settings/registry/language.ts`
- [ ] **S02** 切换浅色、深色、跟随系统，试用后撤销主题，导入并更新关联主题文件，修改字体和聊天背景 → 预览能回退，保留的外观重启后仍在。 `src/lib/features/settings/CustomThemes.svelte`、`src/lib/features/settings/FontSettings.svelte`
- [ ] **S03** 用基线支持的自定义 CSS 改变可见样式，再清空 → 对应控件的外观随规则改变，清空后恢复原貌。 `src/lib/features/settings/QuickCss.svelte`
- [ ] **S04** 切换消息布局、头像、间距、时间戳、讨论串呈现及输入工具栏按钮，返回房间 → 真实时间线与设置预览一致，输入区对应控件可用。 `src/lib/settings/registry/timeline.ts`、`src/lib/settings/registry/composer.ts`
- [ ] **S05** 关闭输入提示、已读回执与在线状态共享，设置头像、媒体和表情模糊 → 另一端收不到禁用的活动通知，本地按设置遮挡并可主动查看。 `src/lib/settings/registry/privacy.ts`
- [ ] **S06** 开启设置同步，换设备查看同步状态和加密状态。导出设置、修改、取消导入、导入损坏及有效文件 → 仅同步适用项，导入需确认，失败不覆盖原配置。 `src/lib/features/settings/SettingsSyncStatus.svelte`、`src/lib/features/settings/SettingsFile.svelte`
- [ ] **S07** 开启开发者选项，检查消息源、隐藏事件、账号数据、推送规则和房间状态，尝试提交非法 JSON → 数据对应当前账号和房间，非法内容不提交，权限错误可见。 `src/lib/settings/registry/developer.ts`、`src/lib/features/room/settings/RoomDeveloperSettings.svelte`
- [ ] **S08** 在诊断页开关日志采集，按级别、类别和关键词过滤，复制、导出并清除 → 导出与筛选范围一致，清空后无旧条目。 `src/lib/features/settings/DeveloperDebugLogs.svelte`

## 键盘与无障碍

- [ ] **X01** 用 F6 和 Shift+F6 循环焦点，Tab 进入按钮，方向键选菜单，Esc 关闭面板及对话框 → 焦点始终可见，模态期间不落入背景，关闭后回到触发处。 `src/lib/ui/shortcuts/focus-regions.ts`、`src/lib/ui/primitives/DialogFrame.svelte`
- [ ] **X02** 用 ⌘ 或 Ctrl 分别配合 K、F、斜杠键打开房间跳转、搜索和快捷键帮助。重绑、制造冲突、解绑再还原 → 搜索与选择可全键盘完成，冲突提示已有命令，帮助和实际绑定同步。 `src/lib/ui/shortcuts/shortcuts.ts`、`src/lib/features/settings/KeyboardSettings.svelte`
- [ ] **X03** 开启屏幕阅读器，浏览同名成员、展开面板、调整分隔条并触发录音错误 → 能听到名称、MXID、展开状态、宽度和错误，键盘能调整面板尺寸。 `src/lib/features/room/members/MemberIdentityRow.svelte`、`src/lib/ui/primitives/ResizeHandle.svelte`
- [ ] **X04** 分别放大界面和文字，开启高对比度、下划线、替代文本和姓名颜色校正 → 窄窗仍能读写、操作按钮和识别链接，图像说明可见。 `src/lib/settings/registry/accessibility.ts`
- [ ] **X05** 开启减少动态效果，关闭 GIF 和贴纸自动播放，切换至后台 → 动画、自动播放及失焦暂停遵循各项选择。 `src/lib/settings/registry/accessibility.ts`

## 桌面集成与发行包

- [ ] **D01** 与原有客户端分别启动并重复启动 Native，检查数据目录、系统密钥存储和登录回调 → 各客户端会话隔离，第二次启动唤回现有窗口，不接管用户已有的 Matrix 链接处理器。 `electron/src/main.ts`、`electron/src/deep-links.ts`
- [ ] **D02** 移动、调整、最大化窗口并重启，再移除外接显示器 → 可用屏幕内恢复可见窗口，标题栏及最小化、恢复、关闭操作可达。 `electron/src/window-state.ts`
- [ ] **D03** Windows 和 Linux 开关托盘、关闭或最小化到托盘，从托盘恢复。macOS 关闭窗口后从 Dock 返回 → 未读提示更新，明确退出后进程结束。 `electron/src/tray.ts`
- [ ] **D04** 在支持的平台修改登录自启、启动最小化、标题栏、输入模式、滚动和硬件编解码选项 → 重启后实际行为与设置一致，依赖硬件加速的选项随主开关变化。 `src/lib/settings/registry/desktop.ts`、`electron/src/autostart.ts`
- [ ] **D05** 在编辑框开关拼写检查，右键纠错、剪切、复制和粘贴，连续下载同名文件 → 菜单随选区及可编辑状态变化，同名下载保留原文件。 `electron/src/context-menu.ts`、`electron/src/downloads.ts`
- [ ] **D06** 在 macOS arm64/x64、Windows x64、Linux x64/arm64 对应机器解压启动，查看关于页、复制版本并打开源码入口 → 应用和版本可识别，能到达登录页并正常退出，沿用手动更新行为。 `SABLE-PLUS.md`、`src/lib/features/settings/AboutSettings.svelte`
