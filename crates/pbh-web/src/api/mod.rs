//! 对齐上游 WebAPI 控制器的完整路由组与共享小工具。
//!
//! 路由分两组：`public_routes()`（无需鉴权：登录、manifest）与
//! `api_routes()`（需要 Token：其余全部）。与上游 Role 的对应关系：
//! Role.ANYONE → public；Role.USER_READ / USER_WRITE → authed
//! （本实现不区分读写角色，Token 一致即可）。

pub mod alerts;
pub mod auth;
pub mod autostun;
pub mod bans;
pub mod btn;
pub mod charts;
pub mod downloaders;
pub mod egg;
pub mod general;
pub mod ipblacklist;
pub mod labs;
pub mod logs;
pub mod manifest;
pub mod peers;
pub mod pbhplus;
pub mod push;
pub mod script;
pub mod statistics;
pub mod sub;
pub mod tasks;
pub mod torrents;

use axum::{
    routing::{delete, get, patch, post, put},
    Router,
};
use serde_json::{json, Value};
use std::collections::HashMap;

/// `IPGeoData` → 上游 Web API 的 JSON 形态（完整字段，非落库精简版）。
///
/// Web API 使用未开启 `@JsonUtil.Hidden` 排除策略的 Gson，因此 `city.iso` /
/// `country.name` / `as.organization` 等字段也会输出；前端 IP 详情与 Peer 列表
/// 依赖这些字段（落库用的 [`pbh_db::peer_geoip_json`] 是精简版，不能直接复用）。
pub(crate) fn ip_geo_json(geo: &pbh_core::geoip::IpGeoData) -> Value {
    json!({
        "city": geo.city.as_ref().map(|c| json!({
            "name": c.name,
            "iso": c.iso,
        })),
        "country": geo.country.as_ref().map(|c| json!({
            "name": c.name,
            "iso": c.iso,
        })),
        "as": geo.as_data.as_ref().map(|a| json!({
            "number": a.number,
            "organization": a.organization,
            "ipAddress": a.ip_address,
            "network": a.network.as_ref().map(|n| json!({
                "ipAddress": n.ip_address,
                "prefixLength": n.prefix_length,
            })),
        })),
        "network": geo.network.as_ref().map(|n| json!({
            "isp": n.isp,
            "netType": n.net_type,
        })),
    })
}

/// 按 IP 实时查询 GeoIP；未安装 IP 库或地址非法时返回 `null`（对齐上游 `IPDBManager`）。
pub(crate) fn query_geo(state: &crate::AppState, ip: &str) -> Value {
    state
        .geo
        .as_ref()
        .and_then(|provider| {
            pbh_core::iputil::parse_addr(ip).and_then(|addr| provider.query(addr))
        })
        .map(|geo| ip_geo_json(&geo))
        .unwrap_or(Value::Null)
}

/// 不需要 Token 鉴权的路由（对齐上游 Role.ANYONE 的端点）。
pub fn public_routes() -> Router<crate::AppState> {
    Router::new()
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/metadata/manifest", get(manifest::manifest))
        .route("/init/token", get(manifest::init_status))
        .route("/oobe/status", get(manifest::init_status))
        // OOBE 向导（Role.ANYONE：向导在认证完成前运行）
        .route("/oobe/testDownloader", post(manifest::oobe_test_downloader))
        .route("/oobe/testDatabaseConfig", post(manifest::oobe_test_database_config))
        .route("/oobe/scanDownloader", post(manifest::oobe_scan_downloader))
        .route("/oobe/init", post(manifest::oobe_init))
        // 彩蛋：上游 `/api/egg` 无 Role 限制，随机 302 到精选链接（无前端入口）
        .route("/egg", get(egg::egg))
}

