//! Server-to-server adapter for a publication's existing signup and conversion service.
use crate::{
    audience,
    core::{Actor, AppError, Res, Tx, conf, req_str, sha256},
};
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use worker::{Env, Method, Request, Response};

const BATCH: usize = 32;

/// A measurement reference is absent, a canonical hyphenated UUID, or a 1–32 digit
/// advertising lead id such as a Meta `leadgen_id` (`^[0-9]{1,32}$`).
fn valid_signup_reference(value: &Value) -> bool {
    value.is_null() || value.as_str().is_some_and(valid_signup_id)
}

fn valid_signup_id(value: &str) -> bool {
    hyphenated_uuid(value) || numeric_lead_id(value)
}

fn hyphenated_uuid(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|id| id.hyphenated().to_string() == value)
}

fn numeric_lead_id(value: &str) -> bool {
    !value.is_empty() && value.len() <= 32 && value.bytes().all(|byte| byte.is_ascii_digit())
}

pub fn record_event(tx: &mut Tx<'_>, sub: &Value, event: &str) -> Res<()> {
    let Some(created) = sub["publisher_signup_at"].as_i64() else {
        return Ok(());
    };
    let subscriber = req_str(sub, "id")?;
    let reference = sub["publisher_signup_id"].as_str();
    if event == "accepted" && reference.is_none() {
        return Ok(());
    }
    let id = format!("{event}_{subscriber}");
    let hash = reference
        .filter(|_| event == "confirmed")
        .and_then(|_| sub["email"].as_str())
        .map(|email| sha256(email.trim().to_lowercase().as_bytes()));
    tx.put(
        "publisher_event",
        &id,
        json!({"id":id,"type":event,"subscriber":subscriber,"signup_id":reference,
        "email_hash":hash,"campaign":if event == "accepted" { &sub["first_touch"] } else { &Value::Null },"created":created,"at":chrono::Utc::now().timestamp()}),
    )
}

async fn accept(tx: &mut Tx<'_>, input: &Value) -> Res<Value> {
    let email = audience::email_key(req_str(input, "email")?)
        .ok_or_else(|| AppError::invalid("Invalid email"))?;
    if !valid_signup_reference(&input["signup_id"]) {
        return Err(AppError::invalid("Invalid signup reference"));
    }
    let reference = input["signup_id"].as_str();
    let prior = audience::lookup(tx, &email).await?;
    if prior.as_ref().is_none_or(|s| {
        matches!(s["status"].as_str(), Some("pending" | "unsubscribed"))
            && (s["challenge_nonce"].is_null()
                || s["challenge_until"].as_i64().unwrap_or(0) <= chrono::Utc::now().timestamp())
    }) {
        audience::signup(tx, input, false, true).await?;
    }
    let sub = audience::lookup(tx, &email).await?;
    let receipt = sub
        .as_ref()
        .filter(|s| {
            reference.is_some()
                && s["publisher_signup_id"] == input["signup_id"]
                && s["publisher_signup_at"].is_i64()
                && matches!(s["status"].as_str(), Some("pending" | "active"))
        })
        .map(|s| json!({"id":s["id"],"created":s["publisher_signup_at"]}));
    Ok(json!({"accepted":true,"receipt":receipt}))
}

pub async fn http(mut req: Request, env: &Env) -> Res<Response> {
    let secret = conf(env, "PUBLISHER_INTEGRATION_KEY")
        .filter(|s| s.len() >= 32)
        .ok_or_else(|| AppError::new("not_found", "Integration unavailable", 404))?;
    let supplied = req.headers().get("Authorization")?.unwrap_or_default();
    if !bool::from(
        sha256(secret.as_bytes())
            .as_bytes()
            .ct_eq(sha256(supplied.strip_prefix("Bearer ").unwrap_or("").as_bytes()).as_bytes()),
    ) {
        return Err(AppError::new(
            "permission_denied",
            "Invalid publisher credential",
            403,
        ));
    }
    let path = req.path();
    let input = if req.method() == Method::Post {
        serde_json::from_slice(&crate::bounded_body(&mut req, 8192).await?)?
    } else {
        Value::Null
    };
    for attempt in 0..4 {
        let mut tx = Tx::begin(env, Actor::system()).await?;
        let result = match (req.method(), path.as_str()) {
            (Method::Post, "/integrations/publisher/subscribe") => accept(&mut tx, &input).await?,
            (Method::Get, "/integrations/publisher/events") => {
                json!({"items":tx.page("publisher_event","",BATCH).await?})
            }
            (Method::Post, "/integrations/publisher/ack") => {
                let ids = input["ids"]
                    .as_array()
                    .filter(|a| a.len() <= BATCH)
                    .ok_or_else(|| AppError::invalid("Invalid acknowledgement batch"))?;
                for id in ids {
                    let id = id
                        .as_str()
                        .filter(|s| {
                            s.strip_prefix("accepted_sub_")
                                .or_else(|| s.strip_prefix("confirmed_sub_"))
                                .is_some_and(|s| {
                                    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
                                })
                        })
                        .ok_or_else(|| AppError::invalid("Invalid confirmation ID"))?;
                    tx.delete("publisher_event", id)?;
                }
                json!({"acknowledged":ids.len()})
            }
            (Method::Post, "/integrations/publisher/opt-out") => {
                audience::legacy_opt_out(
                    &mut tx,
                    req_str(&input, "email")?,
                    input["at"]
                        .as_i64()
                        .ok_or_else(|| AppError::invalid("Missing opt-out time"))?,
                )
                .await?;
                json!({"accepted":true})
            }
            _ => return Err(AppError::new("not_found", "Unknown publisher route", 404)),
        };
        match tx.commit().await {
            Err(e) if e.code == "concurrent_update" && attempt < 3 => continue,
            other => other?,
        };
        return Ok(Response::from_json(&result)?);
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signup_reference_accepts_uuid_numeric_lead_and_null() {
        let uuid = "550e8400-e29b-41d4-a716-446655440000";
        assert!(valid_signup_reference(&Value::Null));
        assert!(valid_signup_reference(&json!(uuid)));
        assert!(valid_signup_reference(&json!("1819482482687440")));
        assert!(valid_signup_reference(&json!("0")));
        assert!(valid_signup_reference(&json!("001819482482687440")));
        let max = "9".repeat(32);
        assert!(valid_signup_reference(&json!(max)));
    }

    #[test]
    fn signup_reference_rejects_malformed_values() {
        for value in [
            "",
            "not-a-lead",
            "lead_1819482482687440",
            "1819482482687440 ",
            " 1819482482687440",
            "1819482482687440\n",
            "1819482482687440\t",
            "1819482482687440\u{0001}",
            "12a",
            "1.0",
            "+1819482482687440",
            "-1",
            "1e10",
            "\u{0661}",
            "550E8400-E29B-41D4-A716-446655440000",
            "550e8400e29b41d4a716446655440000",
            "{550e8400-e29b-41d4-a716-446655440000}",
            "urn:uuid:550e8400-e29b-41d4-a716-446655440000",
            "550e8400-e29b-41d4-a716-446655440000 ",
        ] {
            assert!(!valid_signup_reference(&json!(value)), "{value:?}");
        }
        let too_long = "1".repeat(33);
        assert!(!valid_signup_reference(&json!(too_long)));
        assert!(!valid_signup_reference(&json!(1819482482687440_u64)));
        assert!(!valid_signup_reference(&json!(true)));
        assert!(!valid_signup_reference(&json!(["1819482482687440"])));
        assert!(!valid_signup_reference(&json!({"id": "1819482482687440"})));
    }
}
