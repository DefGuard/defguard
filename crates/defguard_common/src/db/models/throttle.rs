use sqlx::{PgExecutor, PgPool, Type, query, query_scalar};
use time::Duration;
use tracing::debug;

use crate::datetime::now_utc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Type)]
#[sqlx(type_name = "throttle_scope", rename_all = "snake_case")]
pub enum ThrottleScope {
    /// Web and setup login steps, keyed by username.
    WebLogin,
    /// VPN MFA code guesses and legacy mobile signatures.
    /// Code guesses use `<location_id>:<device_id>`; legacy signatures use the session token hash.
    VpnMfaCode,
    /// VPN MFA step initiations, which can send email codes, keyed by `<location_id>:<device_id>`.
    VpnMfaInitiate,
    /// MFA configuration TOTP/email code guesses, keyed by `<user_id>:<method>`.
    MfaConfigCode,
}

impl ThrottleScope {
    #[must_use]
    pub const fn limit(self) -> i32 {
        match self {
            Self::WebLogin => 5,
            Self::VpnMfaCode => 10,
            Self::VpnMfaInitiate => 20,
            Self::MfaConfigCode => 5,
        }
    }

    const fn window(self) -> Duration {
        match self {
            Self::WebLogin => Duration::minutes(5),
            Self::VpnMfaCode | Self::VpnMfaInitiate | Self::MfaConfigCode => Duration::minutes(15),
        }
    }

    /// Charge one attempt for `key`, returning `false` once the window's limit is used up.
    ///
    /// Call it before the credential is examined, and [`Self::refund`] a correct one.
    pub async fn hit<'e, E: PgExecutor<'e>>(self, executor: E, key: &str) -> sqlx::Result<bool> {
        let now = now_utc();
        let expires_at = now + self.window();
        let attempts = query_scalar!(
            "INSERT INTO throttle AS t (scope, key, attempts, expires_at) \
             VALUES ($1, $2, 1, $4) \
             ON CONFLICT (scope, key) DO UPDATE SET \
                attempts = CASE WHEN t.expires_at <= $3 THEN 1 ELSE t.attempts + 1 END, \
                expires_at = CASE WHEN t.expires_at <= $3 THEN $4 ELSE t.expires_at END \
             RETURNING attempts",
            self as Self,
            key,
            now,
            expires_at,
        )
        .fetch_one(executor)
        .await?;

        Ok(attempts <= self.limit())
    }

    pub async fn refund<'e, E: PgExecutor<'e>>(self, executor: E, key: &str) -> sqlx::Result<()> {
        query!(
            "UPDATE throttle SET attempts = attempts - 1 \
             WHERE scope = $1 AND key = $2 AND attempts > 0",
            self as Self,
            key,
        )
        .execute(executor)
        .await?;

        Ok(())
    }

    /// Whether the next [`Self::hit`] for `key` returns `false`.
    pub async fn is_blocked<'e, E: PgExecutor<'e>>(
        self,
        executor: E,
        key: &str,
    ) -> sqlx::Result<bool> {
        let attempts = query_scalar!(
            "SELECT attempts FROM throttle WHERE scope = $1 AND key = $2 AND expires_at > $3",
            self as Self,
            key,
            now_utc(),
        )
        .fetch_optional(executor)
        .await?;

        Ok(attempts.is_some_and(|attempts| attempts >= self.limit()))
    }
}

pub async fn reap_expired(pool: &PgPool) -> sqlx::Result<u64> {
    let result = query!("DELETE FROM throttle WHERE expires_at < (now() AT TIME ZONE 'UTC')")
        .execute(pool)
        .await?;
    let count = result.rows_affected();
    debug!("Reaped {count} expired throttle row(s)");
    Ok(count)
}

#[cfg(any(test, feature = "test-support"))]
impl ThrottleScope {
    pub async fn attempts(self, pool: &PgPool, key: &str) -> Option<i32> {
        query_scalar!(
            "SELECT attempts FROM throttle WHERE scope = $1 AND key = $2",
            self as Self,
            key,
        )
        .fetch_optional(pool)
        .await
        .unwrap()
    }

