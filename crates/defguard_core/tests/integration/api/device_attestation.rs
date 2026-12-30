use defguard_certs::parse_pem_certificate;
use defguard_common::db::{
    Id,
    models::{Device, DeviceType, device::DeviceVerificationStatus},
    setup_pool,
};
use defguard_core::enterprise::{
    handlers::device_attestation::TpmCaCertificatePem, tpm::trust_bundle::tpm_trust_bundle,
};
use reqwest::StatusCode;
use serde_json::{Value, json};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};

use super::common::{
    authenticate_admin, client::TestClient, get_db_device, get_db_user, make_network,
    make_test_client,
};

const CERTIFICATES_URL: &str = "/api/v1/device-attestation/certificates";

async fn setup(options: PgConnectOptions) -> TestClient {
    let pool = setup_pool(options).await;
    let (mut client, _) = make_test_client(pool).await;
    authenticate_admin(&mut client).await;
    client
}

async fn list(client: &TestClient, query: &str) -> Value {
    let response = client
        .get(format!("{CERTIFICATES_URL}?{query}"))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    response.json().await
}

fn field<'a>(page: &'a Value, name: &str) -> Vec<&'a str> {
    page["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item[name].as_str().unwrap())
        .collect()
}

#[sqlx::test]
async fn test_list_tpm_ca_certificates(_: PgPoolOptions, options: PgConnectOptions) {
    let client = setup(options).await;

    let page = list(&client, "").await;
    let names = field(&page, "common_name");
    assert_eq!(names.len(), 50);
    assert_eq!(
        page["pagination"]["total_items"].as_u64().unwrap(),
        tpm_trust_bundle().entries().len() as u64
    );
    let mut sorted = names.clone();
    sorted.sort_by_key(|name| name.to_lowercase());
    assert_eq!(names, sorted);

    let page = list(&client, "search=INFINEON&per_page=100").await;
    let total = page["pagination"]["total_items"].as_u64().unwrap();
    assert!(total > 0);
    assert!(
        page["data"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item.to_string().to_lowercase().contains("infineon"))
    );

    let page = list(&client, "search=no-such-certificate-authority").await;
    assert_eq!(page["pagination"]["total_items"].as_u64().unwrap(), 0);
    assert_eq!(
        page["data"].as_array().unwrap().as_slice(),
        [] as [Value; 0]
    );

    let page = list(&client, "sort_by=not_after&sort_order=desc&per_page=100").await;
    let not_after = field(&page, "not_after");
    assert!(not_after.windows(2).all(|pair| pair[0] >= pair[1]));
}

#[sqlx::test]
async fn test_get_tpm_ca_certificate_pem(_: PgPoolOptions, options: PgConnectOptions) {
    let client = setup(options).await;
    let sha256 = &tpm_trust_bundle().entries()[0].info.sha256;

    let response = client
        .get(format!("{CERTIFICATES_URL}/{sha256}/pem"))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body: TpmCaCertificatePem = response.json().await;
    let der = parse_pem_certificate(&body.pem).unwrap();
    assert_eq!(sha256::digest(der.as_ref()), *sha256);

    let response = client
        .get(format!("{CERTIFICATES_URL}/{}/pem", "00".repeat(32)))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[sqlx::test]
async fn test_tpm_ca_certificates_require_admin(_: PgPoolOptions, options: PgConnectOptions) {
    let pool = setup_pool(options).await;
    let (mut client, _) = make_test_client(pool).await;
    client.login_user("hpotter", "pass123").await;
    let sha256 = &tpm_trust_bundle().entries()[0].info.sha256;

    let response = client.get(CERTIFICATES_URL).send().await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let response = client
        .get(format!("{CERTIFICATES_URL}/{sha256}/pem"))
        .send()
        .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

/// Omits the identity row because the key change guard uses the attestation status.
async fn verified_device(pool: &PgPool, user_id: Id, status: &str) -> Device<Id> {
    let device = Device::new(
        format!("{status}-device"),
        format!("{status}-pubkey"),
        user_id,
        DeviceType::User,
        None,
        true,
    )
    .save(pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE device SET attestation_status = $1::device_attestation_status, \
         attested_at = CASE WHEN $1 LIKE 'attested%' THEN now() AT TIME ZONE 'UTC' END, \
         verification = 'verified' WHERE id = $2",
    )
    .bind(status)
    .bind(device.id)
    .execute(pool)
    .await
    .unwrap();
    get_db_device(pool, device.id).await
}

async fn modify(client: &TestClient, device: &Device<Id>, name: &str, key: &str) -> StatusCode {
    client
        .put(format!("/api/v1/device/{}", device.id))
        .json(&json!({"name": name, "wireguard_pubkey": key, "description": null}))
        .send()
        .await
        .status()
}

#[sqlx::test]
async fn test_wireguard_key_change_is_refused_for_attested_devices_and_resets_verification(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let pool = setup_pool(options).await;
    let (mut client, _) = make_test_client(pool.clone()).await;
    authenticate_admin(&mut client).await;
    make_network(&client, "network").await;
    let admin = get_db_user(&pool, "admin").await;

    for status in ["attested", "attested_manually"] {
        let before = verified_device(&pool, admin.id, status).await;
        assert!(before.attested_at.is_some());
        let response = modify(&client, &before, &before.name, "new-pubkey").await;
        assert_eq!(response, StatusCode::BAD_REQUEST, "{status}");
        assert_eq!(get_db_device(&pool, before.id).await, before, "{status}");

        let new_name = format!("{status}-renamed");
        let response = modify(&client, &before, &new_name, &before.wireguard_pubkey).await;
        assert_eq!(response, StatusCode::OK, "{status}");
        let after = get_db_device(&pool, before.id).await;
        assert_eq!(after.name, new_name);
        assert_eq!(after.attestation_status, before.attestation_status);
        assert_eq!(after.attested_at, before.attested_at);
        assert_eq!(after.verification, DeviceVerificationStatus::Verified);
    }

    for status in ["not_attested", "unrecognized", "attestation_failed"] {
        let before = verified_device(&pool, admin.id, status).await;
        let new_key = format!("{status}-new-pubkey");
        let response = modify(&client, &before, &before.name, &new_key).await;
        assert_eq!(response, StatusCode::OK, "{status}");
        let after = get_db_device(&pool, before.id).await;
        assert_eq!(after.wireguard_pubkey, new_key);
        assert_eq!(after.attestation_status, before.attestation_status);
        assert_eq!(after.verification, DeviceVerificationStatus::Unverified);
    }
}
