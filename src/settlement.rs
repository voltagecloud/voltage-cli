//! Settle an accepted hold receive: check what Voltage issued, encrypt the preimage to the
//! issued key as a compact JWE v1, and keep the exact request so a retry sends identical bytes.
//!
//! Nothing here prints, logs, or stores the preimage. The HTTP body carries only a fresh
//! operation `id` and the ciphertext, which only Voltage's settlement key can open.

use crate::{
    Error, Result,
    config::{new_private, private_dir, read_private},
    preimage::Preimage,
};
use jose_rs::{JoseHeader, JweAlgorithm, JweEncryption, jwe::compact, jwk};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{io::Write, path::Path};
use uuid::Uuid;
use zeroize::Zeroizing;

/// Where retained requests live, below the private configuration directory.
const RETAINED_DIR: &str = "settlements";
/// Seconds the signed deadline must still be away for a new settlement, which leaves time for
/// queuing and network delay. A replay is judged against the deadline alone.
pub const MARGIN_SECONDS: u64 = 60;

/// The UUIDs a settlement binds, from the request path and the caller's scope.
pub struct Binding {
    pub organization_id: Uuid,
    pub environment_id: Uuid,
    pub payment_id: Uuid,
    /// `--wallet`, when the caller named one.
    pub wallet_id: Option<Uuid>,
}

/// What Voltage issued with the receive, checked against the local preimage and the clock.
#[derive(Debug)]
pub struct Terms {
    pub wallet_id: Uuid,
    pub payment_hash: String,
    pub key_id: Uuid,
    /// The issued base64 DER SubjectPublicKeyInfo of an RSA-3072 key.
    public_key: String,
    /// The signed invoice deadline in Unix seconds.
    pub expires_at: u64,
}

/// The encrypted JSON object without its preimage, in field order.
#[derive(Serialize)]
struct Context {
    organization_id: Uuid,
    environment_id: Uuid,
    wallet_id: Uuid,
    payment_id: Uuid,
    operation: &'static str,
    operation_id: Uuid,
    payment_hash: String,
    key_id: Uuid,
    operation_expires_at: u64,
}

fn text<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.get(name).and_then(Value::as_str)
}

fn uuid(value: &Value, name: &str) -> Option<Uuid> {
    text(value, name)
        .and_then(|id| id.parse::<Uuid>().ok())
        .filter(|id| !id.is_nil())
}

fn refuse(what: &str) -> Error {
    Error::usage(format!("Not settling: {what}")).with_hint(
        "Read the payment with `voltage payments get PAYMENT_ID`, and settle only a hold that was accepted.",
    )
}

