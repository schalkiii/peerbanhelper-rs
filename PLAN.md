# PLAN — PeerBanHelper-RS 进度、待办与开发历史

> README 只描述当前状态；本文负责三件事：**已完成什么**、**接下来做什么**、**明确不做什么**，
> 并附录开发历史。行为契约见 [SPEC.md](./SPEC.md)，变更明细见 [CHANGELOG.md](./CHANGELOG.md)。

## 1. 方法论（黄金测试驱动）

- **基线锁定**：以 Java v9.6.0 为行为基线（2026-11-28 合并上游 v9.5.4 / v9.5.5 / v9.6.0 的后端改动）；
  上游新版本不自动追，按差异清单评估后合并。
- **黄金测试先行**：每移植一个模块/适配器，先录制 Java 侧输入输出夹具
  （qB 响应 JSON、上游默认规则、逐 peer 期望决策 `expected.json`），实现必须逐决策复现。
- **垂直切片**：先打通「登录 → 拉 torrent → 拉 peers → 判定 → 封禁 → 落库 → API」端到端链路，
  再水平扩展下载器与模块。
- **测试分层**：L1 匹配器 / L2 模块与配置 / L3 适配器解析 / L4 端到端 /
  L5 对照（同一夹具喂给 Java/Rust 做 diff：mock 双跑 + 实机 dry-run 并行对跑）。
- **确定性测试**：HTTP 依赖最小 trait（`HttpFetcher` / `BtnHttpClient` / `GeoIpHttpClient` 等），
  生产用 reqwest、测试用按 URL 回放夹具的内存实现，无需网络即可全链路测试。
- **验收口径**：`cargo test --workspace` 全绿；每个 `[GOLDEN]` 契约点至少一个夹具用例；
  决策差异为零；`cargo clippy --workspace --all-targets -D warnings` 零警告。

## 2. 当前状态基线

- `cargo test --workspace`：**741 个测试通过 + 1 个本机扫描用例 ignore**；
- `cargo clippy --workspace --all-targets -D warnings`：零警告。
- 与 Java 版并行对比（同配置/同下载器/同 GeoIP）：封禁集合一致；内存实测见 README 的
  「资源占用实测」表（2026-10-28 复测：实跑 116 MB / 空载 18 MB vs Java 780–851 MB）。
  早先记录的 36–104 MB 是本仓库负载增长前的观测区间，已被上表取代。
- 单轮巡检耗时差异只出现在**有下载器不可达**的环境：上游语义对网络失败不进入冷却，
  每轮仍会重试连接；两侧都会出现秒级尖峰（本项目另有 200 页分页防御上界，见 SPEC §7）。

## 3. 已完成（按主题）

### 3.1 基础设施

- [x] workspace 与 crate 划分；领域模型（`PeerAddress` / `PeerFlag` libtorrent flags / `Peer` / `Torrent`）
- [x] 规则引擎：六种匹配器，完整对齐 `RuleParser.matchRule`（FALSE 短路、末条 TRUE 胜、DEFAULT 不命中）、
      Unicode 大小写折叠、`equalsIgnoreCase`、UTF-16 长度口径；默认规则集与上游 `profile.yml` 一致
- [x] HTTP trait 抽象与夹具回放测试设施；`profile.yml` 驱动流水线（模块开关/参数/规则集/bypass），
      模块节缺失或无 `enabled: true` 视为禁用

### 3.2 规则模块（全部上游模块）

- [x] `ip-address-blocker`：CIDR/单 IP/范围/端口 + GeoIP 四维度（ASN/地区/城市/网络类型，
      对齐 `IPDB` + `GeoCN1|2`）
- [x] `peer-id-blacklist` / `client-name-blacklist`（含握手前置条件：仅「握手中且标识为空」才跳过）
- [x] `progress-cheat-blocker`（进度倒退 + 快速测试；IP 实体缓存键不含端口；历史落库）
- [x] `auto-range-ban`（同前缀连锁）/ `multi-dialing-blocker`（子网超限 + 追猎窗口）/
      `anti-vampire`（迅雷预设：做种禁全部、下载放行 0019）
- [x] `ip-address-blocker-rules`：规则文本解析（注释累积 / DAT / 前缀块对齐）、最长前缀匹配、
      sha256 + 本地缓存热更新与回退、`/api/sub/*` Web 管理与更新历史落库
