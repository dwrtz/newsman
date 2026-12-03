//! First-party observations. Classification affects the metrics only. Every valid link serves
//! the same destination and every pixel serves the same image, including automated requests.
use crate::core::{AppError, Res, Tx, now, req_str, uid};
use crate::{audience, editorial};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, Duration, Utc};
use hmac::{Hmac, Mac};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::Sha256;
use std::{collections::BTreeMap, net::IpAddr};
use wasm_bindgen::JsValue;
use worker::{Env, Method, Request, Response};

const GIF: &[u8] = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff!\xf9\x04\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
const VERSION: u8 = 1;

fn instant(text: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(text).ok().map(|t| t.to_utc())
}

fn in_ranges(ip: &[u8], intervals: &[u8]) -> bool {
    let step = ip.len() * 2;
    let (mut low, mut high) = (0, intervals.len() / step);
    while low < high {
        let mid = low + (high - low) / 2;
        let bounds = &intervals[mid * step..(mid + 1) * step];
        let (start, end) = bounds.split_at(ip.len());
        if ip < start {
            high = mid;
        } else if ip > end {
            low = mid + 1;
        } else {
            return true;
        }
    }
    false
}

fn apple_relay(ip: &str) -> bool {
    match ip.parse::<IpAddr>() {
        Ok(IpAddr::V4(v)) => in_ranges(&v.octets(), include_bytes!("../data/apple-relay-v4.bin")),
        Ok(IpAddr::V6(v)) => in_ranges(&v.octets(), include_bytes!("../data/apple-relay-v6.bin")),
        _ => false,
    }
}

struct Signals {
    network: &'static str,
    client: &'static str,
    prefetch: bool,
    navigation: bool,
    image: bool,
    timing: &'static str,
}

impl Signals {
    fn read(req: &Request, attempt: &Value) -> Self {
        let header = |name| {
            req.headers()
                .get(name)
                .ok()
                .flatten()
                .unwrap_or_default()
                .to_ascii_lowercase()
        };
        let ua = header("user-agent");
        let client = if [
            "proofpoint",
            "barracuda",
            "mimecast",
            "urlscan",
            "safelinks",
            "bot/",
            "crawler",
            "spider",
            "headlesschrome",
        ]
        .iter()
        .any(|s| ua.contains(s))
        {
            "scanner"
        } else if [
            "googleimageproxy",
            "yahoo! mail proxy",
            "yahoo-mail-proxy",
            "outlook-ios-android",
            "mailprivacyprotection",
        ]
        .iter()
        .any(|s| ua.contains(s))
        {
            "image_proxy"
        } else if [
            "thunderbird/",
            "microsoft office/",
            "microsoft outlook",
            "applemail/",
            "airmail/",
            "em client",
        ]
        .iter()
        .any(|s| ua.contains(s))
        {
            "mail_client"
        } else if ["firefox/", "chrome/", "version/"]
            .iter()
            .any(|s| ua.contains(s))
            && ua.contains("mozilla/")
        {
            "browser"
        } else {
            "unknown"
        };
        let asn = req.cf().and_then(|cf| cf.asn());
        let network = if apple_relay(&header("cf-connecting-ip")) {
            "apple_relay"
        } else if matches!(asn, Some(714 | 6185)) {
            "apple_network"
        } else {
            "other"
        };
        let since = ["delivered_at", "accepted_at", "tracking_started_at"]
            .iter()
            .find_map(|k| attempt[*k].as_str().and_then(instant))
            .map(|t| (Utc::now() - t).num_seconds());
        let timing = match since {
            Some(s) if s < 10 => "immediate",
            Some(_) => "later",
            None => "unknown",
        };
        let prefetch = ["purpose", "sec-purpose", "x-purpose", "x-moz"]
            .iter()
            .any(|name| {
                let value = header(name);
                value.contains("prefetch")
                    || value.contains("preview")
                    || value.contains("prerender")
            });
        Self {
            client,
            network,
            timing,
            prefetch,
            navigation: header("sec-fetch-user") == "?1"
                && header("sec-fetch-mode") == "navigate"
                && header("sec-fetch-dest") == "document",
            image: header("sec-fetch-dest") == "image",
        }
    }

