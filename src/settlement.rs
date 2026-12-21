//! Settle an accepted hold receive: check what Voltage issued, encrypt the preimage to the
//! issued key as a compact JWE v1, and keep the exact request so a retry sends identical bytes.
//!
//! Nothing here prints, logs, or stores the preimage. The HTTP body carries only a fresh
//! operation `id` and the ciphertext, which only Voltage's settlement key can open.

use crate::{Error, Result, config::read_private, durable, preimage::Preimage};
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

/// Room for the encrypted object: six UUIDs, a hash, a deadline, and the preimage take about 550
/// bytes. A fixed buffer never reallocates, so no plaintext is ever left in freed memory.
const PLAINTEXT_CAPACITY: usize = 1024;

/// The context and the preimage as one JSON object, borrowed rather than copied.
#[derive(Serialize)]
struct Plain<'a> {
    #[serde(flatten)]
    context: &'a Context,
    preimage: &'a str,
}

/// A zeroizing buffer of fixed size that refuses to grow.
struct Fixed(Zeroizing<Vec<u8>>);

impl Write for Fixed {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > PLAINTEXT_CAPACITY - self.0.len() {
            return Err(std::io::Error::other("settlement plaintext is too large"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Serialize the encrypted object straight from the zeroizing hex into a zeroizing buffer
/// allocated once at its final size: the preimage never sits in an ordinary `String`,
/// `Value`, or `Vec`.
fn plaintext(context: &Context, preimage_hex: &str) -> Result<Zeroizing<Vec<u8>>> {
    let mut buffer = Fixed(Zeroizing::new(Vec::with_capacity(PLAINTEXT_CAPACITY)));
    serde_json::to_writer(
        &mut buffer,
        &Plain {
            context,
            preimage: preimage_hex,
        },
    )
    .map_err(|_| Error::usage("The settlement is too large to encrypt"))?;
    Ok(buffer.0)
}

/// The claims a settlement of this operation carries, apart from the preimage.
fn context(binding: &Binding, terms: &Terms, operation_id: Uuid) -> Context {
    Context {
        organization_id: binding.organization_id,
        environment_id: binding.environment_id,
        wallet_id: terms.wallet_id,
        payment_id: binding.payment_id,
        operation: "settle",
        operation_id,
        payment_hash: terms.payment_hash.clone(),
        key_id: terms.key_id,
        operation_expires_at: terms.expires_at,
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
    let plaintext = plaintext(&context(binding, terms, operation_id), &preimage.hex())?;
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

/// The API's limit on a settlement payload.
const MAX_PAYLOAD: usize = 16_384;

/// Whether `id` and `payload` are a request this CLI could have sealed for `key_id`: a
/// non-nil ID and a compact JWE whose five parts decode as strict unpadded base64url, whose
/// protected header is exactly the v1 header for that key, whose wrapped key, IV and tag have
/// the lengths of RSA-3072 OAEP and A256GCM, and whose ciphertext is not empty. Nothing is
/// decrypted, so this does not authenticate the ciphertext.
fn is_request(binding: &Binding, terms: &Terms, id: Uuid, payload: &str) -> bool {
    let key_id = terms.key_id;
    let parts: Vec<&str> = payload.split('.').collect();
    if id.is_nil() || payload.len() > MAX_PAYLOAD || parts.len() != 5 {
        return false;
    }
    let Ok(bytes) = parts
        .iter()
        .map(|part| jose_rs::base64url::decode(part))
        .collect::<std::result::Result<Vec<_>, _>>()
    else {
        return false;
    };
    let header = serde_json::from_slice::<Value>(&bytes[0]).ok();
    header == Some(header_for(key_id))
        && (bytes[1].len(), bytes[2].len(), bytes[4].len()) == (384, 12, 16)
        && Some(bytes[3].len()) == sealed_length(binding, terms, id)
}

/// The ciphertext length of a settlement for this operation: A256GCM keeps the plaintext's
/// length, and the claims serialize deterministically, so a placeholder of the preimage's
/// length gives the exact size without touching the secret.
fn sealed_length(binding: &Binding, terms: &Terms, id: Uuid) -> Option<usize> {
    plaintext(&context(binding, terms, id), &"0".repeat(64))
        .ok()
        .map(|bytes| bytes.len())
}

/// The protected header of a settlement sealed for `key_id`.
fn header_for(key_id: Uuid) -> Value {
    json!({"alg": "RSA-OAEP-256", "enc": "A256GCM", "kid": key_id.to_string(),
        "typ": "application/vnd.voltage.hold-settlement+jwe", "ver": 1})
}

/// The `{id, payload}` body for this payment: the retained one when an earlier attempt exists
/// for the same terms, else a fresh operation, sealed and persisted before it is returned.
/// Different terms never reuse an old ID, and are refused until the caller reconciles.
pub fn body(dir: &Path, binding: &Binding, terms: &Terms, preimage: &Preimage) -> Result<Value> {
    durable::create_private_dir(dir)?;
    let dir = dir.join(RETAINED_DIR);
    durable::create_private_dir(&dir)?;
    let path = dir.join(format!("{}.json", binding.payment_id));
    if path.exists() {
        let unusable = || {
            Error::usage(format!("{} is not a retained settlement", path.display())).with_hint(
                "It was not replaced and nothing was sent. Reconcile with `voltage payments get`; remove the file only after you know the payment did not settle.",
            )
        };
        let kept: Retained = serde_json::from_str(&read_private(&path)?).map_err(|_| unusable())?;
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
        // Only a record for these terms can be sized against them.
        if !is_request(binding, terms, kept.id, &kept.payload) {
            return Err(unusable());
        }
        // An earlier attempt may have failed to flush this file; confirm it before sending.
        durable::resync(&path)?;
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
    durable::create_new(&path, &serde_json::to_vec(&record)?)?;
    Ok(json!({"id": id, "payload": payload}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jose_rs::base64url::decode;

    // A synthetic RSA-3072 key pair that protects nothing: SPKI as issued, PKCS#8 as hex.
    const PUBLIC: &str = "MIIBojANBgkqhkiG9w0BAQEFAAOCAY8AMIIBigKCAYEAomb/aTKh4otqKNEFsIHtv9Fx2jUcvzWNauNTxe2Hx0p1Ew1DNcf7IWMhetfKjpRPMYPQGDn/T8veZ4BFC0S1YpkN+wU8X/czX1QmEhA2TORMaw6BgqZnv6VgdTj/yl7YwxjUoV9LKhBT8surcmSCNHHJhVJy4OjenMarQLtl5De1t8Xl1mSM20DpQflMvTIJ61M8fvJ+GBO5z979rK48CJiLGJmYyQHcUFG87VQ+UzeMV46lpHuUvEyW072Poba2NWGuUsPeM2JfVhRn5qhVeN48oIPsC0FUKtpMlynzcBoB6ne4xed35vOtwb0aNMWF1ZmglWriM4v9wa3u8EWbbFbmYATe7udgZ72ZXTiCH74jr4zoaOLs5Tp4cbq5J/ykjfmSvnF+C8vCLw8XSfI9HsAC2nGTIcdztxrtxk5ah1rcs2ynJVehuDHFgGvNjLE5r+8cUwgQo7exs+bDa0ZN5cVX0E+acf71djQ0YqCyEHSLv41iX61k8km8WxJZn5zlAgMBAAE=";
    const PRIVATE: &str = "308206fe020100300d06092a864886f70d0101010500048206e8308206e40201000282018100a266ff6932a1e28b6a28d105b081edbfd171da351cbf358d6ae353c5ed87c74a75130d4335c7fb2163217ad7ca8e944f3183d01839ff4fcbde6780450b44b562990dfb053c5ff7335f54261210364ce44c6b0e8182a667bfa5607538ffca5ed8c318d4a15f4b2a1053f2cbab7264823471c9855272e0e8de9cc6ab40bb65e437b5b7c5e5d6648cdb40e941f94cbd3209eb533c7ef27e1813b9cfdefdacae3c08988b189998c901dc5051bced543e53378c578ea5a47b94bc4c96d3bd8fa1b6b63561ae52c3de33625f561467e6a85578de3ca083ec0b41542ada4c9729f3701a01ea77b8c5e777e6f3adc1bd1a34c585d599a0956ae2338bfdc1adeef0459b6c56e66004deeee76067bd995d38821fbe23af8ce868e2ece53a7871bab927fca48df992be717e0bcbc22f0f1749f23d1ec002da719321c773b71aedc64e5a875adcb36ca72557a1b831c5806bcd8cb139afef1c530810a3b7b1b3e6c36b464de5c557d04f9a71fef576343462a0b210748bbf8d625fad64f249bc5b12599f9ce50203010001028201800ec06e58dee9878b84641ac07a8d02cc96b8d1ca5b471f152e6d61d1abc6d69a73d1fc356bb033a68fbb9dcdf62f47577e36ebf3176992950129c3a401e706d6e2f23b27f998f9fa67a15c27ede310cef8060d764428db69b41af3eaee89325e5c3268361452de8a4725d9cc4402cf34f65508d039712695fa05adce9e771de8d58fd0e114bd6372130e5d18c918b26fe63954586fac76816c326e9dfa4e85537e8fbbf74fc28a71b9b6030447cfb57d693916d30302dabad3f62b5b9fad5fcc3e2ecd86fb9ef63e45b681e0fc9ae608d88afcc2cce225fed16cffead9965e79aeaa46e6c78fe2cc3ebf30efd9724575a71c6542c014b5ebb49ee249666461b4f836441c0d42987949433d36a4e7525b9f0f57d06f4ed732d9fb8aaf03e5f4d31ba151c3064d71653b3a06fa2c4b4d2f1302bfa07f6cd9d15139a303414ead8f0b54dc17fd4704663d1ea0b4f86e96e042c5266f28001cd16a6cab96eefda46c77009ca031f1197b6cc61fbcf5aa93659cb5ccc67e3d7c6641d4c103f95143cd0281c100d52a436c15623a86444137961c1b894b00543f4250bda564040aa17f4b286f68dac286b02e01bf5ee333480ff86d938bf5cbe6df06cb23fd5bea745f3b2433fd3d6ba3b6d39e5ca6a72b14730b2db99150894273ffe6e11c032e78e9e86dcbd4372db6db6e0ba80cef36be12fb666331f5042f8ce99eed47babb174d39c595e9cf10e5a33467617b9ba2e1ae6fe149025e35ca47e0ebaead397a649829619f1ef815db26660bb57b24f3f05beb246877fdb7851e2b0ceca23037ace923f912bf0281c100c3095f8eb0a306705740be650eb72bea7f9bb10975975d8a9a278d836680b09e02a5d4dd23cd5d87c86dc285c469899edaaf224a6ffb73d2d0004c156b5887c1ed850ae6d1e087766085db0e4b85065d9da79b9ca7f90e982f24f5d311caf956257ef3a7265878b3bed54d86617d8db4e1473ae6c45f9432a648850768870f0a3c8e4c2669fe3db03e5eeb2199e4b7b16be537e25deb571bf62da38e870fab1ddd987f2ae681eb89197eaf51007c47b18d535a8502df664e3296bf96cfadcd5b0281c10089e599502655313f02909e010195deaf223b5de0ec928297bcf5939be166fb0b7dd931806f82b9e60c5c7455c084425adc5b57b31795fa66403bdfa46b81f40ff2d7db44be8947ae979e0ad0917eb6f9067c84fcbda3022538f9ab46c611a1365babbb0b209971d14c3ec19f4dfae258c3043e2e8e433d84958bca7b2ed05f36adb96494bba5d52e3d7495425f26023101f9122e8596719da5fd436e1bf70714e5b05de0ed4acdd0280b9686200ba1795e2c867509ac86b835310f2e9312e1c90281c073664365113c949db9f2b3f4e57d19fdf91d2ce614eec7c92fa70183630df7f2b64c5aa3b2005c3bf02a89734ea0c76df7a4b25c6adfd44b430939fb5e759675f74cc60386e11c25bdbcd5bd22900611342c2cd5c749850a24b2f0c4bf7d6284475153676e37e0cb31b9d1d216330cba9ea4dfc415231c73cf918f2caffb61b9c3d4ca57dc553338e9de8daf66f83e7c3b03f849f71a3d836ce8da2285e58e70f061bfb4a988ebcd46098040245264b53892be377f58a196d935fb0c87bb258b0281c100c08495b754bb4d78a77e1f26def1056366205445f415a36aac59d84a826bd02c2d78b6094b292b1703d56c987d5f5665a7cde3f850c4167d7fc752a6d9dc61d76a13107219075545872ebd15681781d0f1d5ae404197d0d2773849e72147b05ac2bd6555b9606eaf545642ad04af94d40e8e776ec380f3e56fd09e1999ca9fe36c08ca43d4cfa7b0f4c1f23098344d0a95c82e8a1bb6f88cc6e99e7cb81b6733ef29a16595136111f20afb704239e56da4671eaec4c3007accc58f52a3f6d863";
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

    #[cfg(unix)]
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

    #[cfg(unix)]
    #[test]
    fn a_malformed_retained_request_is_never_replaced_or_sent() {
        let (found, preimage) = (terms_of(&payment()).unwrap(), Preimage::generate().unwrap());
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(
            dir.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        let first = body(dir.path(), &binding(), &found, &preimage).unwrap();
        let path = dir
            .path()
            .join("settlements")
            .join(format!("{}.json", id(4)));
        let good = std::fs::read_to_string(&path).unwrap();
        let record = serde_json::from_str::<Value>(&good).unwrap();
        let payload = first["payload"].as_str().unwrap();
        let oversized = format!("{}.b.c.d.e", "a".repeat(MAX_PAYLOAD));
        // A settlement with one part replaced, re-encoded, so every other part stays valid.
        let parts: Vec<&str> = payload.split('.').collect();
        let with = |index: usize, bytes: &[u8]| {
            let mut parts = parts.clone();
            let encoded = jose_rs::base64url::encode(bytes);
            parts[index] = &encoded;
            parts.join(".")
        };
        let header = header_for(id(5));
        let sealed = jose_rs::base64url::decode(parts[3]).unwrap();
        let reheader = |change: &dyn Fn(&mut Value)| {
            let mut header = header.clone();
            change(&mut header);
            with(0, &serde_json::to_vec(&header).unwrap())
        };
        let cases = [
            ("payload", json!("a.b.c.d.e")),
            ("payload", json!("YQ.YQ.YQ.YQ.YQ")),
            (
                "payload",
                json!(reheader(&|h| h["kid"] = json!(id(9).to_string()))),
            ),
            (
                "payload",
                json!(reheader(&|h| h["alg"] = json!("RSA-OAEP"))),
            ),
            ("payload", json!(reheader(&|h| h["enc"] = json!("A128GCM")))),
            ("payload", json!(reheader(&|h| h["ver"] = json!(2)))),
            ("payload", json!(reheader(&|h| h["typ"] = json!("JWT")))),
            ("payload", json!(reheader(&|h| h["zip"] = json!("DEF")))),
            (
                "payload",
                json!(reheader(&|h| drop(
                    h.as_object_mut().unwrap().remove("kid")
                ))),
            ),
            ("payload", json!(with(0, b"[]"))),
            ("payload", json!(with(1, &[0; 383]))),
            ("payload", json!(with(2, &[0; 16]))),
            ("payload", json!(with(3, b""))),
            ("payload", json!(with(3, &[0]))),
            ("payload", json!(with(3, &vec![0; sealed.len() - 1]))),
            ("payload", json!(with(3, &vec![0; sealed.len() + 1]))),
            ("payload", json!(with(4, &[0; 15]))),
            ("id", json!(Uuid::nil())),
            ("payload", json!("")),
            ("payload", json!(oversized)),
            ("payload", json!("a.b.c.d")),
            ("payload", json!("a.b.c.d.e.f")),
            ("payload", json!("a..c.d.e")),
            ("payload", json!("a.b.c.d.e=")),
            ("payload", json!(format!("{payload} "))),
        ];
        for (field, value) in cases {
            let mut bad = record.clone();
            bad[field] = value;
            let bad = serde_json::to_string(&bad).unwrap();
            std::fs::write(&path, &bad).unwrap();
            let error = body(dir.path(), &binding(), &found, &preimage).unwrap_err();
            assert!(
                error.to_string().contains("not a retained settlement"),
                "{bad}"
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), bad);
        }
        // The valid record is still retried byte for byte.
        std::fs::write(&path, &good).unwrap();
        assert_eq!(
            body(dir.path(), &binding(), &found, &preimage).unwrap(),
            first
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), good);
    }

    fn context() -> Context {
        Context {
            organization_id: id(1),
            environment_id: id(2),
            wallet_id: id(3),
            payment_id: id(4),
            operation: "settle",
            operation_id: id(6),
            payment_hash: "ab".repeat(32),
            key_id: id(5),
            operation_expires_at: u64::MAX,
        }
    }

    #[test]
    fn the_plaintext_is_one_object_in_a_buffer_that_never_grows() {
        let hex = "01".repeat(32);
        let bytes = plaintext(&context(), &hex).unwrap();
        let object: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(object["preimage"], hex);
        assert_eq!(object["operation"], "settle");
        assert_eq!(object["payment_id"], id(4).to_string());
        assert_eq!(object["operation_expires_at"], u64::MAX);
        assert_eq!(object.as_object().unwrap().len(), 10);
        // Worst-case fields fit with room to spare, and the allocation is the original one.
        assert!(bytes.len() < PLAINTEXT_CAPACITY - 100, "{}", bytes.len());
        assert_eq!(bytes.capacity(), PLAINTEXT_CAPACITY);
        // Anything larger is refused rather than moved into a bigger buffer.
        let error = plaintext(&context(), &"0".repeat(PLAINTEXT_CAPACITY)).unwrap_err();
        assert!(error.to_string().contains("too large"));
    }

    #[cfg(unix)]
    #[test]
    fn a_retained_request_survives_flush_failures_and_is_flushed_again_on_retry() {
        use crate::durable::faults::{self, Kind};
        use std::os::unix::fs::PermissionsExt;
        let (found, preimage) = (terms_of(&payment()).unwrap(), Preimage::generate().unwrap());
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let record = dir
            .path()
            .join("settlements")
            .join(format!("{}.json", id(4)));
        // A failed flush stops before anything can be sent and leaves no record.
        for kind in [Kind::File, Kind::Directory] {
            faults::set(Some(kind));
            let error = body(dir.path(), &binding(), &found, &preimage).unwrap_err();
            assert!(error.to_string().contains("Cannot flush"), "{kind:?}");
            assert!(!record.exists(), "{kind:?}");
        }
        faults::set(None);
        let first = body(dir.path(), &binding(), &found, &preimage).unwrap();
        // An existing record whose flush fails is not sent until a retry flushes it.
        for kind in [Kind::File, Kind::Directory] {
            faults::set(Some(kind));
            assert!(
                body(dir.path(), &binding(), &found, &preimage).is_err(),
                "{kind:?}"
            );
        }
        faults::set(None);
        // After a restart the same bytes come back.
        assert_eq!(
            body(dir.path(), &binding(), &found, &preimage).unwrap(),
            first
        );
    }

    /// The creator of the retained request fails to flush its directory while another caller
    /// has already found the record. Both the retry and that caller need the same ID and
    /// ciphertext, so the record must survive and nothing may be sealed again.
    #[cfg(unix)]
    #[test]
    fn a_retained_request_found_by_another_caller_survives_the_creators_failed_flush() {
        use crate::durable::faults;
        use std::{os::unix::fs::PermissionsExt, sync::mpsc::channel};
        let (found, preimage) = (terms_of(&payment()).unwrap(), Preimage::generate().unwrap());
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let record = dir
            .path()
            .join("settlements")
            .join(format!("{}.json", id(4)));
        let (reached, published) = channel();
        let (resume, resumed) = channel();
        let (creator, other) = std::thread::scope(|scope| {
            let creator = scope.spawn(|| {
                faults::pause_directory_flush(reached, resumed);
                faults::fail_directory_after_publishing(Some(record.clone()));
                body(dir.path(), &binding(), &found, &preimage)
            });
            // Let the creator's earlier flushes pass; stop it at the one after the link.
            loop {
                published.recv_timeout(faults::BOUND).unwrap();
                if record.exists() {
                    break;
                }
                let _ = resume.send(());
            }
            // Another caller finds the record, confirms it, and gets the retained request.
            let other = body(dir.path(), &binding(), &found, &preimage);
            let _ = resume.send(());
            (creator.join().unwrap(), other.unwrap())
        });
        let error = creator.unwrap_err();
        assert!(error.to_string().contains("Cannot flush"), "{error}");
        // The retry returns exactly what the other caller took: the same ID and ciphertext.
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(&record).unwrap()).unwrap();
        assert_eq!(json!({"id": kept["id"], "payload": kept["payload"]}), other);
        assert_eq!(
            body(dir.path(), &binding(), &found, &preimage).unwrap(),
            other
        );
    }
}