- [x] `expression-engine`：rhai 执行 + **AviatorScript 兼容层**（`avscript::transpile`，
      社区 `.av` 脚本原样运行，实机脚本固化为黄金测试）；迁移指南见 `docs/expression-engine-migration.md`
- [x] `btn`：五类规则 + 现代协议 IP 白/黑名单判定，注册顺序对齐上游
- [x] `ptr-blacklist` / `idle-connection-dos-protection`（上游默认关闭，显式启用即生效）
- [x] 多模块聚合按 `PeerAction` 等级 + 更长 ban 时长择优（非首个模块短路）

### 3.3 下载器（6 个适配器）

- [x] qBittorrent：Cookie 会话 + `buildInfo` 校验、`/torrents/info` 分页、`/sync/torrentPeers` 解析过滤、
      增量 `/transfer/banPeers` 与全量 `setPreferences`、API Key（≥5.2.0）/口令（≥4.5.0）门槛、
      能力标志按版本判定（`RANGE_BAN_IP` 需 ≥5.3.0 / 5.2.0-beta1）
- [x] Transmission（≥4.1.0）：JSON-RPC + 409 会话握手、blocklist 指向 PBH 端点、
      `completedSize = sizeWhenDone * percentDone`、base64 peer_id → ISO-8859-1
- [x] Deluge（插件）：`rpc-url` 默认 `/json`、增量 `ban_ips` 与全量 `replace_blocklist`
- [x] BiglyBT（插件 ≥1.3.0）：Bearer 认证、增量 `POST /bans` / 全量 `PUT /bans`
- [x] BitComet（≥2.18）：BCAESTool 凭据加密登录、恒走整份替换 `ipfilter/upload`
- [x] Aria2Next：JSON-RPC + `--rpc-secret` 双通道鉴权、恒走整份 `setBtPeerBlocklist`
- [x] 通用：登录冷却（`LoginGate`，计数口径逐分支对齐 `AbstractDownloader`）、
      `getSpeedLimiter` / `setSpeedLimiter` 限速接口（六个适配器按上游端点实现）、
      Basic Auth 仅 401 后重试一次

### 3.4 封禁下发链路

- [x] ban wave 三段式（判定 → 写表 → 下发，对齐 `digestion/banPeer/updateDownloader`）；
      下发阶段遍历**全部**下载器且下发前重新登录；fixed-delay 调度
- [x] 到期解封（`now > unbanAt`）、重复封禁全量重放、有解封强制全量；无变化不请求下载器
- [x] `banlist-remapping` CIDR 重映射（IPv6 `/52` 默认开、IPv4 默认关）+ IPv4-mapped IPv6 变体；
      地址翻译（内置 NAT → Teredo（默认关）→ NAT64 → IPv4-mapped 归一）
- [x] 匿名 blocklist 端点（`p2p-plain-format`（含 Transmission 空列表 workaround）/ `ip` / `dat-emule`）

### 3.5 GeoIP 数据库

- [x] 自动更新：三镜像轮换（GitHub Releases → pbh-static.paulzzh.com → pbh-static.ghostchu.com）、
      `.mmdb.xz` + 纯 Rust XZ 解压、45 天 mtime 周期、全网络遍历校验后原子替换；在 `GeoIpDb::load` 之前接线；
      `auto-update: false` 时已存在的库不覆盖、本地缺失的库补下一次（对齐上游 `needUpdateMMDB`）
- [x] 单库容错：City / ASN / GeoCN 任一缺失或损坏只禁用该维度，其余库照常加载（对齐上游 v9.6.0）
- [x] 更新进度上屏：`BackgroundTaskRegistry` + SSE `GET /api/tasks/live`（逐字段对齐上游
      `PBHBackgroundTaskController` 的 DTO 与状态机），更新器经进度 sink 上报各阶段
- [x] 加载失败/`forceDisableIPDB` ⇒ 不注入 provider，四维度全不命中

### 3.6 AutoSTUN

- [x] 地址翻译：TCP STUN（RFC 5389 `XOR-MAPPED-ADDRESS`）+ 静态映射表 + 后台刷新；
      `enabled: false`（默认）严格直通
- [x] UDP NAT 类型探测（对齐 cdnbye/`StunManager`，仅遥测展示、不参与判定）
- [x] TCP 转发器 + 端口保活心跳 + 友好回环映射绑定（对齐 `connectToUpstreamFriendly`）

### 3.7 监控与持久化

