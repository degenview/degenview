# plan.md — 同花顺 (Tonghuashun) 数据源

## 1. 目标

在 `crates/market` 中参照 `twelvedata` 的快照式 venue，新增同花顺数据源，接入
`https://fuyao.aicubes.cn`（`X-api-key` 认证），实现：

- A 股/指数日线历史（`GET /api/a-share/prices/historical`，单只标的）
- snapshot 行情（`GET /api/a-share/prices/snapshot`，批量）
- 标的搜索（`GET /api/meta/tickers/search?q=`）

要求：
- 声明 `Asia/Shanghai` 时区与 `Caching::Never`，**不实现 `CandleStream`**
- 成功须同时满足 **HTTP 200 且业务 `code == 0**；`null` **不补零**
- `429` / `4001` 退避；`daily_limited` **不自动重试**

## 2. 命名（已确认）

| 项 | 值 |
|---|---|
| DataSource 变体名 | `Tonghuashun` |
| serde rename | `"tonghuashun"` |
| watchlist_slug | `"TONGHUASHUN"` |
| display_name | `"同花顺"` |
| 主机 | `https://fuyao.aicubes.cn` |
| 认证头 | `X-api-key: <key>` |
| Logo 源文件 | `/Users/chenshumei/Downloads/Tonghuashun.png` → 拷贝到 `assets/source_logos/tonghuashun.svg`（或按现有格式适配；若无 SVG 转换工具，先保留 PNG 并在 `source_logo.rs` 中按现有模式接入） |

Symbol 格式：同花顺返回的完整 `thscode`（如 `600519.SH`、`000001.SZ`、`399001.SZ`）直接作为 chart symbol，**不拼、不猜后缀**。

## 3. Grammar 与 market_grid（已确认）

- 新增 `crates/market-core/src/market/grammar/ths.rs`，`class(symbol)` 按 `asset_type` 映射：
  - `a-share` → `Class::Stock`
  - `a-share-index` → `Class::Index`
  - `fund-etf`/`fund-lof`/`fund-otc` → `Class::Stock`
- `source.rs` 的 `market_class()` 增加 `Self::Tonghuashun => Some(ths::class(...))`
- `has_extended_hours()` 增加 `Self::Tonghuashun` 到排除列表（A 股无盘前盘后）
- `settle_delay_ms()` 给 `60s`
- `market_grid`：**最小可用不新增 `SHANGHAI_ZONE`**，Tonghuashun 保持 `Grid::Utc`（日线 `date_ms` 已是毫秒时间戳，与 grid 无关；intraday 做第二阶段再补上海时区）
- `provides_volume()` 不按 class 硬编码，按解析到的实际字段是否存在决定（指数日线可能有 volume，不补零）

## 4. Owner（API Key）链路（参照 twelvedata）

1. `crates/market/src/ports/credentials.rs`：`Credentials` trait 新增 `fn tonghuashun(&self) -> Option<String>;`；`FakeCredentials` 增加 `tonghuashun` 字段、`save_tonghuashun`、`impl Credentials::tonghuashun`
2. `src/service/keychain/api_keys.rs`：`ApiKeyStore::tonghuashun()`（keychain 服务名 + 环境变量 `HITHINK_FINANCE_API_KEY`）、`tonghuashun_configured()`、`tonghuashun_api_key()`
3. `src/service/wiring/credentials.rs`：`KeyStores` 增加 `tonghuashun`；`app()` 传 `ApiKeyStore::tonghuashun()`；`Credentials::tonghuashun()` 调用 `api_keys::tonghuashun_api_key_with`
4. `src/service/mod.rs`：新增 `tonghuashun_test_connection()`；`for_source` 的 `DataSource::Tonghuashun` 分支
5. `src/ui/settings/api_keys.rs`：`KeyOwner::Tonghuashun`、`keys.tonghuashun: KeyForm`、`KeyPage::Tonghuashun` 表单（`test_connection: crate::service::tonghuashun_test_connection`）、密钥 URL `https://fuyao.aicubes.cn/admin/`、`saved_badge`
6. `src/mcp/market/mod.rs`：`DataSource::Tonghuashun => "tonghuashun"`

最小可用先做 `crates/market` + `market-core` 核心 venue（可编译、可单测），Settings 表单与 logo 同步做到“可配 key、可选 logo”；MCP、work_queue 等 app 线可后续补。

## 5. 速率与配额

- `ports/http.rs`：`Pace::Tonghuashun { per_minute: u16 }`
- `src/service/net/rate_limit.rs`：`pub fn tonghuashun(per_minute: u16) -> &'static RateLimiter`
- 默认 `per_minute`：**300**（每分钟 300 ≈ 每秒 5，低于官方 10 QPS 留余地，便于 wiring 统一调整）
- `Retry`：网络瞬时失败用 `Retry::Transient`；业务拒单（`3001` 未知市场、`2001` 未认证、`4001 daily_limited`）用 `Retry::Never`，`daily_limited` 不自动重试

## 6. 文件改动清单

### A. crates/market-core（必须，否则 `DataSource::Tonghuashun` 不编译）

1. `market/source.rs`
   - 新增 `Tonghuashun` 变体（`#[serde(rename = "tonghuashun")]`）
   - `display_name = "同花顺"`、`watchlist_slug = "TONGHUASHUN"`
   - 写入 `ALL` 数组
   - `market/venue.rs` 名→源映射（`"TONGHUASHUN"`）
   - `market_class()` 增加 `Self::Tonghuashun` 分支
   - `has_extended_hours()` 排除 `Self::Tonghuashun`
   - `settle_delay_ms()` 给 `60s`
