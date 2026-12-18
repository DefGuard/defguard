//! Database fixtures for tests.

use std::{
    net::{IpAddr, Ipv4Addr},
    sync::atomic::{AtomicUsize, Ordering},
};

use sqlx::PgPool;

use crate::db::{
    Id,
    models::{Device, DeviceType, User, device::WireguardNetworkDevice},
};

// Lets one test create several objects.
fn next_suffix() -> usize {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    COUNTER.fetch_add(1, Ordering::Relaxed)
}

/// Saves a user with a unique username and no password.
pub async fn create_user(pool: &PgPool) -> User<Id> {
    let username = format!("test-user-{}", next_suffix());
    User::new(
        username.clone(),
        None,
        "User".to_owned(),
        "Test".to_owned(),
        format!("{username}@test.example"),
        None,
    )
    .save(pool)
    .await
    .expect("failed to create user")
}

/// Saves a user device with a unique name and public key.
pub async fn create_device(pool: &PgPool, user_id: Id) -> Device<Id> {
    let suffix = next_suffix();
    Device::new(
        format!("test-device-{suffix}"),
        format!("test-pubkey-{suffix}"),
        user_id,
        DeviceType::User,
        None,
        true,
    )
    .save(pool)
    .await
    .expect("failed to create device")
}

pub async fn attach_device_to_location(pool: &PgPool, location_id: Id, device_id: Id) {
    WireguardNetworkDevice::new(
        location_id,
        device_id,
        [IpAddr::V4(Ipv4Addr::new(10, 10, 0, 10))],
    )
    .insert(pool)
    .await
    .expect("failed to attach device to location");
}
