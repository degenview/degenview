//! Futures contract catalog: built-in products, remote ins_query parsing and search.

use super::auth::Session;
use super::TqSdk;
use crate::error::ProviderError;
use crate::venue::search::{Cut, Found, NAME_SEPARATOR, Order, SearchResult, SymbolSearch};
use degenview_market_core::DataSource;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const FUTURES_EXCHANGES: [&str; 6] = ["SHFE", "DCE", "CZCE", "CFFEX", "INE", "GFEX"];

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct FuturesAsset {
    pub symbol: String,
    pub name: String,
    pub exchange_id: String,
    pub class: String,
    pub product_id: String,
    pub pinyin: String,
    pub english_name: String,
    pub price_tick: f64,
    pub volume_multiple: f64,
    pub underlying_symbol: Option<String>,
}


struct BuiltinProduct {
    exchange: &'static str,
    product: &'static str,
    name: &'static str,
    pinyin: &'static str,
    english: &'static str,
    price_tick: f64,
    volume_multiple: f64,
}

const BUILTIN_PRODUCTS: &[BuiltinProduct] = &[
    // SHFE
    BuiltinProduct {
        exchange: "SHFE",
        product: "rb",
        name: "螺纹钢",
        pinyin: "lwg,luoweng",
        english: "Rebar",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "SHFE",
        product: "hc",
        name: "热轧卷板",
        pinyin: "rj,rzjb,rejuan",
        english: "Hot Rolled Coil",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "SHFE",
        product: "au",
        name: "沪金",
        pinyin: "hj,hujin,gold",
        english: "Gold",
        price_tick: 0.02,
        volume_multiple: 1000.0,
    },
    BuiltinProduct {
        exchange: "SHFE",
        product: "ag",
        name: "沪银",
        pinyin: "hy,huyin,silver",
        english: "Silver",
        price_tick: 1.0,
        volume_multiple: 15.0,
    },
    BuiltinProduct {
        exchange: "SHFE",
        product: "cu",
        name: "沪铜",
        pinyin: "ht,hutong,copper",
        english: "Copper",
        price_tick: 10.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "SHFE",
        product: "al",
        name: "沪铝",
        pinyin: "hl,hulv,aluminum",
        english: "Aluminum",
        price_tick: 5.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "SHFE",
        product: "zn",
        name: "沪锌",
        pinyin: "hx,huxin,zinc",
        english: "Zinc",
        price_tick: 5.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "SHFE",
        product: "pb",
        name: "沪铅",
        pinyin: "hq,huqian,lead",
        english: "Lead",
        price_tick: 5.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "SHFE",
        product: "ni",
        name: "沪镍",
        pinyin: "hn,hunie,nickel",
        english: "Nickel",
        price_tick: 10.0,
        volume_multiple: 1.0,
    },
    BuiltinProduct {
        exchange: "SHFE",
        product: "sn",
        name: "沪锡",
        pinyin: "hx,huxi,tin",
        english: "Tin",
        price_tick: 10.0,
        volume_multiple: 1.0,
    },
    BuiltinProduct {
        exchange: "SHFE",
        product: "ss",
        name: "不锈钢",
        pinyin: "bxg,buxiugang",
        english: "Stainless Steel",
        price_tick: 5.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "SHFE",
        product: "fu",
        name: "燃油",
        pinyin: "ry,ranyou",
        english: "Fuel Oil",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "SHFE",
        product: "bu",
        name: "沥青",
        pinyin: "lq,liqing",
        english: "Bitumen",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "SHFE",
        product: "ru",
        name: "天然橡胶",
        pinyin: "xj,trxj,xiangjiao",
        english: "Rubber",
        price_tick: 5.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "SHFE",
        product: "sp",
        name: "纸浆",
        pinyin: "zj,zhijiang",
        english: "Pulp",
        price_tick: 2.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "SHFE",
        product: "ao",
        name: "氧化铝",
        pinyin: "yhl,yanghualv",
        english: "Alumina",
        price_tick: 1.0,
        volume_multiple: 20.0,
    },
    BuiltinProduct {
        exchange: "SHFE",
        product: "br",
        name: "丁二烯橡胶",
        pinyin: "dexxj,br",
        english: "Butadiene Rubber",
        price_tick: 5.0,
        volume_multiple: 5.0,
    },
    // INE
    BuiltinProduct {
        exchange: "INE",
        product: "sc",
        name: "原油",
        pinyin: "yy,yuanyou,crude",
        english: "Crude Oil",
        price_tick: 0.1,
        volume_multiple: 1000.0,
    },
    BuiltinProduct {
        exchange: "INE",
        product: "lu",
        name: "低硫燃料油",
        pinyin: "dlry,diliu",
        english: "Low Sulfur Fuel Oil",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "INE",
        product: "nr",
        name: "20号胶",
        pinyin: "nr,20haojiao",
        english: "TSR 20",
        price_tick: 5.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "INE",
        product: "bc",
        name: "国际铜",
        pinyin: "gjt,guojitong",
        english: "Bonded Copper",
        price_tick: 10.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "INE",
        product: "ec",
        name: "集运欧线",
        pinyin: "jyox,jiyun",
        english: "Containerized Freight",
        price_tick: 0.1,
        volume_multiple: 50.0,
    },
    // CFFEX
    BuiltinProduct {
        exchange: "CFFEX",
        product: "IF",
        name: "沪深300",
        pinyin: "hs,hushen300",
        english: "CSI 300",
        price_tick: 0.2,
        volume_multiple: 300.0,
    },
    BuiltinProduct {
        exchange: "CFFEX",
        product: "IH",
        name: "上证50",
        pinyin: "sz,shangzheng50",
        english: "SSE 50",
        price_tick: 0.2,
        volume_multiple: 300.0,
    },
    BuiltinProduct {
        exchange: "CFFEX",
        product: "IC",
        name: "中证500",
        pinyin: "zz500,zhongzheng500",
        english: "CSI 500",
        price_tick: 0.2,
        volume_multiple: 200.0,
    },
    BuiltinProduct {
        exchange: "CFFEX",
        product: "IM",
        name: "中证1000",
        pinyin: "zz1000,zhongzheng1000",
        english: "CSI 1000",
        price_tick: 0.2,
        volume_multiple: 200.0,
    },
    BuiltinProduct {
        exchange: "CFFEX",
        product: "T",
        name: "十债",
        pinyin: "sz,shizhai",
        english: "10Y Treasury",
        price_tick: 0.005,
        volume_multiple: 10000.0,
    },
    BuiltinProduct {
        exchange: "CFFEX",
        product: "TF",
        name: "五债",
        pinyin: "wz,wuzhai",
        english: "5Y Treasury",
        price_tick: 0.005,
        volume_multiple: 10000.0,
    },
    BuiltinProduct {
        exchange: "CFFEX",
        product: "TS",
        name: "二债",
        pinyin: "ez,erzhai",
        english: "2Y Treasury",
        price_tick: 0.002,
        volume_multiple: 20000.0,
    },
    BuiltinProduct {
        exchange: "CFFEX",
        product: "TL",
        name: "三十债",
        pinyin: "ssz,sanshizhai",
        english: "30Y Treasury",
        price_tick: 0.01,
        volume_multiple: 10000.0,
    },
    // DCE
    BuiltinProduct {
        exchange: "DCE",
        product: "i",
        name: "铁矿石",
        pinyin: "tks,tiekuangshi",
        english: "Iron Ore",
        price_tick: 0.5,
        volume_multiple: 100.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "j",
        name: "焦炭",
        pinyin: "jt,jiaotan",
        english: "Coke",
        price_tick: 0.5,
        volume_multiple: 100.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "jm",
        name: "焦煤",
        pinyin: "jm,jiaomei",
        english: "Coking Coal",
        price_tick: 0.5,
        volume_multiple: 60.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "m",
        name: "豆粕",
        pinyin: "dp,doupo",
        english: "Soybean Meal",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "y",
        name: "豆油",
        pinyin: "dy,douyou",
        english: "Soybean Oil",
        price_tick: 2.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "a",
        name: "豆一",
        pinyin: "dy,douyi",
        english: "No.1 Soybean",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "b",
        name: "豆二",
        pinyin: "de,douer",
        english: "No.2 Soybean",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "p",
        name: "棕榈油",
        pinyin: "zly,zonglvyou",
        english: "Palm Oil",
        price_tick: 2.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "c",
        name: "玉米",
        pinyin: "ym,yumi",
        english: "Corn",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "cs",
        name: "玉米淀粉",
        pinyin: "df,dianfen",
        english: "Corn Starch",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "jd",
        name: "鸡蛋",
        pinyin: "jd,jidan",
        english: "Egg",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "lh",
        name: "生猪",
        pinyin: "sz,shengzhu",
        english: "Live Hog",
        price_tick: 5.0,
        volume_multiple: 16.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "l",
        name: "塑料",
        pinyin: "sl,suliao",
        english: "LLDPE",
        price_tick: 1.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "v",
        name: "PVC",
        pinyin: "pvc",
        english: "PVC",
        price_tick: 1.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "pp",
        name: "聚丙烯",
        pinyin: "jbx,jubingxi",
        english: "Polypropylene",
        price_tick: 1.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "eg",
        name: "乙二醇",
        pinyin: "yec,yierchun",
        english: "MEG",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "eb",
        name: "苯乙烯",
        pinyin: "byx,benyixi",
        english: "Styrene",
        price_tick: 1.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "DCE",
        product: "pg",
        name: "液化石油气",
        pinyin: "lpg,yhq",
        english: "LPG",
        price_tick: 1.0,
        volume_multiple: 20.0,
    },
    // CZCE
    BuiltinProduct {
        exchange: "CZCE",
        product: "SR",
        name: "白糖",
        pinyin: "bt,baitang",
        english: "Sugar",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "CZCE",
        product: "CF",
        name: "棉花",
        pinyin: "mh,mianhua",
        english: "Cotton",
        price_tick: 5.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "CZCE",
        product: "TA",
        name: "PTA",
        pinyin: "pta",
        english: "PTA",
        price_tick: 2.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "CZCE",
        product: "MA",
        name: "甲醇",
        pinyin: "jc,jiachun",
        english: "Methanol",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "CZCE",
        product: "FG",
        name: "玻璃",
        pinyin: "bl,boli",
        english: "Glass",
        price_tick: 1.0,
        volume_multiple: 20.0,
    },
    BuiltinProduct {
        exchange: "CZCE",
        product: "SA",
        name: "纯碱",
        pinyin: "cj,chunjian",
        english: "Soda Ash",
        price_tick: 1.0,
        volume_multiple: 20.0,
    },
    BuiltinProduct {
        exchange: "CZCE",
        product: "OI",
        name: "菜油",
        pinyin: "cy,caiyou",
        english: "Rapeseed Oil",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "CZCE",
        product: "RM",
        name: "菜粕",
        pinyin: "cp,caipo",
        english: "Rapeseed Meal",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "CZCE",
        product: "SF",
        name: "硅铁",
        pinyin: "gt,guitie",
        english: "Ferrosilicon",
        price_tick: 2.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "CZCE",
        product: "SM",
        name: "锰硅",
        pinyin: "mg,menggui",
        english: "Manganese Silicon",
        price_tick: 2.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "CZCE",
        product: "AP",
        name: "苹果",
        pinyin: "pg,pingguo",
        english: "Apple",
        price_tick: 1.0,
        volume_multiple: 10.0,
    },
    BuiltinProduct {
        exchange: "CZCE",
        product: "UR",
        name: "尿素",
        pinyin: "ns,niaosu",
        english: "Urea",
        price_tick: 1.0,
        volume_multiple: 20.0,
    },
    BuiltinProduct {
        exchange: "CZCE",
        product: "PF",
        name: "短纤",
        pinyin: "dx,duanxian",
        english: "Staple Fiber",
        price_tick: 2.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "CZCE",
        product: "PX",
        name: "对二甲苯",
        pinyin: "px,dejb",
        english: "Paraxylene",
        price_tick: 2.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "CZCE",
        product: "SH",
        name: "烧碱",
        pinyin: "sj,shaojian",
        english: "Caustic Soda",
        price_tick: 1.0,
        volume_multiple: 30.0,
    },
    // GFEX
    BuiltinProduct {
        exchange: "GFEX",
        product: "si",
        name: "工业硅",
        pinyin: "gyg,gongyegui",
        english: "Industrial Silicon",
        price_tick: 5.0,
        volume_multiple: 5.0,
    },
    BuiltinProduct {
        exchange: "GFEX",
        product: "lc",
        name: "碳酸锂",
        pinyin: "tsl,tansuanli",
        english: "Lithium Carbonate",
        price_tick: 20.0,
        volume_multiple: 1.0,
    },
    BuiltinProduct {
        exchange: "GFEX",
        product: "ps",
        name: "多晶硅",
        pinyin: "djg,duojinggui",
        english: "Polysilicon",
        price_tick: 5.0,
        volume_multiple: 3.0,
    },
];

