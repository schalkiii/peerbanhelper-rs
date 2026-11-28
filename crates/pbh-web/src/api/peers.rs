//! Peer 信息端点（对齐 `PBHPeerController`）。

use axum::body::to_bytes;
use axum::extract::{Path, Query, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use pbh_core::btn_transport::{BtnIpQueryError, BtnNetwork};
use pbh_core::i18n::{normalize_locale, TranslationComponent};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::OnceLock;

use crate::AppState;

fn parse_ip(ip: &str) -> String {
    let ip = ip.trim();
    if let Ok(address) = ip.parse::<IpAddr>() {
        return address.to_string();
    }
    if let Some(host) = ip
        .strip_prefix('[')
        .and_then(|value| value.split_once(']').map(|(host, _)| host))
    {
        return host.to_string();
    }
    if let Some((host, port)) = ip.rsplit_once(':') {
        if port.parse::<u16>().is_ok() {
            return host.to_string();
        }
    }
    ip.to_string()
}

const MAX_QUERY_LENGTH: usize = 128;
const MAX_COMMENT_JSON_LENGTH: usize = 64 * 1024;
const BTN_MAX_CONCURRENT_REQUESTS: usize = 8;
static BTN_REQUEST_SLOTS: OnceLock<tokio::sync::Semaphore> = OnceLock::new();

fn locale_for(state: &AppState, params: &HashMap<String, String>) -> String {
    normalize_locale(
        params
            .get("locale")
            .map(String::as_str)
            .unwrap_or(&state.locale),
    )
}

fn btn_message(state: &AppState, locale: &str, key: &str) -> String {
    state
        .translator
        .render(&TranslationComponent::new(key), locale)
}

fn query_parameter(params: &HashMap<String, String>, key: &str) -> Result<String, String> {
    let value = params
        .get(key)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "An IP address or CIDR is required".to_string())?;
    if value.len() > MAX_QUERY_LENGTH {
        return Err("An IP address or CIDR is required".to_string());
    }
    Ok(value.to_string())
}

fn integer_parameter(
    params: &HashMap<String, String>,
    key: &str,
    default: i64,
) -> Result<i64, String> {
    match params.get(key) {
        Some(value) => value
            .parse::<i64>()
            .map_err(|_| format!("Invalid integer parameter: {key}")),
        None => Ok(default),
    }
}

async fn read_comment_body(request: Request) -> Result<Value, String> {
    let bytes = to_bytes(request.into_body(), MAX_COMMENT_JSON_LENGTH)
        .await
        .map_err(|_| "Request body is too large".to_string())?;
    if bytes.is_empty() {
        return Err("A JSON request body is required".to_string());
    }
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid JSON request body".to_string())?;
    if value.is_null() {
        return Err("A JSON request body is required".to_string());
    }
    Ok(value)
}

fn canonical_host(input: &str) -> Result<String, String> {
    if input.len() > MAX_QUERY_LENGTH || input.contains('%') {
        return Err("Expected an IP address".to_string());
    }
    let address: IpAddr = input
        .parse()
        .map_err(|_| "Expected an IP address".to_string())?;
    let address = match address {
        IpAddr::V6(address) => address
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(address)),
        address => address,
    };
    Ok(address.to_string())
}

fn bad_request(message: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        crate::std_resp(false, Some(message), Value::Null),
    )
        .into_response()
}