/// 需要鉴权的路由（对齐上游 Role.USER_READ / USER_WRITE 的全部端点）。
///
/// 与上游的差异：`RuleSubController` 在模块未启用时**不注册** `/api/sub/*` 路由
/// （404）；本实现恒注册，由 `SubModule == None` 时返回 404（状态码一致）。
pub fn api_routes() -> Router<crate::AppState> {
    let mut router = Router::new()
        // —— 封禁列表 / 日志 / 排行（PBHBanController）——
        .route("/bans", get(bans::list).put(bans::add).delete(bans::remove))
        .route("/bans/logs", get(bans::logs))
        .route("/bans/ranks", get(bans::ranks))
        // —— 告警（PBHAlertController）——
        .route("/alert/{id}/dismiss", patch(alerts::dismiss))
        .route("/alert/dismissAll", post(alerts::dismiss_all))
        .route("/alert/{id}", delete(alerts::delete_alert))
        // —— 日志（PBHLogsController：history + SSE live）——
        .route("/logs/history", get(logs::history))
        .route("/logs/live", get(logs::live))
        // —— 后台任务（PBHBackgroundTaskController：SSE live，Role.USER_READ）——
        .route("/tasks/live", get(tasks::live))
        // —— 全局通用（PBHGeneralController）——
        .route("/general/status", get(general::status))
        .route(
            "/general/dryrun",
            get(general::dryrun_get).put(general::dryrun_put),
        )
        .route(
            "/general/global",
            get(general::global_get).patch(general::global_patch),
        )
        .route(
            "/general/config",
            get(general::config_get).put(general::config_put),
        )
        .route(
            "/general/profile",
            get(general::config_get).put(general::config_put),
        )
        .route("/general/reload", post(general::reload))
        // 上游旧版 NAT 刷新入口（当前前端用 /autostun/refreshNatType）；保持路由存在
        .route(
            "/general/refreshNatStatus",
            post(autostun::refresh_nat_type),
        )
        .route(
            "/general/checkModuleAvailable",
            get(general::check_module_available),
        )
        .route("/general/heapdump", get(general::heapdump))
        .route("/general/stacktrace", get(general::stacktrace))
        // —— 统计（PBHMetricsController）——
        .route("/statistic/counter", get(statistics::counter))
        .route("/statistic/analysis/field", get(statistics::field))
        .route("/statistic/analysis/date", get(statistics::date))
        .route("/statistic/analysis/banTrends", get(statistics::ban_trends))
        .route("/statistic/rules", get(statistics::rules))
        // —— 图表（PBHChartController）——
        .route("/chart/geoIpInfo", get(charts::geo_ip))
        .route("/chart/trend", get(charts::trend))
        .route("/chart/traffic", get(charts::traffic))
        .route("/chart/sessionAnalyse", get(charts::session_analyse))
        // —— 下载器管理（PBHDownloaderController）——
        .route(
            "/downloaders",
            get(crate::downloaders).put(downloaders::create).post(downloaders::create),
        )
        .route("/downloaders/test", post(downloaders::test))
        .route("/downloaders/scan", post(downloaders::scan))
        .route(
            "/downloaders/{id}",
            patch(downloaders::update).put(downloaders::update).delete(downloaders::remove),
        )
        .route("/downloaders/{id}/status", get(downloaders::status))
        .route("/downloaders/{id}/torrents", get(downloaders::torrents))
        .route(
            "/downloaders/{id}/torrent/{torrent_id}/peers",
            get(downloaders::peers),
        )
        // —— peer 与种子信息（PBHPeerController / PBHTorrentController）——
        // 上游 v9.6.0 把 IP 移到路径末尾，静态段必须先注册，避免被 `{ip}` 吞掉。
        .route("/peer/btnLookup", get(peers::btn_lookup))
        .route(
            "/peer/btnComments",
            get(peers::btn_comments).post(peers::btn_create_comment),
        )
        .route(
            "/peer/btnComments/{id}",
            put(peers::btn_update_comment).delete(peers::btn_delete_comment),
        )
        .route("/peer/btnCommentCounts", post(peers::btn_comment_counts))
        .route("/peer/info/{ip}", get(peers::info))
        .route("/peer/accessHistory/{ip}", get(peers::access_history))
        .route("/peer/banHistory/{ip}", get(peers::ban_history))
        .route("/peer/btnQuery/{ip}", get(peers::btn_query))
        .route("/torrent/query", get(torrents::query))
        .route("/torrent/{info_hash}", get(torrents::details))
        .route(
            "/torrent/{info_hash}/accessHistory",
            get(torrents::access_history),
        )
        .route(
            "/torrent/{info_hash}/banHistory",
            get(torrents::ban_history),
        )
        // —— 推送（PBHPushController）——
        .route("/push", get(push::list).put(push::create))
        .route("/push/test", post(push::test))
        .route("/push/{name}", patch(push::update).delete(push::remove))
        // —— 规则订阅（RuleSubController）——
        .route("/sub/", get(sub::list))
        .route("/sub/rules", get(sub::list))
        .route("/sub/rule", put(sub::add_rule))
        .route("/sub/rules/update", post(sub::refresh_all))
        .route(
            "/sub/rule/{id}",
            // 上游路由分工：PATCH = `switcher`（只改 enabled）、POST = `save(isAdd=false)`
            //（改 ruleName/subUrl）、DELETE = 删除。本移植的 `update_rule` 按 body 里
            // 出现的键增量处理，因此两种方法可复用同一处理器；缺 POST 会让前端
            // `UpdateRuleItem`（WebUI 编辑订阅）拿到 405
            patch(sub::update_rule)
                .post(sub::update_rule)
                .delete(sub::remove_rule),
        )
        .route("/sub/rule/{id}/update", post(sub::refresh_rule))
        .route("/sub/logs", get(sub::logs))
        .route("/sub/logs/{rule_id}", get(sub::logs_for_rule))
        .route(
            "/sub/interval",
            get(sub::interval_get).patch(sub::interval_patch),
        )
        // —— 自定义脚本（`/api/expression-engine/*`，对齐 WebUI `service/script.ts`）——
        // 静态段（scripts / editable）必须先于 `/{id}` 注册：静态优先匹配，
        // 否则名为 `editable` 的脚本会与 editable 端点撞名
        .route("/expression-engine/scripts", get(script::list))
        .route("/expression-engine/editable", get(script::editable))
        .route(
            "/expression-engine/{id}",
            get(script::content)
                .put(script::upsert)
                .delete(script::remove),
        )
        // —— 实验性功能（`Laboratory`）——
        .route("/laboratory/experiments", get(labs::experiments))
        .route("/laboratory/experiment/{id}", put(labs::set_experiment))
        .route(
            "/laboratory/config",
            get(labs::get_config).post(labs::set_config),
        )
        .route(
            "/laboratory/isExperimentActivated",
            get(labs::is_experiment_activated),
        )
        // —— AutoSTUN（`/api/autostun/*`；核心隧道已实现，但这组 WebUI 管理端点
        // 尚未接线。端点仍需存在以免前端拿到 API_NOT_FOUND，响应为「未启用」的诚实状态）——
        .route("/autostun/status", get(autostun::status))
        .route("/autostun/config", put(autostun::config))
        .route("/autostun/tunnels", get(autostun::tunnels))
        .route(
            "/autostun/tunnel/{id}/info",
            get(autostun::tunnel_info),
        )
        .route(
            "/autostun/tunnel/{id}/connections",
            get(autostun::connections),
        )
        .route("/autostun/refreshNatType", post(autostun::refresh_nat_type))
        .route("/autostun/restart", post(autostun::restart))
        // —— BTN / AutoSTUN 模块状态 ——
        .route("/modules/btn", get(btn::status))
        // —— IP 规则黑名单（设置页规则管理，对齐上游 IPBlackList 模块路由）——
        .route(
            "/modules/ipblacklist/{ruleType}",
            get(ipblacklist::get_rule)
                .put(ipblacklist::put_rule)
                .delete(ipblacklist::delete_rule),
        )
        .route("/modules/ipblacklist/ip/test", post(ipblacklist::test_ip))
        // —— PeerBanHelper Plus（Rust 版默认开启全部功能）——
        .route(
            "/pbhplus/status",
            get(pbhplus::status).put(pbhplus::put_key).delete(pbhplus::delete_key),
        )
        .route("/pbhplus/key", put(pbhplus::put_key).delete(pbhplus::delete_key))
        .route(
            "/pbhplus/claimRenewFreeLicenseCaptcha",
            get(pbhplus::claim_captcha),
        )
        .route(
            "/pbhplus/renewFreeLicense",
            post(pbhplus::renew_free_license),
        )
        .route(
            "/modules/auto-stun-port-forwarding",
            get(btn::auto_stun_status),
        );

    // 旧版 `/api/ban/list` 等路径保留兼容（v4 前端）
    router = router
        .route("/ban/list", get(crate::ban_list))
        .route("/ban/logs", get(crate::ban_logs))
        .route("/metrics/general", get(crate::general_metrics))
        .route("/modules/swarm-tracking", get(crate::swarm_tracking))
        .route(
            "/modules/swarm-tracking/details",
            get(crate::swarm_tracking_details),
        )
        .route("/alerts", get(crate::alerts));
    router
}

