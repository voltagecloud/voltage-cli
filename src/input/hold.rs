//! Validate the hash-only create and encrypted settlement shapes before preview or execution.
use super::{Error, OperationId, RawPayload, Result, Uuid};

pub(super) fn validate(operation: OperationId, body: RawPayload<'_>) -> Result<()> {
    match operation {
        OperationId::UpdateWalletPolicies => bounded(
            &body.0["max_active_hold_invoices"],
            u64::from(u32::MAX),
            "max_active_hold_invoices must be a positive 32-bit unsigned integer or null",
        ),
        OperationId::SetHoldInvoicePreference => {
            only(body, &["enabled"])?;
            if !body.0["enabled"].is_boolean() {
                return Err(Error::usage("Provide a boolean enabled preference"));
            }
            Ok(())
        }
        OperationId::SettlePayment | OperationId::CancelPayment => action(operation, body),
        _ if !operation.takes_payment_payload() => Ok(()),
        _ if body.text("payment_kind") == Some("bolt11hold") => create(operation, body),
        _ if body.has("payment_hash") => {
            Err(Error::usage("--payment-hash requires --kind bolt11hold"))
        }
        _ => Ok(()),
    }
}

// Omission uses the server rules. Null explicitly clears a wallet override.
fn bounded(value: &serde_json::Value, max: u64, message: &'static str) -> Result<()> {
    if value.is_null() || value.as_u64().is_some_and(|n| (1..=max).contains(&n)) {
        return Ok(());
    }
    Err(Error::usage(message))
}

fn only(body: RawPayload<'_>, fields: &[&str]) -> Result<()> {
    if body
        .0
        .as_object()
        .is_some_and(|map| map.keys().all(|k| fields.contains(&k.as_str())))
    {
        return Ok(());
    }
    Err(Error::usage(
        "Unexpected hold invoice fields. Never include a plaintext preimage.",
    ))
}

fn create(operation: OperationId, body: RawPayload<'_>) -> Result<()> {
    if operation != OperationId::CreatePayment {
        return Err(Error::usage(
            "Hold invoices only support payments receive or payments create",
        ));
    }
    if body.has("description") {
        return Err(Error::usage("Hold invoices do not accept --description"));
    }
    if !body
        .text("payment_hash")
        .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(Error::usage(
            "Hold invoices require --preimage-file PATH or --payment-hash (64 hex digits)",
        ));
    }
    if body.is_usd() && body.uuid("quote_id")?.is_none() {
        return Err(Error::usage("A USD hold needs --quote QUOTE_ID"));
    }
    bounded(
        &body.0["expiration"],
        7200,
        "Hold expiration must be 1 to 7200 whole seconds",
    )?;
    amount(RawPayload(&body.0["amount"]))?;
    only(
        body,
        &[
            "id",
            "wallet_id",
            "payment_kind",
            "amount",
            "payment_hash",
            "metadata",
            "expiration",
            "quote_id",
        ],
    )
}

fn amount(amount: RawPayload<'_>) -> Result<()> {
    let value = amount.0["amount"].as_u64().unwrap_or_default();
    let valid = match amount.text("currency") {
        Some("btc") => (1..=2_100_000_000_000_000_000).contains(&value),
        Some("usd") => value > 0,
        _ => false,
    };
    if !valid {
        return Err(Error::usage(
            "Hold invoices require a positive fixed --amount in BTC or USD within the supported range",
        ));
    }
    only(amount, &["amount", "currency", "unit"])
}

// Cancellation has no body. Settlement is the fresh operation `id` and the encrypted payload.
fn action(operation: OperationId, body: RawPayload<'_>) -> Result<()> {
    if operation == OperationId::CancelPayment {
        return Err(Error::usage("A cancellation takes no request body"));
    }
    if !body
        .text("id")
        .and_then(|id| id.parse::<Uuid>().ok())
        .is_some_and(|id| !id.is_nil())
    {
        return Err(Error::usage(
            "Supply a non-nil id UUID and retain it for reconciliation",
        ));
    }
    if !body.text("payload").is_some_and(compact_jwe) {
        return Err(Error::usage(
            "Settlement requires an encrypted compact JWE payload",
        ));
    }
    only(body, &["id", "payload"])
}