    pub async fn end_window(self, pool: &PgPool, key: &str) {
        query!(
            "UPDATE throttle SET expires_at = expires_at - interval '1 day' \
             WHERE scope = $1 AND key = $2",
            self as Self,
            key,
        )
        .execute(pool)
        .await
        .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
    use tokio::task::JoinSet;

    use super::*;
    use crate::db::setup_pool;

    #[sqlx::test]
    async fn test_throttle_limits_failures_per_window(_: PgPoolOptions, options: PgConnectOptions) {
        let pool = setup_pool(options).await;
        let scope = ThrottleScope::WebLogin;
        let limit = scope.limit();

        for _ in 0..limit {
            assert!(scope.hit(&pool, "alice").await.unwrap());
        }
        assert!(scope.is_blocked(&pool, "alice").await.unwrap());

        scope.refund(&pool, "alice").await.unwrap();
        assert!(!scope.is_blocked(&pool, "alice").await.unwrap());
        assert!(scope.hit(&pool, "alice").await.unwrap());
        assert!(!scope.hit(&pool, "alice").await.unwrap());

        assert!(!scope.is_blocked(&pool, "bob").await.unwrap());
        assert!(ThrottleScope::VpnMfaCode.hit(&pool, "alice").await.unwrap());
        assert_eq!(
            ThrottleScope::VpnMfaCode.attempts(&pool, "alice").await,
            Some(1)
        );

        scope.end_window(&pool, "alice").await;
        assert!(!scope.is_blocked(&pool, "alice").await.unwrap());
        assert!(scope.hit(&pool, "alice").await.unwrap());
        assert_eq!(scope.attempts(&pool, "alice").await, Some(1));

        scope.end_window(&pool, "alice").await;
        assert_eq!(reap_expired(&pool).await.unwrap(), 1);
        assert_eq!(scope.attempts(&pool, "alice").await, None);
        assert_eq!(
            ThrottleScope::VpnMfaCode.attempts(&pool, "alice").await,
            Some(1)
        );
    }

    #[sqlx::test]
    async fn test_throttle_concurrent_hits_cannot_pass_limit(
        _: PgPoolOptions,
        options: PgConnectOptions,
    ) {
        let pool = setup_pool(options).await;
        let scope = ThrottleScope::VpnMfaCode;

        let mut tasks = JoinSet::new();
        for _ in 0..2 * scope.limit() {
            let pool = pool.clone();
            tasks.spawn(async move { scope.hit(&pool, "1:1").await.unwrap() });
        }
        let allowed = tasks
            .join_all()
            .await
            .into_iter()
            .filter(|allowed| *allowed)
            .count();

        assert_eq!(allowed, scope.limit() as usize);
        assert_eq!(scope.attempts(&pool, "1:1").await, Some(2 * scope.limit()));
    }

    #[sqlx::test]
    async fn test_mfa_config_throttle_is_user_factor_scoped_and_expires(
        _: PgPoolOptions,
        options: PgConnectOptions,
    ) {
        let pool = setup_pool(options).await;
        let scope = ThrottleScope::MfaConfigCode;
        let totp_key = "41:1";
        let email_key = "41:2";
        let other_user_key = "42:1";

        for _ in 0..scope.limit() {
            assert!(scope.hit(&pool, totp_key).await.unwrap());
        }
        assert!(scope.is_blocked(&pool, totp_key).await.unwrap());
        assert!(scope.hit(&pool, email_key).await.unwrap());
        assert!(scope.hit(&pool, other_user_key).await.unwrap());

        scope.end_window(&pool, totp_key).await;
        assert!(!scope.is_blocked(&pool, totp_key).await.unwrap());
        assert!(scope.hit(&pool, totp_key).await.unwrap());
        assert_eq!(scope.attempts(&pool, totp_key).await, Some(1));
    }

    #[sqlx::test]
    async fn test_mfa_config_concurrent_reservations_count_only_admitted_attempts(
        _: PgPoolOptions,
        options: PgConnectOptions,
    ) {
        let pool = setup_pool(options).await;
        let scope = ThrottleScope::MfaConfigCode;
        let key = "41:1";

        let mut tasks = JoinSet::new();
        for _ in 0..2 * scope.limit() {
            let pool = pool.clone();
            tasks.spawn(async move {
                let mut transaction = pool.begin().await.unwrap();
                let allowed = scope.hit(&mut *transaction, key).await.unwrap();
                if allowed {
                    transaction.commit().await.unwrap();
                } else {
                    transaction.rollback().await.unwrap();
                }
                allowed
            });
        }
        let allowed = tasks
            .join_all()
            .await
            .into_iter()
            .filter(|allowed| *allowed)
            .count();

        assert_eq!(allowed, scope.limit() as usize);
        assert_eq!(scope.attempts(&pool, key).await, Some(scope.limit()));
    }
}