- [x] `active-monitoring`（流量日志、日流量阈值告警 + push、滑动窗口限速计算与下发）与
      `peer-analyse-service.{session-analyse,peer-recording,swarm-tracking}`，按上游定时间隔驱动
- [x] `DbMonitorSink`：`alert` / `traffic_journal_v3` / `peer_connection_metrics(_track)` /
      `peer_records` / `tracked_swarm` / `torrents` / `history`，建表、索引与语义逐条对齐上游迁移脚本
      （`*_at_start` 不可变、聚合闭区间、CASE upsert、清理边界等）
- [x] 封禁历史异步落库：单 worker 队列（对齐上游 `PersistMetrics.asyncWriteIOExecutor`），
      ban wave 不等待 SQLite；退出前排空，避免丢最后一批记录
- [x] 告警推送 9 渠道 + 阈值/冷却告警走 push（`publishAlert(push=true)` 语义）

### 3.8 BTN 网络

- [x] 传输层：配置端点握手、协议版本校验（实现版本 21 / 可读版本 3.1，遗留/现代 abilities 分支）、
      `X-BTN-ContentVersion` + 本地缓存（`meta` 表 ≈ `metadataDao`）、PoW captcha、
      各 ability 独立调度（`interval` / `random_initial_delay`，游标成功后推进）与 600s 重试节流；
      `std::thread` + 阻塞客户端驱动，默认禁用 ⇒ 不起线程、零请求
- [x] 上报能力：`submit_bans`（`history` 表游标分页）/ `submit_swarm`（`tracked_swarm` 二元游标）/
      `submit_histories`（`peer_records` 时间游标 + 30 天饱和）/ `heartbeat`（multi_if）/
      `ip_query` / `reconfigure`；`ban-for-disconnect` 不落 `history`（对齐 `PersistMetrics`）
- [x] v9.6.0 BTN IP 查询与评论：`btnLookup` / `btnComments` / `btnCommentCounts`，
      评论计数 1 分钟缓存、最多 50 个地址、只请求未命中项；上游错误码按 400/409/429、
      401/403/404→422、其余→502 映射
- [x] `GET /api/peer/btnQuery/{ip}` 经 `SharedBtnNetwork`；`btn.allow-script-execute` 脚本规则（rhai）

### 3.9 Web 后端

- [x] axum + Token 鉴权 + 静态 WebUI 托管；健康检查、封禁列表/日志/统计/图表 API
- [x] 配置读写、下载器热管理（增删改 + 全量 reload）、推送渠道热管理、手动封禁/解封（立即下发）
- [x] 告警读写（`dismiss` / `dismissAll` / `DELETE`，`read_at` 落库）、
      监控 API（`/api/modules/swarm-tracking(/details)`、`/api/alerts`）、规则订阅管理（`/api/sub/*`）
- [x] 实时日志：SSE `/api/logs/live`（对齐上游弃用 WebSocket 后的现状）+ 环形缓冲

### 3.10 工具链与验证

- [x] `pbh-mockqb`：mock qBittorrent 服务（对跑/基准夹具，含封禁下发录制）
- [x] 双跑与基准脚本：`java_dualrun.ps1` / `rust_dualrun.ps1` / `prepare_live.ps1` / `live_dualrun.ps1`；
      实测数据回填 README
- [x] 数据层对齐上游 + 部署布局兼容 + dry-run 模式；`PBH_DATA_DIR` 暴露给脚本目录解析

### 3.11 2026-10-25 全量 review 与能力补齐

- [x] Web API 契约修复：peers 嵌套结构、profile 规则对象/增量合并、IP 黑名单 netType、
  bans 搜索与 GeoIP、peer info 字段、wastedTraffic、ip/test 计数
- [x] PCB：恢复上游同前缀共享 range 实体与 `pcb_range` 重载；撤销「每 IP 副本」偏差
- [x] ExternalSwitch（环境变量/启动参数）与关键开关、逐下载器并发槽位
- [x] PTR 反查（`lookup` / `resolvers`）：封禁元数据、peer 详情、peers 列表
- [x] `proxy` 三模式、`server.allow-cors`、Windows EcoQoS
- [x] 下载器自动发现（Windows/Linux LISTEN 枚举 + 探测）；详情端点改用 live snapshot
- [x] 配置保存增量合并（保留未建模键、上游 `client` 布局转换）
- [x] BTN `submit_swarm` 兼容 Java 迁移库的 `tracked_swarm.peer_progress TEXT` 列
- [x] 补齐仅后端使用的上游接口：`/api/sub/logs/{ruleId}`、`/api/autostun/tunnel/{id}/info`、
      `/api/general/refreshNatStatus`；BTN iframe 因缺硬件指纹暂缓（见审计报告 §8）

