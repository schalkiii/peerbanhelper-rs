mod auto_stun_manager;
mod backend;
mod btn_legacy;
mod config;
mod ecoqos;
mod history_writer;
mod monitor;
mod push;
mod ring;
mod rulesub;
mod submodule;
mod wave;

use clap::Parser;
use history_writer::HistoryWriter;
use pbh_core::banlist::BannedRecord;
use pbh_core::btn_transport::{
    now_millis, BtnHttpClient, BtnMetadataStore, BtnNetwork, BtnNetworkConfig, BtnSubmitSource,
    ReqwestBlockingHttpClient, SharedBtnNetwork,
};
use pbh_core::config::IpRuleListConfig;
use pbh_core::geoip::{geoip_force_disabled, GeoIpDb, GeoIpProvider, SharedGeoIp};
use pbh_core::modules::progress_cheat::PcbEntityKind;
use pbh_core::modules::{BtnNetworkOnline, MonitorSink, ProgressCheatBlocker};
use pbh_db::{Database, DbBtnSubmitSource, DbMetadataStore, DbMonitorSink};
use pbh_downloader::http::ReqwestFetcher;
use pbh_web::{build_router_with_cors, AppState, DownloaderStatus, Metrics, RingLog};
use ring::RingLayer;
use std::collections::HashMap;
use std::io::IsTerminal as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use tracing::{debug, info, trace, warn};
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;
use wave::{DownloaderEntry, WaveEngine};

#[derive(Parser, Debug)]
#[command(name = "pbh", version, about = "PeerBanHelper Rust faithful rewrite")]
struct Args {
    /// 数据目录（配置、数据库、静态资源）
    #[arg(long, default_value = "./data")]
    data: PathBuf,
    /// 覆盖监听端口
    #[arg(long)]
    port: Option<u16>,
    /// 覆盖监听地址
    #[arg(long)]
    address: Option<String>,
    /// 演练模式：照常登录/拉取/判定/落库，但不向下载器下发封禁、解封与限速
    /// （用于与 Java 版并行观察，避免改动下载器状态）
    #[arg(long)]
    dry_run: bool,
    /// 长时对跑身份标记：写入 `metadata` 表（`dualrun_tag`）并随启动日志输出，
    /// 便于事后区分/归集两侧记录（对齐 PLAN「长时对跑基建 — --dualrun-tag 身份标记」）
    #[arg(long)]
    tag: Option<String>,
}

/// 剔除 ExternalSwitch 的 `key=value` 启动参数（`--pbh.*` / `pbh.*`），
/// clap 不认识这些键；剔除后由 `pbh_core::external_switch::parse` 读取。
fn external_switch_args(args: impl IntoIterator<Item = String>) -> Vec<String> {
    args.into_iter()
        .filter(|argument| !(argument.starts_with("--pbh.") || argument.starts_with("pbh.")))
        .collect()
}

/// 数据库路径：上游部署布局（`<data>/persist/peerbanhelper-nt.db`）优先；
/// 无 `persist/` 目录时沿用本移植的单文件布局 `<data>/peerbanhelper.db`。
fn choose_db_path(data_dir: &Path) -> PathBuf {
    let upstream = data_dir.join("persist").join("peerbanhelper-nt.db");
    if upstream.exists() || data_dir.join("persist").is_dir() {
        upstream
    } else {
        data_dir.join("peerbanhelper.db")
    }
}

