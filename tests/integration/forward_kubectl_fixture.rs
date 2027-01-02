use std::{
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener},
};

fn echo(mut wire: std::net::TcpStream) -> std::io::Result<()> {
    let timeout = Some(std::time::Duration::from_secs(5));
    wire.set_read_timeout(timeout)?;
    wire.set_write_timeout(timeout)?;
    let mut bytes = [0; 4];
    wire.read_exact(&mut bytes)?;
    wire.write_all(&bytes)
}

fn main() -> std::io::Result<()> {
    let arguments: Vec<_> = std::env::args().collect();
    if arguments[1..]
        .windows(2)
        .any(|args| args == ["get", "pods"])
    {
        assert!(arguments[1].starts_with("--context=fixture-"));
        println!("REFRESH_FIXTURE_POD");
        return Ok(());
    }
    assert!(
        arguments
            .iter()
            .any(|arg| arg == "--context=forward-fixture")
    );
    assert!(arguments.iter().any(|arg| arg == "--address=127.0.0.1"));
    assert!(arguments.iter().any(|arg| arg == "service/fixture"));
    let (local, remote) = arguments.last().unwrap().split_once(':').unwrap();
    let port = local.parse::<u16>().unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    println!("Forwarding from 127.0.0.1:{port} -> {remote}");
    std::io::stdout().flush()?;
    // A probe can connect without sending a request. Keep it independent of the smoke client.
    for wire in listener.incoming() {
        let wire = wire?;
        std::thread::spawn(move || {
            let _ = echo(wire);
        });
    }
    Ok(())
}