fn encode_json<T: Serialize>(value: T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn btn_unavailable(state: &AppState, locale: &str, network_missing: bool) -> Response {
    let key = if network_missing {
        "BTN_NETWORK_NOT_ENABLED"
    } else {
        "BTN_ABILITY_IP_QUERY_NOT_PROVIDED"
    };
    (
        StatusCode::NOT_IMPLEMENTED,
        crate::std_resp(false, Some(&btn_message(state, locale, key)), Value::Null),
    )
        .into_response()
}

async fn run_btn_request<T, F, E>(
    state: &AppState,
    locale: &str,
    operation: F,
    encode: E,
) -> Response
where
    T: Send + 'static,
    F: FnOnce(&BtnNetwork) -> Result<Option<T>, BtnIpQueryError> + Send + 'static,
    E: FnOnce(T) -> Value + Send + 'static,
{
    let Some(network) = state.btn_network.get() else {
        return btn_unavailable(state, locale, true);
    };
    let slots =
        BTN_REQUEST_SLOTS.get_or_init(|| tokio::sync::Semaphore::new(BTN_MAX_CONCURRENT_REQUESTS));
    let Ok(_permit) = slots.try_acquire() else {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            crate::std_resp(false, Some("Too many concurrent BTN requests"), Value::Null),
        )
            .into_response();
    };
    let joined = tokio::task::spawn_blocking(move || operation(&network)).await;
    match joined {
        Ok(Ok(Some(value))) => {
            (StatusCode::OK, crate::std_resp(true, None, encode(value))).into_response()
        }
        Ok(Ok(None)) => btn_unavailable(state, locale, false),
        Ok(Err(error)) => {
            let (status, message) = match error {
                BtnIpQueryError::Upstream { status, message } => {
                    let status = match status {
                        400 | 409 | 429 => status,
                        401 | 403 | 404 => 422,
                        _ => 502,
                    };
                    let message = message.unwrap_or_else(|| {
                        state
                            .translator
                            .render(&TranslationComponent::new("BTN_REQUEST_FAILS"), locale)
                    });
                    (status, message)
                }
                _ => (
                    502,
                    state
                        .translator
                        .render(&TranslationComponent::new("BTN_REQUEST_FAILS"), locale),
                ),
            };
            (
                StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
                crate::std_resp(false, Some(&message), Value::Null),
            )
                .into_response()
        }
        Err(error) => (
            StatusCode::BAD_GATEWAY,
            crate::std_resp(
                false,
                Some(&format!("btn query task failed: {error}")),
                Value::Null,
            ),
        )
            .into_response(),
    }
}

/// `GET /api/peer/info/{ip}?pageSize`：peer 概要（封禁数 / 访问数 / 首次与最近活跃）。
pub async fn info(
    State(state): State<AppState>,
    Path(ip): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let host = parse_ip(&ip);
    let btn_query_available = state
        .btn_network
        .get()
        .map(|network| {
            network
                .abilities()
                .iter()
                .any(|ability| ability.kind == pbh_core::btn_transport::BtnAbilityKind::IpQuery)
        })
        .unwrap_or(false);
    // SQLite 查询与 PTR 解析都可能阻塞，一起移出 Tokio worker。
    let db = state.db.clone();
    let ptr = state.ptr.clone();
    let query_host = host.clone();
    let (ban_count, access, ptr_lookup) = tokio::task::spawn_blocking(move || {
        let ban_count = db.history_count_by_ip(&query_host).unwrap_or(0);
        let access = db
            .peer_access_summary(&query_host)
            .unwrap_or((0, 0, 0, 0, 0, 0));
        let ptr_lookup = ptr.lookup(&query_host);
        (ban_count, access, ptr_lookup)
    })
    .await
    .unwrap_or((0, (0, 0, 0, 0, 0, 0), None));
    // 上游 `handleInfo`：`found = banCount > 0 || torrentAccessCount > 0`，
    // `torrentAccessCount` 取 `peer_records` 的**行数**（不是去重种子数）。
    let found = ban_count > 0 || access.0 > 0;
    let data = json!({
        "found": found,
        "address": host,
        "banCount": ban_count,
        "torrentAccessCount": access.0,
        "firstTimeSeen": access.2,
        "lastTimeSeen": access.3,
        "uploadedToPeer": access.4,
        "downloadedFromPeer": access.5,
        "geo": crate::api::query_geo(&state, &host),
        // 上游 `handleInfo` 不检查 `lookup.dns-reverse-lookup`，始终尝试 PTR（3s 超时）
        "ptrLookup": ptr_lookup,
        "btnQueryAvailable": btn_query_available,
    });
    let _ = params;
    (StatusCode::OK, crate::std_resp(true, None, data)).into_response()
}

