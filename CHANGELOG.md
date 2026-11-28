# 变更日志（CHANGELOG）

本文件记录 peerbanhelper-rs 的功能新增、缺陷修复与行为变更，按时间倒序排列。
提交信息遵循 `type(scope): 中文描述` 约定。

## 9.6.0-rs.1（2026-11-28，未发布）

> 上游基线升级到 v9.6.0：合并 BTN IP 查询/评论、GeoIP 单库容错与异步历史写入。

### feat(btn): 移植 v9.6.0 IP 查询与评论能力

- BTN 协议实现版本 20 → 21（可读版本 3.1）；`ip_query` 能力新增
  `lookup_endpoint` / `comments_endpoint` / `comment_counts_endpoint` /
  `comment_counts_pow_captcha` / `iframe_endpoint` 字段。
- 新增 `GET /api/peer/btnLookup`、`GET|POST /api/peer/btnComments`、
  `PUT|DELETE /api/peer/btnComments/{id}`、`POST /api/peer/btnCommentCounts`；
  评论计数按 1 分钟缓存、批量最多 50 个地址、只请求未命中项，零也缓存。
- 上游错误码映射：400/409/429 原样返回，401/403/404 → 422，其余 → 502；
  查询参数、评论 ID、JSON 大小与 IP 规范化均按上游 `PBHPeerController` 校验。
- peer 路由改为 IP 放末尾：`/api/peer/info/{ip}`、`/accessHistory/{ip}`、
  `/banHistory/{ip}`、`/btnQuery/{ip}`；静态段优先注册。
- 修复 IPv6 peer 详情被 `split(':')` 截断的问题。

### fix(geoip): 对齐 v9.6.0 单库容错与完整校验

- City / ASN / GeoCN 任一缺失或损坏只禁用该维度，其余库照常加载。
- 非 XZ 镜像下载同样校验；`validateMMDB` 遍历全部网络，检测损坏的数据树指针。
- 下载失败继续保留旧库，不缺库时不再让整个 IPDB 初始化失败。

### perf(history): 封禁历史异步落库

- 新增单 worker 历史写入队列，ban wave 不再等待 SQLite；退出前排空队列，
  避免丢掉最后一批封禁记录（对齐上游 `PersistMetrics.asyncWriteIOExecutor`）。

### fix(audit): 全面审计发现的问题

- peer SQLite 查询移出 async worker；GeoIP 改为旧库先启动、后台热更新；
  BTN 请求限制 8 并发；BTN/GeoIP 下载与响应体增加大小上限。
- 历史写入改为有界队列，记录丢弃/失败计数，退出前 flush 超时明确报告；
  `HistoryWriter` 拆到独立模块。
- CI 增独立 GUI 测试与 release 构建；部署使用 `--locked` 并断言 health 200；
  GUI build.rs 兼容 Tauri 2.6.3 的 GNU windres/WebView2 路径问题；取消跟踪运行时 `scripts/watchdog.log`。

### test / docs

- 新增 BTN 查询/评论/计数缓存与错误映射、GeoIP 缺库/单库损坏/无效 MMDB、
  历史队列背压/失败、IPv6 peer 真实计数等回归用例。
- SPEC、PLAN、README、docs/API、docs/TESTING 与 WebUI 端点契约清单同步到 v9.6.0；
  全面审计见 `docs/AUDIT-REPORT-2026-11-28.md`。工作区 **741 测试通过**（另 1 ignore）、
  workspace 与 GUI clippy 均零警告。

## 9.5.3-rs.8（2026-11-02）

> 补齐最后一个大缺口：**AutoSTUN 应用层接线**。核心 STUN/TCP 隧道早已移植，
> 但此前没有编排层与管理端点，功能实际不可用。

### feat(autostun): 按上游 `BTStunManager` / `BTStunInstance` 接线

- 新增 `crates/pbh/src/auto_stun_manager.rs`：每 5 秒读一次**实时配置**巡检
  `auto-stun.downloaders`——
  - 只对「在线 + 登录成功 + 声明 `LIVE_UPDATE_BT_PROTOCOL_PORT`」的下载器注册
    （Deluge 与上游一致地不支持）；
  - `!在线 且 连续登录失败 > 10` 次 ⇒ 注销并关闭隧道（对齐 `failedLoginAttempts > 10`）；
  - 隧道失效（keepalive 连续失败）即关旧重建；
  - 建隧道成功后**仅当端口不同才**改写下载器 BT 端口；改写失败 ⇒ 注销（上游异常语义）；
  - 把隧道登记进 `AutoStun` 注册表，`translate` 先查隧道连接表（还原 peer 真实地址与端口）
    再回退到静态映射；关闭开关时立即关闭全部隧道。
- **下载器端口 API**：`Downloader` trait 新增 `bt_protocol_port` / `set_bt_protocol_port`
  与 `endpoint`；实现——qBittorrent（含 EE，`listen_port`）、Transmission（`peer-port`，
  同时关闭随机端口）、BiglyBT（`/listenport`）、BitComet（`connection_config.listen_port_tcp`，
  同时打开 `enable_listen_tcp`）、Aria2Next（`getGlobalOption`/`changeGlobalOption`）。
  失败语义逐适配器对齐上游（有的抛错、有的只记日志、有的返回 -1）。
- `stun.available-test` 现在真正被消费（建映射后做可用性自测）；`auto-stun.enabled`
  改为运行态开关，Web 启停无需重启。

### feat(web): `/api/autostun/*` 从 501 占位改为真实实现

- `GET /status`：enabled / 友好回环 / 已选下载器（id,name,type）/ NAT 类型；
- `PUT /config`：写回 `auto-stun.*`（经配置视图 + 增量合并）后触发重载；
- `GET /tunnels` / `GET /tunnel/{id}/info`：有效位、心跳时间、连接/失败/拒绝计数、
  双向字节、监听与上游端点（字段对齐前端 `TunnelInfo`）；
- `POST /refreshNatType`：立即返回、异步 UDP 探测；`POST /restart`：等价 reload；
- 已知差异：`tunnel/{id}/connections` 返回**空分页**——逐连接明细需要转发器做
  per-connection 记账（建立时间/最近活跃/双向字节/GeoIP），已记入 PLAN §4.3。

### fix: 第二轮复查发现的四处问题

- **GUI `--port` 未传给子进程**：自定义端口时 GUI 只用该端口探活/导航，服务端仍监听 9898
  ⇒ 永远等不到服务、循环重启子进程。现在显式 `--port` 传给服务端。
- **心跳行降级后会被看门狗误判冻结**：`wave#N 主循环返回` 改为 **INFO**——用户按文档
  `RUST_LOG=info` 降噪时，健康进程不会再被判定冻结并重启。
- **`/api/general/heapdump` 不再输出伪产物**：Rust 没有 JVM 堆转储，此前返回的两行文本
  被前端当成 `.hprof.gz` 下载、解开即损坏；改为 501 + 明确说明。
- **补齐实验室只读端点**：`GET /api/laboratory/config` 与
  `GET /api/laboratory/isExperimentActivated?id=`（契约清单同步）。

### test / docs

- 新增：qB 端口读写；`AutoStun::set_enabled` / 隧道登记；管理器 endpoint 主机解析；
  `/api/autostun` 契约测试从前端「501」预期改为真实响应。
- SPEC §3.6/§7、docs/API.md 同步；工作区 **724 测试通过**（另 1 ignore）、clippy 零警告。

## 9.5.3-rs.7（2026-11-02）

> 关闭 PLAN.md §4.2 的剩余高/中优先项。

### feat(reload): 规则流水线支持热重载（无需重启）

- 新增 `SharedPipeline`（`RwLock<Arc<Pipeline>>` 句柄）：wave 每轮、BTN 线程每 tick、
  Web 每次调用各取一次快照，同一轮内模块集合稳定，下一轮即看到新模块。
- `POST /api/general/reload` 与**配置保存**现在都会：从磁盘重读配置 → 重建规则模块。
  此前界面改客户端名 / Peer ID / 模块开关后必须重启进程（上游 SimpleReloadLib 会即时生效）。
- 重建时保证运行态不丢：内存封禁表沿用同一个 Arc；PCB 先 `flush_dirty` 再 `load_persisted`；
  BTN 网络对象不重建、回灌 abilities 与允许列表；规则订阅从 `<data>/sub/*.txt` 缓存恢复。
- 已知差异（已写进代码注释与 PLAN）：`multi-dialing-blocker` /
  `idle-connection-dos-protection` 的内存计数在每次重载时归零（上游原地 reload 不归零）。

### fix(module): Aria2Next 透传下载器上报的 `handshaking` 位

- 上游 `A2Peer.isHandshaking()` 直接返回 `handshaking` 字段；本移植此前一律按速率推导，
  「零速但对端已握手」的 peer 会被错误跳过（影响 PCB / PeerId / ClientName / MultiDialing /
  BTN-legacy 的逐 peer 判定）。`PeerData` 新增 `handshaking: Option<bool>` 覆盖位，
  aria2 适配器填下载器值，其余适配器保持速率推导。

### feat(web): `/api/general/status` 的 `nat_type` / `use_proxy` 接真实值

- `nat_type` 取 AutoSTUN 缓存的 NAT 类型（未启用时为 `Unknown`，与上游 BTSTUN 默认一致）；
  `use_proxy` 由 `proxy.setting != 0` 决定（对齐 `HTTPUtil.getProxyType() != DIRECT`）。

### fix(web): 会话时段分析补齐全部分项；配置保存状态码与封禁列表过滤对齐

- `/api/chart/sessionAnalyse`：聚合层本来就按 PeerFlag 逐 peer 统计了 17 个计数，
  但读取 SQL 只取了 `total/incoming` 两列 ⇒ 其余 14 项恒 0。现在按天聚合全部计数列。
- `PUT /api/general/{config,profile}`：返回 **201 + reload 结果体**（上游 `handleConfigPut`
  先置 201 再用重载结果覆盖响应体）。
- 封禁列表：**无条件**过滤 `excludeFromDisplay` 的条目（上游 `getBanResponseStream`），
  再按 `ignoreBanForDisconnect` 决定是否跳过「封禁即断开」。
- 日志条目键 `seq` → `offset`（前端模型 `api/model/log.ts` 读的是后者）。

### feat(config): 接线 `pbh.demoMode` / `pbh.apiToken` / `pbh.log.level`

- **demoMode**（演示/录屏）：`/api/downloaders` 的 endpoint、下载器状态 DTO 的
  `config`（地址/用户名/密码/API Key/Basic 认证）、配置页的下载器段与 BTN `app-id/app-secret`
  全部打码为 `REDACTED_IN_DEMO_MODE`（对齐上游同名分支）。
- **apiToken**：优先于配置里的 `server.token` 作为 Web API 令牌（对齐 `Main.setupHttpServer`）。
- **log.level**：覆盖默认日志级别（`RUST_LOG` 仍然优先）。

## 9.5.3-rs.6（2026-11-02）

> 关闭 PLAN.md §4.2 最后一个高优先项：规则流水线热重载。

### feat(reload): 规则流水线支持热重载（无需重启）

- 新增 `SharedPipeline`（`RwLock<Arc<Pipeline>>` 句柄）：wave 每轮、BTN 线程每 tick、
  Web 每次调用各取一次快照，同一轮内模块集合稳定，下一轮即看到新模块。
- `POST /api/general/reload` 与**配置保存**现在都会：从磁盘重读配置 → 重建规则模块。
  此前界面改客户端名 / Peer ID / 模块开关后必须重启进程（上游 SimpleReloadLib 会即时生效）。
- 重建时保证运行态不丢：
  - **内存封禁表沿用同一个 Arc**（封禁状态不丢，仍是全量重放的数据源）；
  - **PCB**：旧实例先 `flush_dirty` 落库，新实例再从库 `load_persisted`；
  - **BTN**：网络对象不重建（PoW/提交游标/能力缓存都在它身上），把已缓存的
    abilities 与允许列表回灌到新的 `btn` 模块，不会触发整包重拉；
  - **规则订阅**：从 `<data>/sub/*.txt` 缓存重新解析，重建后不会出现「到下次刷新前无规则」。
- 已知差异（已写进代码注释与 PLAN）：`multi-dialing-blocker` /
  `idle-connection-dos-protection` 的内存计数在每次重载时归零；上游是原地 reload，
  只在重启时归零。`btn` 模块被禁用时 BTN 线程会自行退出（上游返回 REQUIRE_RESTART）。

## 9.5.3-rs.6（2026-11-02）

> 继续关闭 PLAN.md §4.2 的 review 遗留项（逐组提交、逐组验证）。

### fix(module): 不可解析的对等体地址回落到占位地址

- 新增 `iputil::parse_addr_or_invalid`：解析失败返回 `127.123.123.123`
  （上游 `IPAddressUtil.INVALID_ADDRESS_MISSINGNO`，在 `PeerAddress` 构造期就完成回落）。
  IP 黑白名单、订阅规则列表、PCB 前缀键、BTN 规则、自动范围封禁都改用该入口，
  不再「解析失败即 pass」；配置文件里的地址解析仍保持严格（坏配置忽略）。

### fix(downloader): 非 qB 适配器的 `rawIp` 改为裸 IP（对齐上游）

- Transmission / Deluge / BiglyBT / BitComet 构造 `PeerAddress` 时上游传的 rawIp 都是
  **裸 IP**（端口单独存放），本移植此前拼成 `ip:port`。影响面是封禁记录里的
  `downloaderRawIp`（历史 / 日志 / BTN 上报），不下发对象本身不变；qB 仍用原始
  `ip:port` 键做增量封禁（与上游一致）。

### fix(db): 老 Java 库打开时补齐 flyway V1_3 / V1_5 迁移

- 打开数据库时先做 `pcb_range."range"` → `ip_range`（**必须先于 schema.sql**，
  否则新库的唯一索引引用旧库不存在的列会直接报错），再做 `peer_records` 唯一键去 port
  与去重（按 `last_time_seen DESC, id DESC` 保留一条，逐字对齐上游迁移脚本）。
  此前停留在 V1_1/V1_2 的库会因列名/唯一键不同直接报错。

### fix(web): 两处与上游不一致的状态码 / 文案

- `PUT /api/modules/ipblacklist/*` 由 201 改回 **200**（上游 PUT 处理器不设状态码）。
- `/api/chart/geoIpInfo` 在未安装 IP 库时按上游返回**本地化文案 + `data=null`**
  （此前是裸 key `IPDB_NEED_INIT` 与四个空数组；前端 `ispPie.vue` 有
  `if (data.data)` 保护，不会再出现 `.reduce is not a function`）。

### feat(downloader): 补齐 qBittorrentEE 适配（影子封禁）

- 上游 `qbittorrentee` 与普通 qBittorrent 共享 `AbstractQbittorrent`，差异在：
  ① 登录成功后自检下载器的 `shadow_ban_enabled`（`/app/preferences`），未启用 ⇒
  `REQUIRE_TAKE_ACTIONS`（成功结果缓存，未启用时每次重查）；
  ② 增量封禁走 `/transfer/shadowbanPeers`；③ 全量列表写 `shadow_banned_IPs` 偏好键；
  ④ 响应里 `shadowbanned: true` 的 peer 按「不存在」处理。
- 本移植此前构建矩阵里没有该分支（选了直接构造失败），但界面一直暴露这个类型。
  现已接线：`build_downloader` 支持 `qbittorrentee`，`use-shadow-ban` 支持 YAML 与界面
  camelCase（`useShadowBan`）双向，`/api/downloaders/{id}/status` 回显真实开关值。
- 测试：登录自检三态与缓存、影子端点/偏好键、影子封禁 peer 过滤、构建与配置往返。

### fix(downloader): BitComet 解封路径接上、Deluge 会话复用

