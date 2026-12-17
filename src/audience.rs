use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;

const CAMPAIGN_KEYS: [&str; 4] = ["utm_source", "utm_medium", "utm_campaign", "utm_content"];
const PROOF_TTL_SECONDS: i64 = 24 * 3600;
const RESEND_SECONDS: i64 = 120;
const DEFAULT_REMINDER_DELAY_HOURS: i64 = 48;
const MAX_REMINDER_DELAY_HOURS: i64 = 30 * 24;

pub fn email_key(email: &str) -> Option<String> {
    let email = email.trim();
    let (local, domain) = email.rsplit_once('@')?;
    if local.is_empty()
        || local.len() > 64
        || email.len() > 254
        || domain.is_empty()
        || local.contains('@')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || email.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    // Keep aliases and dots intact. Treat the domain case-insensitively.
    Some(format!("{local}@{}", domain.to_ascii_lowercase()))
}

pub fn eligible(sub: &Value) -> bool {
    sub["status"] == "active" && sub["email"].is_string() && sub["suppression_reason"].is_null()
}

pub fn matches(sub: &Value, filter: &Value) -> bool {
    if let Some(wanted) = filter["engagement"].as_str() {
        let e = &sub["engagement"];
        let selected = match wanted {
            "sunset_no_observed" => {
                e["status"] == "sunset_eligible" && e["evidence"] == "no_observed_opens"
            }
            "sunset_proxy_only" => {
                e["status"] == "sunset_eligible" && e["evidence"] == "proxy_only"
            }
            "sunset_ambiguous" => e["status"] == "sunset_eligible" && e["evidence"] == "ambiguous",
            _ => e["status"] == wanted,
        };
        if !selected {
            return false;
        }
    }
    let tags = sub["tags"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if let Some(statuses) = filter["statuses"].as_array() {
        if !statuses.is_empty() && !statuses.contains(&sub["status"]) {
            return false;
        }
    }
    if let Some(all) = filter["tags_all"].as_array() {
        if !all.iter().all(|v| tags.contains(v)) {
            return false;
        }
    }
    if let Some(any) = filter["tags_any"].as_array() {
        if !any.is_empty() && !any.iter().any(|v| tags.contains(v)) {
            return false;
        }
    }
    if let Some(campaign) = filter["campaign"].as_str() {
        if sub["first_touch"]["utm_campaign"] != campaign {
            return false;
        }
    }
    if let Some(test_only) = filter["test_only"].as_bool() {
        if (sub["status"] == "test_only") != test_only {
            return false;
        }
    }
    for (bound, lower) in [("confirmed_since", true), ("confirmed_before", false)] {
        if let Some(value) = filter[bound].as_str() {
            let Some(time) = sub["confirmed_at"]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            else {
                return false;
            };
            let Ok(cut) = chrono::DateTime::parse_from_rfc3339(value) else {
                return false;
            };
            if (lower && time < cut) || (!lower && time >= cut) {
                return false;
            }
        }
    }
    true
}

fn attribution(input: &Value) -> Value {
    let mut result = json!({});
    for key in CAMPAIGN_KEYS {
        if let Some(value) = input[key].as_str() {
            if !value.is_empty()
                && value.len() <= 128
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
            {
                result[key] = json!(value);
            }
        }
    }
    result
}

fn mac(secret: &str, data: &str) -> Hmac<Sha256> {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key length");
    mac.update(data.as_bytes());
    mac
}

pub fn address_digest(secret: &str, email: &str) -> String {
    URL_SAFE_NO_PAD.encode(
        mac(secret, &format!("address|{email}"))
            .finalize()
            .into_bytes(),
    )
}

fn proof(secret: &str, purpose: &str, subject: &str, nonce: &str) -> String {
    let body = format!("v1.{purpose}.{subject}.{nonce}");
    let signature = URL_SAFE_NO_PAD.encode(mac(secret, &body).finalize().into_bytes());
    format!("{body}.{signature}")
}

fn verify_proof<'a>(secret: &str, purpose: &str, token: &'a str) -> Option<(&'a str, &'a str)> {
    let (body, signature) = token.rsplit_once('.')?;
    let mut parts = body.split('.');
    if parts.next()? != "v1" || parts.next()? != purpose {
        return None;
    }
    let subject = parts.next()?;
    let nonce = parts.next()?;
    if subject.is_empty() || nonce.is_empty() || parts.next().is_some() {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(signature).ok()?;
    mac(secret, body).verify_slice(&bytes).ok()?;
    Some((subject, nonce))
}

pub fn unsubscribe_proof(secret: &str, sub: &Value) -> String {
    proof(
        secret,
        "leave",
        sub["id"].as_str().unwrap_or(""),
        &sub["consent_epoch"].as_u64().unwrap_or(1).to_string(),
    )
}

fn public_subscriber(value: &Value) -> Value {
    let mut out = json!({});
    for key in [
        "id",
        "version",
        "email",
        "status",
        "tags",
        "first_touch",
        "engagement",
        "confirmed_at",
        "suppression_reason",
        "evidence_kind",
    ] {
        if !value[key].is_null() {
            out[key] = value[key].clone();
        }
    }
    out
}

use crate::core::{
    Actor, AppError, Res, Tx, conf, expect_version, local, now, page_values, req_str, uid,
};
use std::collections::BTreeSet;
use worker::{Env, Method, Request, Response};

pub fn proof_secret(env: &Env) -> Res<String> {
    match conf(env, "READER_PROOF_SECRET").filter(|v| v.len() >= 32) {
        Some(s) => Ok(s),
        None if local(env) => Ok("local-capture-newsman-reader-test-key".into()),
        None => Err(AppError::new(
            "configuration_missing",
            "Set READER_PROOF_SECRET to a random value of at least 32 bytes",
            503,
        )),
    }
}

fn epoch() -> i64 {
    chrono::DateTime::parse_from_rfc3339(&now())
        .expect("valid UTC clock")
        .timestamp()
}

pub async fn admit(tx: &mut Tx<'_>, hint: &str) -> Res<()> {
    let window = epoch() / 600;
    let id = address_digest(&proof_secret(tx.env)?, &format!("ip|{window}|{hint}"));
    let count = tx
        .get("reader_rate", &id)
        .await?
        .and_then(|v| v["count"].as_u64())
        .unwrap_or(0);
    if count >= 30 {
        return Err(AppError::new("rate_limited", "Please try again later", 429));
    }
    tx.put(
        "reader_rate",
        &id,
        json!({"id":id,"count":count+1,"expires_at":(window+1)*600}),
    )
}

pub async fn lookup(tx: &Tx<'_>, email: &str) -> Res<Option<Value>> {
    let key =
        email_key(email).ok_or_else(|| AppError::invalid("A valid email address is required"))?;
    let digest = address_digest(&proof_secret(tx.env)?, &key);
    if let Some(index) = tx.get("subscriber_key", &digest).await? {
        return tx
            .get("subscriber", req_str(&index, "subscriber_id")?)
            .await;
    }
    Ok(None)
}

pub fn new_subscriber(email: &str) -> Value {
    json!({"id":uid("sub"),"version":1,"email":email,"status":"pending","tags":[],"first_touch":{},
        "created_at":now(),"consent_epoch":1})
}

pub fn persist_subscriber(tx: &mut Tx<'_>, sub: &Value) -> Res<()> {
    let id = req_str(sub, "id")?;
    let digest = match sub["address_digest"].as_str() {
        Some(d) => d.to_owned(),
        None => address_digest(
            &proof_secret(tx.env)?,
            &email_key(req_str(sub, "email")?)
                .ok_or_else(|| AppError::invalid("Invalid address"))?,
        ),
    };
    let mut body = sub.clone();
    body["address_digest"] = json!(digest);
    tx.put(
        "subscriber_key",
        &digest,
        json!({"id":digest,"subscriber_id":id}),
    )?;
    tx.put("subscriber", id, body)
}

pub fn consent_event(
    tx: &mut Tx<'_>,
    id: &str,
    kind: &str,
    source: &str,
    reason: Option<&str>,
) -> Res<()> {
    let event_id = uid("ev");
    let mut e = json!({"id":event_id,"at":now(),"kind":kind,"object_id":id,"source":source});
    if tx.actor.id != Actor::reader().id {
        e["actor_id"] = json!(tx.actor.id);
    }
    if let Some(r) = reason {
        e["reason"] = json!(r);
    }
    tx.put("consent_event", &event_id, e)
}

fn clear_challenge(s: &mut Value) {
    for k in ["challenge_nonce", "challenge_until", "reminder_due_s"] {
        s.as_object_mut().unwrap().remove(k);
    }
}

fn increment(s: &mut Value) {
    s["version"] = json!(s["version"].as_u64().unwrap_or(0) + 1);
}

pub async fn apply_feedback_suppression(tx: &mut Tx<'_>, email: &str, reason: &str) -> Res<()> {
    let email = email_key(email).ok_or_else(|| AppError::invalid("Invalid feedback address"))?;
    let existing = lookup(tx, &email).await?;
    let mut sub = existing.clone().unwrap_or_else(|| new_subscriber(&email));
    if sub["status"] == "erased"
        || (sub["status"] == "suppressed"
            && (sub["suppression_reason"] == reason || sub["suppression_reason"] == "complaint"))
    {
        return Ok(());
    }
    sub["suppression_reason"] = json!(reason);
    sub["status"] = json!("suppressed");
    clear_challenge(&mut sub);
    if existing.is_some() {
        increment(&mut sub);
    }
    persist_subscriber(tx, &sub)?;
    consent_event(
        tx,
        req_str(&sub, "id")?,
        "suppressed",
        "provider",
        Some(reason),
    )
}

pub(crate) async fn legacy_opt_out(tx: &mut Tx<'_>, email: &str, at: i64) -> Res<()> {
    if at <= 0 || at > epoch() + 300 {
        return Err(AppError::invalid("Invalid opt-out time"));
    }
    let Some(mut sub) = lookup(tx, email).await? else {
        return Ok(());
    };
    if !matches!(
        sub["status"].as_str(),
        Some("active" | "pending" | "unsubscribed")
    ) || sub["legacy_opt_out_s"].as_i64().is_some_and(|t| t >= at)
    {
        return Ok(());
    }
    let last_opt_in = sub["last_opt_in_s"].as_i64().or_else(|| {
        sub["confirmed_at"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|d| d.timestamp())
    });
    if last_opt_in.is_some_and(|t| t > at) {
        return Ok(());
    }
    sub["legacy_opt_out_s"] = json!(at);
    sub["status"] = json!("unsubscribed");
    sub["suppression_reason"] = json!("reader_opt_out");
    clear_challenge(&mut sub);
    increment(&mut sub);
    persist_subscriber(tx, &sub)?;
    consent_event(
        tx,
        req_str(&sub, "id")?,
        "unsubscribed",
        "legacy_provider",
        Some("reader_opt_out"),
    )
}

/// Erasure retains only the keyed address tombstone needed to block future mail.
pub async fn erase_record(tx: &mut Tx<'_>, sub: &Value, version: u64) -> Res<()> {
    let id = req_str(sub, "id")?;
    let purge=tx.env.d1("DB")?.prepare("DELETE FROM newsman_records WHERE kind IN ('open','click') AND json_extract(body,'$.subscriber_id')=?").bind(&[id.into()])?;
    tx.before_writes(purge);
    for event in ["accepted", "confirmed"] {
        tx.delete("publisher_event", &format!("{event}_{id}"))?;
    }
    let email = sub["email"].as_str().and_then(email_key);
    for (kind, field) in [
        ("consent_event", "object_id"),
        ("mail_queue", "subscriber_id"),
        ("historical_consent", "subscriber_id"),
    ] {
        for item in tx.list(kind).await? {
            let matches_address = kind == "historical_consent"
                && email.is_some()
                && item["email"].as_str().and_then(email_key) == email;
            if item[field] == id || matches_address {
                tx.delete(kind, req_str(&item, "id")?)?;
            }
        }
    }
    if local(tx.env) && email.is_some() {
        for captured in tx.list("capture").await? {
            if captured["to"].as_str().and_then(email_key) == email {
                tx.delete("capture", req_str(&captured, "id")?)?;
            }
        }
    }
    for receipt in tx.list("receipt").await? {
        if receipt["result"]["id"] == id && receipt["result"]["email"].is_string() {
            if let Some(key) = receipt["id"].as_str() {
                tx.delete("receipt", key)?;
            }
        }
    }
    let digest = match sub["address_digest"].as_str() {
        Some(v) => v.to_owned(),
        None => address_digest(
            &proof_secret(tx.env)?,
            email
                .as_deref()
                .ok_or_else(|| AppError::invalid("Missing address key"))?,
        ),
    };
    persist_subscriber(
        tx,
        &json!({"id":id,"version":version,"status":"erased","tags":[],"first_touch":{},"address_digest":digest}),
    )
}

fn check_inbox() -> Value {
    json!({"outcome":"check_inbox","next_path":"/subscribe/#check-inbox"})
}

pub(crate) async fn signup(
    tx: &mut Tx<'_>,
    a: &Value,
    resend: bool,
    publisher: bool,
) -> Res<Value> {
    let email = email_key(req_str(a, "email")?)
        .ok_or_else(|| AppError::invalid("A valid email address is required"))?;
    if !crate::email_login::pilot_permitted(tx.env, &email) {
        return Ok(check_inbox());
    }
    let entry = lookup(tx, &email).await?;
    if resend && entry.is_none() {
        return Ok(check_inbox());
    }
    let mut sub = entry.clone().unwrap_or_else(|| new_subscriber(&email));
    if !(sub["status"] == "pending" || sub["status"] == "unsubscribed")
        || (resend && sub["status"] == "unsubscribed" && sub["challenge_nonce"].is_null())
    {
        return Ok(check_inbox());
    }
    let t = epoch();
    if t - sub["last_challenge_at"].as_i64().unwrap_or(0) < RESEND_SECONDS {
        return Ok(check_inbox());
    }
    let day = t / 86400;
    let count = if sub["challenge_day"].as_i64() == Some(day) {
        sub["challenge_count"].as_i64().unwrap_or(0)
    } else {
        0
    };
    if count >= 5 {
        return Ok(check_inbox());
    }
    let id = req_str(&sub, "id")?.to_owned();
    if entry.is_none() {
        sub["first_touch"] = attribution(&a["campaign"]);
        if publisher {
            sub["publisher_signup_at"] = json!(t);
            sub["publisher_signup_id"] = a["signup_id"].clone();
            crate::publisher::record_event(tx, &sub, "accepted")?;
        }
        consent_event(tx, &id, "signup_pending", "reader", None)?;
    } else {
        increment(&mut sub);
    }
    if reminder_enabled(tx.env)
        && sub["status"] == "pending"
        && sub["reminder_sent"] != true
        && sub["reminder_due_s"].is_null()
    {
        sub["reminder_due_s"] = json!(t + reminder_delay(tx.env));
    }
    queue_confirmation(tx, &mut sub, t, count + 1, false).await?;
    Ok(check_inbox())
}

/// Seconds after a new pending signup before its single confirmation reminder.
/// `CONFIRMATION_REMINDER_DELAY_HOURS` accepts a whole number of hours from 1 to 720.
/// An unset, blank or invalid value keeps the 48-hour default.
fn reminder_delay(env: &Env) -> i64 {
    let hours = conf(env, "CONFIRMATION_REMINDER_DELAY_HOURS")
        .and_then(|v| v.trim().parse::<i64>().ok())
        .filter(|h| (1..=MAX_REMINDER_DELAY_HOURS).contains(h))
        .unwrap_or(DEFAULT_REMINDER_DELAY_HOURS);
    hours * 3600
}

fn reminder_enabled(env: &Env) -> bool {
    conf(env, "CONFIRMATION_REMINDER_ENABLED").as_deref() == Some("true")
}

async fn queue_confirmation(
    tx: &mut Tx<'_>,
    sub: &mut Value,
    t: i64,
    count: i64,
    reminder: bool,
) -> Res<()> {
    let settings = crate::editorial::settings(tx).await?;
    let id = req_str(sub, "id")?.to_owned();
    let nonce = uid("c");
    sub["challenge_nonce"] = json!(nonce);
    sub["challenge_until"] = json!(t + PROOF_TTL_SECONDS);
    sub["last_challenge_at"] = json!(t);
    sub["challenge_day"] = json!(t / 86400);
    sub["challenge_count"] = json!(count);
    sub["consent_version"] = settings["consent_version"].clone();
    persist_subscriber(tx, sub)?;
    let token = proof(&proof_secret(tx.env)?, "join", &id, &nonce);
    let origin = req_str(&settings, "public_origin")?.trim_end_matches('/');
    let link = format!("{origin}/confirm/{token}");
    let publication = settings["publication_name"]
        .as_str()
        .unwrap_or("this mailing list");
    let message = format!(
        "Confirm your subscription to {publication} by opening this link and choosing Confirm.\n\n{link}"
    );
    let body = crate::reader_pages::confirmation_email(tx.env, publication, &link);
    let q = uid("mail");
    let subject = if reminder {
        format!("Reminder to confirm your subscription to {publication}")
    } else {
        format!("Confirm your subscription to {publication}")
    };
    tx.put("mail_queue",&q,json!({"id":q,"kind":"confirmation","subscriber_id":id,"nonce":nonce,"state":"queued","version":1,
        "created_at":now(),"subject":subject,"text":message,"html":body}))?;
    Ok(())
}

pub async fn reminders(env: &Env) -> Res<()> {
    if !reminder_enabled(env) {
        return Ok(());
    }
    let mut tx = Tx::begin(env, Actor::system()).await?;
    let t = epoch();
    let due = crate::delivery::records(&tx,
        "SELECT body FROM newsman_records WHERE kind='subscriber' AND json_extract(body,'$.reminder_due_s') <= ? ORDER BY json_extract(body,'$.reminder_due_s'),id LIMIT 16",
        &[(t as f64).into()]).await?;
    for mut sub in due {
        sub.as_object_mut().unwrap().remove("reminder_due_s");
        increment(&mut sub);
        if sub["status"] == "pending"
            && sub["reminder_sent"] != true
            && sub["challenge_nonce"].is_string()
            && sub["email"]
                .as_str()
                .is_some_and(|email| crate::email_login::pilot_permitted(env, email))
        {
            sub["reminder_sent"] = json!(true);
            queue_confirmation(&mut tx, &mut sub, t, 1, true).await?;
        } else {
            persist_subscriber(&mut tx, &sub)?;
        }
    }
    tx.commit().await
}

async fn consume(tx: &mut Tx<'_>, a: &Value, join: bool) -> Res<Value> {
    let secret = proof_secret(tx.env)?;
    let token = req_str(a, "token")?;
    let Some((id, nonce)) = verify_proof(&secret, if join { "join" } else { "leave" }, token)
    else {
        return Ok(json!({"outcome":"expired"}));
    };
    let Some(mut sub) = tx.get("subscriber", id).await? else {
        return Ok(json!({"outcome":"expired"}));
    };
    if join {
        if sub["status"] == "active" && sub["last_used_nonce"] == nonce {
            return Ok(json!({"outcome":"already_handled","next_path":"/confirmed/"}));
        }
        if sub["challenge_nonce"] != nonce
            || epoch() >= sub["challenge_until"].as_i64().unwrap_or(0)
            || !(sub["status"] == "pending" || sub["status"] == "unsubscribed")
        {
            return Ok(json!({"outcome":"expired"}));
        }
        let first = sub["first_confirmation_recorded"] != true;
        if first {
            crate::publisher::record_event(tx, &sub, "confirmed")?;
            sub["confirmed_at"] = json!(now());
            sub["first_confirmation_recorded"] = json!(true);
        }
        sub["last_opt_in_s"] = json!(epoch());
        sub["consent_epoch"] = json!(sub["consent_epoch"].as_u64().unwrap_or(0) + 1);
        sub["last_used_nonce"] = json!(nonce);
        sub["status"] = json!("active");
        sub["evidence_kind"] = json!("double_opt_in");
        sub.as_object_mut().unwrap().remove("suppression_reason");
        clear_challenge(&mut sub);
        increment(&mut sub);
        persist_subscriber(tx, &sub)?;
        consent_event(
            tx,
            id,
            if first {
                "first_confirmed"
            } else {
                "reconfirmed"
            },
            "reader",
            None,
        )?;
        let queued = first && crate::welcome::enqueue(tx, id).await?;
        Ok(
            json!({"outcome":"confirmed","next_path":if queued {"/confirmed/?issue=queued"} else {"/confirmed/"}}),
        )
    } else {
        if matches!(
            sub["status"].as_str(),
            Some("erased" | "suppressed" | "unsubscribed" | "held" | "test_only")
        ) {
            return Ok(json!({"outcome":"unsubscribed"}));
        }
        // Previously delivered messages can always opt out their recipient.
        if nonce
            .parse::<u64>()
            .ok()
            .is_none_or(|n| n > sub["consent_epoch"].as_u64().unwrap_or(1))
        {
            return Ok(json!({"outcome":"expired"}));
        }
        sub["status"] = json!("unsubscribed");
        sub["suppression_reason"] = json!("reader_opt_out");
        clear_challenge(&mut sub);
        increment(&mut sub);
        persist_subscriber(tx, &sub)?;
        consent_event(tx, id, "unsubscribed", "reader", None)?;
        Ok(json!({"outcome":"unsubscribed"}))
    }
}

pub(crate) fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

async fn sunset_apply(tx: &mut Tx<'_>, args: &Value) -> Res<Value> {
    let ids: BTreeSet<&str> = args["ids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if ids.is_empty() {
        return Err(AppError::invalid("Select at least one reader to sunset."));
    }
    let profiles = crate::engagement::Profiles::load(tx, None).await?;
    let (mut applied, mut skipped) = (Vec::new(), Vec::new());
    for id in ids {
        let Some(mut sub) = tx.get("subscriber", id).await? else {
            skipped.push(id);
            continue;
        };
        if !eligible(&sub) || profiles.for_reader(id)["status"] != "sunset_eligible" {
            skipped.push(id);
            continue;
        }
        // Observation inserts do not compete for the publication revision. Recheck them in
        // the very same SQLite batch that suppresses the selected reader.
        let guard=tx.env.d1("DB")?.prepare("UPDATE newsman_state SET revision=-1 WHERE id=1 AND EXISTS
          (SELECT 1 FROM newsman_observations e JOIN newsman_tracked_deliveries d ON d.attempt_id=e.attempt_id
           WHERE e.reader_id=?1 AND e.classification='verified' AND julianday(e.at)>=julianday(?2))")
          .bind(&[id.into(),profiles.cutoff.as_str().into()])?;
        tx.before_writes(guard);
        sub["status"] = json!("suppressed");
        sub["suppression_reason"] = json!("inactivity");
        increment(&mut sub);
        clear_challenge(&mut sub);
        persist_subscriber(tx, &sub)?;
        consent_event(
            tx,
            id,
            "suppressed",
            "operator",
            Some("Reviewed inactivity sunset"),
        )?;
        applied.push(id);
    }
    Ok(json!({"applied":applied,"skipped":skipped}))
}

pub async fn run(tx: &mut Tx<'_>, name: &str, a: &Value) -> Res<Value> {
    match name {
        "reader_info" => {
            let s = crate::editorial::settings(tx).await?;
            let mut r = json!({"publication_name":s["publication_name"],"public_origin":s["public_origin"],"consent_version":s["consent_version"]});
            for k in ["archive_url", "feed_url", "next_issue_at"] {
                if !s[k].is_null() {
                    r[k] = s[k].clone();
                } else if matches!(k, "archive_url" | "feed_url") {
                    if let Some(dest) = conf(tx.env, &k.to_ascii_uppercase())
                        .and_then(|u| url::Url::parse(&u).ok())
                        .filter(|u| u.scheme() == "https")
                    {
                        r[k] = json!(dest.as_str());
                    }
                }
            }
            Ok(r)
        }
        "reader_subscribe" | "reader_resend" => signup(tx, a, name == "reader_resend", false).await,
        "reader_confirm" | "reader_unsubscribe" => consume(tx, a, name == "reader_confirm").await,
        "subscribers_list" | "segment_preview" => {
            let search = a["search"].as_str().unwrap_or("").trim().to_lowercase();
            let profiles = crate::engagement::Profiles::for_filter(tx, &a["filter"]).await?;
            let docs = tx
                .list("subscriber")
                .await?
                .into_iter()
                .map(|mut sub| {
                    if let Some(p) = &profiles {
                        p.attach(&mut sub);
                    }
                    sub
                })
                .filter(|s| {
                    matches(s, &a["filter"])
                        && (search.is_empty()
                            || s["email"]
                                .as_str()
                                .is_some_and(|v| v.to_lowercase().contains(&search))
                            || s["id"].as_str().is_some_and(|v| v == search))
                })
                .map(|s| public_subscriber(&s))
                .collect::<Vec<_>>();
            let count = docs.len();
            let mut out = page_values(docs, a)?;
            if name == "segment_preview" {
                out["estimated"] = json!(count);
            }
            Ok(out)
        }
        "subscriber_get" => {
            let id = req_str(a, "id")?;
            let mut sub = tx.require("subscriber", id).await?;
            crate::engagement::Profiles::load(tx, Some(id))
                .await?
                .attach(&mut sub);
            Ok(public_subscriber(&sub))
        }
        "sunset_apply" => sunset_apply(tx, a).await,
        "subscriber_history" => {
            let id = req_str(a, "id")?;
            tx.require("subscriber", id).await?;
            page_values(
                tx.list("consent_event")
                    .await?
                    .into_iter()
                    .filter(|v| v["object_id"] == id)
                    .collect(),
                a,
            )
        }
        "subscriber_tags_set" | "subscriber_suppress" | "subscriber_erase" => {
            let id = req_str(a, "id")?;
            let mut sub = tx.require("subscriber", id).await?;
            expect_version(&sub, a)?;
            if sub["status"] == "erased" {
                return Err(AppError::new("not_found", "Subscriber was erased", 404));
            }
            increment(&mut sub);
            if name == "subscriber_erase" {
                erase_record(tx, &sub, sub["version"].as_u64().unwrap_or(1)).await?;
                return Ok(json!({"id":id,"version":sub["version"]}));
            }
            if name == "subscriber_tags_set" {
                let tags: BTreeSet<&str> = a["tags"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                sub["tags"] = json!(tags);
            } else {
                sub["status"] = json!("suppressed");
                if sub["suppression_reason"] != "complaint"
                    && sub["suppression_reason"] != "hard_bounce"
                {
                    sub["suppression_reason"] = json!("administrative");
                }
                clear_challenge(&mut sub);
                consent_event(tx, id, "suppressed", "operator", a["reason"].as_str())?;
            }
            persist_subscriber(tx, &sub)?;
            Ok(public_subscriber(&sub))
        }
        "segments_list" => page_values(tx.list("segment").await?, a),
        "segment_create" | "segment_update" | "segment_delete" => {
            let id = if name == "segment_create" {
                uid("seg")
            } else {
                req_str(a, "id")?.to_owned()
            };
            let version = if name == "segment_create" {
                1
            } else {
                let s = tx.require("segment", &id).await?;
                expect_version(&s, a)?;
                s["version"].as_u64().unwrap_or(0) + 1
            };
            if name == "segment_delete" {
                tx.delete("segment", &id)?;
                return Ok(json!({"id":id,"version":version}));
            }
            let doc = json!({"id":id,"version":version,"name":a["name"],"filter":a["filter"]});
            tx.put("segment", &id, doc.clone())?;
            Ok(doc)
        }
        _ => Err(AppError::new("not_found", "Unknown audience action", 404)),
    }
}

fn redirect(path: &str) -> Res<Response> {
    let mut r = Response::empty()?.with_status(303);
    r.headers_mut().set("Location", path)?;
    r.headers_mut().set("Cache-Control", "no-store")?;
    Ok(r)
}

pub async fn http(mut req: Request, env: &Env) -> Res<Response> {
    let url = req.url()?;
    let path = url.path().trim_end_matches('/');
    let method = req.method();
    let ip = req
        .headers()
        .get("CF-Connecting-IP")?
        .unwrap_or_else(|| "direct".into());
    let info = crate::execute_reader(env, "reader_info", json!({}), &ip).await?;
    let title = info["publication_name"].as_str().unwrap_or("Mailing list");
    let page = |heading: &str, lead: &str, action: &str| {
        crate::reader_pages::page(env, &info, heading, lead, action)
    };
    if method == Method::Get && path == "/subscribe" {
        let tagged = attribution(
            &url.query_pairs()
                .into_owned()
                .map(|(k, v)| (k, json!(v)))
                .collect::<serde_json::Map<_, _>>()
                .into(),
        );
        let inputs = tagged
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| {
                format!(
                    "<input type=\"hidden\" name=\"{}\" value=\"{}\">",
                    escape(k),
                    escape(v.as_str().unwrap_or(""))
                )
            })
            .collect::<String>();
        return crate::form_with_origin(page(
            "Subscribe by email.",
            &format!(
                "Enter your email to receive {title}. Then check your inbox for a confirmation link."
            ),
            &format!(
                r#"<form id="check-inbox" action="/api/newsletter/subscribe" method="post"><label>Email address<input type="email" name="email" autocomplete="email" maxlength="254" required></label>{inputs}<button>Subscribe</button></form>"#
            ),
        )?);
    }
    if method == Method::Get && path == "/confirmed" {
        let queued = url
            .query_pairs()
            .any(|(k, v)| k == "issue" && v == "queued");
        let lead = if queued {
            "This week’s issue is on its way to your inbox.".to_owned()
        } else {
            format!("You’ll receive the next issue of {title} in your inbox.")
        };
        return page("You’re subscribed.", &lead, "");
    }
    let scope = if let Some(token) = path.strip_prefix("/confirm/") {
        Some(("reader_confirm", token))
    } else {
        path.strip_prefix("/unsubscribe/")
            .map(|t| ("reader_unsubscribe", t))
    };
    if let Some((name, token)) = scope {
        if token.len() > 1024 || token.is_empty() {
            return Err(AppError::invalid("Invalid reader proof"));
        }
        if method == Method::Get {
            return if name == "reader_confirm" {
                page(
                    "Confirm your email.",
                    &format!("One more step to receive {title} in your inbox."),
                    r#"<form method="post"><button>Confirm my email</button></form>"#,
                )
            } else {
                page(
                    "Unsubscribe?",
                    &format!("Choose unsubscribe to stop receiving {title} at this address."),
                    r#"<form method="post"><button>Unsubscribe</button></form>"#,
                )
            };
        }
        if method == Method::Post {
            let out = crate::execute_reader(env, name, json!({"token":token}), &ip).await?;
            if out["outcome"] == "expired" && name == "reader_unsubscribe" {
                return Ok(page(
                    "This link is unavailable.",
                    "Open the unsubscribe link in an email you received from this publication.",
                    "",
                )?
                .with_status(410));
            }
            if out["outcome"] == "expired" {
                return Ok(page(
                    "This link has expired.",
                    "Enter your email again to get a fresh confirmation link.",
                    r#"<p class="action"><a class="button" href="/subscribe/">Request a new link</a></p>"#,
                )?
                .with_status(410));
            }
            if name == "reader_confirm" {
                return redirect(out["next_path"].as_str().unwrap_or("/confirmed/"));
            }
            return page(
                "You’re unsubscribed.",
                &format!("You’ll no longer receive emails from {title}."),
                "",
            );
        }
    }
    if method == Method::Post
        && (path == "/api/newsletter/subscribe" || path == "/api/newsletter/resend")
    {
        let origin = req.headers().get("Origin")?;
        if origin
            .is_some_and(|o| o != url.origin().ascii_serialization() && info["public_origin"] != o)
        {
            return Err(AppError::new(
                "permission_denied",
                "Cross-origin form is unavailable",
                403,
            ));
        }
        let bytes = crate::bounded_body(&mut req, 8192).await?;
        let fields: Value = url::form_urlencoded::parse(&bytes)
            .into_owned()
            .map(|(k, v)| (k, json!(v)))
            .collect::<serde_json::Map<_, _>>()
            .into();
        let name = if path.ends_with("resend") {
            "reader_resend"
        } else {
            "reader_subscribe"
        };
        let mut input = json!({"email":fields["email"]});
        if name == "reader_subscribe" {
            input["campaign"] = attribution(&fields);
        }
        crate::execute_reader(env, name, input, &ip).await?;
        return redirect("/subscribe/#check-inbox");
    }
    Err(AppError::new(
        "method_not_allowed",
        "Unsupported reader method",
        405,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_proof_purposes() {
        let secret = "long-local-test-secret";
        let p = proof(secret, "join", "sub_one", "nonce");
        assert_eq!(verify_proof(secret, "join", &p), Some(("sub_one", "nonce")));
        assert_eq!(verify_proof(secret, "leave", &p), None);
        assert_eq!(verify_proof("different", "join", &p), None);
    }
    #[test]
    fn address_and_segment() {
        assert_eq!(
            email_key(" A+b@Example.ORG "),
            Some("A+b@example.org".into())
        );
        assert!(email_key("bad@@example.org").is_none());
        let s = json!({"status":"active","email":"x@example.test","tags":["member"],"confirmed_at":"2020-01-02T00:00:00Z"});
        assert!(eligible(&s));
        assert!(matches(
            &s,
            &json!({"tags_all":["member"],"confirmed_since":"2020-01-01T19:00:00-05:00"})
        ));
        assert!(!matches(
            &s,
            &json!({"confirmed_before":"2020-01-02T00:00:00Z"})
        ));
    }
}