/// `GET /api/peer/accessHistory/{ip}`：访问记录分页。
pub async fn access_history(
    State(state): State<AppState>,
    Path(ip): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let host = parse_ip(&ip);
    // 上游 `Pageable` 是 **1-based**（`page` 缺省 1，offset = (page-1)*size，见
    // `util/query/Pageable.java:19-35`）；这里必须走同一个入口，否则前端首屏传
    // `page=1` 会拿到第二页数据（此前本处理器把 page 当 0-based 用）
    let (page, size) = crate::api::pagination(&params);
    // `orderBy` 的值是 `field|asc|desc`，按值解析（见 `api::parse_order_by_params`）
    let order: Vec<(String, bool)> = crate::api::parse_order_by_params(&params);
    let db = state.db.clone();
    let query_host = host.clone();
    let offset = (page - 1) * size;
    let result = tokio::task::spawn_blocking(move || {
        db.query_access_history(Some(&query_host), None, &order, size, offset)
    })
    .await
    .unwrap_or_else(|error| Err(anyhow::anyhow!(error)));
    match result {
        Ok((rows, total)) => {
            let results = rows
                .iter()
                .map(|r| {
                    json!({
                        "id": r.id,
                        "address": r.peer_ip,
                        "port": r.port,
                        "torrent": {
                            "id": r.torrent_id,
                            "size": r.torrent_size,
                            "name": r.torrent_name,
                            "infoHash": r.torrent_info_hash,
                        },
                        // 上游给的是 `DownloaderBasicInfo(id,name,type)` 对象
                        //（前端 accessHistoryTable.vue 读 `record.downloader.name`），
                        // 裸字符串会让下载器列显示空白
                        "downloader": crate::api::bans::downloader_info(&state, &r.downloader),
                        "peerId": r.peer_id,
                        "clientName": r.client_name,
                        "uploaded": r.uploaded,
                        "uploadedOffset": r.uploaded_offset,
                        "downloaded": r.downloaded,
                        "downloadedOffset": r.downloaded_offset,
                        "uploadSpeed": r.upload_speed,
                        "downloadSpeed": r.download_speed,
                        "lastFlags": r.last_flags,
                        "firstTimeSeen": r.first_time_seen,
                        "lastTimeSeen": r.last_time_seen,
                    })
                })
                .collect::<Vec<_>>();
            let data = json!({
                "page": page,
                "size": size,
                "total": total,
                "results": results,
            });
            (StatusCode::OK, crate::std_resp(true, None, data)).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            crate::std_resp(false, Some(&e.to_string()), Value::Null),
        )
            .into_response(),
    }
}

/// `GET /api/peer/banHistory/{ip}`：该 IP 的封禁历史（复用 `/api/bans/logs` 逻辑）。
pub async fn ban_history(
    State(state): State<AppState>,
    Path(ip): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let host = parse_ip(&ip);
    let (page, size) = crate::api::pagination(&params);
    let locale = normalize_locale(
        params
            .get("locale")
            .map(String::as_str)
            .unwrap_or(&state.locale),
    );
    let db = state.db.clone();
    let query_host = host.clone();
    let offset = (page - 1) * size;
    let result = tokio::task::spawn_blocking(move || db.history_by_ip(&query_host, size, offset))
        .await
        .unwrap_or_else(|error| Err(anyhow::anyhow!(error)));
    match result {
        Ok((rows, total)) => {
            let results = rows
                .iter()
                .map(|h| crate::api::bans::ban_log_json(&state, &locale, h))
                .collect::<Vec<_>>();
            let data = json!({ "page": page, "size": size, "total": total, "results": results });
            (StatusCode::OK, crate::std_resp(true, None, data)).into_response()
        }
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            crate::std_resp(false, Some(&e.to_string()), Value::Null),
        )
            .into_response(),
    }
}

/// `GET /api/peer/btnLookup?query=`：BTN IP/CIDR 详情与评论权限。
pub async fn btn_lookup(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let locale = locale_for(&state, &params);
    let query = match query_parameter(&params, "query") {
        Ok(query) => query,
        Err(message) => return bad_request(&message),
    };
    run_btn_request(
        &state,
        &locale,
        move |network| network.lookup_ip(&query),
        encode_json,
    )
    .await
}

/// `GET /api/peer/btnComments?scope=&page=&pageSize=`：BTN 评论分页。
pub async fn btn_comments(
    State(state): State<AppState>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let locale = locale_for(&state, &params);
    let scope = match query_parameter(&params, "scope") {
        Ok(scope) => scope,
        Err(message) => return bad_request(&message),
    };
    let page = match integer_parameter(&params, "page", 1) {
        Ok(page) => page,
        Err(message) => return bad_request(&message),
    };
    let page_size = match integer_parameter(&params, "pageSize", 5) {
        Ok(page_size) => page_size,
        Err(message) => return bad_request(&message),
    };
    run_btn_request(
        &state,
        &locale,
        move |network| network.list_ip_comments(&scope, page, page_size),
        encode_json,
    )
    .await
}

/// `POST /api/peer/btnComments`：创建 BTN 评论。
pub async fn btn_create_comment(State(state): State<AppState>, request: Request) -> Response {
    let locale = state.locale.clone();
    let body = match read_comment_body(request).await {
        Ok(body) => body,
        Err(message) => return bad_request(&message),
    };
    run_btn_request(
        &state,
        &locale,
        move |network| network.create_ip_comment(&body),
        encode_json,
    )
    .await
}