- `Downloader` trait 新增 `unban_peers`（默认空操作）；wave 在 `removed` 非空时
  **先按 peer 解封，再整份替换**（对齐上游 `BitComet.setBanList`，`BitComet.java:554-556`）。
  此前 `BitCometDownloader::unban_peers` 是死代码，被封禁后断开连接的 peer 永远不解封。
- Deluge：`auth.login` 只在 `login()`（每轮一次）里发，其余 RPC 复用 cookie 会话；
  会话中途失效（`Not authenticated`）时重新登录并重试一次。此前每个 RPC 前都重发登录，
  每轮请求量翻倍。

### fix(config): 支持上游 v9.5.3 的顶层 `auto-stun:` / `stun:` 段

- 上游把 AutoSTUN 设置放在**顶层**（`auto-stun.enabled/downloaders`、
  `stun.tcp-servers/udp-servers/available-test`），本移植早期放在 `ip-remapping.auto-stun` 下
  ⇒ 直接把 Java 的 `config.yml` 搬过来时这些键被当未知键保留、从不读取（AutoSTUN 静默退回禁用）。
- 现在两套写法都读：`normalize_upstream()` 把顶层值并入 `ip-remapping.auto-stun`（顶层优先），
  保存时移除顶层别名，避免同一组设置两份漂移。
- `stun.available-test` 仅建模读取（STUN 可用性测试尚未移植，见 PLAN §4.2 第 13 条）。

### fix(proxy): `setting=1/2` 的代理类型按上游代码对齐

- `1` ⇒ **HTTP** 代理、`2` ⇒ **SOCKS5**（`socks5h://`，DNS 也交给代理）——
  上游 `HTTPUtil.java:96-117` 的代码如此，`config.yml` 里的注释与代码矛盾，以代码为准。
  此前本移植把 `1` 当成「沿用环境代理」、把 `2` 写成 HTTP 变量，导致填 1 的用户完全不走代理、
  填 2 的用户由 SOCKS 变 HTTP。
- 切换时会显式清除另一类代理变量（HTTP ⇄ ALL_PROXY），避免环境里遗留的变量盖过新设置。
- `setting=0`（默认）仍是「不额外配置、沿用部署环境」——上游此处是强制直连，
  本移植保留为有意差异（2026-10-25 生产实测：清空会切断依赖 `HTTP_PROXY` 的部署）。

## 9.5.3-rs.5（2026-11-02）

> 承接 rs.4 的两处自纠（都由 rs.4 部署到生产后的实测暴露），另有一处测试稳定性加固。

### fix(downloader): qBittorrent 复用会话时仍按状态刷新版本与偏好

- rs.4 把「复用会话直接 SUCCESS」实现成了「什么都不做」，漏了上游 `isLoggedIn()` 内部会调用
  `updateAndApplyMetadataIfRequired()`（`AbstractQbittorrent.java:241-243`、`252-256`）：
  **只要状态不是 HEALTHY**，就重发 `setPreferences` 并刷新 `lastSemver`。
- 生产实测到的后果：qBittorrent 开着「绕过本地认证」时 `buildInfo` 不带 cookie 也返回 200
  ⇒ 永远走复用分支 ⇒ 下载器版本列变空、`RANGE_BAN_IP` 能力位不再声明，
  自动范围封禁退化成单 IP 封禁。
- 现在：复用分支依旧**不做版本门槛**（rs.4 修的那条老版本 qB 整轮不下发的问题不回退），
  但会按状态刷新偏好与版本；已经 HEALTHY 之后不再重复刷新。
- 测试改成三条断言：会话有效 + 版本 4.4.9 ⇒ 仍 SUCCESS 且版本记为 `4.4.9`；
  首轮发了 `setPreferences`/`app/version`；第二轮（已 HEALTHY）两者都不再发。

### fix(config): 默认规则补齐的「已见过」集合必须落盘

- rs.4 只在**真的追加了规则**时才写配置，于是「本次没有缺失项」的启动不会把指纹写回 ⇒
  下次启动仍按第一次见到处理，用户删掉的默认规则会被复活（正好是这个特性要避免的行为）。
- 改为「指纹集合有增长就写盘」。

### test: 放宽 STUN 探测用例的事务超时

- `FAST_TIMEOUT` 30ms → 250ms：整套测试并发跑时环回 UDP 往返偶尔超过几十毫秒，
  `auto_stun_probe` 的几个用例会偶发退化成 `Unknown` 而假失败（单跑稳定、全量并发跑才复现）。

## 9.5.3-rs.4（2026-11-02）

> 对 Java v9.5.3 做全量 review 后的补齐：新增默认规则自动补齐迁移，修复 14 组
> 行为/契约差异；确认但未动的缺口登记在 PLAN.md §4.2（含两侧 file:line 与修法）。

### feat(config): 默认规则补齐迁移（对齐上游 `ProfileUpdateScript` 的意图）

- 新增 `crates/pbh-core/src/rule_backfill.rs` + profile 的 `default-rules-seen` 集合：
  随程序版本新增的默认客户端名 / Peer ID 规则，会自动补进**已有**配置。
- 语义：每条默认规则只在第一次见到时补（补过之后即使用户删掉也不会被复活）；
  模块配置节整体不存在（用户没启用该模块）时不代为创建；补齐后写回 `config.yml` 并 info 记录。
- 上游的做法是 `config-version` + 逐条 `@UpdateScript(version = N)`（`ProfileUpdateScript.java`），
  本移植没有那份脚本历史，改用等价的「已见过集合」机制，效果一致且不需要每次新写迁移脚本。
- 直接动因：2026-10-28 BTN 公告的 Gopeed 家族新变种；`Gopeed bt-` 前缀规则虽已随 v9.5.3
  移植进 `defaults.rs`，但只有全新安装才拿得到——生产 profile 里此前只有旧的 `Gopeed bt-exp`。

### fix(web): 六处会让前端静默出错的契约差异

- **`/api/push` 缺 `config` 子对象**：上游是 `PushWrapperDTO(name, type, saveJson())`，
  本移植只给 `{name,type}` ⇒ 前端 `editPush.vue` 子表单为空，保存即写空该渠道配置。
  现按类型输出与 `webui/src/api/model/downloader…/push.ts` 一致的键集（smtp 的
  `senderName`/`receivers`、serverchan 的 `sendKey`/`openId`、telegram 的 `chatId`、
  bark/ntfy 的 `backend_url`/`server_url`、webhook 的 `content_type`/`body_template`/`headers`）。
- **推送渠道写路径**：补上述 camelCase 的 serde alias；并且**不再**对 push 配置段做
  `_`→`-` 归一——上游各 provider 的 YAML 键名本来就混用（`backend_url` 下划线、
  `content-type` 连字符、`sendPartial` 驼峰），盲目转换会把 bark/ntfy 与自定义
  header 名（如 `X-Token`）写坏。
- **`/api/peer/{ip}/accessHistory` 分页差一页**：本移植把 `page` 当 0-based
  （offset = page*size、回显 page+1），上游 `util/query/Pageable.java` 是 1-based
  ⇒ 前端首屏 `page=1` 实际显示第二页。改用统一的 `pagination()` 入口。
- **accessHistory（peer 与 torrent 两处）字段缺失**：`downloader` 由裸 id 字符串改为
  `DownloaderBasicInfo(id,name,type)` 对象；补 `uploadedOffset`/`downloadedOffset`
  （`peer_records` 查询此前根本没取这两列）；torrent 侧同时补齐 `uploadSpeed`/
  `downloadSpeed`/`lastFlags` 并复用统一分页。
- **`/api/bans?search=` 少一次解码**：前端两次编码（`banList.ts:50` 的
  `encodeURIComponent` + `URLSearchParams`），上游 `PBHBanController.java:159-160` 显式再解一次；
  不解时中文/非 ASCII 关键字变成字面 `%E4%B8%AD` 串，搜索恒空。`filter` 与上游一致**不**解码。
- **缺 `POST /api/sub/rule/{id}`**：上游 `save(isAdd=false)` 是 WebUI「编辑订阅」的入口，
  此前返回 405（`PATCH` 在上游只是 enable 开关）。
- **`/api/chart/sessionAnalyse` 时间窗失效**：读的是 `startTime`/`endTime`，上游/前端都是
  `startAt`/`endAt` ⇒ 永远退化成 `0..now`，图表时间选择器无效。
- **`/api/general/status` 系统信息**：`system.os` 按前端 `OSType` 映射
  （Windows/Linux/Mac OS X/…，原先给小写的 `std::env::consts::OS` 取不到 osLogo）；
  `version` 不再填 CPU 架构（Linux 读内核版本，其它平台无免依赖取法时留空，不给错值）；
  `DownloaderMeta.paused` 由硬编码 `false` 改为配置值（上游回 `downloader.isPaused()`）。

### fix(db): 单种子详情的封禁数不再恒 0

- `torrent_by_hash` 的 `peerBanCount` 改从 `history` 统计（列表查询早已是 `history`），
  此前查废弃表 `ban_logs` ⇒ `/api/torrent/{hash}` 静默显示 0。

### fix(downloader): qBittorrent 登录链路与 Transmission 暂停

- **复用会话时直接 SUCCESS**（对齐 `AbstractQbittorrent.login0()` 第一行
  `if (isLoggedIn()) return SUCCESS`）：此前复用分支也走版本门槛 + `setPreferences`，
  老版本 qB 会每轮拿到 `REQUIRE_TAKE_ACTIONS`，整轮不下发封禁。版本与 `RANGE_BAN_IP`
  能力位因此只在真正登录后更新（与上游 `lastSemver` 的滞后感一致）。
- **表单登录判据**改为 `isSuccessful() && isLoggedIn()`（上游不比较响应体是否等于 `Ok.`）；
  按体判据时旧版或被反向代理改写响应体的部署会被误记为凭据错误并计入登录冷却。
- 登录非成功时复位健康位（上游按 `lastStatus != HEALTHY` 决定是否重发偏好），
  使掉线恢复后重新下发「关闭同 IP 多连接」。
- Transmission 的 `paused` 不再硬编码 `false`，取配置的 `paused`
  （对齐 `Transmission.java:92`），勾选暂停后不再继续巡检与 `blocklist-update`。
- Transmission 版本串截断改用 `chars().take(5)`，非 ASCII 版本号不再 panic。

### fix(module): 规则解析严格性与脚本返回值窄化

- `LENGTH` 缺 `min`/`max` ⇒ 整条规则不可用（上游 `syntax.get("min").getAsInt()` 抛异常）。
  此前的默认值 `0..MAX` 会让该规则命中**所有**字符串 —— 一条手写漏字的规则等于全网误封。
- `hit`/`miss` 出现但取值不在 `DEFAULT/TRUE/FALSE` ⇒ 拒绝（上游 `MatchResultEnum.valueOf` 抛异常）；
  大小写仍按宽松处理（同值不影响判定，避免误伤手写大小写）。
- 规则集解析失败时记 `warn` 并说明「本模块未启用」，不再静默降级。
- 自定义脚本的数字返回值按上游 `Number.intValue()` 先窄化到 32 位
  （`2^32+2` ⇒ SKIP，`2^31` ⇒ 负数 ⇒ 无效值走 pass）。

### fix(alert): 告警落库，抑制判据以数据库为准

- 新增 `AlertStore`（生产注入 `Database`），`publish_alert` 先查
  「同 identifier 是否有**未读**告警」再落库（对齐 `AlertManagerImpl.publishAlert` + `alertDao`）。
- 修掉两个后果：① ban wave 产生的下载器登录失败等告警在 `/api/alerts` 永远看不到
  （该端点只读 `alert` 表）；② 同 identifier 的告警在本进程被永久吞掉——WebUI 标已读
  只改库里的 `read_at`，纯内存判存复位不了。
- 新增 `Database::alert_has_unread` / `alert_exists` / `insert_alert`。

### fix(startup): 启动时解封落在白名单内的持久化封禁

- 新增 `Pipeline::unban_whitelisted()`（对齐上游 `DownloaderServerImpl.unbanWhitelistedPeers`）：
  落在 `ignore-peers-from-addresses` 段内的已持久化封禁从内存表移除并标记全量重放。
  此前从 Java 版迁来的库里那些 LAN/CGNAT 段封禁会在每次重启后继续下发给下载器。

### test / docs

- 新增用例：默认规则补齐 6 个（含「用户删除不复活」「模块节缺失不代建」「键序不同不重复追加」）、
  规则字段严格性、脚本 32 位窄化、push 逐类型键集与 camelCase 往返、
  accessHistory 1-based 分页、bans 双重解码、`torrent_by_hash` 计数、alert 未读语义、启动解封。
- `webui_endpoints.json` 补 `POST /api/sub/rule/{id}` 与两个 accessHistory 的 `results_fields`。
- PLAN.md 新增 §4.2「2026-11-02 全量 review 的遗留项」共 13 组（qBittorrentEE 适配器缺失、
  Aria2Next `handshaking` 口径、规则流水线热重载、`auto-stun`/`stun` 顶层键、
  `proxy.setting` 数值语义、老库 flyway 增量迁移等），每条附两侧 file:line 与修法；
  原 §4.2~4.5 顺延为 §4.3~4.6。

## 9.5.3-rs.3（2026-10-31）

> 日志治理：轮转 + 降噪/降级。生产 `data/pbh-gui.log` 曾 23 天涨到 **236 MB**。

### feat(log): 日志自动轮转

- GUI 每 2s 检查 `data/pbh-gui.log`，超过 **16 MB** 复制为 `pbh-gui.log.1` 并清空原文件
  （`.1 ~ .3` 依次后移、最旧的丢弃）⇒ 日志总占用封顶约 **64 MB**。服务重启与长期运行两条路径都会轮转。
- 实现方式：子进程（tracing → stdout）与 GUI 都以追加方式持有句柄，Windows 下无法靠改名
  让写入方切换文件，因此用「复制 + 截断」——追加句柄截断后继续写新末尾，不会留空洞；
  复制窗口内新写入的少量行会随截断丢失（每几天一次，可接受）。
- 轮转后 `pbh-gui.log` 照常写入，看门狗的「主循环返回」心跳读取路径不变。

### perf(log): 关掉非终端场景的 ANSI 颜色

- 输出不是终端时（GUI 把 stdout 重定向到文件）`tracing` 仍写入 ANSI 转义码：
  实测占日志体积 **11%**，且让 `grep '^...'` 之类的行首匹配失效。改为
  `with_ansi(stdout().is_terminal())`，控制台里仍有颜色。

### perf(log): 把两类高频噪声降级

40 MB 样本（约 4.6 天）构成：Aria2Next 完整 JSON-RPC 响应体 **54%**、
BTN ability 同步心跳 **27%**、ANSI **11%**——真正有价值的巡检打点只占约 9%。

- `Aria2Next RPC Response: <完整响应体>`：每波多次、单条可达数 KB ⇒ DEBUG 降到 **TRACE**。
- `BTN ability 已同步`：每 5 秒一条且绝大多数 `updated=false`（78,580 行/4.6 天）
  ⇒ 仅在有更新时记 DEBUG，其余降到 **TRACE**。
- 默认级别保持 `info,pbh=debug,reqwest=warn`（看门狗心跳与封禁链路排障依赖这些打点，
  整体降到 INFO 会让冻结诊断失明）；需要时用 `RUST_LOG=info` / `RUST_LOG=pbh=trace` 调整。
- 效果：日志量降到原来的约 **1/12**（≈0.7 MB/天），16 MB 一份约覆盖 3 周现场。

### test / docs

- GUI 新增轮转单测：超限轮转、保留份数（`.1 ~ .keep`）、未超限不动、轮转标记行。
- README「出问题时更容易查」补轮转与 `RUST_LOG` 用法；docs/DEPLOY.md 补轮转参数与看门狗兼容性说明。
- 工作区测试 **691 通过**（另 1 个本机扫描用例 ignore）、GUI workspace 4 通过、clippy 零警告。