/// 监听地址：`address:port`；裸 IPv6 地址自动补方括号。
fn parse_bind_addr(address: &str, port: u16) -> anyhow::Result<SocketAddr> {
    let host = if address.contains(':') && !address.starts_with('[') {
        format!("[{address}]")
    } else {
        address.to_string()
    };
    Ok(format!("{host}:{port}").parse()?)
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let ring_log = Arc::new(RingLog::new(4096));
    // 默认 `pbh=debug`：封禁链路的排障依赖这些 DEBUG 打点；「主循环返回」心跳为 INFO。
    // 想更安静用 `RUST_LOG=info`，想看协议级细节用 `RUST_LOG=pbh=trace`。
    // 上游 `Main` 的 `pbh.log.level`：覆盖默认级别；`RUST_LOG` 仍然优先
    let default_level = pbh_core::external_switch::parse("pbh.log.level")
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "info,pbh=debug,reqwest=warn".to_string());
    let env_filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| default_level.into());
    tracing_subscriber::registry()
        .with(env_filter)
        // GUI 把 stdout 重定向到 pbh-gui.log：非终端时关掉 ANSI 颜色，
        // 否则每行都带一串转义码（约 +10% 体积，且让日志无法用 grep 直接匹配）
        .with(
            tracing_subscriber::fmt::layer()
                .with_thread_names(true)
                .with_ansi(std::io::stdout().is_terminal()),
        )
        .with(RingLayer::new(ring_log.clone()))
        .init();

    // 上游 `ExternalSwitch` 支持 `key=value` 启动参数；这些参数不归 clap 管，
    // 先从 argv 中剔除，再由 `external_switch::parse` 读取。
    let args = Args::parse_from(external_switch_args(std::env::args()));
    let data_dir = args.data.clone();
    std::fs::create_dir_all(&data_dir)?;
    // 暴露数据目录给库内按 `<data>/...` 解析的路径（expression-engine 脚本目录等，
    // 对齐上游 Main.getDataDirectory() 的语义）
    std::env::set_var("PBH_DATA_DIR", &data_dir);

    let (mut cfg, cfg_path) = config::AppConfig::load_or_create(&data_dir)?;
    // 默认规则补齐（对齐上游 `ProfileUpdateScript` 的意图）：随程序版本新增的默认
    // 客户端名 / Peer ID 规则也要落到从旧版本或 Java 版带过来的配置里，只补一次，
    // 用户之后删掉的不会被复活。必须在构建流水线之前完成。
    let seen_before = cfg.profile.default_rules_seen.len();
    let backfilled = pbh_core::rule_backfill::apply_missing_defaults(&mut cfg.profile);
    // 只要「已见过」集合有增长就要落盘：否则下次启动又把它当第一次见到，
    // 用户删掉的默认规则会被再次补回来
    if !backfilled.is_empty() || cfg.profile.default_rules_seen.len() != seen_before {
        if let Err(e) = cfg.save_to(&cfg_path) {
            warn!("默认规则补齐后写回配置失败（本次仍按补齐后的内存配置运行）: {e}");
        }
        for fp in backfilled {
            info!("默认规则补齐：已加入 {fp}");
        }
    }
    // 代理必须在构造任何 HTTP 客户端之前写入环境变量（reqwest 默认读环境代理）
    pbh_core::proxy::apply_env(&cfg.proxy);
    if cfg.performance.windows_ecoqos_api {
        let applied = ecoqos::apply();
        debug!("Windows EcoQoS: {}", if applied { "已应用" } else { "应用失败（忽略）" });
    }
    if let Some(port) = args.port {
        cfg.server.http = port;
    }
    if let Some(addr) = args.address {
        cfg.server.address = addr;
    }

    // 数据库：对齐上游部署布局 `<data>/persist/peerbanhelper-nt.db`；
    // 无 `persist/` 目录时沿用本移植的单文件布局 `<data>/peerbanhelper.db`。
    let db_path = choose_db_path(&data_dir);
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let db = Arc::new(Database::open(
        db_path.to_str().unwrap_or("peerbanhelper.db"),
    )?);
    info!("SQLite 已打开: {}", db_path.display());
    if let Some(tag) = &args.tag {
        // 身份标记 + 启动时间：长时对跑的离线对账按 tag 归集两侧记录
        let _ = db.set_meta("dualrun_tag", tag);
        let _ = db.set_meta(
            "dualrun_started_at",
            &chrono::Utc::now().timestamp_millis().to_string(),
        );
        info!("长时对跑标记: {tag}");
    }
    // 演练模式：CLI `--dry-run` 与 config `server.dry-run` 任一开启即生效。
    // 共享 AtomicBool——WebUI 配置页修改并保存/reload 后无需重启即时生效
    // （backend.sync_dry_run 负责热同步）。
    let dry_run_flag = Arc::new(std::sync::atomic::AtomicBool::new(
        args.dry_run || cfg.server.dry_run,
    ));
    if dry_run_flag.load(std::sync::atomic::Ordering::Relaxed) {
        info!("已启用演练模式（--dry-run / server.dry-run）：不会向下载器下发封禁/解封/限速");
    }

    // 内置 NAT（AutoSTUN）：`ip-remapping.auto-stun.enabled=false` 时**严格 no-op**
    //（对齐上游 `BTStunManager.load()`：不注册任何 provider，翻译恒直通）。
    // 启用时构造映射表挂到 remap 配置上，并起后台线程每 5 秒刷新一次隧道映射
    //（对齐 `BTStunInstance` 的 `scheduleWithFixedDelay(this::restart, 0, 5, SECONDS)`）。
    // 隧道编排由 `auto_stun_manager` 负责（5s 巡检 + 端口改写）；这里只建注册表与
    // NAT 类型探测器（上游 `StunManager` 每小时刷新一次 NAT 类型，仅用于展示）。
    let mut _auto_stun_nat_prober: Option<pbh_core::auto_stun::AutoStunRefresher> = None;
    if cfg.ip_remapping.auto_stun.enabled {
        let registry = cfg.ip_remapping.auto_stun.build();
        if cfg.ip_remapping.auto_stun.tcp_servers.is_empty() {
            warn!("auto-stun.enabled=true 但 stun.tcp-servers 为空，翻译将保持直通");
        }
        _auto_stun_nat_prober = Some(registry.clone().spawn_nat_type_prober());
        cfg.ip_remapping = cfg.ip_remapping.clone().with_auto_stun(registry);
        info!(
            "AutoSTUN 已启用（下载器: {:?}，友好回环映射: {}）",
            cfg.ip_remapping.auto_stun.downloaders,
            cfg.ip_remapping.auto_stun.use_friendly_loopback_mapping
        );
    }

    // 下载器
    let remap = Arc::new(cfg.remap_config());
    let blocklist_url = format!(
        "http://{}:{}/blocklist/p2p-plain-format",
        cfg.server.public_host(),
        cfg.server.http
    );
    let mut built_entries: Vec<DownloaderEntry> = Vec::new();
    for d in &cfg.downloaders {
        match backend::build_downloader(d, &remap, &blocklist_url) {
            Ok((downloader, increment)) => built_entries.push(DownloaderEntry {
                downloader,
                increment_ban: increment,
            }),
            Err(e) => warn!("下载器 {} 初始化失败: {e}", d.name),
        }
    }
    info!("已加载 {} 个下载器", built_entries.len());
    let entries: Arc<Mutex<Vec<DownloaderEntry>>> = Arc::new(Mutex::new(built_entries));

    // GeoIP 数据源（对齐上游 `IPDBManager`）：先用旧库立即启动，后台更新完成后热替换。
    // 单个库缺失/损坏只禁用该维度；`forceDisableIPDB` 打开时不注入 provider。
    let background_tasks = Arc::new(pbh_web::BackgroundTaskRegistry::new());
    let geo: Option<Arc<dyn GeoIpProvider>> = if geoip_force_disabled() {
        info!("pbh.forceDisableIPDB 已打开，跳过 GeoIP 数据库加载");
        None
    } else {
        let ipdb_dir = data_dir.join("ipdb");
        let initial = GeoIpDb::load(&ipdb_dir).ok();
        if initial.as_ref().is_some_and(GeoIpDb::has_any_database) {
            info!("GeoIP 数据库已加载: {}", ipdb_dir.display());
        } else {
            info!("GeoIP 数据库尚不可用，等待后台更新");
        }
        let shared = Arc::new(SharedGeoIp::new(initial));
        let geo: Arc<dyn GeoIpProvider> = shared.clone();
        let geoip_task_adapter = Arc::new(pbh_web::GeoIpTaskAdapter::new(background_tasks.clone()));
        let geoip_progress_sink = geoip_task_adapter.sink();
        let updater_dir = ipdb_dir.clone();
        let task_dir = updater_dir.clone();
        let updater_config = cfg.ip_database.clone();
        tokio::spawn(async move {
            let report = tokio::task::spawn_blocking(
                move || -> anyhow::Result<pbh_core::geoip_update::UpdateReport> {
                    let http = pbh_core::geoip_update::ReqwestBlockingHttpClient::new()?;
                    let mut updater = pbh_core::geoip_update::GeoIpUpdater::new(
                        task_dir,
                        updater_config.clone(),
                        &http,
                    )
                    .with_progress_sink(geoip_progress_sink);
                    if !updater_config.auto_update {
                        updater = updater.with_download_missing(true);
                    }
                    anyhow::Ok(updater.update_if_needed())
                },
            )
            .await;
            match report {
                Ok(Ok(report)) => {
                    let (updated, failed) = (report.updated().len(), report.failures().len());
                    if updated > 0 || failed > 0 {
                        info!("GeoIP 数据库更新检查完成: 更新 {updated} 个 / 失败 {failed} 个");
                    }
                }
                Ok(Err(error)) => warn!("GeoIP 下载客户端初始化失败: {error}"),
                Err(error) => warn!("GeoIP 更新任务异常退出: {error}"),
            }
            match GeoIpDb::load(&updater_dir) {
                Ok(db) if db.has_any_database() => {
                    info!("GeoIP 数据库已热更新: {}", updater_dir.display());
                    shared.replace(db);
                }
                Ok(_) => {
                    if !shared.has_any_database() {
                        info!("GeoIP 数据库仍不可用，ASN/地区/城市/网络类型维度不命中");
                    }
                }
                Err(error) => warn!("GeoIP 数据库重新加载失败，保留旧库: {error}"),
            }
        });
        Some(geo)
    };

    // 判定流水线：由 profile 段驱动（模块开关/ban-duration/规则集/bypass 地址/GeoIP 注入）
    let pipeline =
        pbh_core::pipeline::SharedPipeline::new(cfg.profile.build_pipeline_with_geo(geo.clone()));
    {
        let snapshot = pipeline.load();
        let names: Vec<&str> = snapshot.modules.iter().map(|m| m.config_name()).collect();
        if names.is_empty() {
            warn!(
                "没有任何规则模块被启用：请检查 config.yml 的 profile.module 段（与上游一致，\
                 配置节缺失或缺少 enabled: true 的模块会被禁用）"
            );
        } else {
            info!("已启用规则模块: {}", names.join(", "));
        }
    }

    // 文案表：内嵌上游 lang 资源，允许 data/lang 覆盖（与 wave / BTN 上报共用，统一 locale 渲染）
    let translator = Arc::new(pbh_core::i18n::Translator::with_overrides(Some(
        &data_dir.join("lang"),
    )));

    // BTN 传输层（对齐上游 `btn/BtnNetwork`）：规则集 / IP 白黑名单全部由 BTN 服务器下发。
    // `btn.enabled: true` 且 `config-url` 非空（[`BtnNetworkConfig::is_active`]）时才构造客户端
    // 并起后台线程：握手 → abilities 到期调度（含 PoW captcha）→ 注入 `btn` 模块。
    // 否则（出厂默认）**不构造客户端、不发请求、不起线程**，模块保持
    // 「未注入规则 ⇒ 恒 `pass()`、绝不封禁」。
    //
    // 上报类能力（submit_bans / submit_swarm / submit_histories）的数据源是 SQLite
    // （[`DbBtnSubmitSource`]）：`history` / `tracked_swarm` / `peer_records` 表。
    // `rule_name` / `description` 按服务端语言渲染（对齐上游 `tlUI(component)`）。
    let btn_network_slot: pbh_core::btn_transport::SharedBtnNetwork = Default::default();
    // BTN 遗留协议 live peers 快照（wave 每轮写入；见 btn_legacy 模块文档）
    let live_peer_map = btn_legacy::new_live_peer_map();
    let live_snapshot = pbh_core::live::new_live_snapshot();
    let _btn_transport: Option<std::thread::JoinHandle<()>> = if cfg.btn.is_active() {
        // 阻塞式 HTTP 客户端自带 tokio 运行时，**必须**在工作线程内部构造
        // （在 async 上下文里构造/析构会 panic：`Cannot drop a runtime in a context
        // where blocking is not allowed`），因此这里只传入构造函数。
        // 规则缓存落 SQLite 的 `meta` 表（对齐上游 `metadataDao`；重启后回灌、不重拉）
        let metadata = Arc::new(DbMetadataStore::new(db.clone()));
        let submit_source: Arc<dyn BtnSubmitSource> =
            Arc::new(btn_legacy::LegacyAwareSubmitSource::new(
                Arc::new(DbBtnSubmitSource::new(
                    db.clone(),
                    translator.clone(),
                    cfg.language.locale.clone(),
                )),
                live_peer_map.clone(),
                pipeline.ban_list(),
                translator.clone(),
                cfg.language.locale.clone(),
            ));
        let handle = spawn_btn_transport(
            &cfg.btn,
            &pipeline,
            || {
                ReqwestBlockingHttpClient::new()
                    .map(|client| Arc::new(client) as Arc<dyn BtnHttpClient>)
            },
            metadata,
            submit_source,
            btn_network_slot.clone(),
        );
        if handle.is_none() {
            warn!(
                "btn.enabled=true 但流水线里没有启用 btn 模块\
                 （profile.module.btn）：跳过 BTN 接线"
            );
        }
        handle
    } else {
        info!(
            "BTN 传输层未启用（config.yml 的 btn.enabled=false 或 config-url 为空）：\
             不构造客户端、不发起请求、不创建线程；btn 模块恒 pass、绝不封禁"
        );
        None
    };

    // 告警推送：渠道全部来自 `push:` 段（键 = 渠道名，段内 `type` 决定类型）；
    // 段为空 ⇒ 空渠道列表（不产生任何网络流量、不报错）。
    // HTTP 客户端对齐上游 `HTTPUtil.newBuilder()`：校验 TLS（上游默认不跳过校验）、
    // 连接超时 15s；上游未设读超时，这里为不阻塞 ban wave 额外设置了 60s 总超时。
    let push_fetcher = Arc::new(ReqwestFetcher::new(true, 15, 60)?);
    let push_manager = Arc::new(push::PushManager::from_config(&cfg.push, push_fetcher));
    match push_manager.provider_list() {
        [] => info!("未配置推送渠道（config.yml 的 push: 段为空）"),
        providers => {
            let names: Vec<String> = providers
                .iter()
                .map(|p| format!("{}（{}）", p.name(), p.config_type()))
                .collect();
            info!("已加载 {} 个推送渠道: {}", names.len(), names.join(", "));
        }
    }
    let alert_manager = Arc::new(push::AlertManager::new(
        push_manager,
        translator.clone(),
        cfg.language.locale.clone(),
    ));
    // 告警落库（对齐上游 `alertDao.saveOrUpdate`）：WebUI 的告警页只读 `alert` 表，
    // 「同 identifier 未读才抑制」的判据也必须以库为准，否则下载器登录失败一类
    // 告警在界面上永远看不到，且标已读后无法再次告警
    alert_manager.set_store(db.clone());

    // 监控模块（`active-monitoring` / `peer-analyse-service.*`，上游非 RuleFeatureModule，
    // 不参与 peer 判定）：由 ban wave 循环按上游定时任务间隔驱动。
    //
    // 落点为 SQLite（与其余持久化共用同一个 `Database`）：表结构逐条对齐上游
    // `alert` / `traffic_journal_v3` / `peer_connection_metrics(_track)` / `peer_records` /
    // `tracked_swarm`；`peer_records.peer_geoip` 由 sink 内的 IP 库查询填充（对齐上游在 DAO 内查询）。
    // 单元测试仍可用 pbh-core 的内存实现 `InMemoryMonitorSink`。
    let monitor_sink: Arc<dyn MonitorSink> =
        Arc::new(DbMonitorSink::with_geo(db.clone(), geo.clone()));
    // `tracked_swarm` 是「本次运行会话」的临时表：启动时清空一次
    //（对齐上游 `SwarmTrackingModule.onEnable` 的 `TrackedSwarmService.resetTable()`）。
    monitor_sink.reset_tracked_swarm();
    // active-monitoring 的日流量阈值告警除落库外还经推送渠道分发
    //（对齐上游 `AlertManagerImpl.publishAlert(push=true)` 的推送分支）。
    let monitor = Arc::new(
        monitor::MonitorHost::new(&cfg.profile, monitor_sink)
            .with_alert_manager(alert_manager.clone()),
    );
    let monitor_names = monitor.config_names();
    match monitor_names.as_slice() {
        [] => info!(
            "未启用任何监控模块（对应 config.yml 的 profile.module.active-monitoring / \
             profile.module.peer-analyse-service 段）"
        ),
        names => info!(
            "已启用监控模块: {}（落点：SQLite 监控表，Web API: /api/modules/swarm-tracking、/api/alerts）",
            names.join(", ")
        ),
    }

    // PCB 历史恢复（对齐上游 `enable-persist` + `loadFromDatabase` 的落库分支）
    {
        let snapshot = pipeline.load();
        if let Some(pcb) = snapshot.module_as::<ProgressCheatBlocker>("progress-cheat-blocker") {
            let mut rows = db.load_pcb_rows(PcbEntityKind::Addr).unwrap_or_default();
            rows.extend(db.load_pcb_rows(PcbEntityKind::Range).unwrap_or_default());
            info!("已恢复 {} 条 PCB 记录", rows.len());
            pcb.load_persisted(rows);
        }
    }

    // 内存封禁表：从数据库恢复未到期条目（对齐上游 loadBanListToMemory）。
    // 封禁表由 pipeline 持有，auto-range-ban 模块会读取它。
    // `banlist.metadata` 是 `BanMetadata` 的 JSON；解析失败的行跳过（对齐上游
    // `readBanList` 的 `catch` 语义：个别坏数据不阻塞启动）。
    if cfg.persist.banlist {
        let now = chrono::Utc::now().timestamp_millis();
        let mut records: Vec<BannedRecord> = Vec::new();
        for (address, metadata) in db.read_ban_list()? {
            let parsed: pbh_core::banlist::BanMetadata = match serde_json::from_str(&metadata) {
                Ok(parsed) => parsed,
                Err(e) => {
                    warn!("封禁记录 {address} 的 metadata 解析失败，已跳过: {e}");
                    continue;
                }
            };
            if parsed.unban_at_ms > 0 && parsed.unban_at_ms <= now {
                continue; // 已过期
            }
            records.push(BannedRecord {
                ip: address,
                unban_at_ms: parsed.unban_at_ms,
                module: parsed.context.clone(),
                ban_for_disconnect: parsed.ban_for_disconnect,
                metadata: parsed,
            });
        }
        info!("已从数据库恢复 {} 条封禁记录", records.len());
        if let Ok(mut list) = pipeline.ban_list().lock() {
            let restored = records.len();
            list.load(records);
            if restored > 0 {
                // 对齐上游 `load()` 后的 `reApplyBanListForDownloaders()`：重启后要把
                // 恢复出来的封禁表推给下载器（下载器侧重启后名单是空的），否则只能等
                // 下一轮恰好产生新增/解封才会下发。
                list.mark_reapply();
            }
        }
    }

    // 上游 `DownloaderServerImpl.load()` 末尾的 `unbanWhitelistedPeers()`：从 Java 版
    // 或旧配置带过来的持久化封禁里，落在 `ignore-peers-from-addresses` 段（LAN/CGNAT 等）
    // 的条目必须立即排期解封，否则重启后仍在持续下发给下载器。
    let unbanned = pipeline.load().unban_whitelisted();
    if !unbanned.is_empty() {
        info!(
            "启动解封：{} 条封禁落在 ignore-peers-from-addresses 内，已排期解封（示例 {}）",
            unbanned.len(),
            unbanned[0]
        );
    }

    // Web 状态
    let metrics = Arc::new(Mutex::new(Metrics::default()));
    let statuses = Arc::new(Mutex::new(Vec::<DownloaderStatus>::new()));
    // Web 后端：配置读写 / 下载器热管理 / 手动封禁 / 推送渠道（对齐上游各 Controller）
    let wave_trigger = Arc::new(tokio::sync::Notify::new());
    let global_pause = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // 登录闸门：wave 与 Web 后端共享；下载器更新/删除时重置（对齐上游
    // `unregisterDownloader + registerDownloader` 使失败计数随实例重建而清零）
    let login_gates: Arc<Mutex<HashMap<String, wave::LoginGate>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let backend = Arc::new(backend::PbhBackend::new(
        data_dir.clone(),
        cfg_path.clone(),
        cfg.clone(),
        remap.clone(),
        blocklist_url.clone(),
        pipeline.clone(),
        geo.clone(),
        btn_network_slot.clone(),
        db.clone(),
        entries.clone(),
        statuses.clone(),
        alert_manager.clone(),
        wave_trigger.clone(),
        login_gates.clone(),
        dry_run_flag.clone(),
    ));
    // 规则订阅：与 Web 后端（`/api/sub/*`）共享同一份运行时配置
    let rulesub_shared: Arc<RwLock<IpRuleListConfig>> = Arc::new(RwLock::new(
        cfg.profile.module.ip_rule_list.clone().unwrap_or_default(),
    ));
    // 静默登录令牌（对齐上游 `SharedObject.SILENT_LOGIN_TOKEN_FOR_GUI` 的启动期随机 UUID）：
    // GUI 打开 WebUI 时 URL 携带 ?silentLogin=<uuid>，middleware 校验通过即放行并种会话
    // cookie，GUI 内免输入 token。跨进程经 data/silent_login_token 文件传递（GUI 读）。
    let silent_login_path = data_dir.join("silent_login_token");
    let silent_login = match std::fs::read_to_string(&silent_login_path) {
        Ok(t) if !t.trim().is_empty() => t.trim().to_string(),
        _ => {
            use rand::RngCore as _;
            let mut buf = [0u8; 16];
            rand::rngs::OsRng.fill_bytes(&mut buf);
            let t: String = buf.iter().map(|b| format!("{b:02x}")).collect();
            let _ = std::fs::write(&silent_login_path, &t);
            t
        }
    };
    // PTR 反查器：`lookup.dns-reverse-lookup` 控制封禁元数据/peers 列表；
    // `/api/peer/{ip}` 与上游一致始终尝试解析。
    let ptr = std::sync::Arc::new(pbh_core::ptr::PtrLookup::from_config(
        &cfg.resolvers,
        cfg.lookup.dns_reverse_lookup,
    ));
    // 上游 `setupHttpServer`：`externalSwitch pbh.apiToken` 优先于配置里的 server.token
    let api_token = pbh_core::external_switch::parse("pbh.apiToken")
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| cfg.server.token.clone());
    // AutoSTUN 的实时配置读取（Web 状态展示与管理器巡检共用）
    let auto_stun_settings = {
        let backend = backend.clone();
        Arc::new(move || backend.auto_stun_settings()) as Arc<dyn Fn() -> _ + Send + Sync>
    };
    let state = AppState {
        db: db.clone(),
        token: Arc::new(Mutex::new(api_token)),
        silent_login: silent_login.clone(),
        metrics: metrics.clone(),
        started: Arc::new(std::time::Instant::now()),
        downloaders: statuses.clone(),
        static_dir: Arc::new(Mutex::new(Some(data_dir.join("static")))),
        ban_list: pipeline.ban_list(),
        remap: remap.clone(),
        proxy_setting: cfg.proxy.setting,
        auto_stun_registry: cfg.ip_remapping.auto_stun_registry.clone(),
        auto_stun_settings: auto_stun_settings.clone(),
        translator: translator.clone(),
        locale: cfg.language.locale.clone(),
        backend: backend.clone(),
        log_ring: ring_log.clone(),
        global_pause: global_pause.clone(),
        ptr: ptr.clone(),
        live_snapshot: live_snapshot.clone(),
        sub_module: {
            // 规则订阅 Web 后端：共享运行时规则配置，增删改即时回写 config 文件
            let http = reqwest::Client::builder()
                .timeout(Duration::from_secs(120))
                .user_agent("PeerBanHelper-RS")
                .build()
                .ok();
            http.map(|http| {
                let backend: Arc<dyn pbh_web::SubModule> = submodule::RuleSubBackend::new(
                    pipeline.clone(),
                    db.clone(),
                    data_dir.clone(),
                    Arc::new(http),
                    cfg_path.clone(),
                    rulesub_shared.read().unwrap().clone(),
                );
                backend
            })
        },
        btn_network: btn_network_slot.clone(),
        tasks: background_tasks.clone(),
        // 与 ban wave 的 `history.peer_geoip` 落库共用同一份 GeoIP provider
        geo: geo.clone(),
        // 脚本管理目录与 `expression-engine` 模块加载脚本用同一解析规则
        scripts_dir: Some(
            pbh_core::modules::expression_engine::resolve_scripts_dir(
                cfg.profile
                    .module
                    .expression_engine
                    .as_ref()
                    .and_then(|e| e.scripts_dir.as_deref()),
            ),
        ),
        // `laboratory.yml` 与 `config.yml` 同目录（对齐上游 `<config_dir>/laboratory.yml`）
        lab_path: cfg_path.parent().map(|p| p.join("laboratory.yml")),
    };
    let allow_cors = cfg.server.allow_cors
        || pbh_core::external_switch::parse("pbh.allowCors").is_some();
    let app = build_router_with_cors(state, allow_cors);
    let bind = parse_bind_addr(&cfg.server.address, cfg.server.http)?;
    let listener = tokio::net::TcpListener::bind(bind).await?;
    info!("Web 服务监听: http://{bind}");
    let server = tokio::spawn(async move {
        // with_connect_info：status 接口的「浏览器 IP」（client_ip）依赖连接地址
        if let Err(e) = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        {
            warn!("web server error: {e}");
        }
    });

    info!("文案语言: {}", cfg.language.locale);

    // IP 黑名单规则订阅：启动立即拉取一次，之后按 check-interval 刷新
    // （对齐上游 `registerScheduledTask(this::reloadConfig, 0, checkInterval)`）
    // `rulesub_shared` 与 Web 后端（`/api/sub/*`）共享同一份配置：Web 增删改会即时反映到刷新。
    if rulesub_shared.read().unwrap().enabled() {
        let pipeline = pipeline.clone();
        let data_dir = data_dir.clone();
        let db = db.clone();
        let rulesub_shared = rulesub_shared.clone();
        tokio::spawn(async move {
            let http = match reqwest::Client::builder()
                .timeout(Duration::from_secs(120))
                .user_agent("PeerBanHelper-RS")
                .build()
            {
                Ok(client) => client,
                Err(e) => {
                    warn!("规则订阅 HTTP 客户端创建失败: {e}");
                    return;
                }
            };
            loop {
                let cfg = rulesub_shared.read().unwrap().clone();
                let interval = Duration::from_millis(cfg.check_interval_ms.max(60_000) as u64);
                // 启动立即拉取一次（首次不等待 interval，对齐上游 initialDelay=0）
                // 每轮取一次流水线快照：热重载后能跟上新模块
                let snapshot = pipeline.load();
                for line in rulesub::refresh_all(
                    &snapshot,
                    &cfg,
                    &data_dir,
                    &http,
                    Some(&db),
                    rulesub::UPDATE_TYPE_AUTO,
                )
                .await
                {
                    info!("{line}");
                }
                rulesub::log_summary(&snapshot);
                tokio::time::sleep(interval).await;
            }
        });
    }

    // AutoSTUN 编排：每 5 秒读一次实时配置（Web 启停/改下载器无需重启）；
    // 关闭时关闭全部隧道且不产生任何网络活动
    let mut auto_stun_manager = auto_stun_manager::AutoStunManager::spawn(
        cfg.ip_remapping.auto_stun_registry.clone(),
        auto_stun_settings,
        entries.clone(),
        statuses.clone(),
        login_gates.clone(),
        tokio::runtime::Handle::current(),
    );

    // ban wave 引擎
    let engine = WaveEngine {
        entries,
        pipeline,
        db: db.clone(),
        history_writer: HistoryWriter::new(db.clone()),
        metrics,
        statuses,
        persist_banlist: cfg.persist.banlist,
        dry_run: dry_run_flag.clone(),
        alert_manager,
        monitor,
        ptr,
        geo,
        login_gates,
        live_peers: live_peer_map,
        live_snapshot,
    };

    let period = Duration::from_millis(cfg.profile.check_interval.max(500));
    let mut ticker = tokio::time::interval(period);
    // 对齐上游 `scheduleWithFixedDelay`：上一轮结束后再等一个间隔，
    // 避免某轮耗时超过间隔时立刻补跑（突发）导致下载器被连续冲击。
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let cleanup_days = cfg.persist.ban_logs_keep_days;
    // 对齐上游 `AlertManagerImpl` / `AlertServiceImpl`：每天清理一次 30 天前的告警
    const ALERT_KEEP_DAYS: i64 = 30;
    let cleanup_period = Duration::from_secs(24 * 3600);
    let mut next_cleanup = std::time::Instant::now();
    // 封禁列表落库节奏（对齐上游 `saveBanList` 的 10s 首延迟 + 1h 固定间隔）
    let banlist_save_period = Duration::from_secs(3600);
    let mut next_banlist_save = std::time::Instant::now() + Duration::from_secs(10);
    let mut wave_count: u64 = 0;
    // PCB 过期清理：对齐上游 `scheduleWithFixedDelay(this::cleanDatabase, 0, 8, HOURS)`
    let pcb_cleanup_period = Duration::from_secs(8 * 3600);
    let mut next_pcb_cleanup = std::time::Instant::now();

    info!("ban wave 间隔: {:?}", period);
    loop {
        tokio::select! {
            _ = ticker.tick() => {
                let now = chrono::Utc::now().timestamp_millis();
                // 全局暂停（web `/api/general/global` 切换）：暂停期跳过 ban wave 的判定，
                // 但监控模块定时任务照常（上游各模块由独立的 `registerScheduledTask`
                // 调度，不受 pause 影响）。
                let paused = global_pause.load(std::sync::atomic::Ordering::Relaxed);
                if paused {
                    let entries_snapshot: Vec<_> = engine
                        .entries
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    engine
                        .monitor
                        .run_scheduled(&entries_snapshot, now, dry_run_flag.load(std::sync::atomic::Ordering::Relaxed))
                        .await;
                    // 暂停期间手动封禁/解封的变更仍需重放（上游暂停分支里也会检查
                    // `needReApplyBanList`），否则变更要等到恢复后才生效。
                    if engine.consume_pending_replay(&entries_snapshot, now).await {
                        debug!("暂停期间完成一次封禁列表重放");
                    }
                    continue;
                }
                let wave_started = std::time::Instant::now();
                debug!("wave#{} 开始", wave_count + 1);
                let report = engine.run_once(now).await;
                wave_count += 1;
                // 看门狗以这一行为心跳（`scripts/pbh-watchdog.ps1`）：必须是 INFO，
                // 否则用户把日志降到 info 时健康进程会被判「冻结」
                info!("wave#{wave_count} 主循环返回，耗时 {:?}", wave_started.elapsed());
                // 完成日志与上游 `Lang.BAN_WAVE_CHECK_COMPLETED` 逐字一致（含参数顺序），
                // 计数为上游 `ProcessingStatistics` 口径（只统计有检查结果的下载器/种子/peer），
                // 便于长时对跑直接把两侧日志逐行 diff。附加诊断降级到 DEBUG。
                let finish_line = translator.render(
                    &pbh_core::i18n::TranslationComponent::with_params(
                        "BAN_WAVE_CHECK_COMPLETED",
                        vec![
                            report.checked_downloaders.to_string().into(),
                            report.torrents.to_string().into(),
                            report.peers.to_string().into(),
                            report.banned.to_string().into(),
                            report.unbanned.to_string().into(),
                            (wave_started.elapsed().as_millis() as i64)
                                .to_string()
                                .into(),
                        ],
                    ),
                    &cfg.language.locale,
                );
                // 上游：`if (!hideFinishLogs && !downloaderManager.isEmpty())`
                let has_downloaders = !engine
                    .entries
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_empty();
                if !cfg.logger.hide_finish_log && has_downloaders {
                    info!("{finish_line}");
                }
                debug!(
                    "wave#{wave_count}: 在线下载器={} 跳过={} 错误={}",
                    report.online_downloaders,
                    report.skipped,
                    report.errors.len()
                );
                for e in &report.errors {
                    warn!("wave error: {e}");
                }
                // 监控模块的定时任务（内部按各模块的上游间隔判断到期；首次 delay 0 立即执行）：
                // active-monitoring 每 1 分钟 updateTrafficStatus、session-analyse /
                // peer-recording / swarm-tracking 按各自的 flush / cleanup 间隔。
                // 快照后释放锁再 await：定时任务内有网络 I/O，持锁跨 await 会阻塞下载器热管理
                let entries_snapshot: Vec<_> =
                    engine.entries.lock().unwrap_or_else(|e| e.into_inner()).clone();
                engine.monitor.run_scheduled(&entries_snapshot, now, dry_run_flag.load(std::sync::atomic::Ordering::Relaxed)).await;
                // 封禁列表落库（对齐上游 `scheduleWithFixedDelay(saveBanList, 10s, 1h)`：
                // 首轮后 10 秒内首次保存，之后每小时一次）
                if cfg.persist.banlist && std::time::Instant::now() >= next_banlist_save {
                    let written = engine.persist_ban_list();
                    debug!("封禁列表已落库 {written} 条");
                    next_banlist_save = std::time::Instant::now() + banlist_save_period;
                }
                // 过期清理按墙钟时间调度（对齐上游 `scheduleWithFixedDelay(cleanup, 0, 1, DAYS)`）：
                // 封禁历史按 `persist.ban-logs-keep-days`、告警按上游 30 天。
                if std::time::Instant::now() >= next_cleanup {
                    if cleanup_days > 0 {
                        match db.cleanup_history(cleanup_days) {
                            Ok(n) if n > 0 => info!("清理过期封禁日志 {n} 条"),
                            Ok(_) => {}
                            Err(e) => warn!("清理过期封禁日志失败: {e}"),
                        }
                    }
                    match db.cleanup_alerts(ALERT_KEEP_DAYS) {
                        Ok(n) if n > 0 => info!("清理过期告警 {n} 条"),
                        Ok(_) => {}
                        Err(e) => warn!("清理过期告警失败: {e}"),
                    }
                    next_cleanup = std::time::Instant::now() + cleanup_period;
                }
                // PCB 过期清理（默认每 8 小时）
                if std::time::Instant::now() >= next_pcb_cleanup {
                    debug!("PCB 8h 清理开始");
                    if let Some((cutoff, evicted)) = engine.with_pcb_module(|pcb| {
                        let cutoff = now - pcb.config.persist_duration_ms;
                        (cutoff, pcb.cleanup_expired(cutoff))
                    }) {
                        match db.cleanup_pcb(cutoff) {
                            Ok(n) if n > 0 || evicted > 0 => {
                                info!("清理过期 PCB 记录：数据库 {n} 条 / 内存 {evicted} 条");
                            }
                            Ok(_) => {}
                            Err(e) => warn!("清理过期 PCB 记录失败: {e}"),
                        }
                    }
                    next_pcb_cleanup = std::time::Instant::now() + pcb_cleanup_period;
                }
            }
            _ = wave_trigger.notified() => {
                // 手动封禁/解封后的立即 ban wave（对齐上游 web 手动操作即触发）
                let now = chrono::Utc::now().timestamp_millis();
                let report = engine.run_once(now).await;
                if !report.errors.is_empty() {
                    for e in &report.errors {
                        warn!("wave error: {e}");
                    }
                }
            }
            _ = tokio::signal::ctrl_c() => {
                info!("收到退出信号，停止…");
                // 对齐各监控模块的 onDisable：active-monitoring 再跑一次 on_tick、
                // session-analyse 跑 flush_data、peer-recording 跑 flush。
                let entries_snapshot: Vec<_> =
                    engine.entries.lock().unwrap_or_else(|e| e.into_inner()).clone();
                engine
                    .monitor
                    .shutdown(&entries_snapshot, chrono::Utc::now().timestamp_millis())
                    .await;
                // 退出前保存封禁表（对齐上游 `close()` → `saveBanList()`），
                // 否则最多丢失最近一个落库周期内的封禁变更。
                if cfg.persist.banlist {
                    let written = engine.persist_ban_list();
                    debug!("退出前封禁列表已落库 {written} 条");
                }
                // 关闭 AutoSTUN 隧道（上游 shutdown hook → `BTStunManager.close()`）
                auto_stun_manager.close();
                // 排空异步历史写入，避免退出时丢掉最后一批封禁记录。
                if let Err(error) = engine.flush_history() {
                    warn!("退出前历史写入未排空：{error}");
                }
                let dropped = engine.history_writer.dropped_count();
                if dropped > 0 {
                    warn!("历史写入队列累计丢弃 {dropped} 条记录");
                }
                if let Some(prober) = _auto_stun_nat_prober.as_mut() {
                    prober.close();
                }
                break;
            }
        }
    }
    server.abort();
    Ok(())
}