## 4. 计划与未完成（TODO）

### 4.1 与上游差异的对齐项

> 原则：有差异就写在这里，说明现状与上游行为，按影响排序逐项关闭。
> 2026-10-25 review 已关闭：Web API 字段/结构错配、PCB rewind 漏检、PCB 共享 range、
> PTR 反查、ExternalSwitch、代理/CORS/EcoQoS、下载器自动发现、live snapshot、
> 配置保存保留未知键（详见 CHANGELOG）。当前只剩以下**已知实现边界**：
>
> 1. **代理应用方式**：`proxy.setting=1` ⇒ HTTP 代理、`2` ⇒ SOCKS5（以上游
>    `HTTPUtil.java:96-117` 的代码为准，`config.yml` 的注释与代码矛盾）；`0`（默认）保留为
>    「不额外配置、沿用部署环境」——上游此处是强制直连，本移植为兼容依赖 `HTTP_PROXY` 的
>    部署保留该差异（2026-10-25 生产实测）。`pbh.downloader.bypassproxy` 不生效，改 `proxy.*` 需重启。
> 2. **ExternalSwitch 覆盖面**：仅接线行为相关开关（PCB/idle/qBittorrent/并发槽位/
>    forceDisableIPDB/allowCors 等）；GUI、Sentry、MySQL 等基础设施开关不适用。
> 3. **下载器发现平台差异**：Windows/Linux 枚举全部 TCP LISTEN；macOS 等平台退化为
>    默认端口探测（8080/9091/8112/12345/6800）。
>
> `persist.vacuum-interval-days` 的上游启动 VACUUM 在 v9.5.1 中调用被注释（仅实验性
> 手动触发），本移植保留实验室的 `sqlite_vacuum`，不额外实现启动维护。

### 4.2 2026-11-02 全量 review 的遗留项（按影响排序）

> 本轮 review（Java v9.5.3 ↔ 本移植逐模块比对）已修复的项见 CHANGELOG `9.5.3-rs.4`；
> 下列是**已确认但本轮未动**的缺口，每条都给了复核入口。

1. ~~**qBittorrentEE 适配器缺失**~~ —— 已实现：`qbittorrentee` 与普通 qB 共用适配器
   （上游同样共享 `AbstractQbittorrent`），差异点全部接上——登录自检 `shadow_ban_enabled`
   （未启用 ⇒ REQUIRE_TAKE_ACTIONS，成功结果缓存）、增量走 `/transfer/shadowbanPeers`、
   全量写 `shadow_banned_IPs`、`shadowbanned=true` 的 peer 按不存在处理；
   `use-shadow-ban` 支持 YAML/界面 camelCase 往返。
2. ~~**Aria2Next 的「握手中」口径**~~ —— 已修复：`PeerData` 增加 `handshaking: Option<bool>`
   覆盖位，Aria2Next 透传下载器上报值（上游 `A2Peer.isHandshaking()` 直接返回该字段），
   其余适配器保持速率推导；补了「true+有速 / false+零速」两个方向的用例。
3. ~~**规则流水线不热重载**~~ —— 已修复：`SharedPipeline`（`RwLock<Arc<Pipeline>>`）按
   轮/按请求取快照；`POST /api/general/reload` 与配置保存都会从磁盘重读配置并重建流水线。
   重建时沿用同一个 `ban_list` Arc、PCB 先 flush 再 `load_persisted`、BTN 网络对象不重建
   而是回灌 abilities / 允许列表、规则订阅从 `<data>/sub/*.txt` 缓存恢复。
   已知差异：`multi-dialing` / `idle-dos` 的内存计数在重载时归零（上游原地 reload 不归零）。
4. ~~**`auto-stun` / `stun.*` 键路径不一致**~~ —— 已修复：`AppConfig` 建模顶层
   `auto-stun:` / `stun:`，`normalize_upstream()` 把它们并入 `ip-remapping.auto-stun`
   （顶层优先）并在保存时移除别名，搬 Java 的 config.yml 不再静默失效。
   `stun.available-test` 已由 AutoSTUN 管理器消费。