/// 分页参数（对齐上游 `Pageable` / `Paginable`：`page` + `pageSize`，兼容 `size`）。
///
/// 缺省 `page=1`、`pageSize=10`（对齐上游 `Pageable`）；`pageSize` 夹到 1..=500
/// （上游无上限，这里保留既有上限约定，避免一次拉全表）。
pub fn pagination(params: &HashMap<String, String>) -> (i64, i64) {
    let page = params
        .get("page")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(1)
        .max(1);
    let size = params
        .get("pageSize")
        .or_else(|| params.get("size"))
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(10)
        .clamp(1, 500);
    (page, size)
}

/// 解析 `orderBy`（对齐上游 `Orderable` 的 `field|asc/desc`）。
///
/// 上游仅认 `orderBy` 键，经 Javalin `queryParams` 可重复出现、按查询串顺序取值；
/// 本移植的查询层是 `HashMap`（重复键只剩一个值、无迭代顺序），故按**固定键优先级**
/// 保证输出确定有序：先 `orderBy`、后 `sorter`（`sorter` 为移植版兼容别名，上游无此键）。
pub fn parse_order_by_params(params: &HashMap<String, String>) -> Vec<(String, bool)> {
    ["orderBy", "sorter"]
        .iter()
        .filter_map(|key| params.get(*key))
        .map(|value| {
            let value = crate::percent_decode(value);
            let mut parts = value.split('|');
            let field = parts.next().unwrap_or_default().to_string();
            let asc = match parts.next() {
                None => true,
                Some(direction) => {
                    !(direction.eq_ignore_ascii_case("desc")
                        || direction.eq_ignore_ascii_case("descend"))
                }
            };
            (field, asc)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `orderBy`/`sorter` 的值形如 `field|asc|desc`，按值解析（对齐上游 `Orderable`）。
    /// 此前 BTN 上报误用 `parse_order_by`（吃整段查询串），传值会恒返回空——此处锁定正确行为。
    #[test]
    fn parse_order_by_params_decodes_field_and_direction() {
        let mut p = HashMap::new();
        p.insert("orderBy".into(), "banAt|desc".into());
        assert_eq!(parse_order_by_params(&p), vec![("banAt".to_string(), false)]);

        // 缺省方向为 ASC
        let mut p = HashMap::new();
        p.insert("orderBy".into(), "banAt".into());
        assert_eq!(parse_order_by_params(&p), vec![("banAt".to_string(), true)]);

        // 显式 asc
        let mut p = HashMap::new();
        p.insert("orderBy".into(), "field|asc".into());
        assert_eq!(parse_order_by_params(&p), vec![("field".to_string(), true)]);

        // 大小写不敏感，且 `descend` 同样视为降序
        let mut p = HashMap::new();
        p.insert("sorter".into(), "ip|DESC".into());
        assert_eq!(parse_order_by_params(&p), vec![("ip".to_string(), false)]);
        let mut p = HashMap::new();
        p.insert("sorter".into(), "ip|descend".into());
        assert_eq!(parse_order_by_params(&p), vec![("ip".to_string(), false)]);
    }

    #[test]
    fn parse_order_by_params_keeps_order_and_ignores_others() {
        // 可重复出现，按出现顺序作为主次排序键
        let mut p = HashMap::new();
        p.insert("orderBy".into(), "banAt|desc".into());
        p.insert("sorter".into(), "ip|asc".into());
        p.insert("page".into(), "1".into());
        p.insert("size".into(), "20".into());
        assert_eq!(
            parse_order_by_params(&p),
            vec![("banAt".to_string(), false), ("ip".to_string(), true)]
        );

        // 无 orderBy/sorter 键 -> 空
        let mut p = HashMap::new();
        p.insert("page".into(), "1".into());
        assert!(parse_order_by_params(&p).is_empty());
    }
}