## 9.5.3-rs.2（2026-10-31）

> 修复「编辑下载器」弹窗打开后只剩「类型 / 暂停检查」两项、其它字段全部消失的问题（生产反馈）。

### fix(web): 下载器配置改用 Web 专用 DTO 形状

- 根因：`GET /api/downloaders/{id}/status` 的 `config` 直接把内部 `DownloaderConfig`
  用 serde 原样序列化输出 ⇒ 键名是配置文件的 **kebab-case**（`api-key`、`verify-tls`、
  `ignore-private`、`rpc-url`），且未配置的 `basic-auth` 整个对象缺失。
  上游前端 qBittorrent 表单绑定的是 `config.basicAuth.user` / `config.basicAuth.pass`，
  取到 undefined 后子表单渲染抛错，弹窗只剩不依赖子表单的两项。
- 新增 `DownloaderConfig::web_json()`：对齐上游 `saveDownloaderJson()`（Gson 序列化 Java
  `Config` 对象 ⇒ **camelCase**），并按下载器类型裁剪键集，与前端
  `webui/src/api/model/downloader.ts` 各类型表单逐项一致；`basicAuth` 始终以对象形式回显
  （未配置时为 `{user:"",pass:""}`）。`qbittorrentee` 额外回显 `useShadowBan`（本移植未实现，恒 false）。
- 新增 `http-version` / `httpVersion` 字段（上游 Java 无此字段，仅前端下拉框回显用）：
  缺失时编辑弹窗的「HTTP 版本」下拉为空。默认 `HTTP_1_1`，**只回显不参与实际请求**。

### fix(config): 界面保存不再静默重置 TLS 校验与私有网络开关

- `DownloaderConfig` 的 `api-key` / `ignore-private` / `increment-ban` / `verify-tls` /
  `rpc-url` 全部补 camelCase serde alias。此前从界面点保存时，前端提交的 camelCase 载荷
  匹配不上 kebab-case 字段 ⇒ 这些配置被悄悄写回默认值（`verify-ssl=false`、`ignore-private=true`）。
- 规范化 YAML 键名：证书校验改用上游同名键 **`verify-ssl`**（`verify-tls` 作为 alias 继续可读，
  老配置不受影响），序列化时写 `verify-ssl`。

### fix(downloader): qBittorrent Basic 认证真正生效

- `build_downloader` 构造 qBittorrent 适配器时 `basic_auth` 此前硬编码 `None`，
  即使配置了 `basic-auth` 也不会用。现改为 `basic_auth_pair()`（`user` 非空才启用，
  与上游 `QBittorrentBasicAuth` 判定一致）。

### test: 前端契约回归

- 新增 4 个用例（`crates/pbh/src/config.rs`）：逐类型断言 `web_json` 键集与前端表单一致、
  `basicAuth` 必为对象、camelCase 载荷能往返（保存后再读不变）、kebab-case 为 YAML 规范键
  且 `verify-tls` 旧别名仍可读。

### docs: 协作约定新增门禁

- AGENTS.md 的「Web API 字段对齐门禁」改为**优先读上游 `webui/src/**` 源码**（本机 v9.5.3 已 checkout），
  压缩后的 dist 只作次要确认；并新增一条「Web 层 DTO 不得直接复用配置文件的序列化结果」。

## 9.5.3-rs.1（2026-10-28）

> 上游基线由 **v9.5.1** 升级为 **v9.5.3**（合并上游 v9.5.2 与 v9.5.3 的后端改动）；
> Cargo 版本同步为 9.5.3，移植发布序列从 `-rs.1` 重新计数。

### feat(downloader): BitComet v2.23 兼容（上游 9.5.2）

- `getTorrents()` 的 requirements 增加 `keyword: ""`、`query_mode: "stateless"`、
  `validate_task_ids: []`。
- 任务列表改为分页：每页 `pbh.bitcomet.fetchTorrentsLimit`（ExternalSwitch，默认 50）；
  **非 2xx 记日志后跳过该页继续下一页**，某页过滤后取回 0 条即结束；
  单任务 summary 失败仅跳过该任务。
- 与上游差异（已在 SPEC 记录）：上游为 `while(true)`，下载器持续报错时不会终止，
  本移植保留 200 页防御上界，避免 ban wave 被无限分页挂死。

### feat(rule): 脚本语法校验（上游 9.5.2）

- 新增 `expression_engine::validate_script_syntax`（对齐 `ScriptEngine.validateScriptSyntax`）：
  按文件名选引擎（仅 `.av`），只校验语法，不注册编译缓存、不执行。
- `PUT /api/expression-engine/{id}` 写盘前校验，不合法返回 **400 + `RULE_ENGINE_BAD_EXPRESSION`**
  本地化文案且不落盘（此前会先写文件，坏脚本静默加载失败）。
- 与上游差异：上游只 validate Aviator 语法；本移植脚本还需翻译为 rhai，
  「翻译器不支持的构造」同样判为不可用（这类脚本保存后也不会在引擎中生效）。

### fix(auto-stun): STUN 服务器仅用 IPv4、解析失败按 Unknown（上游 9.5.2）

- `query_udp_stun_server`：DNS 解析失败或结果中没有 IPv4 ⇒ `Some((NatType::Unknown, None))`，
  不再等同查询异常，避免「发不出去被误判为 UDP 被封」。
- socket 绑定失败等真正的异常路径仍返回 `None`（与上游 `catch (Exception)` 一致）。

### feat(rule): 新增 `Gopeed bt-` 默认客户端规则（上游 9.5.3）

- `DEFAULT_BANNED_CLIENT_NAME` 与 `default-config.yml` 追加
  `{"method":"STARTS_WITH","content":"Gopeed bt-"}`（上游 `ProfileUpdateScript` v42）。
- 本项目没有 Java 的 `ProfileUpdateScript` 迁移机制：**仅新装/未配置该列表的用户自动获得**；
  已有 profile 的用户需自行添加（与 rs.8 之前的其它默认值差异同性质）。

### docs: README 面向用户重写 + 性能数据复测

- README 的性能表全部换成 2026-10-28 本机实测量值（`9.5.3-rs.1`）：实跑内存 116 MB / 空载 18 MB、
  启动 0.66 s、单轮巡检中位 61 ms、CPU 0.23%、`pbh.exe` 13.7 MB，并写明每项**怎么自己复核**；
  删除已过期的 32.9 MB / 7.82 MB(Linux) / 22 线程 / 4452 ms 等旧数字。
- 自创与内部术语改成用户视角说法（巡检、演练模式、并行对比、以 Java 版输出为基准的回归测试、
  守护脚本、白名单地址等），并新增「词汇对照」表映射回代码/日志里的 `ban wave`、`live snapshot`、
  `PCB`、`dry-run`、`dual-run`、`黄金测试`、`watchdog` 等简称；docs/ARCHITECTURE.md 指向该表。
- 补记用户可感知行为：首次启动会联网下载 GeoIP 数据库（约 1 分钟）。
- PLAN 的内存基线口径同步更新（旧区间标注为已被取代），Java 侧未在同环境重测的指标不再给对比数字。

### test / docs

- 新增覆盖：BitComet 分页与 2.23 字段、`validate_script_syntax`、脚本保存 400、
  STUN 解析失败 → Unknown、出站 UA 纯 ASCII（上游 9.5.2 的 UA 非 ASCII 修复在本移植无从发生）。
- 工作区测试 680 → **686 通过**（另 1 个本机扫描用例 ignore）；clippy 零警告。
- README/SPEC/PLAN/AGENTS/API 的上游基线表述统一改为 v9.5.3，并补记本批合并。

## 9.5.1-rs.8（2026-10-26）

### test: 补齐 mockqb / GUI / 主程序启动逻辑测试（无行为变更）

- mockqb：抽出 `build_app`，新增 6 个端点测试（登录/版本/buildInfo、偏好限速、
  torrents 波次轮转、torrentPeers 按 hash 过滤、封禁载荷录制、BTN config 回指自身）。
- pbh：抽出 ExternalSwitch 参数过滤、数据库路径选择、监听地址解析（裸 IPv6 自动补方括号），
  新增 3 个测试；行为与拆分前一致。
- pbh-gui：抽出 `parse_args_from`，新增 3 个测试（显式参数/非法端口回退、部署布局、
  repo 布局默认值）。
- 工作区 671 → 680 通过（另 1 个本机扫描用例 ignore）；GUI 独立 workspace 3 测试；
  `cargo clippy` 两个 workspace 均零警告。

## 9.5.1-rs.7（2026-10-26）

### refactor: 超大模块拆分（无行为变更）

- `btn_transport.rs`（4,522 行）→ `btn_transport/{mod,types,pow,network,util,tests}.rs`
  （最大 1,367 行）；网络/协议 DTO/PoW/工具分离，外部 `pbh_core::btn_transport::*` 路径不变。
- `modules/monitor.rs`（3,281 行）→ `monitor/{mod,util,rows,sink,active,session,recording,tracking,tests}.rs`
  （最大 1,118 行，测试独立）。
- `push.rs`（2,206 行）→ `push/{mod,provider,services,smtp,manager,tests}.rs`（最大 780 行）。
- `bitcomet/mod.rs`（2,237 行）→ 生产代码 1,169 行 + `tests.rs` 1,067 行。
- 仅移动代码、调整 crate 内可见性（`pub(crate)`）与导入；判定、序列化、请求语义未改。
- 671 测试通过（另 1 个本机扫描用例 ignore）；clippy 零警告。

## 9.5.1-rs.6（2026-10-26）

### feat(api): 补上游彩蛋 `/api/egg`

- 无鉴权：随机 302 跳转到上游 `PBHEasterEggController` 的 22 条精选链接（顺序照抄）；
  上游本就没有前端入口，浏览器直接访问 `/api/egg` 触发。
- 新增「无 Token → 302 + https Location」测试。

### test(web): 契约清单增加嵌套字段断言

- `webui_endpoints.json` 支持 `fields` / `item_fields` / `results_fields`（支持 `a.b` 点路径）；
  空数组样本**直接判失败**，避免字段改名被空列表静默掩盖。
- 已覆盖 bans（`address` / `banMetadata.*` / `ipGeoData`）、downloaders
  （`id/name/type/endpoint/...`）、statistic/counter、general/status、peer 详情、
  chart/trend、metadata/manifest；测试注入封禁与下载器种子数据。
- 自测覆盖「字段改名 / 嵌套改名 / 空样本」三种失败路径。
- `/api/oobe/scanDownloader` 与真实扫描测试标记 `skip`/`ignore`（探测逻辑由
  `pbh-downloader::discovery` 测试覆盖）；pbh-web 测试耗时 8.3s → 0.5s。

### perf(ptr): 反查改为固定大小 worker 池

- wave 回填：4 线程；系统解析器（`getnameinfo` 无超时）独立 4 线程池；
  取代「每条封禁 1~2 条 OS 线程」的无界增长；队列无界不丢任务。
- 新增线程数上界与任务不丢失测试。

### ci: GitHub Actions + 固定 GNU 工具链

- `.github/workflows/ci.yml`：windows-latest + `stable-x86_64-pc-windows-gnu`，
  执行 build / test / `clippy --all-targets -D warnings`。
- `rust-toolchain.toml` 固定完整三元组：本机 rustup host 是 msvc（BuildTools 已卸载），
  裸 `stable` 会被解析回 msvc 导致链接失败。

### test: 环境变量测试隔离

- proxy 测试改为注入 sink，不再改写进程 `HTTP_PROXY`（避免干扰并行构造的 HTTP 客户端）；
  external_switch 的两个环境变量测试串行执行。

### docs: 架构 / API / 部署

- 新增 `docs/ARCHITECTURE.md`（crate 边界、ban wave 数据流、线程模型、改动落点）与
  `docs/API.md`（人类可读端点索引）。
- DEPLOY 标注生产路径 `C:\CommonTools\PeerBanHelper-rs`、补发布产物 sha256 /
  WebView2Loader.dll 校验；修正 autostun 头注释与分页默认值注释。
- 测试 667 → 671（另 1 个本机扫描用例 ignore）；clippy 零警告。

## 9.5.1-rs.5（2026-10-25）

### feat(api): 补齐 3 个仅后端使用的上游接口

- `GET /api/sub/logs/{ruleId}`：单订阅刷新日志分页（`rule_sub_log` 按 ruleId 过滤）；
  `/api/sub/logs` 行为不变。
- `GET /api/autostun/tunnel/{id}/info`：Web AutoSTUN 未接线时诚实返回
  `AUTOSTUN_NOT_SUPPORTED`，不伪造 `TunnelInfoDTO`。
- `POST /api/general/refreshNatStatus`：复用 `/api/autostun/refreshNatType`（当前 501）。
- 新增全量审计报告 `docs/AUDIT-REPORT-2026-10-25.md`：前端 73 端点契约无缺失，
  剩余差异为未使用/旧版/非目标接口。
- 测试 666 → 667；clippy 零警告。

## 9.5.1-rs.4（2026-10-25）

> 测试与文档增量发布：运行时二进制与 9.5.1-rs.3 功能一致，**无生产代码变更**。

### test: 测试分支补测（646 → 666 用例）

- qBittorrent（6）：会话复用、表单回退与版本门槛、API Key、分页+properties、
  peer 过滤与地址翻译、封禁载荷与能力标志。
- Transmission（4）：409 会话握手、版本/blocklist 配置、torrents 过滤+completedSize、
  peers 解码、全量封禁 no-op。
- Deluge（3）/ BiglyBT（1）：暂停短路、传输失败转 EXCEPTION、torrents RPC 错误按上游返回空。
- BTN（3）：submit_bans / submit_swarm 失败不推进游标、ip_query 非 2xx 上抛。
- CIDR remap（2）：独立期望值的 IPv4/IPv6 property/golden，种子 `PBH_PROP_SEED` 可配置并打印。
- bans API（1）：peer/client/torrent 搜索 + 实时 GeoIP。
- 28 个测试目标；`cargo clippy --workspace --all-targets -D warnings` 零警告。

## 9.5.1-rs.3（2026-10-25）

### feat(review): XERJ 双索引 + 写码前参考检索工作流

- XERJ 本机节点建两个索引：本项目 `pbh-rs`、上游 Java 基线 `pbh-java`（v9.5.1）。
  写码前先检索上游如何实现同类逻辑，再落到本移植；命令与刷新方式写入 `AGENTS.md`。
- 全量 review 覆盖规则模块、qBittorrent 适配器、Web API、配置与持久化；修复项如下。

### fix(web): 五处前端静默错配（review 发现）

- `GET /api/downloaders/{id}/torrent/{torrentId}/peers` 返回扁平对象，前端按
  `record.peer.address.ip` / `record.peer.uploadSpeed` / `record.geo.*` 读取 ⇒
  活动种子 Peer 弹窗整表空白。改为上游 `PopulatedPeerDTO(peer, geo, ptrRecord)`
  嵌套结构，并按 `uploadSpeed` 倒序；端点补入契约清单 + 单测锁定嵌套字段。
- `GET /api/general/profile` 的 `banned_peer_id` / `banned_client_name` / `ptr_rules`
  是 JSON **字符串**数组，前端模型要求对象数组 ⇒ 规则表空白、保存后回写失败。
  读取时解析为对象、保存时转回字符串；模块 `ban_duration: 0` 按上游显示为
  `"default"`；`PUT` 改为上游 `mergeYaml` 式**增量合并**，保存 profile 不再清空
  WebUI 未展示的模块段（如 `ptr-blacklist`）。
