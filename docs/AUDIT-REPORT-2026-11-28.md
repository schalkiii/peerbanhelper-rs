# 项目全面审计报告（2026-11-28）

> 审计对象：`D:\workspace\peerbanhelper-rs`（PeerBanHelper v9.6.0 的 Rust 移植）
> 对照基线：`D:\workspace\upstream-PeerBanHelper`（tag `v9.6.0`）
> 方法：上游 v9.5.3..v9.6.0 差异逐文件核对 + 全量测试/clippy + 三路只读审计
> （文档一致性、架构与代码、测试与工程规范）。本报告先落盘，随后按清单修复。

## 1. 现状描述

| 项               | 数值                                                                                               |
| ---------------- | -------------------------------------------------------------------------------------------------- |
| Rust 源码        | 69,951 行 / 136 个 `.rs` 文件                                                                      |
| workspace crates | 7 个（pbh / pbh-core / pbh-downloader / pbh-db / pbh-web / pbh-golden / pbh-mockqb）；pbh-gui 独立 |
| 项目 Markdown    | 12 篇（README / SPEC / PLAN / CHANGELOG / AGENTS / docs/*）                                        |
| 测试             | 741 passed / 0 failed / 1 ignored；clippy `--all-targets -D warnings` 零警告                       |
| 前端契约         | `webui_endpoints.json` 85 个端点，契约测试通过                                                     |
| 当前版本         | `9.6.0-rs.1`（未打 tag、未发布，已部署生产）                                                           |
| 生产版本         | `9.6.0-rs.1`（2026-11-28 部署，health 200，WebUI 已同步 v9.6.0）                                                           |
| WebUI            | 上游 v9.6.0 `webui/dist` 已在临时目录构建成功，尚未复制到生产                                      |

结构：工作区按「核心规则引擎 / 下载器 / 数据库 / Web / 二进制装配 / 黄金测试 /
mock」分层，
`WebBackend`、`Downloader`、`BtnHttpClient`、`GeoIpHttpClient` 提供可注入边界。
本轮已合并上游 v9.6.0 的 BTN IP 查询/评论、GeoIP 单库容错与异步历史写入。

## 2. 七个维度结论

| 维度       | 结论                                                                                                                |
| ---------- | ------------------------------------------------------------------------------------------------------------------- |
| 文档一致性 | 发现多处过期：版本基线仍写 v9.5.3，AutoSTUN/heapdump 状态过时，peer 旧路由仍出现在 SPEC，GeoIP 降级描述与实现相反。 |
| 文档缺漏   | BTN v9.6.0 新端点、异步历史队列、GeoIP 单库容错未完整进入架构/API/测试矩阵。                                        |
| 架构优化点 | 同步 SQLite 仍出现在 async handler；GeoIP 更新阻塞启动；历史队列无界；BTN 阻塞请求无全局上限。                      |
| 代码写法   | clippy 零警告；发现缓存淘汰任意、响应体无大小上限、若干超大文件等可维护性问题。                                     |
| 测试覆盖率 | 741 用例覆盖主链路；审计发现的 GeoIP 单库损坏、BTN 评论 CRUD/错误边界、历史队列背压缺口已补。                       |
| 测试严谨性 | 部分新测试只断言 `unwrap()` 或请求发生过，未校验响应、认证头、缓存过期/容量、IPv6 数据路径。                        |
| 工程规范   | CI 未覆盖独立 GUI 与部署脚本；部署未用 `--locked`；运行时 `scripts/watchdog.log` 被 Git 跟踪。                      |

## 3. 问题清单

| ID  | 位置                                                     | 问题                                                                       | 严重度 | 影响范围                                             |
| --- | -------------------------------------------------------- | -------------------------------------------------------------------------- | ------ | ---------------------------------------------------- |
| A1  | `crates/pbh-web/src/api/peers.rs`                        | async handler 内直接执行同步 SQLite 查询，慢查询/写锁等待阻塞 Tokio worker | 高     | 所有 peer Web API，严重时拖住整个 Web 服务           |
| A2  | `crates/pbh/src/main.rs` GeoIP 启动段                    | 启动等待三个库更新完成，最坏可延误约 27 分钟；上游 v9.6.0 为后台异步初始化 | 高     | 服务可用性、看门狗、启动时间                         |
| A3  | `crates/pbh/src/wave.rs` HistoryWriter                   | 无界队列；写失败仅日志；flush 超时被忽略；Drop join 无上限                 | 高     | 高封禁速率内存增长、SQLite 故障时静默丢历史/退出卡死 |
| A4  | `crates/pbh-web/src/api/peers.rs` BTN handler            | 每个 BTN 请求新建阻塞任务，无全局并发上限                                  | 中     | 线程池耗尽、BTN 限流                                 |
| A5  | `geoip_update.rs` / `btn_transport/mod.rs`               | 下载、解压、BTN 响应整块读入内存，无大小上限                               | 中     | 异常/恶意上游可导致 OOM                              |
| A6  | `btn_transport/network.rs` 评论缓存                      | 4096 满时删除任意 key，不是最旧条目                                        | 低     | 热点 IP 可能提前驱逐                                 |
| A7  | `btn_transport/network.rs`、`geoip_update.rs`、`wave.rs` | 单文件过大，协议/HTTP/调度/落库/测试混在一起                               | 中     | 定位、review、并行开发成本高                         |
| D1  | `AGENTS.md`、`PLAN.md`、`docs/ARCHITECTURE.md`           | 基线与当前状态仍写 v9.5.3 / 2026-11-02                                     | 高     | 后续 Agent 用错上游索引与版本                        |
| D2  | `docs/API.md`、`SPEC.md`                                 | AutoSTUN 仍称未接线/501；heapdump 仍称占位；SPEC 仍列旧 peer 路由          | 高     | 排障与接口接入误判                                   |
| D3  | `webui_endpoints.json`                                   | 缺若干实际端点；BTN 新端点全为 `shape:any`                                 | 中     | 字段错配可能静默通过契约门禁                         |
| D4  | `README.md` GeoIP 段                                     | 仍称任一库损坏则四维全失效                                                 | 中     | 故障判断错误                                         |
| D5  | `PLAN.md` §4.2/§4.3                                      | `stun.available-test` 重复遗留；BT 端口仍写未实现                          | 中     | 待办失真                                             |
| T1  | `geoip.rs` 测试                                          | 只测三库全缺失，未测单库损坏时其余维度仍命中                               | 中     | 单库容错回归未被钉住                                 |
| T2  | `pbh-web/src/tests.rs`                                   | BTN 评论 CRUD、400/409/429、非法 JSON/超 64KB/越界 ID 缺端到端测试         | 中     | 写操作与错误契约可能失效                             |
| T3  | `btn_transport/tests.rs`                                 | 新评论测试断言不充分；缺缓存过期、去重、容量淘汰测试                       | 中     | 缓存回归可能漏检                                     |
| T4  | `pbh-web/src/tests.rs` IPv6 用例                         | 只断言地址回显，未验证完整 IPv6 的数据库查询路径                           | 中     | 原截断缺陷的核心数据路径未被钉住                     |
| T5  | `wave.rs` 测试                                           | 异步历史只有成功路径，无背压、失败、超时测试                               | 中     | A3 回归无法被 CI 发现                                |
| E1  | `.github/workflows/ci.yml`、`scripts/deploy.ps1`         | CI 不构建 GUI/不验证部署脚本；部署未用 `--locked`，health 接受任意状态码   | 中     | GUI/发布回归可能直达生产                             |
| E2  | `AGENTS.md`、`crates/pbh-gui/Cargo.toml`                 | 基线/版本未统一，GUI 仍 0.1.0                                              | 低     | 发布内容误判                                         |
| E3  | `scripts/watchdog.log`、`.gitignore`                     | 运行时日志被 Git 跟踪                                                      | 低     | 持续产生无意义差异                                   |

## 4. 改进建议

### P1-1 历史写入队列有界且可观测

- 做法：改为有界通道（建议 4096）；满时计数并告警，不阻塞 wave；`flush` 返回
  `Result` 并在超时时明确报告；Drop 不再无限 join。
- affected_files：`crates/pbh/src/wave.rs`、`crates/pbh/src/main.rs`、`crates/pbh/src/wave.rs`
  内测试。
- 验证：补队列满丢弃、flush 成功/超时、写失败可观测测试；全量测试与 clippy。

### P1-2 peer SQLite 查询移出 async worker

- 做法：`info` / `access_history` / `ban_history` 的同步 DB 查询放入
  `spawn_blocking`，保持响应结构不变。
- affected_files：`crates/pbh-web/src/api/peers.rs`、`crates/pbh-web/src/tests.rs`。
- 验证：现有契约/分页测试 + IPv6 数据路径测试。

### P1-3 GeoIP 后台初始化

- 做法：引入可热替换的 `GeoIpProvider`
  句柄；启动先加载旧库，后台更新完成后热替换；更新失败保留旧 provider。
- affected_files：`crates/pbh-core/src/geoip.rs`、`crates/pbh/src/main.rs`、`crates/pbh/src/wave.rs`、相关测试。
- 验证：缺库启动不阻塞、旧库立即可用、后台更新失败不影响旧库。

### P2-1 BTN 请求限流与缓存淘汰

- 做法：进程级信号量限制 BTN 阻塞请求；满时返回 429；缓存满时按时间淘汰最旧项。
- affected_files：`crates/pbh-web/src/api/peers.rs`、`crates/pbh-core/src/btn_transport/network.rs`、对应测试。
- 验证：并发上限、429、缓存容量/过期测试。

### P2-2 文档与契约清单一次性对齐

- 做法：统一 v9.6.0 /
  9.6.0-rs.1（未发布）；修正 AutoSTUN/heapdump/GeoIP/peer 路由；补清单缺失端点与 BTN
  shape。
- affected_files：`README.md`、`SPEC.md`、`PLAN.md`、`CHANGELOG.md`、`AGENTS.md`、`docs/API.md`、`docs/ARCHITECTURE.md`、`docs/TESTING.md`、`crates/pbh-web/src/webui_endpoints.json`。
- 验证：Markdown 链接扫描、契约测试、`git diff --check`。

### P2-3 补齐测试严谨性

- 做法：补 GeoIP 单库损坏、BTN
  CRUD/错误边界、缓存过期/容量、IPv6 真实计数、历史背压测试。
- affected_files：`crates/pbh-core/src/geoip.rs`、`crates/pbh-core/src/geoip_update.rs`、`crates/pbh-core/src/btn_transport/tests.rs`、`crates/pbh-web/src/tests.rs`、`crates/pbh/src/wave.rs`。
- 验证：每个新用例先红后绿；全量回归。

### P3-1 工程脚本与仓库卫生

- 做法：CI 增 GUI 构建；部署加 `--locked` 并断言 health 200；取消跟踪
  `scripts/watchdog.log` 并加 ignore。
- affected_files：`.github/workflows/ci.yml`、`scripts/deploy.ps1`、`.gitignore`、`scripts/watchdog.log`（从索引移除）。
- 验证：CI 配置静态检查、部署脚本 PowerShell 解析、`git status`。

### P3-2 拆分超大模块（software-improvement 代码质量分支）

- 做法：先拆 `HistoryWriter` 到独立模块，再拆 BTN IP 查询/评论辅助；不改变行为。
- affected_files：`crates/pbh/src/wave.rs`、新增
  `crates/pbh/src/history_writer.rs`、`crates/pbh/src/main.rs`
  模块声明；BTN 相关文件按审计后确定。
- 验证：拆分前后测试数/行为一致，clippy 零警告。

## 5. 优先级与并行性

| 优先级 | 项              | 并行性                                                        |
| ------ | --------------- | ------------------------------------------------------------- |
| P1     | P1-1 历史队列   | 与 P1-2 文件不重叠，可并行；P1-3 涉及 main/wave，与 P1-1 串行 |
| P1     | P1-2 peer DB    | 与 P1-1 可并行                                                |
| P1     | P1-3 GeoIP 后台 | 与 P1-1 串行                                                  |
| P2     | P2-1 BTN 限流   | 与 P1-2 同文件，串行                                          |
| P2     | P2-2 文档       | 与代码项可并行                                                |
| P2     | P2-3 测试       | 与对应代码项串行                                              |
| P3     | P3-1 工程脚本   | 独立可并行                                                    |
| P3     | P3-2 模块拆分   | 在 P1/P2 稳定后执行                                           |

## 6. 明确不是本轮缺口

- Java GUI/SWT、MainJumpLoader、Gradle/依赖升级：Rust 项目无对应实现，不移植。
- `/api/peer/btnQueryIframe/{ip}`：上游仍需 SMBIOS
  hardwareId，Rust 无等价指纹，继续按 2026-10-26 决策不实现。
- `/api/utilities/replaceTracker`：上游前端不调用，继续保留为外部集成 API 差异。
- MySQL/PostgreSQL：扩展项，不在本轮范围。

## 7. 执行记录（2026-11-28）

| 项                   | 状态                              | 说明                                                                                         |
| -------------------- | --------------------------------- | -------------------------------------------------------------------------------------------- |
| A1 peer SQLite 阻塞  | 已修复                            | info/accessHistory/banHistory 的同步查询移入 `spawn_blocking`                                |
| A2 GeoIP 启动阻塞    | 已修复                            | `SharedGeoIp` 先加载旧库，后台更新完成后热替换；失败保留旧库                                 |
| A3 历史队列          | 已修复                            | 有界 4096 队列、丢弃/失败计数、30s flush 上限、退出明确报告                                  |
| A4 BTN 请求上限      | 已修复                            | 进程级 8 并发信号量，满时 429                                                                |
| A5 响应体上限        | 已修复                            | BTN 16MB、GeoIP 压缩下载 512MB、解压 1GB                                                     |
| A6 缓存淘汰          | 已修复                            | 按写入时间淘汰最旧条目，并补过期/容量测试                                                    |
| A7 超大文件          | 部分完成                          | `HistoryWriter` 已拆到 `pbh/src/history_writer.rs`；BTN/GeoIP 大文件保留，后续按相同方式拆分 |
| D1–D5 文档           | 已修复                            | v9.6.0 基线、AutoSTUN/heapdump/GeoIP/peer 路由/PLAN 全部对齐                                 |
| T1–T5 测试           | 已修复                            | 单库损坏、BTN CRUD/错误映射、缓存过期/容量、IPv6 数据路径、历史背压/失败均已覆盖             |
| E1–E3 工程规范       | 已修复                            | CI 增 GUI 构建/测试；部署 `--locked` + health 200；watchdog.log 取消跟踪；GUI 版本 9.6.0；build.rs 兼容 Tauri GNU windres/WebView2 路径 |
| software-improvement | 代码质量分支完成                  | 纯等价拆分，无重命名；死代码扫描无新增删除项；rustfmt + clippy 把关                          |
| 最终验证             | 741 passed / 0 failed / 1 ignored；GUI 4 passed             | workspace 与 GUI clippy `--locked -D warnings` 均通过                    |
| Markdownlint         | pending                                                  | 既有 README/SPEC/PLAN/TESTING 的 MD013/MD060 等历史违规未清零；新增报告已自动修复可修复项，长表格/中文行宽待统一文档格式政策 |

### 代码质量分支改动清单

- `crates/pbh/src/history_writer.rs`：从 `wave.rs`
  拆出，模块 Doc 说明有界队列与可观测丢失。
- `crates/pbh/src/wave.rs`：仅保留 `HistoryWriter` 字段与 `flush_history`
  调用，职责回到 wave 编排。
- `crates/pbh/src/main.rs`：模块声明与优雅退出时 flush/丢弃计数。
- 重命名映射：无。
- 死代码清理：无（拆分前 `HistoryWriter` 的 `with_sink`
  仅测试使用，保留为故障/背压注入 seam）。