2. `market/grammar/mod.rs`：`pub mod ths;`
3. 新增 `market/grammar/ths.rs`：`Grammar` 与 `class(symbol)`

### B. crates/market（核心 venue，参照 `twelvedata/` 结构）

1. `lib.rs`：`mod tonghuashun;`
2. `tonghuashun/mod.rs`：`Tonghuashun` 结构体、`VenueInfo { id: DataSource::Tonghuashun, caching: Caching::Never, older_pages: OlderPages::Reuse, pace: Some(Pace::Tonghuashun{..}) }`、`Venue` 实现（只暴露 `candles()`/`search()`/`quotes()`/`asset_names()`，**不**实现 socket/CandleStream）
3. `tonghuashun/wire.rs`：`BASE_URL = "https://fuyao.aicubes.cn"`，请求头 `X-api-key`，`Statuses` 表，`refusal(body)`：HTTP 200 已由 `http::fetch`/`statuses` 保障，再解析 JSON 要求顶层 `code == 0`；非零码映射 `ProviderError`（`429`/`4001`→`RateLimited`，`daily_limited` 映射为不自动重试的种类；`2001`→`Unauthorized`/`MissingKey`；`3001`→`UnknownSymbol`）
4. `tonghuashun/klines.rs`：`impl CandleSource`（`Candles::Ranged`），`GET /api/a-share/prices/historical?thscode=&interval=1d&start=&end=&adjust=forward`，**时间按 `Asia/Shanghai` 解析成 `open_time`**，`close_time = open + nominal_ms - 1`，**`null`/缺字段不补零**（`number()` 返回 `None` 时保持缺失，不 `unwrap_or(0.0)`），`Retry::Transient` 用于瞬时失败，业务拒单用 `Retry::Never`
5. `tonghuashun/quotes.rs`：`impl QuoteSource`，`GET /api/a-share/prices/snapshot?thscodes=` 批量取价，**`null` 不补零**（`prev_price` 缺失即 `None`），单市场拒单按名拒绝，关键字拒绝整轮，`Retry::Never`
6. `tonghuashun/catalog.rs`：`GET /api/meta/tickers/search?q=`，`SymbolSearch`/`NamedAssets`/`stock_listing`，列表缓存，关键字本地匹配、排序截断；返回字段 `thscode`/`ticker`/`name`/`exchange`/`asset_type`
7. `venues.rs`：注册 `tonghuashun: Tonghuashun` 与 `DataSource::Tonghuashun => &self.tonghuashun` 分支
8. `ports/credentials.rs`、`ports/fakes.rs`：加 `tonghuashun()` 与假凭据

### C. App 线（让源可配置、可选 logo、可测连接）

1. `src/service/wiring/credentials.rs`、`src/service/keychain/api_keys.rs`、`src/service/mod.rs`、`src/ui/settings/api_keys.rs`、`src/mcp/market/mod.rs`：同上 owner 做法
2. `assets/source_logos/`：放入同花顺 logo（由 PNG 转为可用格式，或按 `source_logo.rs` 现有 `include_image!` 模式接入）；`src/ui/kit/source_logo.rs` 增加 `tonghuashun` 条目

### D. 交付物

1. `changes/<slug>.json`（`kind: "new"`，`rank`，中英及全部 `assets/locales/*.po` 的 `text`；新文本走 `tr!`，同一次把 `.po` 翻译齐）
2. `crates/market/src/tonghuashun/` 下单元测试（用 `ports::fakes::Rig` 模拟 HTTP 200/code==0、非零 code、429、null 字段、`daily_limited`）
3. `cargo check -p degenview-market -p degenview-market-core` 及 `cargo test -p degenview-market` 通过

## 7. 测试计划（单元测试，均不依赖真实网络）

- `wire.rs`：`refusal()` 对 `code==0` 通过、`code!=0` 映射对应 `ErrorKind`、`daily_limited` 不标记为可自动重试
- `klines.rs`：日线请求 URL 正确（`interval=1d`、`start`/`end` 毫秒、`adjust=forward`）；`date_ms` 映射 `open_time`；`null` 字段不补零；未知市场 `3001` → `UnknownSymbol`；HTTP 429/`4001` 退避
- `quotes.rs`：snapshot 批量 URL；`prev_price` 缺失为 `None`；单市场拒单按名拒绝；关键字拒绝整轮
- `catalog.rs`：`/api/meta/tickers/search` 解析 `thscode`/`ticker`/`name`/`exchange`/`asset_type`；关键字匹配与截断；无 key 时 `MissingKey` 且不发请求

## 8. 分支名推荐

```
feat/market-tonghuashun
```

## 9. 验收标准

- `cargo check -p degenview-market -p degenview-market-core` 无错误
- `cargo test -p degenview-market` 全部通过（含新增 `tonghuashun` 模块测试）
- `cargo test -p degenview-market-core` 全部通过
- i18n 测试通过（新 `tr!` 文本在全部 `assets/locales/*.po` 中有对应翻译）
- `changes/` 中有对应的 `kind: "new"` 片段

## 10. 不在本次范围内（后续阶段）

- A 股 intraday / 分钟线（需 `SHANGHAI_ZONE` 与交易时段）
- `CandleStream` / socket 行情
- MCP 工具、work_queue 注册（可后续补）
- Logo 的专业设计与 SVG 化（先按现有 `source_logo.rs` 模式接入可用图片）