- IP 黑名单 `netType` 读写全断：读取查了归一化后不存在的 `net-type` 键；写入用
  kebab 键名而前端提交 camelCase，且漏掉 `datacenter` ⇒ 设置页勾选无效。统一以
  前端 `netTypeArray` 的 camelCase 为准（`dataCenter` 作为别名），9 键全覆盖。
- `/api/modules/ipblacklist/ip/test`：IPv4 的 `count` 误按 128 位计算、纯 IP 被
  `IpNet` 解析拒绝。改为按地址族计算（IPv4 /24 = 256）并接受单 IP；`generatedCidr`
  输出前缀块（主机位清零，对齐 `toCompressedString`）。
- `/api/bans?search=` 只匹配 IP；恢复上游「IP + peer id/client/torrent/规则/描述」
  匹配面，并返回真实 `ipGeoData`（此前恒 null）。`/api/peer/{ip}` 恢复 GeoIP、
  `torrentAccessCount` 口径（记录行数）、`found = 封禁数>0 || 访问数>0`、
  `btnQueryAvailable`（检查 `ip_query` 能力）。
- `/api/statistic/counter` 的 `wastedTraffic` 恒 0；按上游 `recordPeerBan` 语义
  在每次封禁时累加 `peer.uploaded`。
- `GET /api/general/config` 补 `privacy.analytics` 视图；`PUT /api/general/config`
  的 `privacy.analytics` 映射回内部 `analytics`（此前配置页匿名统计开关无效）。
- 下载器扫描端点返回 `[]`（对齐上游 `List`，此前是 `{downloaders: []}`）。

### fix(core): PCB 首次安排等待窗口时漏跑进度倒退检测

- 上游 `differenceTest` 返回 null 后仍继续执行 `progressRewind`；本移植在「首次
  安排等待窗口」分支提前 `return pass()`，导致该轮漏掉 rewind 判定。改为安排窗口
  后继续执行（`ProgressCheatBlocker.java:312-374`）。

### feat: 关闭 PLAN §4.1 的剩余能力缺口（2026-10-25 续）

- **PCB 恢复上游共享 range 实体**：`RangeKey` 改回 `(downloader, torrent, prefix)`，
  同前缀不同 IP 的上传增量合并（`computedUploaded = max(peer, addr, range)`）；
  `pcb_range` 行重启后可加载，不再从零重计。移除上一轮登记的「每 IP 副本」偏差，
  新增 `pcb_shares_range_entity_across_ips_in_same_prefix` 回归。
- **ExternalSwitch**：新增 `pbh-core::external_switch`（环境变量原样键/大写下划线键 +
  `key=value` 启动参数覆盖），接线 `pbh.pcb.disable-completed-excessive`、
  `pbh.module.idle-connection-dos-protection.ignore-if-any-interested`、
  qBittorrent 的 `bypassVersionCheck` / `enableRangeBanIp` / `ignoreRangeBanIpCondition` /
  `disableSameIpMultiConnection`，以及逐下载器并发槽位
  `pbh.downloader.<Name>.maxConcurrentPeerRequestSlots`（qB/BiglyBT 128、Deluge 32、其它 16）。
- **PTR 反查**：新增 `lookup.dns-reverse-lookup` 与 `resolvers.{use-system,servers}`（普通 DNS 含自定义端口 + DoH POST）；
  封禁元数据异步回填 `reverseLookup`、`/api/peer/{ip}` 的 `ptrLookup`、
  peers 列表的 `ptrRecord`。系统解析器走 `dns-lookup`（getnameinfo，跨平台），
  显式服务器走内置 UDP PTR 客户端（支持自定义端口）或 DoH POST（RFC 8484）。
- **代理 / CORS / EcoQoS**：`proxy.setting=2` 在启动期写入
  `HTTP(S)_PROXY` / `NO_PROXY`（reqwest 全局生效）；`0/1` 保留环境代理
  （0 不强制清除，避免切断依赖 `HTTP_PROXY` 的部署——2026-10-25 生产实测）；`server.allow-cors`
  （或 `pbh.allowCors`）启用任意来源 CORS；`performance.windows-ecoqos-api`
  通过 `SetProcessInformation(ProcessPowerThrottling)` 应用 Windows EcoQoS。
- **下载器自动发现**：枚举本机 TCP LISTEN 端点（Windows `GetExtendedTcpTable` /
  Linux `/proc/net/tcp*`，其它平台用默认端口兜底），探测并识别
  qBittorrent / Transmission / BiglyBT / BitComet；`/api/downloaders/scan` 与
  OOBE scan 已接入。
- **下载器详情改用 live snapshot**：wave 每轮维护 `下载器 → torrent + peers` 快照，
  `/api/downloaders/{id}/torrents|peers` 直接读取并按上游排序，不再额外请求下载器。
- **配置保存保留未知键**：`save_to` 改为与现有 YAML 增量合并，WebUI/本移植未建模的
  `gui` / `pbh-plus-key` / `proxy` 等键不再被清空；上游 `client:` 布局保存时转换为
  `downloaders:`，`profile.yml` 的未知段同样保留。
- 上游 `persist.vacuum-interval-days` 的启动 VACUUM 在 v9.5.1 中**调用被注释**
  （仅实验室手动实验），故不实现，避免与上游行为不一致。
- **BTN submit_swarm 兼容 Java 迁移库**：上游手误把 `tracked_swarm.peer_progress`
  建成 `TEXT`，此前按 `f64` 读取导致每轮 `submit_swarm 数据源查询失败`（生产 WARN）。
  改为 REAL 优先、文本回退（复用 `real_like`），并补 TEXT 列回归测试。

### fix: 撤销 PCB「每 IP 副本」偏差

- 复核确认 Java 缓存键是 3 元组 `(downloader, torrent, prefix)`
  （`ProgressCheatBlocker.java:469`，第 220 行的 5 元组只是日志字符串），
  已恢复上游同前缀共享实体与 range 行重载（详见上方「关闭 PLAN §4.1 剩余能力缺口」）。
  `PLAN.md` / `docs/TESTING.md` 中关于该偏差的记录同步更正。

## 9.5.1-rs.2（2026-10-13）

### fix(web): 收尾两项——oobe/init 令牌落盘 + 契约清单补 downloaders/{id}

- `POST /api/oobe/init` 原先只把访问令牌写进运行态内存，**重启即丢**。新增
  `WebBackend::set_token`（对齐 `set_dry_run` / `set_analytics` 的既有持久化模式：
  更新内存配置 + 经 `save_config` 写回 `config.yml`），向导设置的令牌重启后保持生效。
  下载器仍交由后端持久化；`btn` / `database` 段按现状忽略（Rust 固定内置 SQLite）。
- 端点契约清单补 `/api/downloaders/{id}`（PATCH/DELETE 单个下载器）——全量扫描前端
  `webui/src/**` 时发现该路径此前未纳入门禁，已补齐。

### feat(test): WebUI 端点契约全量校验（防「端点缺失」与「data 形状不符」）

- 新增 `crates/pbh-web/src/webui_endpoints.json`：**前端完整端点契约清单**，从上游
  `webui/src/service/*.ts` 提取（路径 + 方法 + `data` 形状）。仓库内不含前端源码，
  故固化为清单作为测试源；前端升级后需重新提取刷新（清单头部已注明来源）。
- 新增测试 `webui_contract_all_endpoints_exist_and_match_shape`：逐条请求清单端点，
  断言 ① 不落到 `/api` fallback 的 `API_NOT_FOUND`（即端点存在，405 也算存在）；
  ② `data` 形状匹配（`array`/`object`/`number`/`string`/`page`/`geo`/`lab`）。
- **为什么需要它**：此前 `mod tests` 里已有「WebUI 契约测试（生产事故回归集）」，
  但那是**手工挑选的事故点**——`/api/expression-engine/*`、`/api/laboratory/*`
  从未被任何测试请求过，于是「缺端点」一直没暴露。这里改为**以前端完整调用面
  为契约源**，把两类缺陷一次性变成红测。

该机制上线即发现并修复 **11 项契约不符**：

- **端点缺失（9 个）**：`POST /api/oobe/init`（OOBE 向导最后一步会失败）、
  `GET /api/pbhplus/claimRenewFreeLicenseCaptcha`、`POST /api/pbhplus/renewFreeLicense`、
  `/api/autostun/*` 全套 6 个（`status`/`config`/`tunnels`/`tunnel/{id}/connections`/
  `refreshNatType`/`restart`）。
  - AutoSTUN 本移植未实现功能，但端点必须存在：读操作返回**结构完整、语义诚实**
    的「未启用」状态（字段对齐前端 `AutoSTUNStatus`），写操作返回 501 +
    `AUTOSTUN_NOT_SUPPORTED`，**不假装生效**。
  - Plus 两个许可端点返回 `PLUS_LICENSE_NOT_REQUIRED`（本移植无许可体系、全功能默认开启）。
- **`data` 形状不符（1 个）**：`GET /api/push` 曾返回 `{channels:[...]}`，而前端
  `GetPushChannelList()` 是 `CommonResponse<PushConfig[]>`——**`data` 必须是数组**，
  包一层对象会让推送设置页拿不到任何渠道。

### fix(web): 修复统计/规则订阅/自定义脚本/实验性功能四个页面的契约错配

WebUI（上游预构建 dist，**不在本仓库**）是按上游 Java 的响应契约写的；本轮四个问题
全部是「端点缺失或 `data` 形状/字段名与前端期望不符」，前端没有报错位就表现为空白页。

- **统计页「位置与运营商」`n.reduce is not a function`**：`GET /api/chart/geoIpInfo`
  返回 `{city:{},isp:{},...}`（**对象**），而前端 `ispPie.vue` 的 `onSuccess` 只判
  `if (data.data)` 后直接 `data.data[field].reduce(...)` ⇒ 对象没有 reduce，整页报错。
  同时补上真实数据：新增加权 `Database::distinct_ips`（`bannedOnly` 取 `history.ip`、
  否则取 `peer_records.address`），Web 层注入已有的 `GeoIpProvider`，按上游 `handleGeoIP`
  逐 IP 查库聚合为 `KV[]`（按 value 降序）；未装 IP 库时返回四个空数组并标
  `IPDB_NEED_INIT`，保证渲染为空而不是抛异常。
- **规则订阅页面用 java 版配置显示为空**：`GET /api/sub/rules` 的 `data` 曾是
  `{rules,count}` 对象（前端 `CommonResponse<ruleBrief[]>` 要求**数组**），且条目字段是
  `id/name/url/entries`，与前端 `ruleBrief`（`ruleId/ruleName/subUrl/entCount/lastUpdate`）
  全不对。现已对齐：`data` 为数组，字段按 `RuleSubInfoEntity`（`lastUpdate`/`entCount`
  取 `rule_sub_info`）；`GET /api/sub/interval` 的 `data` 改为**裸数字**；
  `PATCH /api/sub/interval` 改读 `checkInterval`；新增/更新改读 `ruleId/ruleName/subUrl`。
- **自定义脚本页面为空**：缺整套 `/api/expression-engine/*` 端点，请求落到 `/api` 的
  JSON 404。新增 `scripts`（分页 `{page,size,total,results}`）、`editable`、
  `GET/PUT/DELETE /{id}`（body 为源码纯文本），脚本目录与引擎加载用同一解析规则，
  并对 id 做路径穿越/后缀校验。
- **启用实验性功能提示 api not found**：缺 `/api/laboratory/*`。新增 `experiments`
  （`{labEnabled, experiments[]}`）、`PUT /experiment/{id}`、`POST /config`，
  持久化到 `<config_dir>/laboratory.yml`，实验组按 `abs(installationId.hashCode() % 5)`
  对齐上游 `Laboratory` 的灰度语义。

- 新增测试：`expression_engine_script_endpoints_roundtrip`、
  `laboratory_endpoints_expose_and_toggle_experiments`、
  `sub_endpoints_return_bare_array_and_number`、`geo_ip_aggregates_distinct_banned_ips`，
  并把 `chart_endpoints_response_shape` 的断言从「对象」收紧为「数组」。

### fix(web): 修复 SPA 子路由直接刷新时资源与 API 请求错配

- **现象**：从 `/list`（封禁名单）等子路由直接刷新时，页面报「无法解析接口返回数据」，
  脚本/样式加载失败，主内容区停在状态页（dashboard）不切换。
- **根因**：前端 dist（上游原样复用）的 `index.html` 使用相对路径引用
  `assets/...`、`api/...`、`favicon.ico`。从非根路由刷新时浏览器把这些相对路径
  加上当前路径前缀（如 `/list/assets/...`、`/list/api/metadata/manifest`），导致：
  ① JS/CSS 请求被 SPA fallback 回退成 HTML，浏览器把 HTML 当脚本解析；
  ② API 请求同样被回退成 HTML，前端把 HTML 当 JSON 解析后报错。
- **修复**（三层防护，均在服务端，不改 dist）：
  1. 回退的 `index.html` 动态注入 `<base href="/">`，让所有相对路径以根为基准
     （`serve_index_html`）；
  2. `*/api/...` 形态的请求 308 重定向到 `/api/...`（兜底未走 base 的 API 调用）；
  3. 子路径下的 `assets/...` 与 `favicon.ico` 直接映射到真实文件（兜底资源加载）。
- 新增测试：`spa_fallback_injects_base_href`、`spa_route_api_request_redirects_to_api_root`。
- 真实 WebUI 验证（Kimi WebBridge 浏览器逐页截图）：`/dashboard`、`/list`（含子路由
  硬刷新）、`/log`、`/ipHistory`、`/torrentHistory`、`/metricsCharts`、`/ruleSubscribe`、
  `/config` 全部正常渲染，活动种子速度列显示真实速率（无 `NaN undefined/s`）。

### fix(web): 修复「恶意:正常 连接比例」恒为 0.00%

- **根因**：`/api/statistic/counter` 返回的字段名为 `peerBlockRate`，但上游前端
  `statisticInfo.vue` 读取的是 `peersBlockRate`（`formatPercentage(undefined)` 恒返回 0），
  导致该指标**永远显示 0.00%**，与是否真的封禁无关。
- **修复**：`crates/pbh-web/src/api/statistics.rs` 将字段名改为 `peersBlockRate`，
  并将分母从「当前 wave 的 `peer_count`」改为与上游一致的 `trackedSwarmCount`
  （已跟踪 swarm 总数；`tracked_swarm` 为上游临时表，按会话累计）。前端经
  `formatPercentage` 乘 100 后正常显示为百分比。
- 已构建部署到生产目录，`/health` 200，端点复测字段正确；封禁日志（3757 条）经
  核查无异常，封禁决策一直正常工作。

### fix(web): 对齐统计/图表/封禁日志等端点的 JSON 字段名与上游

全面复核 Web API 输出字段名（对照上游 Java 控制器与前端读取字段），修复一类
「字段名/结构不一致导致前端静默显示 0 或空白」的问题：

- `statistic/analysis/field`：`key`→`data`、`value`→`count`（对齐 `UniversalFieldNumResult`）
- `bans/ranks`：`address`→`peerIp`（对齐 `rankTable` 读取）
- `chart/traffic`：重塑为数组 `{timestamp, dataOverallDownloaded, dataOverallUploaded}`
  （对齐 `TrafficDataComputed`，原 `downloaded/uploaded` 子对象结构前端不识别）
- `chart/sessionAnalyse`：字段名驼峰化并补齐 `PeerConnectionMetricsDTO` 全部 18 字段
- `peer/{ip}`（info）：`ip`→`address`、`geoData`→`geo`，补齐 `ptrLookup`/`btnQueryAvailable`
  （对齐 `PeerInfoDTO`）
