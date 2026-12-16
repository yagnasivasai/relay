use super::*;

#[test]
fn forwarded_agent_rejects_mutation_and_unknown_extensions() {
    assert!(allowed_agent_request(&[11]));
    assert!(allowed_agent_request(&[13, 0]));
    assert!(!allowed_agent_request(&[17, 0])); // add key
    assert!(!allowed_agent_request(&[19])); // remove all keys
    assert!(!allowed_agent_request(&[27, 0, 0, 0, 1, b'x']));
}

#[tokio::test]
async fn agent_relay_keeps_mutation_off_the_local_agent() -> Result<()> {
    let (mut remote, channel) = tokio::io::duplex(128);
    let (agent, mut local) = tokio::io::duplex(128);
    let relay = tokio::spawn(filter_agent(channel, agent));
    send_agent_frame(&mut remote, &[19]).await?;
    assert_eq!(agent_frame(&mut remote).await?, [5]);
    send_agent_frame(&mut remote, &[11]).await?;
    assert_eq!(agent_frame(&mut local).await?, [11]);
    send_agent_frame(&mut local, &[12, 0, 0, 0, 0]).await?;
    assert_eq!(agent_frame(&mut remote).await?, [12, 0, 0, 0, 0]);
    relay.abort();
    Ok(())
}

#[tokio::test]
async fn x11_relay_authenticates_to_local_loopback() -> Result<()> {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let route = X11Route {
        port: listener.local_addr()?.port(),
        screen: 0,
        fake: [7; 16],
        real: Zeroizing::new([8; 16]),
    };
    let (mut remote, channel) = tokio::io::duplex(128);
    let relay = tokio::spawn(async move { route.proxy(channel).await });
    let mut setup = vec![b'B', 0, 0, 11, 0, 0, 0, 18, 0, 16, 0, 0];
    setup.extend(X11_PROTOCOL);
    setup.extend([0, 0]);
    setup.extend([7; 16]);
    remote.write_all(&setup).await?;
    let (mut local, _) = timeout(DEADLINE, listener.accept()).await??;
    let mut credentials = [0; 48];
    local.read_exact(&mut credentials).await?;
    assert_eq!(&credentials[..32], &setup[..32]);
    assert_eq!(&credentials[32..], &[8; 16]);
    local.write_all(b"X").await?;
    assert_eq!(remote.read_u8().await?, b'X');
    relay.abort();
    Ok(())
}

#[tokio::test]
async fn x11_setup_replaces_only_the_matching_cookie() -> Result<()> {
    let route = X11Route {
        port: 6000,
        screen: 0,
        fake: [7; 16],
        real: Zeroizing::new([8; 16]),
    };
    for cookie in [[7; 16], [9; 16]] {
        let mut setup = vec![b'l', 0, 11, 0, 0, 0, 18, 0, 16, 0, 0, 0];
        setup.extend(X11_PROTOCOL);
        setup.extend([0, 0]);
        setup.extend(cookie);
        let result = route.setup(&mut &setup[..]).await;
        if cookie == route.fake {
            let (_, credentials) = result?;
            assert_eq!(&credentials[20..], &[8; 16]);
        } else {
            assert!(result.is_err());
        }
    }
    Ok(())
}