5. ~~**`proxy.setting` 数值语义**~~ —— 已修复：`1` ⇒ HTTP、`2` ⇒ SOCKS5（按上游代码），
   `0` 保留环境为有意差异，见 §4.1 第 1 条。
6. ~~**不可解析 IP 的回落缺失**~~ —— 已修复：新增 `iputil::parse_addr_or_invalid`
   （占位地址 `127.123.123.123`），IP 黑名单 / 订阅列表 / PCB / BTN / 范围封禁统一回落。
7. **PCB 内存实体不做空闲淘汰（中，已核对不宜按 review 建议改）**：上游两个缓存是
   `expireAfterAccess=180s`（`ProgressCheatBlocker.java:56-73`），活跃 swarm 每 2 分钟被
   访问一次实际不会淘汰；本移植常驻。注意**不能**改成「解封时连内存一起删」——
   10.9 天对跑已证明那会造成 46 行误封（docs/TESTING.md pending-5、`progress_cheat.rs:335` 注释）。
8. **下载器能力缺口（中）**：~~① BitComet 解封路径~~ 已修复（trait 新增
   `unban_peers`，wave 在 `removed` 非空时先解封再整份替换，对齐 `BitComet.java:554-556`）；
   ~~④ Deluge 每个 RPC 前重复 `auth.login`~~ 已修复（会话由 `login()` 建立，
   RPC 只在「Not authenticated」时重登重试一次）。
   仍缺：③ `/api/utilities/replaceTracker` 整套缺失（需 trait 增 `getTrackers`/`setTrackers`/
   `getAllTorrents`）。
9. ~~**`raw_ip` 口径**~~ —— 已核对并修正：上游这四个适配器构造 `PeerAddress` 时
   rawIp 传的都是**裸 IP**（`TRPeer.java:20`、`Deluge.java:143`、`BiglyBT.java:394`、
   `BitComet.parseAddress`），qB 自己仍是 `ip:port`（它用原始键做增量封禁，本移植本来就对）。
   影响面是封禁记录里的 `downloaderRawIp`（历史/日志/BTN 上报），不影响下发给谁。
10. ~~**老 Java 库的增量迁移缺失**~~ —— 已修复：打开时先做 V1_5（`pcb_range."range"`
    → `ip_range`，**必须先于 schema.sql**，否则新索引引用旧库不存在的列）与 V1_3
    （`peer_records` 唯一键去 port + 按 `last_time_seen DESC, id DESC` 去重），
    与上游 flyway 脚本逐条一致；补了构造老库的迁移用例。
11. ~~**`/api/general/status` 与图表的字段缺口**~~ —— 已修复：`network.nat_type` 取
    AutoSTUN 缓存（未启用 `Unknown`）、`use_proxy` 看 `proxy.setting`；
    `sessionAnalyse` 的全部 17 个计数列按天聚合（聚合层本就按 PeerFlag 逐 peer 统计，
    此前只是读取 SQL 只取了前两列）；`system.version` 在非 Linux 平台仍留空
    （无免依赖取法，已在此说明）。
12. ~~**状态码与文案差异**~~ —— 已全部修复：黑名单规则 PUT 200、`geoIpInfo` 本地化 +
    `data=null`、配置保存返回 **201 + reload 结果体**（上游 `handleConfigPut` 的行为）、
    封禁列表**无条件**过滤 `excludeFromDisplay`（`PBHBanController.java:190-193`）、
    日志条目键改为前端模型读取的 `offset`。
13. **上游有、本移植未建模的配置（低）**：`pbh-plus-key`、`server.external-webui`、`gui`、
    `database.host/port/username/password/database`（MySQL/PG，属扩展项）。
    ~~`pbh.demoMode` / `pbh.apiToken` / `pbh.log.level`~~ 已接线；
    ~~`ip-database.account-id` / `license-key` 模板缺项~~ 已核对：**上游模板同样没有这两项**
    （代码按可选键读取，缺省即空），本移植模板与上游一致，无需补。
    模板 `config-version`：故意不写——我们的 profile 并非逐版执行过上游迁移脚本，
    写一个「看起来已迁移」的版本号反而会让 Java 端跳过必要迁移。

### 4.3 已知且保留的行为差异（说明，不计划「修复」）