- `access_history`（peers/torrents）：`torrent.hash`→`infoHash`（对齐 `TorrentEntityDTO`）
- `ipblacklist/ip/test`：`lower`→`from`、`upper`→`to`、`compressed`→`generatedCidr`
- 已构建部署，`/health` 200，并通过脚本实测确认各端点字段名与上游一致。

### fix(web): 修复「活动种子」速度列显示 `NaN undefined/s`

- **根因**：`GET /api/downloaders/{id}/torrents` 只返回 `{id, name, size, progress}` 四项，
  缺少上游 `TorrentWrapper` 的 `rtUploadSpeed` / `rtDownloadSpeed`。前端
  `downloader.ts` 的 `Torrent` 模型直接读这两个字段，缺失时经速度格式化后渲染成
  `NaN undefined/s`（表格列与卡片两处均受影响）。
- **修复**：`crates/pbh-web/src/api/downloaders.rs` 补齐 `TorrentWrapper` 全部 9 个字段——
  新增 `rtUploadSpeed`（`upspeed`）、`rtDownloadSpeed`（`dlspeed`）、`hash`、
  `completedSize`（`TorrentData::completed_size()`）、`privateTorrent`。
- 已构建部署，`/health` 200，实测端点返回真实速度（如 `rtUploadSpeed=66829`）。

### fix(db): 修复两个导致端点返回 500 的读取缺陷

- **`/api/peer/{ip}/accessHistory` 恒 500**：`query_access_history` 把 `{cond}`
  直接拼在 `p.torrent_id` 后**缺一个空格**，拼成 `p.torrent_idWHERE ...` ⇒ SQLite
  语法错误。该端点自上线起从未可用（测试此前只覆盖到 200 断言，未真正请求它）。
  修复：`crates/pbh-db/src/lib.rs` 模板改为 `ON t.id = p.torrent_id {cond}`。
- **`/api/modules/swarm-tracking/details` 500（Java 迁移用户必现）**：上游迁移脚本把
  `tracked_swarm.peer_progress` 建成 `TEXT`（手误，其实体是 `double`），本移植 schema
  按 REAL 声明，但 `CREATE TABLE IF NOT EXISTS` **不会改写既有库** ⇒ 从 Java 迁移的库
  该列仍是 TEXT，按 `f64` 读取报 `Invalid column type Text`。
  修复：`crates/pbh-db/src/monitor.rs` 新增 `real_like()`，先按数值读、失败再按文本解析
  （与既有 `text_like()` 同一思路），`downloader_progress` / `peer_progress` 均已兼容。
- 验证：对生产实例 **50+ 个 GET 端点**做全量扫描，修复后非 200 计数为 **0**。

### test(web): 新增「字段级」契约测试，堵住「只断言 200」的覆盖漏洞

前两批契约测试对部分端点只断言 HTTP 200，未断言字段名，导致三类生产缺陷连续漏网
（`peerBlockRate` 恒 0.00%、`ranks` 的 `address`、`downloaders/{id}/torrents` 缺
`rtUploadSpeed`）。本批新增 5 个用例，对**前端实际读取**的字段集合做全等断言：

- `statistic/counter` 字段全等 + 显式断言旧字段 `peerBlockRate` 不得复现
- `peer/{ip}` 对齐 `PeerInfoDTO` 全 11 字段
- `downloaders/{id}/torrents` 对齐 `TorrentWrapper` 全 9 字段（JSON 构造抽成
  `torrent_data_json` 以便单测，无需 26 方法的 mock 后端）
- 分页端点统一 `{page,size,total,results}`；图表端点断言数组/对象形状
- 断言辅助 `assert_fields()` 做**全等**比较，多字段/缺字段/错字段名都会失败

### test(monitor): 修复 `flush` 缓存断言与「缓存淘汰」逻辑矛盾，并补回归测试

- **问题**：8a89319 的「监控缓存无界增长」修复改变了 `peer-recording` 的行为
  （`flush` 写库后按 `PEER_RECORDING_CACHE_TIMEOUT_MS` 淘汰过期条目），
  但 `crates/pbh/src/monitor.rs` 的 `peers_retrieved_then_scheduled_flush_reaches_the_sink`
  仍断言旧契约（`flush 不清空缓存`），且该修复本身**没有测试覆盖** ⇒ `cargo test --workspace` 失败。
- **修复**：该测试改传真实当前时间戳（原传 `0`，被淘汰逻辑判为 1970 年的过期条目），
  保留「flush 保留未过期缓存」的原意；新增 `peer_recording_flush_evicts_stale_entries`
  覆盖淘汰语义（先落库再淘汰，数据不丢）。
- 门禁：`cargo test --workspace` 全绿（pbh 54 → 55），`cargo clippy --workspace
  --all-targets -- -D warnings` 零警告。

### fix(core/db): 监控缓存无界增长 + DB 锁中毒处理不一致

- **监控缓存无界增长（24/7 运行潜在内存泄漏）**：`SessionAnalyseServiceModule.track_cache`
  与 `PeerRecordingServiceModule.cache` 原为无淘汰的普通 `HashMap`（注释明言未实现上游
  `PBHCache` 的容量/超时淘汰），仅定时 flush 写库、不清缓存，跨天/长时间累积后无界增长。
  - `track_cache`：`flush_all` 全量 upsert 后仅保留当天时段条目（`timeframe_at_ms == 今日零点`）。
  - `peer cache`：`flush` 全量 upsert 后置 dirty=false，再按 `PEER_RECORDING_CACHE_TIMEOUT_MS`
    （180s）淘汰，仍超限则按时间戳淘汰最旧（`PEER_RECORDING_CACHE_SIZE=3500` 兜底）。
  - 淘汰前均已落库，故不丢数据，行为对齐上游「flush 后淘汰」。
- **DB 锁中毒处理不一致**：`pbh-db` 内 27 处 `self.conn.lock().unwrap()` 与少量
  `unwrap_or_else(|e| e.into_inner())` 混用——中毒时前者会直接 panic（HTTP 500），后者自愈。
  统一为 `unwrap_or_else(|e| e.into_inner())`，中毒时优雅降级而非整端点崩溃。
- 已构建部署，`cargo clippy -p pbh-core -p pbh-db` 零 warning，`/health` 200。

## 9.5.1-rs.1（2026-10-09）

首个对外发布版本——功能基线对齐上游 PeerBanHelper v9.5.1，WebUI 沿用上游 dist。

**发布内容**：Windows x64 的 `pbh.exe`（服务端）+ `pbh-gui.exe`（Tauri 托盘壳，
含 `WebView2Loader.dll`）；Linux x64 可自行从源码构建（单二进制）。

> 版本号约定：Cargo 版本号对齐上游基线（9.5.1），Rust 移植自身的发布序列以
> `-rs.N` 后缀体现在 Git tag 与 Release 标题上。

### fix(web/gui): 构建时间异常 + 后端版本 unknown + 托盘直达实时日志

- **构建时间显示 58739 年**：`compile_time` 误用毫秒（`as_millis`），前端按上游
  语义以秒解析 → 乘出天文数字。改为 `as_secs`。
- **后端版本 9.5.1 (unknown)**：`commit_id` 无默认值。该字段的前端语义是「所配套
  WebUI 的构建 commit」（上游 jar 内嵌前端同源构建，两者恒等并据此比对显示
  「WebUI Commit 与后端不同」警告）——Rust 仓库的 git commit 与前端无关，返回
  它会恒触发警告。改为默认返回配套 WebUI 的 commit（01b0b945），unknown 与
  警告一并消除。
- **实时日志入口**：前端实时日志页路由为 `/log`（上游侧边栏无此入口，仅状态页
  「查看日志」按钮可达）——GUI 托盘新增「查看实时日志（浏览器）」直达；
  README 说明两种访问方式。侧边栏菜单本身属上游前端，不在此仓库改动范围。

### feat(gui): 托盘「重启服务」菜单 + 外部链接转交系统浏览器

- **托盘右键新增「重启服务」**：结束 pbh 子进程并由监督线程立即拉起（约 2 秒，
  配置/数据无损）。实现为「kill + 置位立即重启标志」，**保持单 spawn 点**——
  避免托盘与监督线程竞态造成双子进程/端口冲突。
- **外部链接不再劫持主窗口**：主窗口迁移到代码创建（`WebviewWindowBuilder` +
  `on_navigation` 导航守卫）——本机 WebUI 与占位页正常加载，**其它链接一律转交
  系统默认浏览器打开**；修复「在 WebUI 点击外链跳走后无法返回」（此前外链会把
  整个 WebView 导航走且无返回手段）。
- README 托盘功能清单同步更新。

### fix(web): BTN 状态卡片真实根因——缺 `webapi-btn` FeatureModule 记录

- **上一轮修复不彻底**：只做了模块名大小写兼容（`BTN`→`btn`），但用浏览器实测
  渲染发现卡片仍显示「未启用」。
- **真实根因**（前端 fetch hook 抓到实际请求）：WebUI 的「BTN 状态」卡片查询的是
  `checkModuleAvailable?module=webapi-btn`——上游把 BTN 的上报/WebAPI 实现为独立
  FeatureModule `PBHBtnController`（`getConfigName()="webapi-btn"`），与规则模块
  `BtnNetworkOnline`（`"btn"`）是两个条目；Rust 的 `modules()` 只列规则流水线模块，
  缺 `webapi-btn` → 查询恒 false。
- **修复**：`modules()` 补充 `webapi-btn` 记录（对齐上游 FeatureModule 体系）。
- **验证方式升级**：本次以 agent-browser 驱动真实浏览器走完「登录 → 设置 → 状态
  标签」，截图确认卡片渲染为「模块状态：已启用 / 配置文件获取成功」——不再是
  仅验证 API 返回值。

### feat(gui/web): 演练模式一键开关（GUI 托盘 + dryrun API）

- **新增 `GET/PUT /api/general/dryrun`**：读写演练模式状态，PUT 落盘
  `server.dry-run` 并同步运行时标志（与配置页写回同路径，热生效无需重启）
- **GUI 托盘新增「演练模式（不向下载器下发封禁）」复选菜单**：点击切换调本机
  API（凭据复用静默登录 token）；启动就绪后自动同步后端当前状态
- 上游 WebUI 前端无此字段的图形开关（上游也无 dry-run 功能）——本项为 Rust 侧增强
- 实测：PUT true → 落盘 + GET 回读一致；workspace 测试 0 失败

### fix(web): general/status 补齐内存/IP 字段，修复 BTN 状态误显示未启用

- **BTN 状态卡片误显示「未启用」**：前端 `checkModuleAvailable?module=BTN` 用
  上游大写模块名查询，Rust 配置段名为小写 `btn` → 比较失败返回 `data:false`。
  模块名匹配改为大小写不敏感。
- **浏览器 IP 为空**：status 接口的 `system.network.client_ip` 此前硬编码空串；
  现按上游语义取 `X-Forwarded-For`/`X-Real-IP`（反代场景），否则取连接地址
  （serve 层加 `into_make_service_with_connect_info`，IPv4 映射地址折叠）。
- **内存总量/内存压力/堆内存信息**：
  - 补齐 `system.memory: {total, free, page_size}`（上游
    `generateSystemMemoryData` 同名字段，此前整段缺失）；
  - `jvm.memory.heap` 从「系统内存粗略拷贝」改为**进程真实工作集**
    （`GetProcessMemoryInfo.WorkingSetSize`），`max` 为系统物理内存总量——
    「堆内存信息」不再显示整个机器内存被占用的误导值。

### fix(web): 下载器 CRUD 对齐上游 id 语义，修复「添加下载器报 DL_NOT_FOUND / 405」

- **现象**：WebUI 添加 Aria2Next 下载器（JSON-RPC）报 `DL_NOT_FOUND`；实测
  `POST /api/downloaders` 直接 405。
- **根因**（三处叠加）：
  1. 路由方法缺失：`create` 只挂在 PUT（前端发 POST → 405）、`update` 只挂
     PATCH（前端发 PUT → 405）；
  2. id 匹配不一致：上游下载器 id 为 UUID（config 条目可显式配置 `id`），
     前端按 UUID 提交更新，而 `update_downloader`/`remove_downloader` 只按
     `name` 匹配 config → UUID 必然 `DL_NOT_FOUND`，删除时还会残留 config 条目；
  3. 新添加的下载器在下一轮 wave 前不出现在 list（statuses 驱动）。
- **修复**：路由补齐 `POST /downloaders` 与 `PUT/PATCH /downloaders/{id}`；
  update/remove/add-查重统一为 `name == id || config.id == id` 双匹配。
- **实测**：POST 添加 Aria2Next（`http://localhost:29100/jsonrpc`）→ success；
  wave 后 statuses `online=true`（JSON-RPC `getVersion`/`tellActive` 均通）；
  按 UUID PATCH 更新 200；workspace 测试 0 失败。

### feat(gui/web): 原版图标 + GUI 默认路径修复 + 启动占位页 + dry-run 可配置

- **图标**：`pbh-gui` 换用上游原版图标（`icon.png` 256px + 多尺寸 `icon.ico`
  16-256px），托盘/窗口/exe 资源同步更新。
- **GUI 默认路径**（修复「双击 pbh-gui.exe 不拉起 pbh.exe」）：`--pbh-path`/
  `--data-dir` 缺省值改为 exe 同目录布局（部署形态），开发环境回退
  `target/release` 布局；此前无参数启动指向 repo 相对路径，部署机上 spawn 必然失败。
- **启动 UX**：主窗口改为 `about:blank` 起始（不预加载服务地址），就绪检测
  30s→120s；超时显示本地「正在启动…」占位页并后台重试，就绪后自动切入
  WebUI——杜绝「找不到网页」错误页。
- **dry-run 可配置**：新增 `server.dry-run`（YAML kebab 对齐 `external-address`），
  与 CLI `--dry-run` 任一开启即生效；`WaveEngine.dry_run` 改为共享
  `Arc<AtomicBool>`，WebUI 配置页修改保存后热生效（`save_config`/`reload` 均同步），
  无需重启。WebUI 其余配置项（下载器/推送/规则订阅等）同样经 config 编辑 +
  热重建路径生效；wave 间隔等启动期参数需重启。
- **修复配置持久化 bug**：`PbhBackend::save_config` 此前固定写
  `<data>/config.yml`，而读取按上游布局优先 `<data>/config/config.yml`——写读
  路径不一致导致 WebUI 保存的配置重启即丢；backend 现持有 `config_path`
  （`load_or_create` 返回值），写回与读取同路径。
- **deploy.ps1**：纳入 GUI 构建与部署（此前只部署 pbh.exe）。

### feat(web): OOBE 端点与下载器扫描 + 契约测试补全（web 层全覆盖收官）

- **OOBE 向导端点**（Role.ANYONE，向导在认证前运行）：
  `POST /api/oobe/testDownloader`（复用 `backend.test_downloader`，返回
  success 布尔）、`POST /api/oobe/testDatabaseConfig`（内置 SQLite 恒成功）、
  `POST /api/oobe/scanDownloader`（mDNS 扫描未移植，返回空列表——手动添加
  为主路径）。此前这些端点缺失且被 SPA fallback 兜成假 200。
- **`POST /api/downloaders/scan`**：同上，返回空列表。
- **契约测试 +4**：push CRUD/test 全链路（PUT/GET/PATCH/test/DELETE）、
  oobe 三端点（无凭据直测——Role.ANYONE 语义）、downloaders/scan 空列表。
  **pbh-web 契约测试达 28 条、总用例 38 个**。
- **NoopBackend 语义统一**：全部写操作改 Ok（「空实现但成功」），测试聚焦
  响应结构而非后端状态。
- **看门狗自启**：启动文件夹注册 `pbh-watchdog.cmd`（登录自动拉起看门狗，
  免管理员权限；任务计划程序 ONLOGON 需提权故弃用）。