fn builtin_futures_catalog() -> Vec<FuturesAsset> {
    let mut assets = Vec::with_capacity(BUILTIN_PRODUCTS.len() * 2);
    for prod in BUILTIN_PRODUCTS {
        assets.push(FuturesAsset {
            symbol: format!("KQ.m@{}.{}", prod.exchange, prod.product),
            name: format!("{}主连", prod.name),
            exchange_id: "KQ".to_owned(),
            class: "CONT".to_owned(),
            product_id: prod.product.to_owned(),
            pinyin: format!("{},{}zl", prod.pinyin, prod.product.to_lowercase()),
            english_name: format!("{} Main", prod.english),
            price_tick: prod.price_tick,
            volume_multiple: prod.volume_multiple,
            underlying_symbol: None,
        });
        assets.push(FuturesAsset {
            symbol: format!("KQ.i@{}.{}", prod.exchange, prod.product),
            name: format!("{}指数", prod.name),
            exchange_id: "KQ".to_owned(),
            class: "INDEX".to_owned(),
            product_id: prod.product.to_owned(),
            pinyin: format!("{},{}zs", prod.pinyin, prod.product.to_lowercase()),
            english_name: format!("{} Index", prod.english),
            price_tick: prod.price_tick,
            volume_multiple: prod.volume_multiple,
            underlying_symbol: None,
        });
    }
    assets
}

