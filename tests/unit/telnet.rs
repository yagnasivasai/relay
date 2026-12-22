use super::*;
use crate::terminal_core::Session;
use std::{net::TcpListener, thread, time::Instant};

#[test]
fn telnet_session_negotiates_and_renders_a_loopback_echo() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (ready, negotiated) = std::sync::mpsc::channel();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        socket.write_all(&[IAC, WILL, ECHO, IAC, DO, NAWS]).unwrap();
        let mut negotiation = [0; 15];
        socket.read_exact(&mut negotiation).unwrap();
        assert_eq!(
            &negotiation[..],
            &[
                IAC, DO, ECHO, IAC, WILL, NAWS, IAC, SB, NAWS, 0, 80, 0, 24, IAC, SE
            ]
        );
        ready.send(()).unwrap();
        let mut input = [0; 6];
        socket.read_exact(&mut input).unwrap();
        assert_eq!(&input, b"test\r\n");
        socket.write_all(b"telnet echo\r\n").unwrap();
        let mut byte = [0];
        assert_eq!(socket.read(&mut byte).unwrap(), 0);
    });
    let mut session =
        Session::open_telnet("127.0.0.1", port, Size::checked(80, 24).unwrap(), 200).unwrap();
    negotiated.recv_timeout(Duration::from_secs(4)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    let mut cells = Vec::new();
    assert!(session.input("test\r".into()).unwrap());
    loop {
        if let Some(view) = session.try_snapshot(None, &mut cells).unwrap()
            && cells.chunks_exact(view.columns).any(|row| {
                row.iter()
                    .map(|cell| cell.character)
                    .take(11)
                    .eq("telnet echo".chars())
            })
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Telnet echo did not reach the VT grid"
        );
        thread::sleep(Duration::from_millis(10));
    }
    session.close();
    server.join().unwrap();
}