- 教训重申：release 构建遗漏再次发生——部署脚本化提上日程（见遗留）。
- 部署实测：oobe/scan 三端点 200；全量测试 0 失败。

### test(web): WebUI 契约测试集——把每个生产缺陷变成回归用例

### test(core/mockqb): 覆盖矩阵最后缺口消除——BTN L5 对跑实现、ptr L5 定性 n/a

- **BTN L5 对跑（矩阵 ❌ → ✅）**：mockqb 新增 BTN mock——`/btn/config` 返回
  协议 20/20 的 ability 清单（heartbeat/submit_bans/ip_denylist，endpoint 回指
  自身、random_initial_delay=1000——0 会使 Java `nextLong(0)` 崩溃）、上报事件
  录制进对跑 diff（`BTN:<事件>` 行，Sort-Unique 去重后自然比对）。注入脚本
  `inject_btn` 把两侧 `btn.config-url` 指向 mock 并启用模块。实测对跑：
  CONFIG_REQUESTED / heartbeat 上报（20B 逐字）/ IP_DENYLIST_SYNCED 三类事件
  全部「共有」——两侧 BTN 客户端行为完全一致。
- **ptr_blacklist L5 定性 n/a（非缺口）**：上游 `PeerBanHelper.java` 中
  `moduleClasses.add(PTRBlacklist.class)` 被注释——Java 生产不存在该判定，
  对跑无从比对。Rust 默认 `enabled: false` 与上游行为一致；L1/L2 已覆盖
  规则匹配与缓存。矩阵图例补充注⁴。
- 教训沉淀：nested group 的 re.sub 替换串不得重复拼接 group（group1 已含
  group2/3，重复拼接产生 `enabled:   enabled: true` 的 YAML 损坏）。

### test(web): WebUI 契约测试集——把每个生产缺陷变成回归用例

### test(web): WebUI 契约测试集——把每个生产缺陷变成回归用例

- **背景**：单元/黄金测试全绿但实机部署后前端大面积不可用——缺陷集中在
  「API 表面契约」（端点缺失/占位、响应结构与前端期望不符、认证流程断裂、
  `/api` 未命中被 SPA fallback 兜成假 200），属于既有测试的盲区：单测验证
  实现内部逻辑，不验证 API 表面与前端/上游的契约。
- **新增 9 条契约测试**（`lib.rs` tests mod，每条对应一个已发生的生产缺陷）：
  `btn_status_contract`（enabled/abilities/configSuccess 字段）、
  `general_status_contract`（btn 段/堆内存 available/compile_time/network）、
  `pbhplus_status_contract`（enabledFeatures 含 basic+paid）、
  `downloaders_list_contract`（endpoint/paused）、`downloader_status_contract`
  （lastStatus/activeTorrents/activePeers/config/paused）、
  `login_sets_session_cookie_and_authorizes`（login→Set-Cookie→cookie 过认证）、
  `silent_login_flow_sets_cookie_via_document`（文档入口 302+Set-Cookie 闭环）、
  `spa_fallback_and_api_404`（SPA 回退 html + /api 未命中 404）、
  `counter_reads_accumulated_metrics`（counter 读累计字段）。
- **配套修复**：`/api` 未命中端点改为 404 JSON（`api_not_found`）——此前冒泡
  到 SPA fallback 返回 index.html（假 200），掩盖后端缺端点。
- **教训**：改完源码后 `cargo build --release` 必须重跑——test profile 的
  验证不会更新 release 产物（本轮部署遗漏即此原因）。

### fix(web): general/status 占位字段填充 + pbhplus 端点（设置页运行状态修复）

### fix(web): general/status 占位字段填充 + pbhplus 端点（设置页运行状态修复）

- **设置页「网络/运行时信息/BTN 状态」大量占位**：`jvm.memory` 为空对象
  （首页显示「0 Bytes 可用」红点）、`compile_time: 0`（显示 1970-01-01）、
  `internet_access` 硬编码 false、`nat_type: unknown`、**无 `btn` 段**
  （设置页 BTN 状态读这里，显示「未启用」）。
- **修复**：
  - `jvm.memory.heap/non_heap`：系统物理内存（windows-sys 的
    `GlobalMemoryStatusEx`，`max/committed/used/available/init`；无 JVM 堆
    概念，用系统内存近似驱动「X 可用」显示）
  - `compile_time`：exe 修改时间戳（否则 1970）
  - `internet_access`：真实 TCP 探针（国内 baidu.com:443 / 国际
    cloudflare.com:443，900ms 超时，对齐上游内外网语义）；补
    `use_proxy/reverse_proxy/client_ip` 字段
  - 新增 `btn` 段：与 `/api/modules/btn` 同源（提取共享函数
    `btn::btn_status_data`）
- **Plus 订阅**：新增 `/api/pbhplus/status|key`（对齐上游 `PBHPlusController`）。
  上游为付费许可体系（`enabledFeatures` 由 license 聚合，前端以
  `enabledFeatures.includes('basic'/'paid')` 门控页面可用性）；Rust 版按用户
  要求**默认开启全部功能**：`enabledFeatures` 恒返回 `["basic", "paid"]`，
  `licenses` 为空。
- 实测：`heap.available≈1.94GB`；`internet_access={国内 true, 国际 false}`；
  `btn.enabled=True`；`compile_time=2026-10-07`；`enabledFeatures=[basic, paid]`。

### fix(web): 静默登录闭环修正——文档入口种会话 cookie（GUI 骨架屏根治）

### fix(web): 静默登录闭环修正——文档入口种会话 cookie（GUI 骨架屏根治）

- **headless Chrome 自主复现用户视角**：全新 profile 打开 `/?silentLogin=` 仍为
  骨架屏（下载器 0 处、skeleton 1 处）——上一版静默登录未闭环。
- **根因**：`?silentLogin=` 的豁免挂在 `/api` 的 auth_middleware 上，而**页面
  文档请求（GET /）不经过该中间件**——cookie 永远不会被种下；前端 API 请求
  又不携带 silentLogin（只有首页 URL 带），所以每次 API 仍 401。此前 curl 验证
  成功是因为手动在 API URL 上补了 silentLogin（真实前端不会）。
- **闭环修正**：static_handler（文档入口）检测 `?silentLogin=<token>` → 校验
  secret → 302 重定向到无参首页并下发 `PBH_SESSION` cookie → 页面内所有 API
  请求由浏览器自动携带 cookie 认证。`/api` middleware 的静默豁免保留（兼容）。
- **验证方法升级**：`chrome --headless --virtual-time-budget=12000 --dump-dom`
  （virtual-time 让异步 API 渲染完成后再抓 DOM——不带时 API 未返回，骨架屏
  假象会误导判断）。实测闭环后：**qBittorrent/MotrixNext 卡片真实渲染、
  skeleton=0**；正确 cookie 值调 `/api/metrics/general` → 200。

### fix(web): BTN 状态端点实现——设置页「BTN 模块未启用」假象

### fix(web): BTN 状态端点实现——设置页「BTN 模块未启用」假象

- `GET /api/modules/btn` 此前是硬编码占位（`"BTN is not available in this
  build"`），BTN 实际运行（ability 同步/上报日志正常）时设置页仍显示未启用。
- 对齐上游 `PBHBtnController.status` 的 `DownloaderStatusDTO` 语义：
  `enabled`（SharedBtnNetwork 是否有实例）、`configSuccess`/`configResult`
  （BtnConfigStatus 枚举转状态文本）、`abilities`（name/displayName/
  lastSuccess/lastUpdateAt）、`appId`/`appSecret`（>5 字符截断打码）、`configUrl`；
  未启用分支返回 `BtnNetwork == null` 的「需重启」结构（StdResp success=false）。
- `BtnNetwork` 补充 `config()` 配置快照访问方法（appId/appSecret/configUrl
  在 `BtnNetworkConfig`，Web 层原本无法触达）。
- GUI 静默登录导航增加诊断日志（写入 `data/pbh-gui.log`），失败不再静默。
- 实测：`enabled=True, configSuccess=True, abilities=8, configResult=SUCCESS`。

### feat(gui/web): 静默登录 + IP 规则黑名单管理端点（设置页功能修复）

### feat(gui/web): 静默登录 + IP 规则黑名单管理端点（设置页功能修复）

- **GUI 骨架屏（认证缺失）**：GUI 的 WebView2 有独立 cookie 存储，无人登录过 →
  全部 API 401。对齐上游 GUI 免登机制：`SILENT_LOGIN_TOKEN_FOR_GUI`（启动期随机
  UUID，Java 经 URL `&silentLogin=` 传给 WebUI，accessManager 豁免）——
  Rust 版 pbh 生成/持久化 `data/silent_login_token`；`auth_middleware` 对
  `?silentLogin=` 匹配的请求放行并下发会话 cookie；GUI 窗口就绪后导航到
  带 `?silentLogin=` 的 URL。前端零感知（cookie 自动携带）。
- **设置页 IP 规则黑名单管理缺失**：上游 `IPBlackList` 模块自注册
  `/api/modules/ipblacklist/{ruleType}` CRUD（GET/PUT/DELETE + ip/test），
  前端设置页的 IP/端口/ASN/地区/城市/网络类型规则管理全部依赖——Rust 缺失
  且被 SPA fallback 兜成 index.html（`/api/module/config` 类似，均为假 200）。
  新增 `api/ipblacklist.rs`：读写 `profile.yml` 的 `module.ip-address-blocker`
  段（经 `WebBackend::read/write_config`，兼容 `-`/`_` 键 normalize）；
  `netType` 按上游 Set 语义与 profile 的 8 键布尔对象互转；`ip/test` 返回
  CIDR 范围（对齐 `UserIPTestResult`）。
- **前端调用方式实测**（编译 JS 逆向）：所有请求带 `Authorization: Bearer
  ${authToken}`（登录后的内存凭据，无持久化）；PUT body 为 `{<ruleType>: <值>}`。
- 实测：silentLogin 无凭据调 metrics → 200 + Set-Cookie；ipblacklist
  GET/PUT/DELETE/city（含「浙江省 温州市」真实数据）全链路通过。

### fix(wave): counter 累计字段无人累加——WebUI「共检查/封禁/解封」恒为 0

### fix(wave): counter 累计字段无人累加——WebUI「共检查/封禁/解封」恒为 0

- `/api/statistic/counter` 读取 `Metrics.checks/peer_bans/peer_unbans`（累计字段），
  但 wave 只更新了「当前值」类字段（downloader_count 等），累计字段从未被写入，
  WebUI 首页「共检查 X 次 / 封禁 Peer X 次 / 解封 X 次」恒为 0。
- 修复：run_once 收尾处按本轮 report 累加（`checks += peers`、`peer_bans += banned`、
  `peer_unbans += unbanned`，对齐上游 BasicMetrics 的累计语义）。
  实测：首轮 wave 后 `checkCounter` 0 → 9。

### fix(gui): WebView2 磁盘缓存残留旧占位页的处置说明

- 生产教训的最后一环：部署早期缓存的占位页存在于 WebView2 用户数据目录
  （`%LOCALAPPDATA%\com.pbh-rs.gui\EBWebView`），服务端 `no-store` 只能阻止
  新缓存、无法清除已有缓存。处置：停止 GUI 后删除该目录（副作用仅为需要
  重新登录，凭据本身在服务端会话 cookie 中）。

### fix(web): SPA 子路由回退 + 下载器 list/status 对齐上游 DTO（WebUI 三缺陷）

### fix(web): SPA 子路由回退 + 下载器 list/status 对齐上游 DTO（WebUI 三缺陷）

- **GUI/子路由刷新显示占位页**：static_handler 对未命中路径一律返回
  「静态资源未安装」占位页——WebUI 是 history 路由 SPA，前端子路由
  （封禁名单/统计等）在磁盘无同名文件，刷新必中占位页；对齐上游 Jetty 的
  SPA fallback 语义：未命中回退 index.html（占位页仅用于前端未安装场景）。
- **下载器卡片状态「未知」**：上游 `DownloaderStatusDTO(lastStatus 枚举,
  lastStatusMessage, activeTorrents, activePeers, config, paused)`，前端状态
  文案读 `lastStatus`（HEALTHY/PAUSED/ERROR/…）；Rust 原 status 响应只有
  `{id, name, type, online, version}`，无该字段 → 显示 UNKNOWN。
- **编辑下载器弹窗全空**：前端从 status 响应的 `config`（上游
  `saveDownloaderJson()`）填充表单；Rust 缺失 → 弹窗空白。
- **修复**：`DownloaderStatus` 补 `torrents/peers` 计数（wave 聚合后回填）；
  `WebBackend` 新增 `downloader_meta(id)`（endpoint/配置快照，serde 序列化
  `DownloaderConfig` 保证与 PATCH 回写无损往返）；list 响应补 `endpoint/paused`
  （对齐 `DownloaderWrapperDTO`）；status 响应按 DTO 逐字段对齐
  （实测：`lastStatus=HEALTHY`、`activeTorrents=9`、`config` 完整）。

### fix(web): 登录下发会话 cookie，修复 WebUI 空白（数据全 0/骨架屏）

### fix(web): 登录下发会话 cookie，修复 WebUI 空白（数据全 0/骨架屏）

- **现象**：WebUI 页面外壳正常渲染但所有 API 数据为空——前端登录后全部请求 401。
- **根因**：上游为 Javalin 服务端会话（`sessionAttribute("authenticated", token)` +
  JSESSIONID cookie 由浏览器自动携带），且 WebUI 前端**没有任何手动凭据存储**
  （无 localStorage/请求拦截器，登录后完全依赖 cookie）；Rust 版 `auth/login`
  只校验返回 200、不下发任何 cookie，`auth_middleware` 也只认 Bearer/`?token=`，
  登录成功后后续 API 依然全部 401。
- **修复**：login 成功下发 `PBH_SESSION=<token>`（HttpOnly/Path=/，值即凭据，
  与 Bearer 同权；token 为 hex 无需编码）；middleware 增加会话 cookie 验证通道；
  logout 清除 cookie（对齐 `sessionAttribute(null)`）。
- **实测**：登录 → Set-Cookie → 带 cookie 调 `/api/metrics/general` 返回真实数据。

### docs(test): 新增测试覆盖矩阵与用例清单文档

- 新增 `docs/TESTING.md`：分层模型（L1 单元 / L2 模块与解析黄金 / L3 下载器集成 /
  L4 端到端 / L5 mock 对跑）、23 个测试目标 587 个用例的模块 × 覆盖矩阵、
  8 个 mock 对跑 fixture 的场景与断言清单、4 项已知缺口（pending）与
  对跑沉淀的 4 条上游行为语义。
- 本次覆盖率梳理的实测产出：`anti_vampire` / `pcb_desync` / `auto_range_ban` /
  `modules_matrix` 四个新对跑场景全部两侧一致；pending-1（PCB 过量下载累计在
  BanForDisconnect 后翻倍）经补充取证解除——Java 同样封禁（全量重放下发，
  BanForDisconnect 静默不打日志），1.8G 为 fastPcbTest 断开重连后重计的共同上游语义。
- 新增 `idle_protection.json` 对跑场景与 idle 加速参数注入（速度阈值 1e9、
  空闲上限 3s）；Java OOBE 会还原模块开关导致对跑不稳定，与注入时序一并
  列为 pending-2/3。
- 新增「生产部署替代 Java 版评估」（TESTING.md §5）：核心链路具备替代条件，
  前端复用上游 `webui/dist`、迁移即复制 data 目录；缺自更新器与数月级长周期数据，
  建议灰度并行迁移。

### test(mockqb): 多波 fixture 支持 + 确定性双跑基建参数化（行为类保真验证）