pub fn parse_catalog_nodes(nodes: &[Value]) -> Vec<FuturesAsset> {
    let mut assets = Vec::with_capacity(nodes.len());
    for node in nodes {
        if node.get("expired").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let raw_class = node
            .get("class")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let class = match raw_class {
            "FUTURE_CONT" => "CONT",
            "FUTURE_INDEX" => "INDEX",
            other => other,
        };
        let exchange_id = node
            .get("exchange_id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let symbol = node
            .get("instrument_id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if symbol.is_empty() || !is_supported_futures_node(class, exchange_id, symbol) {
            continue;
        }
        let name = node
            .get("ins_name")
            .or_else(|| node.get("instrument_name"))
            .and_then(Value::as_str)
            .unwrap_or(symbol)
            .to_owned();
        let pinyin = node
            .get("py_wh")
            .or_else(|| node.get("py"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let english_name = node
            .get("english_name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let price_tick = node
            .get("price_tick")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(0.01);
        let volume_multiple = node
            .get("volume_multiple")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(1.0);
        let underlying_symbol = node
            .get("underlying_symbol")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                node.pointer("/underlying/edges/0/node/instrument_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            })
            .map(str::to_owned);
        let product_id = node
            .get("product_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| infer_product_id(symbol));

        assets.push(FuturesAsset {
            symbol: symbol.to_owned(),
            name,
            exchange_id: exchange_id.to_owned(),
            class: class.to_owned(),
            product_id,
            pinyin,
            english_name,
            price_tick,
            volume_multiple,
            underlying_symbol,
        });
    }
    assets.sort_by(|a, b| {
        class_priority(&a.class)
            .cmp(&class_priority(&b.class))
            .then_with(|| a.symbol.cmp(&b.symbol))
    });
    assets
}

fn is_supported_futures_node(class: &str, exchange_id: &str, symbol: &str) -> bool {
    match class {
        "FUTURE" => FUTURES_EXCHANGES.contains(&exchange_id),
        "CONT" | "INDEX" => {
            exchange_id == "KQ"
                && FUTURES_EXCHANGES
                    .iter()
                    .any(|ex| symbol.contains(&format!("@{ex}.")))
        }
        _ => false,
    }
}

fn infer_product_id(symbol: &str) -> String {
    let rest = symbol
        .strip_prefix("KQ.m@")
        .or_else(|| symbol.strip_prefix("KQ.i@"))
        .unwrap_or(symbol);
    let after_dot = rest.split_once('.').map_or(rest, |(_, code)| code);
    after_dot
        .trim_end_matches(|c: char| c.is_ascii_digit())
        .to_owned()
}

fn class_priority(class: &str) -> u8 {
    match class {
        "CONT" => 0,
        "FUTURE" => 1,
        "INDEX" => 2,
        _ => 3,
    }
}

const DEFAULT_POPULAR_SYMBOLS: [&str; 12] = [
    "KQ.m@SHFE.rb",
    "KQ.m@SHFE.au",
    "KQ.m@SHFE.ag",
    "KQ.m@SHFE.cu",
    "KQ.m@CFFEX.IF",
    "KQ.m@CFFEX.IC",
    "KQ.m@CFFEX.IM",
    "KQ.m@DCE.m",
    "KQ.m@DCE.i",
    "KQ.m@CZCE.TA",
    "KQ.m@CZCE.MA",
    "KQ.m@INE.sc",
];

fn search_catalog(assets: &[FuturesAsset], query: &str) -> Vec<SearchResult> {
    let raw = query.trim();
    if raw.is_empty() {
        let mut popular = Vec::new();
        for symbol in DEFAULT_POPULAR_SYMBOLS {
            if let Some(asset) = assets.iter().find(|a| a.symbol == symbol) {
                popular.push(to_search_result(asset));
            }
        }
        if popular.is_empty() {
            popular.extend(assets.iter().take(20).map(to_search_result));
        }
        return popular;
    }

    let lower = raw.to_lowercase();
    let mut ranked: Vec<(u8, u8, &FuturesAsset)> = assets
        .iter()
        .filter_map(|asset| {
            let tier = rank_asset(asset, raw, &lower)?;
            Some((tier, class_priority(&asset.class), asset))
        })
        .collect();

    ranked.sort_by(|(tier_a, class_a, a), (tier_b, class_b, b)| {
        tier_a
            .cmp(tier_b)
            .then_with(|| class_a.cmp(class_b))
            .then_with(|| a.symbol.cmp(&b.symbol))
    });

    let mut out: Vec<SearchResult> = ranked
        .into_iter()
        .take(40)
        .map(|(_, _, asset)| to_search_result(asset))
        .collect();

    if let Some(direct) = synthesize_direct_contract(assets, raw)
        && !out.iter().any(|r| r.full_symbol == direct.full_symbol)
    {
        out.insert(0, direct);
    }
    out
}

fn synthesize_direct_contract(assets: &[FuturesAsset], raw: &str) -> Option<SearchResult> {
    let (explicit_ex, code) = raw
        .split_once('.')
        .map_or((None, raw), |(ex, c)| (Some(ex), c));
    let digit_pos = code.find(|c: char| c.is_ascii_digit())?;
    let (prod_part, month_part) = code.split_at(digit_pos);
    if prod_part.is_empty()
        || !(3..=4).contains(&month_part.len())
        || !month_part.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let template = assets.iter().find(|a| {
        a.product_id.eq_ignore_ascii_case(prod_part)
            && explicit_ex.is_none_or(|ex| {
                a.exchange_id.eq_ignore_ascii_case(ex)
                    || a.symbol.contains(&format!("@{}.", ex.to_ascii_uppercase()))
            })
    })?;
    let exchange = if let Some(ex) = explicit_ex {
        ex.to_ascii_uppercase()
    } else if let Some((_, rest)) = template.symbol.split_once('@') {
        rest.split_once('.').map(|(ex, _)| ex.to_owned())?
    } else {
        template.exchange_id.clone()
    };
    let full_symbol = format!("{exchange}.{}{month_part}", template.product_id);
    let base_name = template
        .name
        .trim_end_matches("主连")
        .trim_end_matches("指数");
    let display = format!("{full_symbol}{NAME_SEPARATOR}{base_name}{month_part}");
    Some(SearchResult::new(DataSource::TqSdk, display, full_symbol))
}

fn to_search_result(asset: &FuturesAsset) -> SearchResult {
    let display = if asset.name.is_empty() {
        asset.symbol.clone()
    } else {
        format!("{}{NAME_SEPARATOR}{}", asset.symbol, asset.name)
    };
    SearchResult::new(DataSource::TqSdk, display, asset.symbol.clone())
}

fn rank_asset(asset: &FuturesAsset, raw: &str, lower: &str) -> Option<u8> {
    let sym_lower = asset.symbol.to_lowercase();
    let code_after_dot = sym_lower
        .rsplit_once('.')
        .map_or(sym_lower.as_str(), |(_, c)| c);
    let prod_lower = asset.product_id.to_lowercase();
    let py_lower = asset.pinyin.to_lowercase();
    let en_lower = asset.english_name.to_lowercase();

    if sym_lower == lower
        || code_after_dot == lower
        || asset.name == raw
        || (prod_lower == lower && asset.class == "CONT")
    {
        return Some(0);
    }
    if prod_lower == lower || py_lower == lower {
        return Some(1);
    }
    if code_after_dot.starts_with(lower)
        || sym_lower.starts_with(lower)
        || py_lower.starts_with(lower)
        || asset.name.starts_with(raw)
    {
        return Some(2);
    }
    if sym_lower.contains(lower)
        || asset.name.contains(raw)
        || py_lower.contains(lower)
        || (!en_lower.is_empty() && en_lower.contains(lower))
    {
        return Some(3);
    }
    None
}

impl SymbolSearch for TqSdk {
    fn search_tickers(&self, query: &str) -> Result<Found, ProviderError> {
        let session = self.session()?;
        let assets = self.catalog.get(|| self.load_catalog(&session))?;
        let hits = search_catalog(&assets, query);
        Ok(Found {
            hits,
            order: Order::Ranked {
                looked_for: query.trim().to_owned(),
            },
            cut: Cut::All,
        })
    }
}

impl TqSdk {
    pub fn asset_meta(&self, symbol: &str) -> Option<FuturesAsset> {
        let session = self.session().ok()?;
        let assets = self.catalog.get(|| self.load_catalog(&session)).ok()?;
        assets
            .iter()
            .find(|asset| asset.symbol == symbol || asset.symbol.eq_ignore_ascii_case(symbol))
            .cloned()
    }

    pub(super) fn load_catalog(&self, session: &Session) -> Result<Vec<FuturesAsset>, ProviderError> {
        if !session.md_url.contains("free-openmd")
            && let Ok(assets) = self
                .md
                .ins_query(&session.access_token, &session.md_url)
            && !assets.is_empty()
        {
            return Ok(assets);
        }
        Ok(builtin_futures_catalog())
    }

    pub fn clear_catalog(&self) {
        self.auth.clear();
    }
}
