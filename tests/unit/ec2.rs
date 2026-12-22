use super::*;
use crate::terminal_core::{
    Session, Size,
    ssh::{SshConnection, SshOptions},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
#[ignore = "opt-in EC2 signing fixture that loads the native certificate store"]
async fn sends_signed_request_with_ephemeral_public_key() -> Result<()> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await?;
        let mut headers = Vec::new();
        while !headers.ends_with(b"\r\n\r\n") {
            headers.push(stream.read_u8().await?);
        }
        let headers = std::str::from_utf8(&headers)?;
        ensure!(
            headers
                .to_ascii_lowercase()
                .contains("authorization: aws4-hmac-sha256")
        );
        let length: usize = headers
            .lines()
            .find_map(|line| {
                let (key, value) = line.split_once(':')?;
                key.eq_ignore_ascii_case("content-length")
                    .then_some(value.trim())
            })
            .context("Request Content-Length")?
            .parse()?;
        let mut body = vec![0; length];
        stream.read_exact(&mut body).await?;
        let body = String::from_utf8(body)?;
        ensure!(
            body.contains("i-0123456789abcdef0")
                && body.contains("ec2-user")
                && body.contains("us-east-1a")
        );
        let response = r#"{"Success":true}"#;
        stream.write_all(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/x-amz-json-1.1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()
        ).as_bytes()).await?;
        Ok::<_, anyhow::Error>(body)
    });
    let client = Client::from_conf(
        aws_sdk_ec2instanceconnect::config::Builder::new()
            .behavior_version_latest()
            .region(Region::new("us-east-1"))
            .endpoint_url(endpoint)
            .credentials_provider(aws_sdk_ec2instanceconnect::config::Credentials::new(
                "fixture-access-key",
                "fixture-secret-key",
                None,
                None,
                "fixture",
            ))
            .build(),
    );
    let options = Ec2InstanceConnect {
        instance_id: "i-0123456789abcdef0".into(),
        region: "us-east-1".into(),
        availability_zone: Some("us-east-1a".into()),
        aws_profile: None,
    };
    let key = tokio::time::timeout(
        std::time::Duration::from_secs(15),
        options.push_key(&client, "ec2-user"),
    )
    .await??;
    let body = server.await??;
    assert!(body.contains(&key.public_key().to_openssh()?));
    assert!(!body.contains("fixture-secret-key"));
    Ok(())
}

#[test]
#[ignore = "requires an authorized reachable EC2 instance and local AWS credentials"]
fn live_ec2_instance_connect() -> Result<()> {
    let required =
        |name| std::env::var(name).with_context(|| format!("Set {name} for the live EC2 test"));
    let host_key_sha256 = std::env::var("RELAY_EC2_HOST_FINGERPRINT").ok();
    let known_hosts = std::env::var_os("RELAY_EC2_KNOWN_HOSTS").map(std::path::PathBuf::from);
    ensure!(
        host_key_sha256.is_some() ^ known_hosts.is_some(),
        "Set exactly one of RELAY_EC2_HOST_FINGERPRINT or RELAY_EC2_KNOWN_HOSTS"
    );
    let connection = SshConnection::connect(SshOptions {
        tofu_directory: None,
        ec2_instance_connect: Some(Ec2InstanceConnect {
            instance_id: required("RELAY_EC2_INSTANCE_ID")?,
            region: required("RELAY_EC2_REGION")?,
            availability_zone: std::env::var("RELAY_EC2_AVAILABILITY_ZONE").ok(),
            aws_profile: std::env::var("RELAY_EC2_AWS_PROFILE").ok(),
        }),
        host: required("RELAY_EC2_HOST")?,
        port: 22,
        user: required("RELAY_EC2_USER")?,
        host_key_sha256,
        known_hosts,
        identity_file: None,
        jump_hosts: vec![],
        outbound_proxy: None,
        proxy_command: None,
        agent: false,
        pageant: false,
        agent_forward: false,
        x11: None,
        reuse_key: None,
        login_script: vec![],
        keyboard_interactive: false,
        socks_ports: vec![],
        passphrase_env: None,
        password_env: None,
        saved_password: None,
        saved_key_passphrase: None,
        local_forwards: vec![],
        remote_forwards: vec![],
    })?;
    let _session: Session = connection.terminal(Size::checked(80, 24)?, 200)?;
    connection.disconnect();
    Ok(())
}