// Screen obvious plaintext. The service authenticates and decrypts the envelope.
fn compact_jwe(payload: &str) -> bool {
    payload.len() <= 16_384
        && payload.split('.').count() == 5
        && payload.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const OPERATION: &str = "a915c05c-9340-4d85-8d03-6eec38fe41e3";

    #[test]
    fn only_fixed_hash_only_invoices_can_be_created() {
        let mut hold = json!({"payment_kind":"bolt11hold","payment_hash":"01".repeat(32),
            "amount":{"currency":"btc","amount":1000}});
        assert!(validate(OperationId::CreatePayment, RawPayload(&hold)).is_ok());
        assert!(validate(OperationId::CheckPayment, RawPayload(&hold)).is_err());
        for (key, value) in [
            ("payment_kind", json!("bolt11")),
            ("description", json!("memo")),
            ("payment_hash", json!("tiny")),
            ("payment_hash", json!("zz".repeat(32))),
            ("preimage", json!("private")),
            ("amount", json!(null)),
            ("amount", json!({"currency":"btc","amount":0})),
            (
                "amount",
                json!({"currency":"btc","amount":2_100_000_000_000_000_001u64}),
            ),
            ("amount", json!({"currency":"usd","amount":1})),
            ("amount", json!({"currency":"asset","amount":10})),
            (
                "amount",
                json!({"currency":"btc","amount":5,"preimage":"private"}),
            ),
        ] {
            let mut bad = hold.clone();
            bad[key] = value;
            assert!(
                validate(OperationId::CreatePayment, RawPayload(&bad)).is_err(),
                "{key}"
            );
        }
        hold["amount"]["currency"] = json!("usd");
        hold["quote_id"] = json!(OPERATION);
        assert!(validate(OperationId::CreatePayment, RawPayload(&hold)).is_ok());
        hold["amount"]["amount"] = json!(0);
        assert!(validate(OperationId::CreatePayment, RawPayload(&hold)).is_err());
    }

    #[test]
    fn hold_limits_allow_inheritance_and_reject_out_of_range_values() {
        for (operation, key, max, base) in [
            (
                OperationId::CreatePayment,
                "expiration",
                7200,
                json!({"payment_kind":"bolt11hold",
             "payment_hash":"01".repeat(32), "amount":{"currency":"btc","amount":1}}),
            ),
            (
                OperationId::UpdateWalletPolicies,
                "max_active_hold_invoices",
                u64::from(u32::MAX),
                json!({}),
            ),
        ] {
            let mut body = base;
            assert!(validate(operation, RawPayload(&body)).is_ok());
            for value in [json!(null), json!(1), json!(max)] {
                body[key] = value;
                assert!(validate(operation, RawPayload(&body)).is_ok());
            }
            for value in [
                json!(0),
                json!(max + 1),
                json!(-1),
                json!(2.5),
                json!("2"),
                json!(true),
            ] {
                body[key] = value;
                assert!(validate(operation, RawPayload(&body)).is_err());
            }
        }
        let pref = |value: &serde_json::Value| {
            validate(OperationId::SetHoldInvoicePreference, RawPayload(value))
        };
        assert!(pref(&json!({"enabled":false})).is_ok());
        assert!(pref(&json!({"enabled":true})).is_ok());
        for body in [
            json!({}),
            json!({"enabled":"true"}),
            json!({"enabled":true,"parent_enabled":true}),
        ] {
            assert!(pref(&body).is_err());
        }
    }

    #[test]
    fn reject_plaintext_extra_fields_and_invalid_operation_ids() {
        let old = json!({"operation_id": OPERATION, "payload":"ab.cd.e-.fa.gh_"});
        let settle = json!({"id": OPERATION, "payload":"ab.cd.e-.fa.gh_"});
        assert!(validate(OperationId::SettlePayment, RawPayload(&settle)).is_ok());
        // The settlement id replaces operation_id, and a cancellation sends no body at all.
        assert!(validate(OperationId::SettlePayment, RawPayload(&old)).is_err());
        assert!(validate(OperationId::CancelPayment, RawPayload(&settle)).is_err());
        assert!(
            validate(
                OperationId::SettlePayment,
                RawPayload(&json!({"id": OPERATION}))
            )
            .is_err()
        );
        for id in [json!(null), json!("bad"), json!(Uuid::nil())] {
            let body = json!({"id":id, "payload":"ab.cd.e-.fa.gh_"});
            assert!(validate(OperationId::SettlePayment, RawPayload(&body)).is_err());
        }
        let plaintext = json!({"id": OPERATION, "payload":"ab.cd.e-.fa.gh_", "preimage":"private"});
        assert!(validate(OperationId::SettlePayment, RawPayload(&plaintext)).is_err());
        for payload in [
            "fa".repeat(32),
            "ab..cd.ef.gh".into(),
            "ab.cd.ef.gh./=".into(),
            "x".repeat(16385),
        ] {
            assert!(!compact_jwe(&payload));
        }
    }
}
