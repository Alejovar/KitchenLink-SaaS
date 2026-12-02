//! La auditoría no debe interbloquearse con escrituras concurrentes del mismo tenant y la cadena
//! de hashes debe quedar íntegra. Requiere KL_TEST_DATABASE_URL.

use kl_core::{BranchId, UserId};
use kl_db::audit::{self, AuditAction};

#[tokio::test]
async fn concurrent_audit_writes_keep_chain_without_deadlocks() {
    let Ok(url) = std::env::var("KL_TEST_DATABASE_URL") else {
        return;
    };
    let db = kl_db::Db::connect(&url).await.unwrap();
    let ctx = kl_db::TenantCtx::system(
        "aaaaaaaa-0000-4000-8000-000000000001".parse().unwrap(),
        BranchId(1),
        "test",
    );
    let mut handles = vec![];
    for i in 0..20 {
        let (db, ctx) = (db.clone(), ctx);
        handles.push(tokio::spawn(async move {
            let mut tx = db.begin().await.unwrap();
            audit::record(
                &mut tx,
                &ctx,
                Some(UserId(1)),
                AuditAction::Login,
                "test",
                i,
                serde_json::json!({"i": i}),
            )
            .await?;
            kl_db::commit(tx).await
        }));
    }
    for h in handles {
        h.await.unwrap().expect("sin deadlocks");
    }
    let rows = kl_db::scoped(&ctx,
        "SELECT actor_user_id, action, entity, entity_id, details, created_at AS created_at_raw, prev_hash, hash \
         FROM audit_log WHERE tenant_id = :tenant ORDER BY id ASC")
        .unwrap().fetch_json(db.pool()).await.unwrap();
    assert_eq!(
        audit::verify_chain(&rows, &ctx.tenant_id().as_db()),
        Ok(()),
        "cadena de auditoría íntegra"
    );
}