> ~~**`setBTProtocolPort` / `getBTProtocolPort` 未实现**~~ —— 已实现（qBittorrent /
> Transmission / BiglyBT / BitComet / Aria2Next；Deluge 与上游一致地不支持），
> AutoSTUN 管理器在映射成功后按需改写监听端口。
> **`/api/autostun/tunnel/{id}/connections` 恒空**：上游的逐连接明细（建立时间、最近活跃、
> 双向字节、GeoIP）依赖转发器的 per-connection 记账，本移植只做地址反查与总量计数；
> 前端该弹窗会显示「无连接」。补齐需要在 `TcpForwarder` 增加连接生命周期表。
> **`/api/utilities/replaceTracker` 未实现**：上游前端**从不调用**该接口（是给外部脚本的
> 集成 API），本移植的下载器 trait 没有 `getTrackers/setTrackers/getAllTorrents` 三件套，
> 单独为它扩接口的收益低于风险。若将来有人需要，按 PLAN 记录的方式在 trait 上补齐。

- 表达式脚本 1500ms 超时兜底：上游 `maxScriptExecuteTime` 是死字段（声明后无引用），
  本移植保留该上限属**更严格**的防御性行为（只会把超时脚本判为 pass，方向安全）。
- 表达式脚本直接返回 `PeerAction` / `CheckResult` 对象：rhai 无对应类型，按 `pass()` 处理
  （上游会直接使用返回值）；实践中脚本均返回 bool / 数字 / 字符串，无实际差异。
- BTN 遗留协议封禁上报的 `ban_unique_id`：上游为 `sha256(metadata.toString())`（Java toString
  无法逐字节复现），本移植用同样唯一的封禁元数据 `random_id`（语义一致：去重键）。
- GeoIP 更新失败策略：上游「下载失败仍 move 空临时文件」会截断既有数据库，本移植失败时
  一律保留原文件（不复刻该缺陷）。
- 每日流量阈值告警等上游默认关闭的功能：默认配置下无行为差异，仅 `enabled: true` 时生效。
- **AutoSTUN 的 Web 状态面**：核心能力（TCP STUN / UDP NAT 探测 / TCP 转发器，见 §3.6）已实现并经
  `ip-remapping.auto-stun.enabled` 在 `main.rs` 接线；但 `/api/autostun/status` 返回的是**静态
  「未启用」结构**（`AppState::auto_stun_status()`），不反映真实 registry 状态；写操作
  （`PUT /autostun/config`、`refreshNatType`、`restart`）返回 `501 AUTOSTUN_NOT_SUPPORTED`。
  端点存在是为了避免前端拿到 `API_NOT_FOUND`；如需在 WebUI 里真实启停 AutoSTUN，
  须把 `ip-remapping.auto-stun` 的 registry 注入 `AppState`（当前未接）。
- **OOBE 向导 `/api/oobe/init`**：仅落实**有实际效果**的两项——访问令牌（经
  `WebBackend::set_token` 写回 `config.yml`，重启保持）与下载器（经后端持久化）；
  `btn` 与 `database` 段忽略（Rust 版固定内置 SQLite，无外部数据库配置项）。

### 4.4 2026-11-02 第二轮复查的遗留项（按影响排序）

> 本轮复查（覆盖 i18n / BTN / 监控 / 推送 / PTR / 工具接口 / GUI / 构建）已修复：
> GUI `--port` 未传给子进程、心跳行降级后会被看门狗误判冻结、`heapdump` 伪产物、
> 实验室两个只读端点缺失。下列为仍未完成项：

1. **BTN `multi_if` 心跳在生产永不发送（中高）**：`btn_transport/network.rs` 的
   `local_ips_provider` 只有测试注入，且未按源地址 bind、未做「每个 IP 直连/代理各发一次
   取外部 IP」；服务端下发 `multi_if:true` 时心跳恒失败。修：启动时枚举网卡并把结果注入，
   或先退化为 `["default"]` + 上游双发语义。
2. **BTN reconfigure 后同轮用旧下标（中）**：`network.rs` 的 `reset_abilities()`
   重建列表后继续用旧 `index` 执行剩余能力，可能发到别的 endpoint。修：`run_ability`
   内按 kind 重新定位。
3. **监控写入节奏绑在 wave 循环（低中）**：`check-interval > 60s` 时流量日志、日阈值告警、
   flush/cleanup 全部变慢；上游各模块有独立 scheduler。修：监控用独立 tokio interval。
4. **PTR 解析模型与上游不同（中低）**：逐服务器串行各 3s（最坏 N×3s）、系统 DNS 只作最后
   兜底而未并入 resolver 列表；上游是列表 + load-balance + 单查询总预算 3s。