- **背景**：真实流量双跑存在架构性观测干扰（Java 先封禁 → qB 断开 peer → Rust
  永远看不到），只能验证长期稳定性，不能验证逐条判定保真。保真验证改用
  mockqb 确定性对跑：两侧连同一 mock 服务（peer 恒定在线、不真封禁），逐条比对。
- **mockqb 多波序列**：fixture 新增可选 `waves: [{torrents?, peers?}, ...]`，
  按 `torrentPeers` 请求次数轮转（超界恒用最后一份，未给出的沿用当前值），
  覆盖 PCB 进度回退 / 多拨累计等**跨波状态**场景；无 `waves` 时行为不变。
- **双跑脚本参数化**：`java_dualrun.ps1` / `rust_dualrun.ps1` 支持
  `-Fixture` / `-Tag`（录制文件按场景区分）；两侧复用 Java 现役 GeoIP 库
  （缺失时 Rust 启动会被在线补下阻塞）；diff 增加 IP 归一化（增量 raw_ip
  带端口 vs 全量不带端口，语义等价）。
- **三场景实测结论**：
  - 静态基线（sample）：判定集合完全一致（多拨 3 + PeerId 1）；暴露全量下发
    mapped 变体格式差异 → fix(remap) 修复。
  - PCB 进度回退（pcb_rewind，跨波 0.90→0.45）：两侧同波封禁、同模块
    （rewindProgress）、同格式，**跨波状态判定一致**。
  - 真实数据重放（Java history 3097 封禁 peer 回放）：**99.3%（954/961）一致**；
    仅 Rust 103 个全部为多拨子网收敛路径差异（上游 ForkJoinPool 并发竞态 +
    有限波数，上游注释明示「其他 IP 会在下一周期被封禁」，Rust 串行逐波补封
    即设计意图）；仅 Java 7 个中 4 个为 Java history 表自身的 IPv6 截断脏数据
    （尾冒号），其余为 dualrun 场景 BTN 输入不对齐。
- **工具**：`crates/pbh-mockqb/gen_replay_fixture.py`（从 Java 快照合成重放
  fixture；输出含真实 IP，默认落 gitignore 区不入库）。
- **回归用例扩展**（`eac0623`）：
  - `modules_matrix.json`：IP CIDR/单 IP/端口/城市（GeoCN 双温州 IP）/
    client-name REGEX/PeerId/握手豁免对照/不命中对照，10 个 peer 一次覆盖
    6 类判定路径；配 `inject_test_profile.py` 向两侧配置注入同一规则集
    （幂等、跟随序列既有缩进，避免 snakeyaml 因缩进不一致拒载整个 profile）。
  - `pcb_desync.json`：deSync 开窗跨波状态机（差值 20% 开窗 → 30s 窗口过期封禁）。
  - `auto_range_ban.json`：wave0 单 IP 封禁 → wave1 同 /30 peer AutoRangeBan 连锁。
  - `java/rust_dualrun.ps1`：修复 Java 慢启动下 profile.yml 未生成时注入静默
    失败的时序竞争（等待生成 + 失败即中止）。
  - 五个场景实测全部两侧封禁集合逐字一致；握手豁免（up/dl 全 0 跳过判定）
    与 REGEX 整段 matches() 语义两侧一致，均属上游行为。

### fix(web): `parse_order_by_params` 输出顺序确定化（pull 自带测试暴露）

- `HashMap` 迭代序不定导致 `orderBy` 与 `sorter` 并存时输出顺序随机（新增测试
  `parse_order_by_params_keeps_order_and_ignores_others` 间歇性失败）。
- 对齐上游 `Orderable`（LinkedHashMap 保序、仅认 `orderBy`）：改为固定键优先级
  先 `orderBy` 后 `sorter`（`sorter` 为移植版兼容别名，上游无此键）；补注释说明
  `HashMap` 查询层下重复键只剩单值的已知限制。

### fix(geoip): 内嵌行政区划表，修复 GeoCN 城市规则漏封（长跑对账发现）

- **问题**：12 小时双跑对账（`compare_dualrun`）发现 Java 侧 7 条封禁 Rust 全部漏掉，
  其中「IP 规则: 浙江省 温州市」类（`IPBlackList` 城市维度，对账期间 234 条）Rust 恒不命中。
- **根因**：`GeoCN2` 解析 rev2 记录依赖 `ok_data_level3.csv` 行政区划表——上游打包在 jar
  资源里永远可用；移植版只在 ipdb 目录查找，部署环境缺失该文件时 `DivisionTable` 为
  `None`，rev2 记录整条丢弃，GeoIP 查询结果 `city.name = null`，城市规则无法 contains 匹配。
- **修复**：将 `ok_data_level3.csv`（上游 jar 资源，GPL-3.0）随二进制内嵌
  （`include_str!`，对齐上游「jar 内资源永远可用」语义）；ipdb 目录同名文件仍可覆盖
  （便于更新区划数据），缺失/损坏时回退内嵌表。
- **回归用例**：`embedded_division_table_resolves_city_rule_prefix`（内嵌表按
  `330300000000` 逐级命中「浙江省 温州市」，join 格式与上游封禁 Reason 一致）。

### test(黄金对照): 补充细粒度用例与覆盖未覆盖模块

- **`ip-address-blocker-rules`（`ip_rule_list`）**：新增 `tests/l2_ip_rule_list.rs`，
  黄金对照解析（DAT/注释累积/尾注释/`level>=128` 丢弃/非对齐区间向下对齐到前缀块）、
  最长前缀匹配、`rule_key` 取订阅名、`reason` 走 `MODULE_IBL_MATCH_IP_RULE`、更新决策
  `plan_rule_update` 对齐上游 sha256 比对流程、握手中 peer 跳过。
- **`string_blacklist`**：细粒度用例补充 REGEX（整段 `matches()` 锚定）模式、
  `LENGTH`（UTF-16 码元区间含边界）模式，以及 `peer_id`/`client_name` 模块
  `data.type` 字段区分（`peerId` vs `clientName`）、`data.rule` 为规则串。
- **`pbh-web` `parse_order_by_params`**：新增单元测试锁定 `field|asc|desc` 解析
  （此前 BTN 上报误用 `parse_order_by` 导致排序参数恒空）。

### fix(移植对齐): 全面 review 修复与上游行为不一致

- **Web 鉴权**：`token` 为空时不再放行任何鉴权 API，改为 `303 /init`（对齐上游
  `WEBAPI_NEED_INIT`）；首次启动随机生成访问令牌并写回 `config.yml`（替代原匿名裸奔）。
- **统计接口**（`pbh-db`）：`ban_trends` / `field_stats` / `weeklySessions` 数据源改为
  `history` 表（JOIN `torrents`），对齐上游 `HistoryServiceImpl` / `PBHMetricsController`；
  按天分桶使用**本地时区当日 0 点**闭区间；`field_stats` 走上游 `mapField` 字段映射
  （`peerId` 按 `substringLength=8` 截断）。
- **种子查询**：修正关键词参数占位符绑定（`?1||'%'` 复用占位符导致 `SQLITE_RANGE`）；
  封禁数取自 `history.torrent_id`（原 `ban_logs` 为废弃表）。
- **下载器适配**：qBittorrent 的版本/登录/种子列表/peers/封禁下发均校验 HTTP 状态码，
  失败不再静默；Transmission 的 Basic Auth 在用户名或密码任一非空即带上（反代常见
  `空用户名+密码`），`blocklist-update` 失败仅记日志不抛出（对齐上游不阻断本轮）；
  HTTP 方法解析失败报错、响应体读取失败上抛（不再吞为 `GET`/空串）。
- **规则/模型**：`PeerFlag` 的 `is_from_incoming` / `outgoing_connection` 改为恒 `false`
  （`parseLibTorrent` 不设这两位，原按 `local_connection` 反推会把 NAT 误配告警条件写反）；
  `MultiDialingBlocker` 的 `keep-hunting-time` 默认值改为 `2592000s→2_592_000_000ms`；
  `StringBlacklist` 命中的 `data.rule` 改为命中规则的 `metadata()`（规则串，如 `-hp`），
  原为 peer 自身值；`peer_id` 截断按 **UTF-16 码元**口径（含 emoji 等增补平面字符不多吃字符）；
  i18n 反序列化新增 `null` 参数分支（上游 `null` 渲染为 `"null"`）；SMTP 正文补
  `text/html; charset=utf-8` 避免中文乱码。
- **空闲连接保护**：`idle-connection-dos-protection`（默认关闭）的 `onPeersRetrieved`
  在 `wave::run_downloader` 显式派发，缺失会让跟踪表只增不减；并修复除零。
- **BTN 上报**：`orderBy` 改用 `parse_order_by_params`（原 `parse_order_by` 传值恒空）；
  `DELETE /api/bans` 返回实际解封条数（上游 `count`）；订阅日志分页 1-based（off-by-one 修复）；
  `/blocklist/ip` 每行补 `/32` `/128` 前缀（下游按 CIDR 解析会丢弃裸地址）；
  历史上报循环加防死循环保护（游标不推进即退出）；遗留封禁上报游标初值取构造时刻
  （对齐上游 `lastReport = OffsetDateTime.now()`，避免首轮重报全部历史）；`reconfigure`
  后按 `kind` 重新定位 ability（避免下标串位）。

### feat(wave): 单条封禁日志（Lang.BAN_PEER）对齐上游

- 新增逐条封禁 INFO 日志（对齐 `DownloaderServerImpl` 第 252 行：**仅 `action != BAN_FOR_DISCONNECT`
  时打印**，ban-for-disconnect 静默）；
- 首参数复刻上游 `PeerAddress` 的 Lombok `@Data` `toString()` 全字段 dump
  （字段顺序一致；NAT/Teredo 翻译字段在默认直通场景恒为 `null`/`0`/`false`，与上游逐字一致）；
- 浮点参数按 **Java `Double.toString`** 语义格式化（整数值补 `.0`；`< 1e-3` / `>= 1e7`
  走 `1.0E-4` 风格科学计数法）——`Progress=` 与上游逐字可比；
- 由此长时对跑两侧的 `[封禁]` 行可直接 diff；新增 `wave::tests::ban_peer_log_helpers_match_upstream_formatting`。

### fix(wave): ban wave 完成日志对齐上游文案与计数口径（ProcessingStatistics）

- **计数口径**：`downloaders` / `torrents` 只统计「至少有一个 peer 通过判定」的条目
  （对齐 `DigestionSession.convertBanDetails` 的 `handled` 映射）——登录成功但 0 peer 的
  下载器、0 peer 的种子都不计入（实机对照：Java 与 Rust 同报「1 个下载器」，aria2 无 peer 被排除）；
- **日志文案**改用上游 i18n `BAN_WAVE_CHECK_COMPLETED`（含参数顺序），长时对跑可直接把
  两侧日志逐行 diff；附加诊断（在线下载器 / 跳过 / 错误数）降级到 DEBUG；
- 新增 `logger.hide-finish-log` 配置支持（上游语义：`true` 隐藏；下载器列表为空时不打印）；
- 新增测试 `wave_report_counts_follow_upstream_processing_statistics`。

### feat(dualrun): 长时对跑基建补齐（快照/水位/身份标记 + 对账增强）

- `longrun_sample.ps1`：新增**共享读 DB 快照**（主库 + `-wal` + `-shm`，`FileShare.ReadWrite`
  可在两侧运行中安全取证；周期 `-SnapshotEveryRounds` + 退出时最终快照）、**磁盘水位告警**
  （剩余空间 / 单库体积阈值，JSONL 打 `disk`/`db_warn` 字段）、退出时结束 Rust 子进程；
- `pbh` 新增 `--tag <str>` 长时对跑身份标记：写入 `metadata.dualrun_tag` 与
  `metadata.dualrun_started_at`，并随启动日志输出；
- `compare_dualrun` 增强：**IP 文本规范化**（两侧 IPv6 十六进制/点分映射写法差异不误报）、
  **命中模块集合比对**（同址同小时但模块无交集 = 真实行为差异，独立报告 + CSV `module-mismatch` 行）；
- 实机 Java 数据库经取证确认为 **SQLite**（`data/persist/peerbanhelper-nt.db`，魔数
  `SQLite format 3`），运行中可共享读快照——PLAN「Java 侧 H2 导出」待补项关闭；
- `prepare_live.ps1`：预建 `persist/` 使 Rust 采用上游 DB 布局（与快照/对账工具链路径一致）。

### feat(gui,dualrun): Tauri 原生 GUI 壳（M1 托盘）+ 长时对跑基建（采样脚本 + DB 对账工具）

- 新增 `crates/pbh-gui`（**独立 crate，不在 workspace members**）：tauri v2 托盘壳——子进程拉起
  `pbh`（崩溃 5 秒自动重启）、系统托盘（显示/浏览器打开/退出）、WebView 指向 `http://127.0.0.1:<port>`
  复用上游 WebUI、关窗=隐藏到托盘、附加模式（服务已在运行则不重复拉起）；
  Windows 侧 `cargo check` 通过（构建要求与里程碑见 PLAN「原生 GUI」）；
- 新增 `longrun_sample.ps1`：天级对跑健康采样（两侧 RSS/CPU/DB 大小/health → JSONL，Rust 崩溃自动拉起）；
- `pbh-db` 新增 `compare_dualrun` bin：长跑结束后的离线对账（`history` 按 IP+端口+小时桶匹配、
  列名容错探测、差异输出 CSV；在线逐条比对决策记录见 PLAN「长时对跑基建」）。

### feat(web,ptr): 后台任务 SSE 端点（GeoIP 进度上屏）+ PTR 解析所有权移入模块

- 对齐上游 `PBHBackgroundTaskController`：新增 `BackgroundTaskRegistry` 与 SSE `GET /api/tasks/live`
  （DTO/状态枚举/barType/locale 渲染逐字段一致）；GeoIP 更新器经 `with_progress_sink` 上报
  下载（按镜像 URL / 字节进度）/ 校验 / 写盘各阶段，`auto-update:false` 且库齐全 ⇒ 零任务零请求；
- `PtrBlacklist` 收编解析职责：`observe()` 入口 + 注入式 `PtrResolver`（std UDP 实现，读
  `/etc/resolv.conf`）、3 秒超时、负缓存 TTL/容量对齐上游 `ModuleMatchCache`；`check()` 只读不变；
- 忠实性评审修复（live_peers 生命周期）：改为**每轮整表清空**（对齐上游 `endSession` 整表替换，
  登录失败/已删除下载器的旧快照随之消失）；锁毒化统一 `into_inner()` 恢复策略；
  修复两个与本次改动无关的既有测试竞态（rulesub 临时目录、AutoSTUN 端口抢占）。

### feat(btn): 遗留协议上报快照落地（live peers + ban list 内存数据源）

- 新增 `pbh/src/btn_legacy.rs`：`LegacyAwareSubmitSource` 组合数据源——DB 批量数据
  （history / swarm / peer_records）委托 `DbBtnSubmitSource`，遗留协议
  `legacy_peer_snapshot` / `legacy_ban_snapshot` 来自内存；
- live peers：wave 每下载器轮次开始清空旧快照、每个 torrent 拉取成功后写入
  （对齐上游 `DownloaderServer` 每轮覆盖 livePeers）；
- 封禁快照对齐 `LegacyBtnAbilitySubmitBans.generateBans`：跳过 `ban_for_disconnect` /
  `exclude_from_report`、按 peer 去重、`btn_ban` 按 context 判定、`rule` 渲染 description；
  `ban_unique_id` 用元数据 `random_id`（上游 sha256(toString) 无法逐字节复现，见 PLAN §4.2）；
- 表达式引擎补 `peer.handshaking` getter（对齐上游 `Peer.isHandshaking()`）。

### fix(wave): 下发阶段对齐上游 `updateDownloader`（全部下载器 + 下发前重新登录）

