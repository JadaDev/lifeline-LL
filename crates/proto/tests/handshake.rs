use lifeline_proto::auth::{self, AuthError, Verifier};
use lifeline_proto::{Record, SecureReader, SecureWriter};
use std::net::{TcpListener, TcpStream};
use std::sync::OnceLock;
use std::thread;

const PASSWORD: &str = "correct horse battery";

fn verifier() -> &'static Verifier {
    static V: OnceLock<Verifier> = OnceLock::new();
    V.get_or_init(|| auth::register(PASSWORD).unwrap())
}

type Side = Result<(SecureReader<TcpStream>, SecureWriter<TcpStream>), AuthError>;

fn login(password: &str) -> (Side, Side) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let v = verifier();
    let server = thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let hello = auth::server_hello(&mut s)?;
        auth::server(s, &hello, v)
    });
    let client = auth::client(TcpStream::connect(addr).unwrap(), password);
    (client, server.join().unwrap())
}

#[test]
fn right_password_opens_a_channel_both_ways() {
    let (c, s) = login(PASSWORD);
    let ((mut crx, mut ctx), (mut srx, mut stx)) = (c.unwrap(), s.unwrap());
    ctx.json(&"hello").unwrap();
    assert_eq!(srx.json::<String>().unwrap(), "hello");
    let big = vec![7u8; 1_000_000];
    let sent = big.clone();
    let t = thread::spawn(move || stx.data(&sent).unwrap());
    assert!(matches!(crx.next().unwrap(), Record::Data(d) if d == big));
    t.join().unwrap();
}

#[test]
fn wrong_password_fails_on_both_sides() {
    let (c, s) = login("correct horse batterz");
    assert!(matches!(c, Err(AuthError::BadPassword)));
    assert!(matches!(s, Err(AuthError::BadPassword)));
}

#[test]
fn stored_verifier_does_not_contain_the_password() {
    let v = verifier();
    for blob in [&v.setup, &v.record] {
        assert!(!blob.windows(PASSWORD.len()).any(|w| w == PASSWORD.as_bytes()));
    }
}

#[test]
fn altered_replayed_or_reordered_records_are_rejected() {
    let key = [3u8; 32];
    let mut wire = Vec::new();
    let mut w = SecureWriter::new(&mut wire, &key);
    w.json(&"one").unwrap();
    w.json(&"two").unwrap();
    drop(w);
    let half = wire.len() / 2;
    let read = |bytes: &[u8]| {
        let mut r = SecureReader::new(bytes, &key);
        (r.json::<String>().ok(), r.json::<String>().ok())
    };
    assert_eq!(read(&wire), (Some("one".into()), Some("two".into())));
    for i in 0..half {
        let mut bad = wire.clone();
        bad[i] ^= 1;
        assert_eq!(read(&bad).0, None, "byte {i}");
    }
    assert_eq!(read(&wire[half..]).0, None, "reordered");
    let replay = [&wire[..half], &wire[..half]].concat();
    assert_eq!(read(&replay), (Some("one".into()), None));
}

/// Hostile sign-in messages must be refused cleanly, never crash the agent or get in.
#[test]
fn malformed_sign_ins_are_refused() {
    let mut x = 0x9e3779b97f4a7c15u64;
    let mut random = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as u8
    };
    for i in 0..400usize {
        let hello: Vec<u8> = (0..i % 200).map(|_| random()).collect();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (s, _) = l.accept().unwrap();
        drop(c);
        assert!(auth::server(s, &hello, verifier()).is_err());
    }
    // A length that promises more than the limit is refused before anything is read.
    use std::io::Write;
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
    c.write_all(b"LFLINE\x00\x01\xff\xff").unwrap();
    assert!(auth::server_hello(&mut l.accept().unwrap().0).is_err());
}
