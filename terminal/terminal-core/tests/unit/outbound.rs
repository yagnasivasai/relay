use super::*;
use tokio::net::TcpListener;

#[tokio::test]
async fn proxies_preserve_tunnel_bytes_and_resolve_dns_remotely() -> Result<()> {
    for kind in [ProxyKind::HttpConnect, ProxyKind::Socks5] {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let proxy = OutboundProxy {
            kind,
            auth: None,
            host: "127.0.0.1".into(),
            port: listener.local_addr()?.port(),
        };
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await?;
            match kind {
                ProxyKind::HttpConnect => {
                    let expected = b"CONNECT ssh.example.invalid:2222 HTTP/1.1\r\nHost: ssh.example.invalid:2222\r\n\r\n";
                    let mut bytes = vec![0; expected.len()];
                    socket.read_exact(&mut bytes).await?;
                    assert_eq!(bytes, expected);
                    socket
                        .write_all(
                            b"HTTP/1.1 200 Connection Established\r\n\r\nSSH-2.0-fixture\r\n",
                        )
                        .await?;
                }
                ProxyKind::Socks5 => {
                    let mut greeting = [0; 3];
                    socket.read_exact(&mut greeting).await?;
                    assert_eq!(greeting, [5, 1, 0]);
                    socket.write_all(&[5, 0]).await?;
                    let mut request = [0; 5];
                    socket.read_exact(&mut request).await?;
                    assert_eq!(request, [5, 1, 0, 3, 19]);
                    let mut address = [0; 19];
                    socket.read_exact(&mut address).await?;
                    assert_eq!(&address, b"ssh.example.invalid");
                    assert_eq!(socket.read_u16().await?, 2222);
                    let mut reply = vec![5, 0, 0, 1, 127, 0, 0, 1, 0, 22];
                    reply.extend(b"SSH-2.0-fixture\r\n");
                    socket.write_all(&reply).await?;
                }
            }
            Ok::<_, anyhow::Error>(())
        });
        let mut tunnel = tokio::time::timeout(
            super::super::DEADLINE,
            dial(Some(&proxy), "ssh.example.invalid", 2222),
        )
        .await??;
        let mut banner = [0; 17];
        tunnel.read_exact(&mut banner).await?;
        assert_eq!(&banner, b"SSH-2.0-fixture\r\n");
        server.await??;
    }
    Ok(())
}
#[tokio::test]
async fn http_basic_auth_preserves_the_ssh_banner() -> Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let address = listener.local_addr()?;
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await?;
        let expected = b"CONNECT example.invalid:22 HTTP/1.1\r\nHost: example.invalid:22\r\nProxy-Authorization: Basic dGVzdDpmaXh0dXJl\r\n\r\n";
        let mut request = vec![0; expected.len()];
        stream.read_exact(&mut request).await?;
        assert_eq!(request, expected);
        stream.write_all(b"HTTP/1.1 200 OK\r\n\r\nSSH").await
    });
    let mut client = TcpStream::connect(address).await?;
    let credentials = Credentials {
        username: "test",
        password: Zeroizing::new("fixture".into()),
    };
    http_connect(&mut client, "example.invalid", 22, Some(&credentials)).await?;
    let mut banner = [0; 3];
    client.read_exact(&mut banner).await?;
    assert_eq!(&banner, b"SSH");
    server.await??;
    Ok(())
}

#[tokio::test]
async fn socks5_requires_the_configured_method_and_checks_auth_status() -> Result<()> {
    for (method, status, accepted) in [(0, 0, false), (2, 1, false), (2, 0, true)] {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let address = listener.local_addr()?;
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await?;
            let mut greeting = [0; 3];
            stream.read_exact(&mut greeting).await?;
            assert_eq!(greeting, [5, 1, 2]);
            stream.write_all(&[5, method]).await?;
            if method == 2 {
                let expected = b"\x01\x04test\x07fixture";
                let mut request = vec![0; expected.len()];
                stream.read_exact(&mut request).await?;
                assert_eq!(request, expected);
                stream.write_all(&[1, status]).await?;
                if status == 0 {
                    let mut connect = [0; 10];
                    stream.read_exact(&mut connect).await?;
                    assert_eq!(connect, [5, 1, 0, 1, 127, 0, 0, 1, 0, 22]);
                    stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
                }
            }
            Ok::<_, anyhow::Error>(())
        });
        let mut client = TcpStream::connect(address).await?;
        let credentials = Credentials {
            username: "test",
            password: Zeroizing::new("fixture".into()),
        };
        assert_eq!(
            socks_connect(&mut client, "127.0.0.1", 22, Some(&credentials))
                .await
                .is_ok(),
            accepted
        );
        server.await??;
    }
    Ok(())
}