- 本轮有新增封禁或解封时，对**全部**下载器下发（此前只对判定阶段成功的下载器下发）；
  判定阶段登录失败的下载器会在下发阶段**重新登录**，有机会补上封禁列表
  （对齐上游 `downloaderManager.stream().map(dl -> updateDownloader(dl, …))` 的全量遍历）；
- 下发前重新登录（每轮第二次 `login()`，经同一 LoginGate 计数，对齐上游语义），
  失败仅记日志并跳过（PAUSED 静默）；
- dry-run 仍在登录前短路（不下发任何请求）。

### fix(script): 忠实性审查修复（表达式引擎 + 登录冷却计数口径）

对本轮新增的 AviatorScript 兼容层与登录冷却机制做全面源码级审查（对照上游
`AbstractDownloader` / `DownloaderLoginResult` / `AVScriptEngine` / `BtnNetworkOnline` 等），
修复以下真实缺陷：

#### 表达式引擎 / 翻译器

- 浮点返回值改为向零截断（对齐上游 `number.intValue()`）：此前 `round()` 会把
  `return 0.9` 误判为 BAN、`return 1.5` 误判为 SKIP；
- 裸赋值 `x = …` **一律**改写为 `let x = …`：Aviator 语句分隔符可省略（换行即分隔），
  按「语句起始位置」判定会漏 `let` → rhai 运行期未声明变量 → 整脚本静默 pass（漏封）；
- 注册跨类型 `+`（String+任意值 / 任意值+String）：Aviator `'下载=' + downloaded` 是合法拼接，
  rhai 缺省报运行期错 → 整脚本 pass（漏封）；
- 补齐类型转换内建 `double()` / `long()` / `int()` / `str()`（对齐上游
  `upload_ratio_check.av` 的 `double(uploaded) / double(downloaded)`）；
- BTN 脚本注入变量对齐 `BtnNetworkOnline`：`ramStorage` → `kvStorage`；脚本展示名改为
  解析内容里的 `## @NAME`（缺省回退规则集 key）；`parse_metadata` 移入 avscript 共享。

#### 登录冷却（LoginGate）计数口径——重写

- `LoginResult` 新增 `status` 枚举（对齐上游 `DownloaderLoginResult.Status`）；
- 计数口径与上游 `AbstractDownloader.login()` 逐分支对齐：**只有 `INCORRECT_CREDENTIAL`
  与 `login0` 外抛异常（如 Transmission 无 try/catch）才计数**；qB / BitComet / Deluge /
  BiglyBT / Aria2 的 `login0` 内部 catch 异常返回 EXCEPTION / NETWORK_ERROR，**不计数**——
  此前 Rust 对 qB 的传输错误计数，会导致上游没有的「下载器短暂宕机恢复后仍被冷却
  最长 30 分钟（期间不拉取、不封禁）」盲区；
- 各适配器按上游 `login0` 语义标注状态（qB 会话校验自捕获 / API Key 与口令失败 →
  INCORRECT_CREDENTIAL；BitComet 版本不达标 → MISSING_COMPONENTS；BiglyBT 传输错误 →
  NETWORK_ERROR 等）；
- 冷却期内每次登录尝试发布 WARN 告警（identifier `downloader-too-many-failed-attempt-<id>`，
  push=true，按 identifier 去重），对齐上游 `publishAlert`；
- `login_gates` 改为 wave 与 Web 后端共享，下载器更新/删除时移除对应闸门（对齐上游
  `unregisterDownloader + registerDownloader` 使失败计数随实例重建清零——用户改对密码后
  立即恢复，不再受旧冷却影响）；
- `pbh` 主程序把数据目录暴露为 `PBH_DATA_DIR`：修复 `--data` 模式下 expression-engine
  脚本目录（`<data>/scripts`）解析不到的问题（此前只有 CWD 相对路径回退）。

> 注：上游 `ExpressionRule.maxScriptExecuteTime = 1500` 是死字段（声明后全文件无引用），
> 本移植保留 1500ms 兜底属**更严格**的防御性行为（方向安全：只会把超时脚本判为 pass）。

### perf/观测: 与实机部署 Java PBH 的 dry-run 并行对跑

直接在用户实机部署的 Java PBH（同配置、同下载器、同 GeoIP 库）旁边并行跑 Rust `--dry-run`
（只读接入，不向任何真实下载器下发封禁），实测一轮 10 分钟、5 个 wave 样本：

| 指标 | Rust | Java(实机 v9.5.1) | 结论 |
|---|---|---|---|
| 稳态 RSS | **102 MB** | 851 MB | 内存约为 Java 的 **1/8** |
| 单轮 wave 中位 | 2116 ms | 87 ms | **Rust 明显偏慢，待定位** |

- wave 耗时口径已核对可比：Java 的 `startTimer`（`DownloaderServerImpl.java:190`）设在
  ban wave 最开头，覆盖「计划任务 + 解封过期 + 登录 + 拉取 + 判定 + 下发」；
  Rust 的 `耗时` 为 `engine.run_once` 全程，两者一致。
- **慢因已定位并修复（隔离实验）**：差距全部来自环境里那个连不上的下载器
  `127.0.0.1:9093`。单一下载器对照（`check-interval` 临时调到 10s 取样）：

  | 只保留的下载器 | 单轮 wave 中位 |
  |---|---|
  | 在线 qB@9091 | 186 ms |
  | aria2@30000 | 1 ms |
  | **不可达 qB@9093** | **2003 ms**（六轮恒为 2002–2004） |
  | 全部三个 | 2101 ms |

  - 该 2s **不是**本项目的超时配置（`CONNECT_TIMEOUT_SECS=10`），也不是系统代理
    （曾尝试对下载器客户端 `.no_proxy()` 验证，实测无变化，已回退该改动）。
  - **裸 TCP 实测**：`127.0.0.1:9093` 连接耗时 **2016ms 后失败**，属操作系统层面
    （防火墙丢包导致等待 SYN 超时），任何程序连接该端口都要付这笔开销。
  - 真正的差异是**重试策略**：Java 五轮里只有一轮是 2631ms（≈2s，即那一轮才真正去连），
    其余 76–188ms —— 说明上游**不会每轮都去连持续失败的下载器**；
    而 Rust 每轮都重试登录，于是每轮固定付 ~2s。
  - ⇒ 已在 Rust 侧对齐上游的失败退避策略，见「fix(wave)」条目。
- 行为侧：该窗口内真实流量无可封禁 peer，两版封禁数均为 0（平凡一致）；
  判定等价性此前已由 mock 对跑证明（同 4 个 IP、同规则）。

### fix(wave): 连续登录失败的下载器进入冷却（对齐上游 AbstractDownloader）

上游 `AbstractDownloader.login()` 在 `failedLoginAttempts >= 15` 后把 `nextLoginTry`
推到 `now + 30min`，此后 `login()` **立即返回、完全不发网络请求**（并发布一条 WARN 告警）。
本移植此前缺这一层，于是每个不可达的下载器都会让每一轮 ban wave 白付一次连接超时。

- 新增 `wave::LoginGate`（挂在 `WaveEngine.login_gates`，按下载器 ID 存放）：
  `MAX_ATTEMPTS = 15`、`COOLDOWN_MS = 30min`；冷却期内 `login()` 直接返回失败。
- 计数口径：上游对 `IOException`/`Throwable` 递增，返回的 `LoginResult` 仅
  `INCORRECT_CREDENTIAL` 递增；本移植的 `LoginResult` 无状态码，故**只在 `Err`
  （网络/IO 异常）时递增**，避免把版本不兼容等非凭据原因也计入冷却。
- **实测验证**（只挂 `127.0.0.1:9093` 这个不可达下载器，`check-interval=10s`）：
  wave#1–15 每轮 2003–2060 ms，第 15 次触发冷却，wave#16–24 **全部 0 ms**。
- 单测：`wave::tests::login_gate_cools_down_after_max_attempts`（冷却边界与到期恢复）。

### 新增观测：wave 单轮耗时

- `crates/pbh/src/main.rs`：wave 日志增加 `耗时={}ms`（Java 侧日志自带 `(Nms)`，
  Rust 此前没有，无法与实机/对跑对等测量）。

### feat(script): AviatorScript 兼容层——社区 `.av` 脚本原样运行（补齐实机对跑暴露的忠实度缺口）

上游 `expression-engine` 与 BTN 脚本规则均为 **AviatorScript**；本移植此前要求用户把脚本
手写改写成 rhai，导致实机部署的 PBH-BTN 社区脚本（`gopeed-random-peerid.av`、
`name-id-verify.av`、`2e0-61ff-fe.av`、`dot-1-ipv6-tr296.av`）在 Rust 侧编译失败被跳过、
自定义规则不生效。现新增 `crates/pbh-core/src/avscript.rs` 兼容层：

- **翻译器 `transpile`**（词法级扫描，字符串/注释/嵌套括号感知）：`##` 注释、单引号字符串、
  `string.*` / `seq.*` / `isBlank` / `toLowerCase` / `toString` 等内建、语句级裸赋值、`nil`
  全部自动翻译为 rhai；无法翻译的构造（三目、`=~`、`string.split` 等）显式报错跳过（对齐上游
  「编译失败 → 跳过该脚本」）。
- **保序 map（正确性关键）**：`seq.map(...)` 翻译为扁平数组 + `av_keys`/`av_get` 保序访问函数，
  而非 rhai 的 `#{}` map——rhai 的 Map 按键排序（BTreeMap），而 Aviator 保持**插入序**；
  `name-id-verify.av` 依赖 `'aria2explorer'` 先于 `'aria2'` 被前缀匹配，否则
  `aria2explorer` 客户端会被误判为伪装封禁。
- **共享引擎 `build_script_env`**：expression-engine 与 BTN 脚本规则统一走同一构造；
  同时注册上游驼峰 + snake_case 两套 getter，并按上游 `Peer`/`Torrent` 接口补齐
  `peer.peerAddress.{ip,port,address}`（`address` 对齐 `IPAddressUtil.getIPAddress(ip)
  .toPrefixBlock().toString()`——无前缀单地址返回规范化地址串，社区脚本据此做
  `endsWith("::1")`/`contains(":2e0:61ff:fe")` 判定）、`torrent.completedSize`/`private`/
  `seeding`/`hashedIdentifier`。
- **语义实证**（部署 JRE + aviator 5.4.4 / ipaddress 5.6.2 jar 探针）：`isBlank`/`toLowerCase`/
  `toString`/`string.*`/`seq.*` 行为、`indexOf` 未命中返回 -1、整数除法截断均与 rhai 一致或已对齐；
  此前迁移文档「rhai `3/2 == 1.5`」的记载有误，已更正（两语言整数除法都截断）。
- **黄金测试**：4 个实机社区脚本原样固化为夹具（`tests/fixtures/scripts/`），
  `tests/av_script_golden.rs` 锁定每个脚本的 BAN/pass 判定与 **reason 原文**（含伪装检测的
  拼接消息、插入序敏感的 `aria2explorer` 用例、`peer.peerAddress.address` 的 IPv6 特征段用例）；
  另有 16 个翻译器/引擎单测。
- 全量 `cargo test --workspace` 523 个测试通过，clippy 零警告。

### 待办（实机对跑暴露的忠实度缺口）

（无——表达式脚本缺口已由本条关闭。）

### fix(remap): 封禁列表补齐 IPv4 的 IPv4-mapped IPv6 变体

由 L5 双跑（Java v9.5.1 与 Rust 连同一个 mock 下载器、同一份 fixture）发现的忠实度缺口：

- `remap::equivalent_forms` 此前把「IPv4 → IPv4-mapped IPv6」按空操作处理、不生成，
  而上游 `IPAddressUtil.generateRemappedPairIfPossible` 对 IPv4 恒附带 `::ffff:a.b.c.d`。
  缺少该变体时，同一主机改走 IPv6 栈连入不会被 qBittorrent 阻断（双跑中 Java 下发了
  `::ffff:c612:b` 等条目，Rust 侧缺失）。
- 现按上游分支顺序实现（IPv4 分支优先）：IPv4 → 映射写法；NAT64 / Teredo → 内嵌 IPv4。
  IPv4-mapped IPv6 输入仍先归一为 IPv4，再由映射配对补回（`parse_addr` 已处理）。
- **影响面**：全量封禁列表与 `/blocklist/p2p-plain-format` 对每个 IPv4 封禁地址
  会多输出一条 `::ffff:` 映射条目（与上游一致）。
- 同步更新 golden 断言：`crates/pbh-core/tests/remap_golden.rs`、
  `crates/pbh-golden/tests/l3_qb_parse.rs`，以及 aria2 / biglybt / deluge / bitcomet
  四个下载器适配器的封禁载荷测试。

## 已提交

### feat(mockqb): mock qBittorrent 服务（对跑 / 性能基准夹具）

- 新增 `crates/pbh-mockqb`：由 fixture JSON 提供 qB v2 API 子集（auth/login、app/version、
  app/buildInfo、app/preferences、app/setPreferences、torrents/info、torrents/properties、
  sync/maindata、sync/torrentPeers、transfer/banPeers），使 Java 与 Rust 两版能吃同一份
  确定性输入，用于 L5 双跑与性能基准。
- 支持 `--record`：把收到的封禁下发（增量 `banPeers` 与全量 `banned_IPs`）逐 IP 追加录制，
  两版封禁集合因此可直接 diff。
- `fixtures/sample.json`：1 torrent / 7 peer，覆盖 peer-id 黑名单、多拨（同 /24 三 IP >
  `tolerate-num-ipv4`）、进度作弊候选与两个对照组。
- 双跑环境要点（踩坑）：
  - 须关闭 `ip-database.auto-update`，否则启动会卡在从 GitHub 下载 20MB 的 mmdb（本机约 15KB/s）。
  - mock 端口需避开已被占用的 8080；Java 侧 WebUI 需改端口（9898 常有已初始化的实例，
    而 OOBE 路由只在未初始化时注册）。
  - Java 侧用 `-Dpbh.datadir=<dir>` 隔离数据目录，再经 `POST /api/oobe/init` 设置 token
    并注册指向 mock 的下载器。

### feat(rulesub): 规则订阅 Web 后端与 DB 落库

补齐 IP 规则订阅（`module.ip-address-blocker-rules`）的实质性缺口：

- 实现 `SubModule`（`crates/pbh/src/submodule.rs`），使 `/api/sub/*` 真正可用：
  - `GET /api/sub/` 订阅规则列表（含运行时条目数）
  - `PUT /api/sub/rule` 新增、`PATCH /api/sub/rule/{id}` 更新、`DELETE /api/sub/rule/{id}` 删除
    （增删改即时回写 `config.yml` 的 `module.ip-address-blocker-rules` 段并触发一次刷新）
  - `POST /api/sub/rules/update`、`POST /api/sub/rule/{id}/update` 手动刷新
  - `GET /api/sub/logs` 更新历史（分页）、`GET/PUT /api/sub/interval` 刷新间隔
- `rulesub::refresh_all` 现在写入 `rule_sub_log`（更新历史）与 `rule_sub_info`（当前状态），
  对齐上游 `RuleSub*Service` 落库行为；`AppState.sub_module` 由此前恒为 `None`（致 404）改为
  模块启用时挂载真实后端。
- 调度器：启动立即拉取一次，之后按 `check-interval` 周期刷新（对齐上游 `initialDelay=0`）。
- `pbh-db`：新增 `count_rule_sub_log` / `get_rule_sub_info` 公开方法，`list_rule_sub_log` 增加分页 `offset`。

### 测试

- `crates/pbh/src/rulesub.rs`：新增 `refresh_all_writes_rule_sub_log_and_info_on_cache_parse`、
  `refresh_all_skips_disabled_rule_in_db` 两个集成测试，覆盖缓存解析落库与禁用订阅只更新状态。
