use anyhow::{Context, Result, ensure};
use aws_sdk_ec2instanceconnect::{Client, config::Region, error::DisplayErrorContext};
use russh::keys::{Algorithm, PrivateKey};

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Ec2InstanceConnect {
    pub instance_id: String,
    pub region: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub availability_zone: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aws_profile: Option<String>,
}

impl Ec2InstanceConnect {
    pub fn validate(&self) -> Result<()> {
        let id = self.instance_id.strip_prefix("i-").unwrap_or_default();
        ensure!(
            matches!(id.len(), 8 | 17)
                && id
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "Enter the EC2 instance ID (i- followed by lowercase hexadecimal digits)"
        );
        ensure!(
            self.region.len() <= 32
                && self.region.contains('-')
                && self
                    .region
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_lowercase)
                && self
                    .region
                    .as_bytes()
                    .last()
                    .is_some_and(u8::is_ascii_digit)
                && self
                    .region
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "Enter a valid AWS Region"
        );
        if let Some(zone) = &self.availability_zone {
            ensure!(
                zone.len() <= 32
                    && zone.starts_with(&self.region)
                    && zone.len() > self.region.len()
                    && zone
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
                "The Availability Zone must belong to the selected Region"
            );
        }
        if let Some(profile) = &self.aws_profile {
            ensure!(
                !profile.trim().is_empty() && !profile.chars().any(char::is_control),
                "Enter a valid AWS profile name"
            );
        }
        Ok(())
    }

    pub(super) async fn ephemeral_key(&self, user: &str) -> Result<PrivateKey> {
        self.validate()?;
        let mut config = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .region(Region::new(self.region.clone()));
        if let Some(profile) = &self.aws_profile {
            let provider = aws_config::profile::ProfileFileCredentialsProvider::builder()
                .configure(
                    &aws_config::provider_config::ProviderConfig::default()
                        .with_region(Some(Region::new(self.region.clone()))),
                )
                .profile_name(profile)
                .build();
            config = config.profile_name(profile).credentials_provider(provider);
        }
        let client = Client::new(&config.load().await);
        self.push_key(&client, user).await
    }

    async fn push_key(&self, client: &Client, user: &str) -> Result<PrivateKey> {
        let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)
            .context("Generating an ephemeral EC2 SSH key")?;
        let public_key = key.public_key().to_openssh()?;
        let response = client
            .send_ssh_public_key()
            .instance_id(&self.instance_id)
            .instance_os_user(user)
            .set_availability_zone(self.availability_zone.clone())
            .ssh_public_key(public_key)
            .send()
            .await
            .map_err(|error| {
                anyhow::anyhow!(
                    "AWS SendSSHPublicKey failed: {}",
                    DisplayErrorContext(&error)
                )
            })?;
        ensure!(response.success(), "AWS declined the temporary SSH key");
        Ok(key)
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/terminal_core/ec2.rs"]
mod tests;
