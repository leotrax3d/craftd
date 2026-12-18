use tokio::io::{duplex, AsyncWriteExt, DuplexStream};

use super::*;

fn pkt(id: i32, kind: i32, body: &[u8]) -> Packet {
    Packet {
        id,
        kind,
        body: body.to_vec(),
    }
}

#[test]
fn encodes_known_packet() {
    let bytes = pkt(1, TYPE_LOGIN, b"pw").encode().expect("encode");
    assert_eq!(
        bytes,
        [12, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, b'p', b'w', 0, 0]
    );
    // Empty body: just the 10 fixed bytes.
    let bytes = pkt(7, 0, b"").encode().expect("encode");
    assert_eq!(&bytes[..4], [10, 0, 0, 0]);
    assert_eq!(bytes.len(), 14);
}

#[test]
fn decode_roundtrip_and_errors() {
    let packet = pkt(-1, TYPE_COMMAND, "héllo".as_bytes());
    let bytes = packet.encode().expect("encode");
    assert_eq!(Packet::decode(&bytes[4..]).expect("decode"), packet);

    assert!(matches!(
        Packet::decode(&[0; 9]),
        Err(RconError::Protocol(_))
    ));
    let mut bad = bytes[4..].to_vec();
    *bad.last_mut().expect("byte") = 1;
    assert!(matches!(Packet::decode(&bad), Err(RconError::Protocol(_))));
}

#[test]
fn refuses_oversized_body() {
    assert!(pkt(1, 2, &vec![b'a'; MAX_BODY_OUT]).encode().is_ok());
    assert!(matches!(
        pkt(1, 2, &vec![b'a'; MAX_BODY_OUT + 1]).encode(),
        Err(RconError::TooLong)
    ));
}

#[tokio::test]
async fn read_packet_validates_length() {
    for len in [-5i32, 0, 9, MAX_PACKET_IN as i32 + 1, i32::MAX] {
        let mut data = len.to_le_bytes().to_vec();
        data.extend_from_slice(&[0; 32]);
        let mut r = &data[..];
        assert!(
            matches!(read_packet(&mut r).await, Err(RconError::Protocol(_))),
            "{len}"
        );
    }
    // Truncated stream.
    let mut r = &[12u8, 0, 0, 0, 1][..];
    assert!(matches!(read_packet(&mut r).await, Err(RconError::Io(_))));
}

/// Writes the packets a Minecraft server would answer with.
async fn write_all(s: &mut DuplexStream, packets: &[Packet]) {
    for p in packets {
        s.write_all(&p.to_bytes()).await.expect("write");
    }
}

/// Server side of a login: checks the password, answers with success or -1.
async fn serve_login(s: &mut DuplexStream, password: &str) -> bool {
    let login = read_packet(s).await.expect("login");
    assert_eq!(login.kind, TYPE_LOGIN);
    let ok = login.body == password.as_bytes();
    let id = if ok { login.id } else { -1 };
    write_all(s, &[pkt(id, TYPE_COMMAND, b"")]).await;
    ok
}

#[tokio::test]
async fn login_ok_and_wrong_password() {
    let (client, mut server) = duplex(4096);
    let srv = tokio::spawn(async move { serve_login(&mut server, "secret").await });
    RconClient::login(client, "secret").await.expect("login");
    assert!(srv.await.expect("join"));

    let (client, mut server) = duplex(4096);
    let srv = tokio::spawn(async move { serve_login(&mut server, "secret").await });
    let err = RconClient::login(client, "wrong").await.expect_err("err");
    assert!(matches!(err, RconError::AuthFailed));
    assert!(!srv.await.expect("join"));
}

#[tokio::test]
async fn login_skips_empty_output_packet() {
    let (client, mut server) = duplex(4096);
    tokio::spawn(async move {
        let login = read_packet(&mut server).await.expect("login");
        write_all(
            &mut server,
            &[
                pkt(login.id, TYPE_RESPONSE, b""),
                pkt(login.id, TYPE_COMMAND, b""),
            ],
        )
        .await;
    });
    RconClient::login(client, "x").await.expect("login");
}

/// Reads a command and answers with `chunks`, like Minecraft.
async fn serve_exec(s: &mut DuplexStream, chunks: &[&[u8]]) -> String {
    let cmd = read_packet(s).await.expect("command");
    assert_eq!(cmd.kind, TYPE_COMMAND);
    let mut reply: Vec<Packet> = chunks
        .iter()
        .map(|c| pkt(cmd.id, TYPE_RESPONSE, c))
        .collect();
    if reply.is_empty() {
        reply.push(pkt(cmd.id, TYPE_RESPONSE, b""));
    }
    write_all(s, &reply).await;
    String::from_utf8(cmd.body).expect("utf8")
}

async fn connected() -> (RconClient<DuplexStream>, DuplexStream) {
    let (client, mut server) = duplex(1 << 20);
    let login = tokio::spawn(async move {
        serve_login(&mut server, "pw").await;
        server
    });
    let client = RconClient::login(client, "pw").await.expect("login");
    (client, login.await.expect("join"))
}

