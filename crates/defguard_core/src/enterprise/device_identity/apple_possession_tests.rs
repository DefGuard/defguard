use defguard_common::{
    datetime::now_utc,
    db::{
        Id,
        models::{Device, WireguardNetwork, device_identity::DeviceAttestationStatus},
        setup_pool,
    },
};
use defguard_proto::enterprise::{
    attestation::{
        AppleAssertion, PossessionChallenge, PossessionChallengeSolution, Signature,
        SignatureAlgorithm, possession_challenge_solution::Result as Proof,
    },
    posture::DevicePostureData,
};
use sha2::{Digest, Sha256};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use tonic::Code;

use super::{apple::test_support::Evidence, integration_tests::session, possession};
use crate::enterprise::db::models::device_identity::{DeviceIdentity, DeviceIdentityBackend};

struct Setup {
    pool: PgPool,
    device: Device<Id>,
    location_id: Id,
    posture: DevicePostureData,
    evidence: Evidence,
}

async fn setup(options: PgConnectOptions) -> Setup {
    let pool = setup_pool(options).await;
    let (_, device) = session(&pool, "app-attest-posture").await;
    let evidence = Evidence::new();
    let device = DeviceIdentity {
        device_id: device.id,
        backend: DeviceIdentityBackend::AppleAppAttest,
        public_key_der: evidence.public_key_der.clone(),
        apple_sign_count: Some(0),
        tpm_ek_public: None,
        tpm_ek_certificate_chain_der: None,
        android_attestation: None,
        apple_key_id: Some(evidence.key_id.clone()),
    }
    .save_verified(
        &mut pool.acquire().await.unwrap(),
        DeviceAttestationStatus::Attested,
        now_utc(),
    )
    .await
    .unwrap();
    let location_id = WireguardNetwork::default()
        .try_set_address("10.1.1.1/30")
        .unwrap()
        .save(&pool)
        .await
        .unwrap()
        .id;
    Setup {
        pool,
        device,
        location_id,
        posture: DevicePostureData::default(),
        evidence,
    }
}

impl Setup {
    async fn challenge(&self) -> PossessionChallenge {
        possession::issue(
            &self.pool,
            &self.device,
            self.location_id,
            &self.posture,
            possession::Connection::PostureOnly,
        )
        .await
        .unwrap()
    }

    async fn prove(
        &self,
        challenge: &PossessionChallenge,
        proof: Proof,
        commit: bool,
    ) -> Result<(), Code> {
        let solution = PossessionChallengeSolution {
            identity_id: self.device.id.to_string(),
            challenge_id: challenge.challenge_id.clone(),
            result: Some(proof),
        };
        let mut transaction = self.pool.begin().await.unwrap();
        possession::verify_and_consume(
            &mut transaction,
            &self.device,
            self.location_id,
            &self.posture,
            possession::Connection::PostureOnly,
            &solution,
        )
        .await
        .map_err(|status| status.code())?;
        if commit {
            transaction.commit().await.unwrap();
        }
        Ok(())
    }

    async fn prove_counter(
        &self,
        challenge: &PossessionChallenge,
        counter: u32,
        commit: bool,
    ) -> Result<(), Code> {
        let proof = apple(self.evidence.assert(&challenge.data, counter, |_| {}));
        self.prove(challenge, proof, commit).await
    }

    async fn counter(&self) -> Option<i32> {
        DeviceIdentity::find_by_device_id(&self.pool, self.device.id)
            .await
            .unwrap()
            .unwrap()
            .apple_sign_count
    }
}

fn apple(assertion_object: Vec<u8>) -> Proof {
    Proof::AppleAppAttest(AppleAssertion { assertion_object })
}

const DENIED: Result<(), Code> = Err(Code::PermissionDenied);

#[sqlx::test]
async fn test_app_attest_posture_proof_checks_key_app_data_posture_kind_and_counter(
    _: PgPoolOptions,
    options: PgConnectOptions,
) {
    let mut setup = setup(options).await;
    let first = setup.challenge().await;
    let other_app = setup.evidence.assert(&first.data, 1, |auth_data| {
        auth_data[..32].copy_from_slice(&Sha256::digest("82GZ7KN29J.net.other"));
    });
    let mut changed_data = first.data.clone();
    changed_data[0] ^= 1;
    let tpm_signature = Signature {
        algorithm: SignatureAlgorithm::EcdsaSha256 as i32,
        signature: vec![1],
    };
    for (name, proof) in [
        (
            "other key",
            apple(Evidence::new().assert(&first.data, 1, |_| {})),
        ),
        ("other app", apple(other_app)),
        (
            "changed challenge",
            apple(setup.evidence.assert(&changed_data, 1, |_| {})),
        ),
        ("TPM signature", Proof::Signature(tpm_signature)),
    ] {
        assert_eq!(setup.prove(&first, proof, true).await, DENIED, "{name}");
    }
    setup.posture.defguard_client_version = "10.0.0".into();
    assert_eq!(
        setup.prove_counter(&first, 1, true).await,
        DENIED,
        "changed posture"
    );
    setup.posture = DevicePostureData::default();

    // Rejected and rolled back proofs left the challenge unused.
    assert_eq!(setup.prove_counter(&first, 1, false).await, Ok(()));
    assert_eq!(setup.counter().await, Some(0));
    assert_eq!(setup.prove_counter(&first, 1, true).await, Ok(()));
    assert_eq!(setup.counter().await, Some(1));
    assert_eq!(
        setup.prove_counter(&first, 2, true).await,
        DENIED,
        "reused challenge"
    );

    let second = setup.challenge().await;
    for counter in [0, 1, i32::MAX as u32 + 1] {
        assert_eq!(
            setup.prove_counter(&second, counter, true).await,
            DENIED,
            "{counter}"
        );
    }
    assert_eq!(setup.counter().await, Some(1));
    // Apple allows the counter to skip values.
    assert_eq!(setup.prove_counter(&second, 5, true).await, Ok(()));
    assert_eq!(setup.counter().await, Some(5));
}