5. **BTN 面板字段仍是占位（中低）**：`/api/modules/btn` 的 `displayName` 用枚举 Debug 名、
   `description` 是 endpoint、`configResult` 是裸码；上游本地化展示。
6. **`/api/pbhplus/claimRenewFreeLicenseCaptcha` 恒失败（低）**：前端「免费试用」会抛错；
   属于 PBH+ 许可域，未实现。
7. **GUI 自身版本号仍 0.1.0（低）**：Cargo 版本与主程序 9.5.3 不一致（仅展示用）。

### 4.5 原生 GUI（Tauri 托盘壳）——已完成（M1）

- [x] **架构**：独立 crate `crates/pbh-gui`（**不在 workspace members**——Tauri 在 Linux 需要
      webkit2gtk 系统库，纳入工作区会破坏 WSL/容器构建；Windows 侧单独构建）。
      职责：① 以子进程拉起 `pbh --data <dir>`（保留窗口关闭=隐藏到托盘、崩溃自动重启、日志重定向到文件）；
      ② 系统托盘（显示主窗口 / 浏览器打开 WebUI / 查看实时日志 / 演练模式开关 / 重启服务 / 退出）；
      ③ WebView 加载 `http://127.0.0.1:9898`（**复用上游 WebUI dist**，不重写前端）。
- [x] **技术选型**：tauri v2（`tray-icon` feature，WebView2 系统组件）+ 单实例互斥（命名 Mutex +
      端口探测）；托盘图标内嵌；`--pbh-path <pbh.exe>` 已存在服务时进入**附加模式**。
- [x] **里程碑 M1**：托盘壳 + 子进程管理 + WebView 指向本地服务（Windows），
      已随 `9.5.1-rs.1` 发布（产物含 `pbh-gui.exe` + `WebView2Loader.dll`）。
- [ ] **里程碑 M2/M3（未做）**：开机自启、托盘菜单进一步完善、Linux（libwebkit2gtk-4.1）/macOS 适配与打包。

### 4.6 长时对跑基建（数十小时 ~ 数天）

- [x] **采样脚本 `longrun_sample.ps1`**：周期（默认 5 分钟）采样两侧进程 RSS/私有内存/CPU、
      SQLite 文件大小、`/health` 状态，追加 JSONL；Rust 侧崩溃自动拉起（对账游标存 DB，重启无损）。
- [x] **对账工具 `compare_dualrun`**（`pbh-db` 新增 bin）：读两侧 SQLite，比对 `history`
      （封禁历史：IP+端口+ban_at 时间窗匹配）、`alert` 数量与共享表行数摘要，差异输出 CSV + 控制台报告；
      容忍两侧表结构差异（先 PRAGMA 探测列）。**已增强**：IP 文本规范化（Java/Rust 的 IPv6
      映射写法差异不误报）与**命中模块集合比对**（同址同小时但模块无交集 = 真实行为差异）。
- [x] **在线比对不采用**（决策记录）：时钟漂移 + 重试时序差异会在天级产生大量假阳性；
      以离线 DB 对账为准，运行期只做健康采样。
- [x] 补齐（2026-09-23）：Java 侧数据库实测为 **SQLite**（`data/persist/peerbanhelper-nt.db`，
      魔数 `SQLite format 3`），无需 H2 导出；运行中经 `FileShare.ReadWrite` **共享读快照**
      （主库 + `-wal` + `-shm`）即可离线对账，已内置于 `longrun_sample.ps1`（周期 + 退出快照）；
      磁盘水位告警（剩余空间 / 单库体积阈值，JSONL 打 flag）；`pbh --tag` 身份标记
      （写入 `metadata.dualrun_tag` + `dualrun_started_at` + 启动日志）。

### 4.7 扩展项（超出上游对等范围）

- [ ] MySQL / PostgreSQL 支持（sqlx）——上游默认 sqlite/h2，属部署扩展
- [ ] 插件系统评估（WASM / wasmtime）
- [ ] 跨平台打包与发布：Windows/macOS 产物、Docker（scratch/Alpine）镜像、CI 自动发布

## 5. 计划不做（Non-goals）

- **不重写前端**：原样复用上游 Vue3 + ArcoDesign WebUI，仅静态托管与 API 对齐。
- **不移植上游死代码**：如 `peer-name-blocker-rules`（上游整个文件被注释且未注册）、
  WebSocket 实时推送（上游 v9.5.1 已弃用，实际走 SSE，已对齐）。