#[tokio::test]
async fn exec_single_packet() {
    let (mut client, mut server) = connected().await;
    let srv = tokio::spawn(async move {
        serve_exec(&mut server, &[b"There are 0 of a max of 20 players online"]).await
    });
    let out = client.exec("list").await.expect("exec");
    assert_eq!(out.text, "There are 0 of a max of 20 players online");
    assert!(!out.truncated);
    assert_eq!(srv.await.expect("join"), "list");
}

#[tokio::test]
async fn exec_multi_packet_and_empty_output() {
    let (mut client, mut server) = connected().await;
    let big_a = vec![b'a'; 4096];
    let big_b = vec![b'b'; 100];
    let srv = tokio::spawn(async move {
        serve_exec(&mut server, &[&big_a, &big_b]).await;
        serve_exec(&mut server, &[]).await;
        server
    });
    let out = client.exec("help").await.expect("exec");
    assert_eq!(out.text.len(), 4196);
    assert!(out.text.starts_with("aaa") && out.text.ends_with("bbb"));
    // Ids move on between commands and no output is fine.
    let out = client.exec("save-all").await.expect("exec");
    assert_eq!(out.text, "");
    srv.await.expect("join");
}

#[tokio::test]
async fn exec_ignores_foreign_packets_and_strips_formatting() {
    let (mut client, mut server) = connected().await;
    let srv = tokio::spawn(async move {
        let cmd = read_packet(&mut server).await.expect("command");
        write_all(
            &mut server,
            &[
                pkt(cmd.id + 1000, TYPE_RESPONSE, b"stale output"),
                pkt(cmd.id, TYPE_RESPONSE, "§aHello §lworld".as_bytes()),
            ],
        )
        .await;
    });
    let out = client.exec("say hi").await.expect("exec");
    assert_eq!(out.text, "Hello world");
    srv.await.expect("join");
}

#[tokio::test]
async fn exec_output_is_capped() {
    let (mut client, mut server) = connected().await;
    let srv = tokio::spawn(async move {
        let chunk = vec![b'x'; 4096];
        let chunks: Vec<&[u8]> = vec![&chunk[..]; 20];
        serve_exec(&mut server, &chunks).await;
        server
    });
    let out = client.exec("big").await.expect("exec");
    assert_eq!(out.text.len(), MAX_OUTPUT);
    assert!(out.truncated);
    srv.await.expect("join");
}

#[tokio::test(start_paused = true)]
async fn exec_times_out_without_reply() {
    let (mut client, _server) = connected().await;
    let err = client.exec("list").await.expect_err("err");
    assert!(matches!(err, RconError::Timeout));
}

#[tokio::test]
async fn exec_refuses_oversized_command() {
    let (mut client, _server) = connected().await;
    let err = client
        .exec(&"a".repeat(MAX_BODY_OUT + 1))
        .await
        .expect_err("err");
    assert!(matches!(err, RconError::TooLong));
}

#[test]
fn validates_commands() {
    assert_eq!(validate_command("list"), Ok("list"));
    assert_eq!(validate_command("  say hi  "), Ok("say hi"));
    assert_eq!(validate_command("/say hi"), Ok("say hi"));
    assert_eq!(validate_command("say héllo §"), Ok("say héllo §"));
    for empty in ["", "   ", "/", " / "] {
        assert_eq!(
            validate_command(empty),
            Err(CommandError::Empty),
            "{empty:?}"
        );
    }
    for bad in [
        "say hi\nop me",
        "say hi\r",
        "say\thi",
        "\x1b[2Jlist",
        "li\0st",
        "say \u{7f}",
        "say \u{85}",
        "say \u{2028}x\n",
    ] {
        // U+2028 is not a control character in Unicode terms (Zl); the
        // newline in that last case is.
        assert_eq!(
            validate_command(bad),
            Err(CommandError::ControlChars),
            "{bad:?}"
        );
    }
    assert!(validate_command(&"a".repeat(MAX_COMMAND_BYTES)).is_ok());
    assert_eq!(
        validate_command(&"a".repeat(MAX_COMMAND_BYTES + 1)),
        Err(CommandError::TooLong)
    );
    // Length counts bytes, not characters.
    assert_eq!(
        validate_command(&"é".repeat(MAX_COMMAND_BYTES / 2 + 1)),
        Err(CommandError::TooLong)
    );
}

#[tokio::test(start_paused = true)]
async fn exec_ends_after_an_exactly_full_packet_without_follow_up() {
    let (mut client, mut server) = connected().await;
    let full = vec![b'a'; CHUNK];
    let srv = tokio::spawn(async move {
        serve_exec(&mut server, &[&full]).await;
        server
    });
    let out = client.exec("x").await.expect("exec");
    assert_eq!(out.text.len(), CHUNK);
    srv.await.expect("join");
}

#[tokio::test]
async fn exec_sends_only_the_command() {
    let (mut client, mut server) = connected().await;
    let srv = tokio::spawn(async move {
        serve_exec(&mut server, &[b"ok"]).await;
        let extra =
            tokio::time::timeout(Duration::from_millis(100), read_packet(&mut server)).await;
        assert!(extra.is_err(), "unexpected extra packet");
    });
    client.exec("list").await.expect("exec");
    srv.await.expect("join");
}