/// BTN 后台同步线程的 tick 间隔。
///
/// 上游每个 ability 由 `ScheduledExecutorService` 按自己的 `interval`（典型值 24h）+
/// `random_initial_delay` 调度；本移植由本线程统一轮询 [`BtnNetwork::sync_due`]，
/// tick 只决定「多快注意到某个 ability 到期」。取 5 秒：远小于服务端可能的分钟级
/// `interval`（保证到期即跑、误差 ≤ 5s），又没有可观测开销；配置握手失败的重试由
/// [`BtnNetwork`] 自己按上游 `RETRY_PERIOD_SECONDS`（600s）节流，与 tick 无关。
const BTN_SYNC_TICK: Duration = Duration::from_secs(5);

/// 接线 BTN 传输层：仅当 `btn.enabled && config-url` 非空（[`BtnNetworkConfig::is_active`]）、
/// 且流水线里启用了 `btn` 模块时才构造 [`BtnNetwork`] 并起后台线程；
/// 其余情况返回 `None` —— **不构造客户端、不发请求、不起线程**。
///
/// 用 `std::thread` + 阻塞式 HTTP 客户端（而非 tokio task）：`reqwest::blocking` 自带运行时、
/// 不能在 async 上下文构造/析构，故 `http_factory` 也只在线程内被调用一次。
/// 独立线程同样不会拖慢/阻塞 ban wave。
///
/// 构造完成的 [`BtnNetwork`] 会写入 `network_slot`，供 Web 层的 `btnQuery` 端点复用
/// （对齐上游注入 `PBHPeerController` 的 `BtnNetwork` 单例）。
fn spawn_btn_transport<F>(
    config: &BtnNetworkConfig,
    pipeline: &pbh_core::pipeline::SharedPipeline,
    http_factory: F,
    metadata: Arc<dyn BtnMetadataStore>,
    submit_source: Arc<dyn BtnSubmitSource>,
    network_slot: SharedBtnNetwork,
) -> Option<std::thread::JoinHandle<()>>
where
    F: Fn() -> anyhow::Result<Arc<dyn BtnHttpClient>> + Send + 'static,
{
    if !config.is_active() {
        return None;
    }
    // 上游 `BtnNetwork` 与判定模块是两个对象，但本移植的规则注入入口全部在模块上：
    // 流水线里没有 `btn` 模块就没有任何可落地的数据 ⇒ 视为未启用（直接返回 `None`）。
    pipeline.load().module_as::<BtnNetworkOnline>("btn")?;
    let pipeline = pipeline.clone();
    let config_url = config.config_url.clone();
    let config = config.clone();
    let thread = std::thread::Builder::new()
        .name("btn-transport".to_string())
        .spawn(move || {
            let http = match http_factory() {
                Ok(http) => http,
                Err(e) => {
                    warn!("BTN HTTP 客户端初始化失败，BTN 同步线程退出: {e}");
                    return;
                }
            };
            // 允许列表更新后需要解封（上游 `DownloaderServer.getBanList()`）
            let network = Arc::new(
                BtnNetwork::new(config, http, metadata)
                    .with_ban_list(pipeline.ban_list())
                    .with_submit_source(submit_source),
            );
            network_slot.set(network.clone());
            info!("BTN 传输层已启动：config-url={config_url}, tick={BTN_SYNC_TICK:?}");
            loop {
                // 每轮取一次快照：热重载后 BTN 线程自动跟上新的 btn 模块
                let snapshot = pipeline.load();
                // 对齐上游 `scheduleWithFixedDelay(this::updateRule, 0, interval, MS)`：先跑再等
                let Some(module) = snapshot.module_as::<BtnNetworkOnline>("btn") else {
                    warn!("btn 模块已不在流水线中，BTN 同步线程退出");
                    return;
                };
                // 上游各 ability 的 `try/catch`：任何失败都记日志并继续下一轮
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    network.check_if_need_retry_config(module);
                    network.sync_due(module, now_millis())
                })) {
                    Ok(report) => {
                        for sync in report {
                            // 5 秒一次的「无变化」同步是纯噪声（占日志行数一半以上）：
                            // 有更新才记 DEBUG，其余降到 TRACE
                            if sync.updated {
                                debug!("BTN ability 已同步: {} updated=true", sync.key);
                            } else {
                                trace!("BTN ability 已同步: {} updated=false", sync.key);
                            }
                        }
                    }
                    Err(_) => warn!("BTN 同步出现异常，已忽略并继续下一轮"),
                }
                std::thread::sleep(BTN_SYNC_TICK);
            }
        });
    match thread {
        Ok(handle) => Some(handle),
        Err(e) => {
            warn!("BTN 同步线程创建失败: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pbh_core::btn_transport::{
        BtnHttpRequest, BtnHttpResponse, ClosureHttpClient, InMemoryMetadataStore,
    };
    use pbh_core::model::{PeerData, TorrentData};
    use pbh_core::module::{CheckContext, PeerAction};
    use pbh_core::RuleModule;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn counting_http(calls: Arc<AtomicUsize>) -> Arc<dyn BtnHttpClient> {
        Arc::new(ClosureHttpClient::new(move |_: &BtnHttpRequest| {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok(BtnHttpResponse::new(200, "{}"))
        }))
    }

    fn btn_pipeline() -> pbh_core::pipeline::SharedPipeline {
        let mut pipeline = pbh_core::pipeline::Pipeline::default();
        pipeline.add_module(Box::new(BtnNetworkOnline::new(
            pbh_core::modules::btn::BTN_BAN_DURATION_MS,
        )));
        pbh_core::pipeline::SharedPipeline::new(pipeline)
    }

    /// 测试用空数据源：trait 默认实现即「没有任何待提交数据」。
    #[derive(Debug)]
    struct EmptySubmitSource;
    impl BtnSubmitSource for EmptySubmitSource {}

    fn peer() -> PeerData {
        PeerData {
            client_name: Some("Xunlei".to_string()),
            peer_id: Some("-hp001-abcdefghijkl".to_string()),
            dl_speed: 1000,
            downloaded: 1000,
            up_speed: 1000,
            uploaded: 1000,
            progress: 0.5,
            flags: Some("d u".to_string()),
            ip: "1.2.3.4".to_string(),
            port: 51413,
            raw_ip: "1.2.3.4:51413".to_string(),
            connection: Some("uTP".to_string()),
            handshaking: None,
        }
    }

    fn torrent() -> TorrentData {
        TorrentData {
            hash: "h".to_string(),
            name: "t".to_string(),
            progress: 1.0,
            total_size: 1_000_000_000,
            piece_size: 0,
            pieces_have: 0,
            completed_override: None,
            dlspeed: 0,
            upspeed: 0,
            is_private: Some(false),
        }
    }

    /// 出厂默认（`btn` 未启用/未配置）⇒ 不构造 `BtnNetwork`、不起线程、零 HTTP 请求，
    /// 模块保持「未注入规则 ⇒ 恒 pass、绝不封禁」
    #[test]
    fn disabled_btn_spawns_no_transport_and_module_passes() {
        let calls = Arc::new(AtomicUsize::new(0));
        let http = counting_http(calls.clone());
        let pipeline = btn_pipeline();
        let metadata = Arc::new(InMemoryMetadataStore::new());

        for config in [
            BtnNetworkConfig::default(),
            BtnNetworkConfig {
                enabled: true,
                ..Default::default()
            },
            BtnNetworkConfig {
                config_url: "https://btn.test/config".to_string(),
                ..Default::default()
            },
            BtnNetworkConfig {
                enabled: true,
                config_url: "   ".to_string(),
                ..Default::default()
            },
        ] {
            let http = http.clone();
            assert!(
                spawn_btn_transport(
                    &config,
                    &pipeline,
                    move || Ok(http.clone()),
                    metadata.clone(),
                    Arc::new(EmptySubmitSource),
                    SharedBtnNetwork::default(),
                )
                .is_none(),
                "未启用时不得构造客户端/起线程"
            );
        }
        assert_eq!(calls.load(Ordering::Relaxed), 0, "未启用时一个请求都不能发");

        let snapshot = pipeline.load();
        let btn = snapshot
            .module_as::<BtnNetworkOnline>("btn")
            .expect("btn 模块");
        assert!(!btn.is_manager_initialized());
        let result = btn.check("qbittorrent", &torrent(), &peer(), &CheckContext::default());
        assert_eq!(result.action, PeerAction::NoAction);
        assert_eq!(result.data["status"], "pass");
    }

    /// `btn` 段启用但流水线里没有 `btn` 模块 ⇒ 同样不起线程、不发请求
    #[test]
    fn active_btn_without_module_spawns_nothing() {
        let calls = Arc::new(AtomicUsize::new(0));
        let http = counting_http(calls.clone());
        // 流水线里没有 btn 模块 ⇒ 不起线程（用空流水线构造快照）
        let config = BtnNetworkConfig {
            enabled: true,
            config_url: "https://btn.test/config".to_string(),
            ..Default::default()
        };
        assert!(spawn_btn_transport(
            &config,
            &pbh_core::pipeline::SharedPipeline::new(pbh_core::pipeline::Pipeline::default()),
            move || Ok(http.clone()),
            Arc::new(InMemoryMetadataStore::new()),
            Arc::new(EmptySubmitSource),
            SharedBtnNetwork::default(),
        )
        .is_none());
        assert_eq!(calls.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn external_switch_args_are_removed_before_clap() {
        let args = external_switch_args(
            [
                "pbh",
                "--data",
                "./d",
                "--pbh.pcb.disable-completed-excessive=true",
                "pbh.forceDisableIPDB=1",
                "--pbh-path",
                "x.exe",
            ]
            .into_iter()
            .map(str::to_string),
        );
        assert_eq!(args, ["pbh", "--data", "./d", "--pbh-path", "x.exe"]);
    }

    #[test]
    fn db_path_prefers_upstream_persist_layout() {
        let dir = std::env::temp_dir().join(format!("pbh-dbpath-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(
            choose_db_path(&dir),
            dir.join("peerbanhelper.db"),
            "无 persist/ 时用单文件布局"
        );
        std::fs::create_dir_all(dir.join("persist")).unwrap();
        assert_eq!(
            choose_db_path(&dir),
            dir.join("persist").join("peerbanhelper-nt.db"),
            "存在 persist/ 时用上游布局"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bind_addr_handles_ipv4_and_bare_ipv6() {
        assert_eq!(
            parse_bind_addr("127.0.0.1", 9898).unwrap().to_string(),
            "127.0.0.1:9898"
        );
        assert_eq!(
            parse_bind_addr("0.0.0.0", 9898).unwrap().to_string(),
            "0.0.0.0:9898"
        );
        assert_eq!(
            parse_bind_addr("::", 9898).unwrap().to_string(),
            "[::]:9898"
        );
        assert_eq!(
            parse_bind_addr("[::1]", 9898).unwrap().to_string(),
            "[::1]:9898"
        );
        assert!(parse_bind_addr("not-an-ip", 9898).is_err());
    }
}
