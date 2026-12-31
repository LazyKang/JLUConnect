use super::*;
use sha2::Sha256;

// Fixtures obtained by running the original C# codec with these synthetic inputs.
#[test]
fn matches_original_packet_fixtures() {
    let mac = [2, 10, 11, 12, 13, 14];
    let ip = [192, 0, 2, 18];
    for (pass, expected) in [
        (
            "x",
            "4ae9c9bd870de9bfcb379fd8cdf766115fca31c12b80564aa1486dbe2cfaecec",
        ),
        (
            "abcd",
            "54878d459b84813df5bbe9332871d1ff245d0843c125fbfb7ca3f2d42012873c",
        ),
        (
            "fictional-demo",
            "c6a50da41e2316b2a4859bb7c8b61609276ad1fb65c914f93897064a421bb5d5",
        ),
        (
            "042abcde12345678900",
            "ce0769d5c286a3752953a12bc37e4cd16bd8aa5dd5cf5e292f6ffa5c33cb5b97",
        ),
    ] {
        let account = Login::new("test-user".into(), pass.into()).unwrap();
        let (p, _) = login_packet(&account, &[7, 8, 9, 10], ip, mac, "TEST-PC", [10, 11]);
        assert_eq!(fingerprint(&p), expected);
    }
    let k = keep40(3, [0xdc, 2], [1, 2, 3, 4], Some(ip), [10, 11]);
    assert_eq!(
        fingerprint(&k),
        "436aa41be5cdf28254b7b4e75052b2ed121a9361e364e6a67a0f8583d3a91a04"
    );
}
fn fingerprint(bytes: &[u8]) -> String {
    use sha2::Digest;
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
#[test]
fn reply_codes_map_precisely() {
    assert_eq!(Failure::from_reply(0x07), Failure::IpMismatch);
    assert_eq!(Failure::from_reply(0x08), Failure::AlreadyOnline);
    assert_eq!(Failure::from_reply(0x15), Failure::ClientVersion);
    assert_eq!(Failure::from_reply(0x17), Failure::DhcpRequired);
    for code in [0x07, 0x08, 0x15, 0x17] {
        assert!(!Failure::from_reply(code).transient());
    }
}
#[test]
fn terminal_errors_never_retry() {
    for code in [1, 3, 4, 5, 7, 11, 20, 21, 22, 23, 255] {
        assert!(!Failure::from_reply(code).transient())
    }
    assert!(Failure::from_reply(2).transient());
    assert!(!Failure::PortOccupied.transient());
}
#[tokio::test]
async fn loopback_session_and_logout() {
    let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    socket.connect(server.local_addr().unwrap()).await.unwrap();
    let fake = tokio::spawn(async move {
        let mut buf = [0u8; 512];
        for (request, size, response) in [
            (1, 20, 2),
            (3, 338, 4),
            (255, 38, 7),
            (7, 40, 7),
            (7, 40, 7),
            (7, 40, 7),
            (1, 20, 2),
            (6, 80, 4),
        ] {
            let (n, addr) = server.recv_from(&mut buf).await.unwrap();
            assert_eq!((buf[0], n), (request, size));
            let mut resp = [0u8; 40];
            resp[0] = response;
            server.send_to(&resp, addr).await.unwrap();
        }
    });
    let account = Login::new("test".into(), "offline".into()).unwrap();
    let mut sess = Session::start(socket, &account, Ipv4Addr::LOCALHOST, [2, 1, 2, 3, 4, 5])
        .await
        .unwrap();
    let rtt = sess.heartbeat().await.unwrap();
    assert!(rtt >= 0.0 && rtt < 1000.0);
    sess.logout(&account).await;
    timeout(Duration::from_secs(2), fake)
        .await
        .unwrap()
        .unwrap();
}
#[tokio::test]
async fn malformed_response_is_rejected() {
    let s = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let c = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    c.connect(s.local_addr().unwrap()).await.unwrap();
    s.send_to(&[2], c.local_addr().unwrap()).await.unwrap();
    assert_eq!(challenge(&c, 4, 200).await, Err(Failure::ServerRejected));
}
#[test]
fn gateway_html_parser_handles_jlu_and_fee_enabled() {
    let sample = "flow0=flow%1024;fee1=fee-fee%100;time='24680     ';flow='54844780  ';fsele=0;fee='1234567890';";
    let parsed = parse_gateway_html(sample, 1700000000).unwrap();
    assert_eq!(parsed.used_minutes, 24680);
    assert_eq!(parsed.used_flow_kb, 54844780);
    assert_eq!(parsed.gateway_balance_cents, None);
    assert_eq!(parsed.fetched_at, 1700000000);

    let with_fee = "time='120 ';flow='1024 ';fsele=1;fee='605000';";
    let parsed2 = parse_gateway_html(with_fee, 1700000001).unwrap();
    assert_eq!(parsed2.gateway_balance_cents, Some(6050));

    assert!(parse_gateway_html("<html>no fields</html>", 0).is_none());
}