- **不复刻上游缺陷**：见 §4.2（GeoIP 更新截断、每轮重复登录等——Rust 侧按正确语义实现）。
- **上游版本跟进**：基线 v9.6.0（2026-11-28 合并 v9.5.4 / v9.5.5 / v9.6.0）；不自动追新，按差异清单逐条评估后合并，合并记录见 CHANGELOG。
- **不引入额外默认依赖**：默认部署只依赖 SQLite 与单二进制；MySQL/PG 等仅作为显式扩展项。

## 6. 风险与对策

| 风险 | 对策 |
| --- | --- |
| 上游无自动化测试，行为基线难锁定 | 录制夹具 + 默认规则 + 源码阈值三重固化；L5 双跑 diff |
| 正则/大小写等细微语义偏差 | L1 专项用例，REGEX 用 `\A(?:...)\z` 对齐 `Matcher.matches()` 整段匹配 |
| ProgressCheat 跨轮历史语义复杂 | 先移植状态机与持久化，再用多轮夹具回归 |
| 下载器 API 差异大 | Downloader trait 统一，按适配器逐个黄金测试 |
| 表达式脚本语义差异 | AviatorScript 兼容层 + 实机社区脚本黄金测试 + 迁移指南 |

## 7. Definition of Done（每个模块/适配器）

1. SPEC 中有对应契约；
2. 至少一个黄金夹具且对应分层通过；
3. `cargo build` / `clippy -D warnings` / `test` 全绿；
4. 默认值与阈值与上游一致；
5. 本文件「已完成」勾选 + CHANGELOG 记录。

## 8. 开发历史（里程碑）

> 变更明细见 [CHANGELOG.md](./CHANGELOG.md) 与 git log；此处仅保留里程碑脉络。

| 时间 | 里程碑 | 测试规模 |
| --- | --- | --- |
| 2026-09-20 | 骨架、规则引擎与 L1 黄金测试；qB 端到端垂直切片（L2/L3/L4）；SQLite、ban wave、axum 服务 | 36 → 114 |
| 2026-09-20/21 | 逐行保真修复（匹配器语义、聚合择优、下发决策、CIDR 重映射、i18n、地址翻译）；规则订阅/多拨/连锁/反吸血/ptr/idle 模块；Transmission 与 blocklist 端点 | 151 → 152 |
| 2026-09-21 | 表达式引擎（rhai）；其余下载器（Deluge/BiglyBT/BitComet/Aria2Next）；GeoIP 四维度；BTN 判定模块；监控模块与推送渠道；AutoSTUN 翻译 | 368 |
| 2026-09-21 | 监控 SQLite 持久化与监控 Web API；上传限速下发；GeoIP 自动更新、AutoSTUN 探测/转发、阈值告警推送；BTN 传输层与脚本规则；AviatorScript→rhai 迁移文档 | 417 → 480 |
| 2026-09-22 | 数据层对齐上游 + 部署布局兼容 + dry-run 对跑；BTN 上报数据源（history + DbBtnSubmitSource + btnQuery）；规则订阅 Web 后端；mockqb 与双跑脚本；L5 双跑修复（IPv4-mapped 变体） | — |
| 2026-09-23 | AviatorScript 兼容层（社区 `.av` 原样运行）；登录冷却计数口径重写；下发阶段对齐 `updateDownloader`；实机并行对跑与基准回填 | 530+ |
| 2026-10-25 | 全量 review + 能力补齐（Web API 契约、PCB 共享 range、PTR、ExternalSwitch、代理/CORS/EcoQoS、下载器发现、live snapshot、配置合并）；XERJ 双索引参考检索工作流 | 667 |
| 2026-10-26 | 审计 backlog：`/api/egg`、契约嵌套字段断言、CI + 固定 GNU 工具链、PTR 有界线程池、测试提速/环境隔离、ARCHITECTURE/API 文档 | 671 |
| 2026-10-26 | 模块拆分 + 测试补强：五个超大文件拆分、mockqb/GUI/main 启动逻辑测试 | 680 |
| 2026-10-28 | 合并上游 v9.5.2 / v9.5.3（基线升至 9.5.3）：BitComet 2.23 分页、脚本语法校验、STUN IPv4/Unknown、Gopeed bt- 规则 | 686 |