    fn classify(&self, kind: &str) -> (&'static str, &'static str) {
        if self.prefetch {
            return ("machine", "explicit_prefetch");
        }
        if self.client == "scanner" {
            return ("machine", "scanner_client");
        }
        if self.client == "image_proxy" {
            return ("proxy", "image_proxy");
        }
        // A user-activated navigation is independent corroboration, even behind a privacy relay.
        if kind == "click" && self.client == "browser" && self.navigation {
            return ("verified", "user_navigation");
        }
        if self.network == "apple_relay" {
            return ("proxy", "published_relay");
        }
        if self.network == "apple_network" {
            return ("unknown", "shared_network");
        }
        if self.timing != "later" {
            return ("unknown", "delivery_timing");
        }
        if kind == "open"
            && (self.client == "mail_client" || (self.client == "browser" && self.image))
        {
            return ("verified", "direct_image");
        }
        ("unknown", "insufficient_evidence")
    }
}

fn pixel_mac(secret: &str, id: &str) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC");
    mac.update(b"newsman/open/v1\n");
    mac.update(id.as_bytes());
    mac
}

pub fn add_pixel(html: &str, origin: &str, secret: &str, attempt: &str) -> String {
    let signature = URL_SAFE_NO_PAD.encode(pixel_mac(secret, attempt).finalize().into_bytes());
    let url = format!(
        "{}/o/{attempt}.{signature}.gif",
        origin.trim_end_matches('/')
    );
    let img = format!(r#"<img src="{url}" width="1" height="1" alt="" role="presentation">"#);
    let pos = html
        .to_ascii_lowercase()
        .rfind("</body>")
        .unwrap_or(html.len());
    format!("{}{}{}", &html[..pos], img, &html[pos..])
}

pub async fn pixel(req: &Request, env: &Env) -> Res<Response> {
    if !matches!(req.method(), Method::Get | Method::Head) {
        return Ok(Response::error("Use GET or HEAD", 405)?);
    }
    if req.method() == Method::Get
        && let Some((id, signature)) = req
            .path()
            .strip_prefix("/o/")
            .and_then(|p| p.strip_suffix(".gif"))
            .and_then(|p| p.split_once('.'))
        && id.len() <= 128
        && signature.len() == 43
        && let Ok(bytes) = URL_SAFE_NO_PAD.decode(signature)
        && pixel_mac(&audience::proof_secret(env)?, id)
            .verify_slice(&bytes)
            .is_ok()
    {
        let db = env.d1("DB")?;
        if let Some(body) = db
            .prepare("SELECT body FROM newsman_records WHERE kind='attempt' AND id=?")
            .bind(&[id.into()])?
            .first::<String>(Some("body"))
            .await?
        {
            let attempt: Value = serde_json::from_str(&body)?;
            if attempt["open_tracking"] == true {
                record(req, env, &attempt, None).await?;
            }
        }
    }
    let mut res = if req.method() == Method::Head {
        Response::empty()?
    } else {
        Response::from_bytes(GIF.to_vec())?
    };
    res.headers_mut().set("Content-Type", "image/gif")?;
    res.headers_mut().set(
        "Cache-Control",
        "private, no-store, no-cache, must-revalidate",
    )?;
    res.headers_mut().set("X-Content-Type-Options", "nosniff")?;
    Ok(res)
}

pub async fn record(req: &Request, env: &Env, attempt: &Value, link: Option<&Value>) -> Res<()> {
    let kind = if link.is_some() { "click" } else { "open" };
    let signals = Signals::read(req, attempt);
    let (class, reason) = signals.classify(kind);
    let id = uid(kind);
    let reader = req_str(attempt, "subscriber_id")?;
    let proof = attempt["kind"] == "test";
    let mut data = json!({"id":id,"attempt_id":attempt["id"],"subscriber_id":reader,"issue_id":attempt["issue_id"],
        "campaign_id":attempt["campaign_id"],"at":now(),"rule_version":VERSION,"classification":class,"reason":reason,
        "network":signals.network,"client":signals.client,"timing":signals.timing,"prefetch":signals.prefetch,
        "user_navigation":signals.navigation,"image_request":signals.image,"test":proof});
    if let Some(link) = link {
        data["link_id"] = link["id"].clone();
        data["purpose"] = link["purpose"].clone();
    }
    // The erasure check and insert are a single SQLite statement. Never persist a network address or UA.
    env.d1("DB")?.prepare("INSERT INTO newsman_records(kind,id,body) SELECT ?1,?2,?3 WHERE ?4=1 OR EXISTS
        (SELECT 1 FROM newsman_records WHERE kind='subscriber' AND id=?5 AND json_extract(body,'$.status')!='erased')")
        .bind(&[kind.into(),id.into(),data.to_string().into(),i32::from(proof).into(),reader.into()])?.run().await?;
    Ok(())
}

#[derive(Deserialize)]
struct Counts {
    editions: u32,
    tracked_deliveries: u32,
    open_base: u32,
    click_base: u32,
    observed: u32,
    verified: u32,
    machine_only: u32,
    clickers: u32,
    ctor_base: u32,
    ctor_clickers: u32,
}

pub async fn media_kit(tx: &Tx<'_>, from: &str, to: &str, issue: Option<&str>) -> Res<Vec<Value>> {
    let c = tx
        .env
        .d1("DB")?
        .prepare(include_str!("sql/media_kit.sql"))
        .bind(&[
            from.into(),
            to.into(),
            issue.map(Into::into).unwrap_or(JsValue::NULL),
        ])?
        .first::<Counts>(None)
        .await?
        .ok_or_else(|| AppError::invalid("Missing delivery totals"))?;
    let mut rows = vec![];
    for (label, value, unit) in [
        ("tracked editions", c.editions, "editions"),
        ("tracked deliveries", c.tracked_deliveries, "messages"),
    ] {
        rows.push(json!({"label":label,"value":value,"unit":unit,"source":"delivery_ledger","from":from,"to":to}));
    }
    for (label, n, d) in [
        ("total open rate", c.observed, c.open_base),
        (
            "verified human open rate (estimate)",
            c.verified,
            c.open_base,
        ),
        ("machine/proxy-only share", c.machine_only, c.observed),
        ("unique verified click rate", c.clickers, c.click_base),
        ("verified click-to-open rate", c.ctor_clickers, c.ctor_base),
    ] {
        let mut row = json!({"label":label,"unit":"percent","source":"first_party_engagement","numerator":n,"denominator":d,"from":from,"to":to});
        if d == 0 {
            row["unavailable_reason"] = json!("No eligible measured denominator in this window.");
        } else {
            row["value"] = json!((10000.0 * n as f64 / d as f64).round() / 100.0);
        }
        rows.push(row);
    }
    Ok(rows)
}

#[derive(Deserialize)]
struct Reader {
    id: String,
    first_tracked_at: Option<String>,
    last_delivery_at: Option<String>,
    delivered_editions: u32,
    last_verified_open_at: Option<String>,
    last_verified_click_at: Option<String>,
    last_pixel_at: Option<String>,
    last_proxy_at: Option<String>,
    last_ambiguous_at: Option<String>,
}

pub struct Profiles {
    pub cutoff: String,
    days: u64,
    minimum: u64,
    rows: BTreeMap<String, Value>,
}
impl Profiles {
    pub async fn load(tx: &Tx<'_>, only: Option<&str>) -> Res<Self> {
        let settings = editorial::settings(tx).await?;
        let days = settings["sunset_days"].as_u64().unwrap_or(90);
        let minimum = settings["sunset_min_editions"].as_u64().unwrap_or(8);
        let boundary = Utc::now() - Duration::days(days as i64);
        let cutoff = boundary.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut rows = BTreeMap::new();
        let data = tx
            .env
            .d1("DB")?
            .prepare(include_str!("sql/reader_engagement.sql"))
            .bind(&[
                cutoff.as_str().into(),
                only.map(Into::into).unwrap_or(JsValue::NULL),
            ])?
            .all()
            .await?
            .results::<Reader>()?;
        for r in data {
            let recent = |v: &Option<String>| {
                v.as_deref()
                    .and_then(instant)
                    .is_some_and(|t| t >= boundary)
            };
            let mature = r
                .first_tracked_at
                .as_deref()
                .and_then(instant)
                .is_some_and(|t| t <= boundary)
                && u64::from(r.delivered_editions) >= minimum;
            let evidence = if recent(&r.last_verified_open_at) {
                "verified"
            } else if !recent(&r.last_pixel_at) {
                "no_observed_opens"
            } else if recent(&r.last_proxy_at) && !recent(&r.last_ambiguous_at) {
                "proxy_only"
            } else {
                "ambiguous"
            };
            let status = if evidence == "verified" {
                "verified"
            } else if mature {
                "sunset_eligible"
            } else {
                "insufficient_history"
            };
            let mut row = json!({"status":status,"evidence":evidence,"delivered_editions":r.delivered_editions,"days":days,"min_editions":minimum});
            for (k, v) in [
                ("first_tracked_at", r.first_tracked_at),
                ("last_delivery_at", r.last_delivery_at),
                ("last_verified_open_at", r.last_verified_open_at),
                ("last_verified_click_at", r.last_verified_click_at),
                ("last_pixel_at", r.last_pixel_at),
            ] {
                if let Some(v) = v {
                    row[k] = json!(v);
                }
            }
            rows.insert(r.id, row);
        }
        Ok(Self {
            cutoff,
            days,
            minimum,
            rows,
        })
    }
    pub fn for_reader(&self, id: &str) -> Value {
        self.rows.get(id).cloned().unwrap_or_else(||json!({"status":"insufficient_history","evidence":"no_observed_opens","delivered_editions":0,"days":self.days,"min_editions":self.minimum}))
    }
    pub fn attach(&self, sub: &mut Value) {
        let mut data = self.for_reader(sub["id"].as_str().unwrap_or(""));
        if !audience::eligible(sub) {
            data["status"] = json!("ineligible");
        }
        sub["engagement"] = data;
    }
    pub async fn for_filter(tx: &Tx<'_>, filter: &Value) -> Res<Option<Self>> {
        if filter["engagement"].is_string() {
            Ok(Some(Self::load(tx, None).await?))
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_lookup_supports_both_address_families_and_bounds() {
        assert!(apple_relay("104.28.28.0"));
        assert!(apple_relay("2606:54c0::"));
        for address in ["192.0.2.1", "2001:db8::1", ""] {
            assert!(!apple_relay(address));
        }
        let ranges = [2, 4, 7, 9];
        for value in 0..12 {
            assert_eq!(
                in_ranges(&[value], &ranges),
                (2..=4).contains(&value) || (7..=9).contains(&value)
            );
        }
    }

    #[test]
    fn timing_and_shared_networks_need_corroboration() {
        let mut s = Signals {
            network: "other",
            client: "mail_client",
            prefetch: false,
            navigation: false,
            image: false,
            timing: "immediate",
        };
        assert_eq!(s.classify("open").0, "unknown");
        s.timing = "later";
        assert_eq!(s.classify("open").0, "verified");
        s.network = "apple_network";
        assert_eq!(s.classify("open").0, "unknown");
        s.network = "apple_relay";
        assert_eq!(s.classify("open").0, "proxy");
        s.client = "browser";
        s.navigation = true;
        assert_eq!(s.classify("click").0, "verified");
        s.prefetch = true;
        assert_eq!(s.classify("click").0, "machine");
    }
}
