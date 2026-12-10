//! Webhooks de Stripe contra MySQL + DynamoDB Local (KL_TEST_DATABASE_URL, KL_TEST_DDB_ENDPOINT).

use kl_billing::{AppState, StripeConfig, enforce_grace, router, sign};
use kl_http::HttpRequest;
use serde_json::{Value, json};
use std::sync::Arc;

const B: &str = "bbbbbbbb-0000-4000-8000-000000000002";

#[tokio::test]
async fn webhooks_idempotent_grace_and_recovery() {
    let (Ok(url), Ok(ep)) = (
        std::env::var("KL_TEST_DATABASE_URL"),
        std::env::var("KL_TEST_DDB_ENDPOINT"),
    ) else {
        return;
    };
    let db = kl_db::Db::connect(&url).await.unwrap();
    let conf = aws_sdk_dynamodb::Config::builder()
        .behavior_version(aws_sdk_dynamodb::config::BehaviorVersion::latest())
        .region(aws_sdk_dynamodb::config::Region::new("mx-central-1"))
        .endpoint_url(ep)
        .credentials_provider(aws_sdk_dynamodb::config::Credentials::new(
            "l", "l", None, None, "t",
        ))
        .build();
    let d = kl_ddb::Ddb {
        client: aws_sdk_dynamodb::Client::from_conf(conf),
    };
    let directory = Arc::new(kl_ddb::Directory::new(
        d.clone(),
        "kl-local-directory".into(),
    ));
    let mut stripe = StripeConfig {
        webhook_secret: "whsec_local".into(),
        ..Default::default()
    };
    stripe
        .prices
        .insert("pro_monthly".into(), "price_pro".into());
    let r = router(AppState {
        db: db.clone(),
        directory,
        stripe,
        http: reqwest::Client::new(),
    });
    let run = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let hook = |ev: Value, secret: &str| {
        let body = ev.to_string().into_bytes();
        HttpRequest {
            method: "POST".into(),
            path: "/v1/billing/stripe/webhook".into(),
            headers: [
                (
                    "stripe-signature".to_string(),
                    sign(&body, secret, chrono::Utc::now().timestamp()),
                ),
                ("content-type".to_string(), "application/json".to_string()),
            ]
            .into(),
            body: Some(body),
            ..Default::default()
        }
    };
    let status = |d: kl_ddb::Ddb| async move {
        kl_ddb::Directory::new(d, "kl-local-directory".into())
            .by_slug("otro")
            .await
            .unwrap()
            .unwrap()
    };

    // Firma inválida → 401 y nada cambia.
    let bad = r
        .handle(hook(
            json!({"id": format!("evt_bad_{run}"), "type": "invoice.payment_failed",
        "data": {"object": {"metadata": {"tenant_id": B}}}}),
            "whsec_otro",
        ))
        .await;
    assert_eq!(bad.status, 401);

    // Pago fallido → GRACE (sigue operando).
    let failed = json!({"id": format!("evt_fail_{run}"), "type": "invoice.payment_failed", "data": {"object": {"metadata": {"tenant_id": B}}}});
    assert_eq!(
        r.handle(hook(failed.clone(), "whsec_local")).await.status,
        200
    );
    assert_eq!(status(d.clone()).await.status, "GRACE");
    // Reintento del mismo evento: idempotente.
    assert_eq!(
        r.handle(hook(failed, "whsec_local")).await.json()["duplicate"],
        true
    );
    // Gracia vencida → la tarea programada suspende.
    let ctx = kl_db::TenantCtx::system(B.parse().unwrap(), kl_core::BranchId(1), "test");
    kl_db::scoped(&ctx, "UPDATE subscriptions SET grace_until = UTC_TIMESTAMP() - INTERVAL 1 DAY WHERE tenant_id = :tenant").unwrap()
        .execute(db.pool()).await.unwrap();
    assert!(enforce_grace(r.state()).await.unwrap() >= 1);
    assert_eq!(status(d.clone()).await.status, "SUSPENDED");
    // Pago recibido + suscripción al plan pro → ACTIVE y plan actualizado.
    let paid = json!({"id": format!("evt_paid_{run}"), "type": "customer.subscription.updated", "data": {"object": {
        "id": "sub_123", "customer": "cus_123", "status": "active", "current_period_end": 1_900_000_000,
        "items": {"data": [{"price": {"id": "price_pro"}}]}, "metadata": {"tenant_id": B}}}});
    assert_eq!(r.handle(hook(paid, "whsec_local")).await.status, 200);
    let e = status(d.clone()).await;
    assert_eq!((e.status.as_str(), e.plan), ("ACTIVE", kl_core::Plan::Pro));
    // checkout.session.completed no trae precio: conserva el plan y no falla (antes: plan NULL → 500).
    let ctx_b = kl_db::TenantCtx::system(B.parse().unwrap(), kl_core::BranchId(1), "test");
    kl_db::scoped(
        &ctx_b,
        "DELETE FROM subscriptions WHERE tenant_id = :tenant",
    )
    .unwrap()
    .execute(db.pool())
    .await
    .unwrap();
    let session = json!({"id": format!("evt_cs_{run}"), "type": "checkout.session.completed", "data": {"object": {
        "id": "cs_1", "customer": "cus_123", "subscription": "sub_123", "status": "complete", "client_reference_id": B, "metadata": {}}}});
    assert_eq!(r.handle(hook(session, "whsec_local")).await.status, 200);
    let row = kl_db::scoped(
        &ctx_b,
        "SELECT plan, stripe_subscription_id FROM subscriptions WHERE tenant_id = :tenant",
    )
    .unwrap()
    .fetch_one_json(db.pool())
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        (row["plan"].as_str(), row["stripe_subscription_id"].as_str()),
        (Some("pro"), Some("sub_123"))
    );
    // Un evento registrado pero sin procesar (falló antes) se vuelve a procesar en el reintento.
    let retry = json!({"id": format!("evt_retry_{run}"), "type": "invoice.payment_failed", "data": {"object": {
        "metadata": {}, "parent": {"subscription_details": {"metadata": {"tenant_id": B}}}}}});
    kl_db::PlatformQuery::new(&kl_db::PlatformToken::system("test"),
        "INSERT INTO billing_events (stripe_event_id, type, target_tenant_id, received_at, payload_hash) VALUES (?, 'invoice.payment_failed', ?, UTC_TIMESTAMP(), 'x')")
        .bind(format!("evt_retry_{run}")).bind(B).execute(db.pool()).await.unwrap();
    let again = r.handle(hook(retry.clone(), "whsec_local")).await;
    assert_eq!(again.status, 200);
    assert_ne!(again.json()["duplicate"], true);
    assert_eq!(status(d.clone()).await.status, "GRACE");
    // Ya procesado: ahora sí es duplicado.
    assert_eq!(
        r.handle(hook(retry, "whsec_local")).await.json()["duplicate"],
        true
    );
    // Restaurar el seed (plan starter) para otras pruebas.
    let t = kl_db::PlatformToken::system("test");
    kl_tenants::apply_plan(
        &db,
        &kl_ddb::Directory::new(d, "kl-local-directory".into()),
        &t,
        B.parse().unwrap(),
        kl_core::Plan::Starter,
    )
    .await
    .unwrap();
}