/// Unix seconds of a strict RFC 3339 UTC timestamp with whole seconds, such as
/// `2026-12-21T17:24:27Z`. Anything looser could differ from the signed deadline.
pub fn parse_deadline(text: &str) -> Option<u64> {
    let shape = b"dddd-dd-ddTdd:dd:ddZ";
    let fits = text.len() == shape.len()
        && text.bytes().zip(shape).all(|(byte, kind)| match kind {
            b'd' => byte.is_ascii_digit(),
            _ => byte == *kind,
        });
    let spans = [(0, 4), (5, 7), (8, 10), (11, 13), (14, 16), (17, 19)];
    let fields: Vec<i64> = spans
        .iter()
        .map(|&(from, to)| fits.then(|| text[from..to].parse().ok()).flatten())
        .collect::<Option<_>>()?;
    let [year, month, day, hour, minute, second] = fields[..] else {
        return None;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let months = [
        31,
        28 + i64::from(leap),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let length = months[(month.clamp(1, 12) - 1) as usize];
    let within = [
        (year, 1970..=9999),
        (month, 1..=12),
        (day, 1..=length),
        (hour, 0..=23),
        (minute, 0..=59),
        (second, 0..=59),
    ];
    if !within.iter().all(|(value, range)| range.contains(value)) {
        return None;
    }
    // Days since 1970-01-01, counting March as the first month so the leap day ends the year.
    let shifted = year - i64::from(month <= 2);
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = shifted % 400 * 365 + shifted % 400 / 4 - shifted % 400 / 100 + day_of_year;
    let days = shifted / 400 * 146_097 + day_of_era - 719_468;
    u64::try_from(((days * 24 + hour) * 60 + minute) * 60 + second).ok()
}

/// Check a payment read against the local preimage hash, the scope, and the issued key. `now`
/// is Unix time; `replay` judges the deadline alone, without the safety margin.
pub fn terms(
    payment: &Value,
    binding: &Binding,
    payment_hash: &str,
    now: u64,
    replay: bool,
) -> Result<Terms> {
    if uuid(payment, "id") != Some(binding.payment_id) {
        return Err(refuse("the payment read does not carry the requested ID"));
    }
    for (name, expected) in [
        ("organization_id", binding.organization_id),
        ("environment_id", binding.environment_id),
    ] {
        if payment.get(name).is_some() && uuid(payment, name) != Some(expected) {
            return Err(refuse(&format!(
                "the payment's {name} is outside the selected scope"
            )));
        }
    }
    let wallet_id =
        uuid(payment, "wallet_id").ok_or_else(|| refuse("the payment names no wallet"))?;
    if binding.wallet_id.is_some_and(|wallet| wallet != wallet_id) {
        return Err(refuse(
            "the payment belongs to a different wallet than --wallet",
        ));
    }
    if text(payment, "type") != Some("bolt11hold") || text(payment, "direction") != Some("receive")
    {
        return Err(refuse("this is not a hold receive"));
    }
    if text(payment, "status") != Some("receiving") {
        return Err(refuse("the hold is no longer open to settlement"));
    }
    let data = payment.get("data").unwrap_or(&Value::Null);
    if text(data, "payment_hash") != Some(payment_hash) {
        return Err(refuse(
            "the preimage file does not match this payment's hash",
        ));
    }
    let key = data.get("settlement_key").unwrap_or(&Value::Null);
    let supported = text(key, "key_spec") == Some("rsa_3072_spki")
        && text(key, "purpose") == Some("decryption")
        && text(key, "envelope_format") == Some("jwe_compact_v1")
        && key.get("envelope_version").and_then(Value::as_u64) == Some(1);
    let (Some(key_id), Some(public_key), true) =
        (uuid(key, "key_id"), text(key, "public_key"), supported)
    else {
        return Err(refuse("the payment has no supported settlement key"));
    };
    let expires_at = text(data, "expires_at")
        .and_then(parse_deadline)
        .ok_or_else(|| refuse("the payment has no valid signed expiry"))?;
    let margin = if replay { 0 } else { MARGIN_SECONDS };
    if now.saturating_add(margin) >= expires_at {
        return Err(refuse(
            "the signed expiry is too close or has passed; cancel the hold instead",
        ));
    }
    Ok(Terms {
        wallet_id,
        payment_hash: payment_hash.to_owned(),
        key_id,
        public_key: public_key.to_owned(),
        expires_at,
    })
}

/// A webhook delivery that Voltage recorded as the hold's acceptance: a `receive` event named
/// `detected` whose data is this very payment. The payment's own status cannot tell an open
/// hold from an accepted one.
pub fn check_acceptance(
    delivery: &Value,
    ids: (Uuid, Uuid),
    binding: &Binding,
    terms: &Terms,
) -> Result<()> {
    let (delivery_id, webhook_id) = ids;
    let payload = delivery.get("payload").unwrap_or(&Value::Null);
    let detail = payload.get("detail").unwrap_or(&Value::Null);
    let data = detail.get("data").unwrap_or(&Value::Null);
    let payment = data.get("data").unwrap_or(&Value::Null);
    let proven = uuid(delivery, "id") == Some(delivery_id)
        && uuid(delivery, "webhook_id") == Some(webhook_id)
        && text(payload, "type") == Some("receive")
        && text(detail, "event") == Some("detected")
        && uuid(data, "id") == Some(binding.payment_id)
        && uuid(data, "wallet_id") == Some(terms.wallet_id)
        && text(data, "type") == Some("bolt11hold")
        && text(payment, "payment_hash") == Some(terms.payment_hash.as_str());
    if proven {
        Ok(())
    } else {
        Err(refuse(
            "the delivery is not this hold's `detected` receive event, so acceptance is unproven",
        ))
    }
}

/// Encrypt the settlement for `terms` as a compact JWE v1 string.
pub fn seal(
    binding: &Binding,
    terms: &Terms,
    operation_id: Uuid,
    preimage: &Preimage,
) -> Result<String> {
    let refused = |what| Error::usage(format!("The issued settlement key is {what}"));
    let lines: Vec<_> = terms
        .public_key
        .as_bytes()
        .chunks(64)
        .map(String::from_utf8_lossy)
        .collect();
    let pem = format!(
        "-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----\n",
        lines.join("\n")
    );
    let mut key = jwk::jwk_from_spki_pem(&pem).map_err(|_| refused("not a valid public key"))?;
    // 3072 bits is 384 bytes, 512 characters of unpadded base64url.
    if key.kty != "RSA" || key.n.as_deref().map(str::len) != Some(512) {
        return Err(refused("not an RSA-3072 key"));
    }
    key.alg = Some("RSA-OAEP-256".to_owned());
    let mut object = serde_json::to_value(Context {
        organization_id: binding.organization_id,
        environment_id: binding.environment_id,
        wallet_id: terms.wallet_id,
        payment_id: binding.payment_id,
        operation: "settle",
        operation_id,
        payment_hash: terms.payment_hash.clone(),
        key_id: terms.key_id,
        operation_expires_at: terms.expires_at,
    })?;
    object["preimage"] = Value::from(preimage.hex().as_str());
    let plaintext = Zeroizing::new(serde_json::to_vec(&object)?);
    let mut header = JoseHeader::for_jwe(JweAlgorithm::RsaOaep256, JweEncryption::A256GCM);
    header.kid = Some(terms.key_id.to_string());
    header.typ = Some("application/vnd.voltage.hold-settlement+jwe".to_owned());
    header.extra.insert("ver".to_owned(), Value::from(1));
    compact::encrypt_with_jwk_header(&key, header, &plaintext, JweEncryption::A256GCM)
        .map_err(|_| Error::usage("The settlement could not be encrypted to the issued key"))
}

/// The exact request kept before the first attempt, so every retry sends the same bytes.
#[derive(Serialize, Deserialize)]
struct Retained {
    id: Uuid,
    payload: String,
    payment_hash: String,
    key_id: Uuid,
    operation_expires_at: u64,
}

/// Whether an earlier attempt for this payment left a retained request.
pub fn retained(dir: &Path, payment_id: Uuid) -> bool {
    dir.join(RETAINED_DIR)
        .join(format!("{payment_id}.json"))
        .exists()
}

/// The `{id, payload}` body for this payment: the retained one when an earlier attempt exists
/// for the same terms, else a fresh operation, sealed and persisted before it is returned.
/// Different terms never reuse an old ID, and are refused until the caller reconciles.
pub fn body(dir: &Path, binding: &Binding, terms: &Terms, preimage: &Preimage) -> Result<Value> {
    private_dir(dir)?;
    let dir = dir.join(RETAINED_DIR);
    private_dir(&dir)?;
    let path = dir.join(format!("{}.json", binding.payment_id));
    if path.exists() {
        let kept: Retained = serde_json::from_str(&read_private(&path)?).map_err(|_| {
            Error::usage(format!("{} is not a retained settlement", path.display()))
        })?;
        if kept.payment_hash != terms.payment_hash
            || kept.key_id != terms.key_id
            || kept.operation_expires_at != terms.expires_at
        {
            return Err(Error::usage(
                "An earlier settlement attempt for this payment used different terms",
            )
            .with_hint(format!(
                "Reconcile it with `voltage payments get`. {} holds the earlier request; remove it only after you know it did not settle.",
                path.display()
            )));
        }
        return Ok(json!({"id": kept.id, "payload": kept.payload}));
    }
    let id = Uuid::new_v4();
    let payload = seal(binding, terms, id, preimage)?;
    let record = Retained {
        id,
        payload: payload.clone(),
        payment_hash: terms.payment_hash.clone(),
        key_id: terms.key_id,
        operation_expires_at: terms.expires_at,
    };
    let mut file = new_private(&path)?;
    file.write_all(&serde_json::to_vec(&record)?)?;
    file.sync_all()?;
    Ok(json!({"id": id, "payload": payload}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jose_rs::base64url::decode;

    // A synthetic RSA-3072 key pair that protects nothing, shared with the integration tests:
    // SPKI as issued (base64) and PKCS#8 (hex).
    const PUBLIC: &str = include_str!("../tests/support/hold-key.pub.b64");
    const PRIVATE: &str = include_str!("../tests/support/hold-key.pkcs8.hex");
    const RSA_2048: &str = "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAuJ6NJFvNRYRQD/GxYHutocWet9cWT3TfnS7esxb7ByeGqs8Tdjl9zKyOGpi4us3pCaAxtD/uasxp7i/XtJLJJLrzshe0r0aTwOBOGmBcMLBa2Y01ekOFODNTkkeGiyBHk7lWXJSRWcJfFPkkoa9Fi7dSQHvY3J0h8FQZmr2JFGKwntxfzZRrEPvfhkAUCsK6ZFQGo+R37cgwNnJuG2UD/gvrGIwgNbOFAcRYg9wMS3gDSALWlj7mU7JWQtNCxrG3Xdc4NajxCFBfQ4Iakx7UMrujgFX4FPgQ5xudJeKlNzlzXaDXsKXJ/cnD5bQfyvJf+YQkcUIbD514EX9eQ2yXwQIDAQAB";
    /// Built with Node's crypto module (RSA-OAEP with SHA-256, A256GCM, the header as AAD).
    const FROM_NODE: &str = "eyJhbGciOiJSU0EtT0FFUC0yNTYiLCJlbmMiOiJBMjU2R0NNIiwia2lkIjoiMDAwMDAwMDAtMDAwMC0wMDAwLTAwMDAtMDAwMDAwMDAwMDA1IiwidHlwIjoiYXBwbGljYXRpb24vdm5kLnZvbHRhZ2UuaG9sZC1zZXR0bGVtZW50K2p3ZSIsInZlciI6MX0.F3iJjZlAqQC3v26BChNmZOefw5wIgLVjNDFDjzr7lL2VCg2erxw0JIOqcj8uSf0jyaerIUqsPx4Py4OTi9KvsIBOwFVU9qucsOPcTceRXrvYV_A-u38T673wQGv5Kttu0oplD883lyidDhwYGczNP0XvvllYgRJu7rgiz_jyx6lPKV0BXUOr6ruNZRZrCgFmfP2ov-nKaUZ7Btgs_Oeg9b4exwddLoch7M4Pxgfel9rJSzWKzrfWYofjySSQryGt8b3HhXDQs02L-2msxOkFFicCY0rd0YE0wrl7jpcvVtuYuB111RvDKZdfGKpBfnulCKAAoNaKTljVz2OKYm5HzSjFMEYeedB0yHCqrOGwj_IqlOePBYs2ewfEtUkRSmXAbOyp8Cn0WyvkfsxNescF7t5XZx5luC_gprS1M7z-aGvasRy6FX1EcXMGtXVfEg1MlNLYosImkng2D24vxY6k1lJ_kZAdbEu_LhtSHzfB_H7xfIpzvUm1P3LIf5oUyrwy.KUf89gNFCRNf0pRV.V6eKDfm7JlP-YZxxzFzWwmw.Zm-6sZ5yi6GyCDV5WKViSQ";
    const NOW: u64 = 1_797_873_000;
    const EXPIRES: &str = "2026-12-21T17:24:27Z";

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn binding() -> Binding {
        Binding {
            organization_id: id(1),
            environment_id: id(2),
            payment_id: id(4),
            wallet_id: None,
        }
    }

    fn payment() -> Value {
        json!({"id": id(4), "organization_id": id(1), "environment_id": id(2), "wallet_id": id(3),
            "type": "bolt11hold", "direction": "receive", "status": "receiving",
            "data": {"payment_hash": "ab".repeat(32), "expires_at": EXPIRES, "settlement_key": {
                "key_id": id(5), "key_spec": "rsa_3072_spki", "purpose": "decryption",
                "envelope_format": "jwe_compact_v1", "envelope_version": 1, "public_key": PUBLIC}}})
    }

    fn terms_of(payment: &Value) -> Result<Terms> {
        terms(payment, &binding(), &"ab".repeat(32), NOW, false)
    }

    #[test]
    fn deadlines_are_strict_and_exact() {
        assert_eq!(parse_deadline(EXPIRES), Some(1_797_873_867));
        assert_eq!(parse_deadline("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_deadline("2028-02-29T00:00:00Z"), Some(1_835_395_200));
        assert_eq!(parse_deadline("2026-12-31T23:59:59Z"), Some(1798761599));
        assert_eq!(parse_deadline("2100-03-01T00:00:00Z"), Some(4107542400));
        assert_eq!(parse_deadline("2000-02-29T12:00:00Z"), Some(951825600));
        assert_eq!(parse_deadline("1999-01-01T00:00:01Z"), Some(915148801));
        for bad in [
            "2026-12-21T17:24:27z",
            "2026-12-21T17:24:27+00:00",
            "2026-12-21T17:24:27.5Z",
            "2026-12-21 17:24:27Z",
            "2026-12-21T17:24:27",
            "2027-02-29T00:00:00Z",
            "2026-13-01T00:00:00Z",
            "2026-00-10T00:00:00Z",
            "2026-04-31T00:00:00Z",
            "2026-12-21T24:00:00Z",
            "2026-12-21T17:60:00Z",
            "2026-12-21T17:24:60Z",
            "1969-12-31T23:59:59Z",
            "2026-12-0aT00:00:00Z",
            "",
        ] {
            assert_eq!(parse_deadline(bad), None, "{bad}");
        }
    }

    #[test]
    fn terms_come_only_from_an_open_hold_that_matches_the_preimage_and_scope() {
        let found = terms_of(&payment()).unwrap();
        assert_eq!(
            (found.wallet_id, found.key_id, found.expires_at),
            (id(3), id(5), 1_797_873_867)
        );
        let wallet = Binding {
            wallet_id: Some(id(3)),
            ..binding()
        };
        assert!(terms(&payment(), &wallet, &"ab".repeat(32), NOW, false).is_ok());
        let other = Binding {
            wallet_id: Some(id(9)),
            ..binding()
        };
        assert!(terms(&payment(), &other, &"ab".repeat(32), NOW, false).is_err());
        let edits: [(&str, Value); 13] = [
            ("/id", json!(id(9))),
            ("/organization_id", json!(id(9))),
            ("/environment_id", json!(id(9))),
            ("/wallet_id", json!(null)),
            ("/type", json!("bolt11")),
            ("/direction", json!("send")),
            ("/status", json!("completed")),
            ("/data/payment_hash", json!("cd".repeat(32))),
            ("/data/expires_at", json!("soon")),
            ("/data/settlement_key", json!(null)),
            ("/data/settlement_key/key_spec", json!("rsa_2048_spki")),
            ("/data/settlement_key/purpose", json!("signing")),
            ("/data/settlement_key/envelope_version", json!(2)),
        ];
        for (pointer, value) in edits {
            let mut bad = payment();
            *bad.pointer_mut(pointer).unwrap() = value;
            let error = terms_of(&bad).unwrap_err().to_string();
            assert!(error.starts_with("Not settling"), "{pointer}: {error}");
        }
        for (name, value) in [
            ("key_id", json!(Uuid::nil())),
            ("envelope_format", json!("jwe_json")),
        ] {
            let mut bad = payment();
            bad["data"]["settlement_key"][name] = value;
            assert!(terms_of(&bad).is_err(), "{name}");
        }
    }

    #[test]
    fn a_new_settlement_needs_the_margin_but_a_replay_only_the_deadline() {
        let expires = 1_797_873_867;
        assert!(
            terms(
                &payment(),
                &binding(),
                &"ab".repeat(32),
                expires - 61,
                false
            )
            .is_ok()
        );
        for now in [expires - 60, expires - 1, expires, expires + 1] {
            assert!(terms(&payment(), &binding(), &"ab".repeat(32), now, false).is_err());
        }
        assert!(terms(&payment(), &binding(), &"ab".repeat(32), expires - 1, true).is_ok());
        assert!(terms(&payment(), &binding(), &"ab".repeat(32), expires, true).is_err());
    }

    fn delivery() -> Value {
        json!({"id": id(7), "webhook_id": id(8), "payload": {"type": "receive", "detail": {
            "event": "detected", "data": {"id": id(4), "wallet_id": id(3), "type": "bolt11hold",
            "data": {"payment_hash": "ab".repeat(32)}}}}})
    }

    #[test]
    fn only_this_holds_detected_event_proves_acceptance() {
        let found = terms_of(&payment()).unwrap();
        let check =
            |delivery: &Value| check_acceptance(delivery, (id(7), id(8)), &binding(), &found);
        check(&delivery()).unwrap();
        let edits = [
            ("/id", json!(id(9))),
            ("/webhook_id", json!(id(9))),
            ("/payload/type", json!("send")),
            ("/payload/detail/event", json!("generated")),
            ("/payload/detail/data/id", json!(id(9))),
            ("/payload/detail/data/wallet_id", json!(id(9))),
            ("/payload/detail/data/type", json!("bolt11")),
            (
                "/payload/detail/data/data/payment_hash",
                json!("cd".repeat(32)),
            ),
            ("/payload", json!(null)),
        ];
        for (pointer, value) in edits {
            let mut bad = delivery();
            *bad.pointer_mut(pointer).unwrap() = value;
            assert!(check(&bad).is_err(), "{pointer}");
        }
        assert!(check(&json!({})).is_err());
    }

    #[test]
    fn the_envelope_has_the_exact_header_and_decrypts_to_the_exact_context() {
        let (found, preimage) = (terms_of(&payment()).unwrap(), Preimage::generate().unwrap());
        let token = seal(&binding(), &found, id(6), &preimage).unwrap();
        assert_ne!(token, seal(&binding(), &found, id(6), &preimage).unwrap());
        let parts: Vec<_> = token.split('.').map(|part| decode(part).unwrap()).collect();
        // Header, 384-byte wrapped key, 12-byte IV, ciphertext, 16-byte tag.
        assert_eq!(
            (parts.len(), parts[1].len(), parts[2].len(), parts[4].len()),
            (5, 384, 12, 16)
        );
        let header: Value = serde_json::from_slice(&parts[0]).unwrap();
        assert_eq!(
            header,
            json!({"alg":"RSA-OAEP-256","enc":"A256GCM","kid":id(5).to_string(),
            "typ":"application/vnd.voltage.hold-settlement+jwe","ver":1})
        );
        let context = compact::decrypt(&hex::decode(PRIVATE).unwrap(), &token).unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&context).unwrap(),
            json!({"organization_id":id(1),"environment_id":id(2),"wallet_id":id(3),"payment_id":id(4),
                "operation":"settle","operation_id":id(6),"payment_hash":"ab".repeat(32),"key_id":id(5),
                "operation_expires_at":1_797_873_867u64,"preimage":preimage.hex().as_str()})
        );
        assert!(!token.contains(preimage.hex().as_str()) && token.len() < 16_384);
    }

    #[test]
    fn an_envelope_from_an_independent_implementation_opens_with_the_same_key() {
        let plaintext = compact::decrypt(&hex::decode(PRIVATE).unwrap(), FROM_NODE).unwrap();
        assert_eq!(plaintext, br#"{"hello":"world"}"#);
    }

    #[test]
    fn an_unusable_issued_key_is_refused_without_echoing_anything() {
        let preimage = Preimage::generate().unwrap();
        for key in ["", "not base64!", "AAAA", RSA_2048] {
            let mut bad = payment();
            bad["data"]["settlement_key"]["public_key"] = json!(key);
            let error = seal(&binding(), &terms_of(&bad).unwrap(), id(6), &preimage).unwrap_err();
            assert!(error.to_string().contains("settlement key"));
            assert!(!error.to_string().contains(preimage.hex().as_str()));
        }
    }

    #[test]
    fn a_retry_reuses_the_retained_request_and_changed_terms_are_refused() {
        let (found, preimage) = (terms_of(&payment()).unwrap(), Preimage::generate().unwrap());
        let dir = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(
            dir.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        let first = body(dir.path(), &binding(), &found, &preimage).unwrap();
        assert_eq!(
            body(dir.path(), &binding(), &found, &preimage).unwrap(),
            first
        );
        let kept = std::fs::read_to_string(
            dir.path()
                .join("settlements")
                .join(format!("{}.json", id(4))),
        )
        .unwrap();
        assert!(
            kept.contains(first["payload"].as_str().unwrap())
                && !kept.contains(preimage.hex().as_str())
        );
        let mut later = payment();
        later["data"]["expires_at"] = json!("2026-12-21T18:00:00Z");
        let error = body(
            dir.path(),
            &binding(),
            &terms_of(&later).unwrap(),
            &preimage,
        )
        .unwrap_err();
        assert!(error.to_string().contains("different terms"));
        let other = Binding {
            payment_id: id(10),
            ..binding()
        };
        let mut moved = payment();
        moved["id"] = json!(id(10));
        let other_terms = terms(&moved, &other, &"ab".repeat(32), NOW, false).unwrap();
        assert_ne!(
            body(dir.path(), &other, &other_terms, &preimage).unwrap()["id"],
            first["id"]
        );
    }
}