/// `PUT /api/peer/btnComments/{id}`：编辑 BTN 评论。
pub async fn btn_update_comment(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    request: Request,
) -> Response {
    let locale = state.locale.clone();
    if id <= 0 {
        return bad_request("Invalid comment ID");
    }
    let body = match read_comment_body(request).await {
        Ok(body) => body,
        Err(message) => return bad_request(&message),
    };
    run_btn_request(
        &state,
        &locale,
        move |network| network.update_ip_comment(id, &body),
        encode_json,
    )
    .await
}

/// `DELETE /api/peer/btnComments/{id}`：删除 BTN 评论。
pub async fn btn_delete_comment(State(state): State<AppState>, Path(id): Path<i64>) -> Response {
    let locale = state.locale.clone();
    if id <= 0 {
        return bad_request("Invalid comment ID");
    }
    run_btn_request(
        &state,
        &locale,
        move |network| network.delete_ip_comment(id),
        encode_json,
    )
    .await
}

/// `POST /api/peer/btnCommentCounts`：批量评论计数，保留调用方原始 IP 文本作为键。
pub async fn btn_comment_counts(State(state): State<AppState>, request: Request) -> Response {
    let locale = state.locale.clone();
    let bytes = match to_bytes(request.into_body(), MAX_COMMENT_JSON_LENGTH).await {
        Ok(bytes) => bytes,
        Err(_) => return bad_request("Request body is too large"),
    };
    let inputs: Vec<String> = match serde_json::from_slice(&bytes) {
        Ok(inputs) => inputs,
        Err(_) => return bad_request("Invalid JSON request body"),
    };
    if inputs.is_empty() || inputs.len() > pbh_core::btn_transport::MAX_COMMENT_COUNT_BATCH {
        return bad_request("Expected between 1 and 50 IP addresses");
    }
    let mut canonical = Vec::with_capacity(inputs.len());
    for input in inputs {
        match canonical_host(&input) {
            Ok(address) => canonical.push((input, address)),
            Err(message) => return bad_request(&message),
        }
    }
    let mut addresses = Vec::new();
    for (_, address) in &canonical {
        if !addresses.contains(address) {
            addresses.push(address.clone());
        }
    }
    run_btn_request(
        &state,
        &locale,
        move |network| network.ip_comment_counts(&addresses),
        move |counts| {
            let mut result = serde_json::Map::new();
            for (input, address) in canonical {
                if let Some(count) = counts.get(&address) {
                    result.insert(input, json!(count));
                }
            }
            Value::Object(result)
        },
    )
    .await
}

/// `GET /api/peer/btnQuery/{ip}`：BTN 信誉查询（对齐上游 `handleBtnQuery`）。
///
/// - BTN 未启用（`BtnNetwork == null`）⇒ `success=false` + `BTN_NETWORK_NOT_ENABLED`；
/// - 服务端未下发 `ip_query` 能力 ⇒ `success=false` + `BTN_ABILITY_IP_QUERY_NOT_PROVIDED`；
/// - 查询成功 ⇒ `success=true` + `IpQueryResult`（认证与 PoW 在 `query_ip` 内完成）；
/// - HTTP/认证失败 ⇒ 500（上游此时抛 `IOException`）。
pub async fn btn_query(
    State(state): State<AppState>,
    Path(ip): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let locale = normalize_locale(
        params
            .get("locale")
            .map(String::as_str)
            .unwrap_or(&state.locale),
    );
    let host = parse_ip(&ip);
    let Some(network) = state.btn_network.get() else {
        let message = state.translator.render(
            &TranslationComponent::new("BTN_NETWORK_NOT_ENABLED"),
            &locale,
        );
        return (
            StatusCode::OK,
            crate::std_resp(false, Some(&message), Value::Null),
        )
            .into_response();
    };
    // `ip_query` 是阻塞 HTTP（含 PoW）：放到阻塞线程池，避免卡住 tokio worker
    let queried = tokio::task::spawn_blocking(move || network.query_ip(&host)).await;
    match queried {
        Ok(Ok(Some(result))) => (
            StatusCode::OK,
            crate::std_resp(
                true,
                None,
                serde_json::to_value(result).unwrap_or(Value::Null),
            ),
        )
            .into_response(),
        Ok(Ok(None)) => {
            let message = state.translator.render(
                &TranslationComponent::new("BTN_ABILITY_IP_QUERY_NOT_PROVIDED"),
                &locale,
            );
            (
                StatusCode::OK,
                crate::std_resp(false, Some(&message), Value::Null),
            )
                .into_response()
        }
        Ok(Err(e)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            crate::std_resp(false, Some(&e.to_string()), Value::Null),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            crate::std_resp(
                false,
                Some(&format!("btn query task failed: {e}")),
                Value::Null,
            ),
        )
            .into_response(),
    }
}
