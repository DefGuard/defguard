use defguard_common::{
    datetime::now_utc,
    db::{NoId, models::WireguardNetwork, setup_pool},
};
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};

use super::{
    super::{DeviceIdentityChallenge, DeviceIdentityChallengePurpose},
    device,
};

#[sqlx::test]
async fn test_challenge_stamped_by_a_core_clock_ahead_of_the_database_is_consumed_once(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let row = device(&pool, "clock-ahead").await;
    let network = WireguardNetwork::default()
        .try_set_address("10.1.1.1/30")
        .unwrap()
        .save(&pool)
        .await
        .unwrap();
    let created_at = (now_utc() + time::Duration::seconds(30)).truncate_to_microsecond();
    let challenge = DeviceIdentityChallenge {
        id: NoId,
        purpose: DeviceIdentityChallengePurpose::PostureConnection,
        device_id: row.id,
        location_id: Some(network.id),
        mfa_session_id: None,
        mfa_session_token_hash: None,
        data: vec![1],
        created_at,
        expires_at: created_at + time::Duration::minutes(2),
        consumed_at: None,
    }
    .save(&pool)
    .await
    .unwrap();
    let consume = || {
        DeviceIdentityChallenge::consume(
            &pool,
            challenge.id,
            row.id,
            DeviceIdentityChallengePurpose::PostureConnection,
            Some(network.id),
            None,
        )
    };
    let consumed = consume()
        .await
        .unwrap()
        .expect("challenge was not consumed");
    assert_eq!(consumed.consumed_at, Some(created_at));
    assert!(
        consume().await.unwrap().is_none(),
        "challenge was consumed twice"
    );
}
