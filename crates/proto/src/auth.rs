use crate::secure::{SecureReader, SecureWriter};
use hkdf::Hkdf;
use opaque_ke::argon2::Argon2;
use opaque_ke::rand::rngs::OsRng;
use opaque_ke::{
    CipherSuite, ClientLogin, ClientLoginFinishParameters, ClientRegistration,
    ClientRegistrationFinishParameters, CredentialFinalization, CredentialRequest,
    CredentialResponse, RegistrationResponse, RegistrationUpload, ServerLogin,
    ServerLoginParameters, ServerRegistration, ServerSetup,
};
use sha2::Sha256;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use zeroize::Zeroizing;

const MAGIC: &[u8; 8] = b"LFLINE\x00\x01";
const CONTEXT: &[u8] = b"lifeline/1";
const IDENTITY: &[u8] = b"owner";
const MAX_HANDSHAKE: usize = 2048;

struct Suite;
impl CipherSuite for Suite {
    type OprfCs = opaque_ke::Ristretto255;
    type KeyExchange = opaque_ke::TripleDh<opaque_ke::Ristretto255, sha2::Sha512>;
    type Ksf = Argon2<'static>;
}

/// What the receiver keeps on disk. Neither value contains the password.
pub struct Verifier {
    pub setup: Vec<u8>,
    pub record: Vec<u8>,
}

#[derive(Debug)]
pub enum AuthError {
    /// The password is wrong, or the other side is not the machine it claims to be.
    BadPassword,
    /// The peer does not speak this protocol. No password attempt was made.
    NotLifeline,
    Io(io::Error),
}

impl From<io::Error> for AuthError {
    fn from(e: io::Error) -> Self {
        AuthError::Io(e)
    }
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AuthError::BadPassword => f.write_str("wrong password"),
            AuthError::NotLifeline => f.write_str("no LL Receiver answered on this port"),
            AuthError::Io(e) => write!(f, "{e}"),
        }
    }
}

fn bad<E: std::fmt::Debug>(e: E) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("{e:?}"))
}

/// Create the receiver's stored verifier for `password`.
pub fn register(password: &str) -> io::Result<Verifier> {
    let mut rng = OsRng;
    let setup = ServerSetup::<Suite>::new(&mut rng);
    let start =
        ClientRegistration::<Suite>::start(&mut rng, password.as_bytes()).map_err(bad)?;
    let reply =
        ServerRegistration::<Suite>::start(&setup, start.message, IDENTITY).map_err(bad)?;
    let reply = RegistrationResponse::deserialize(&reply.message.serialize()).map_err(bad)?;
    let finish = start
        .state
        .finish(&mut rng, password.as_bytes(), reply, ClientRegistrationFinishParameters::default())
        .map_err(bad)?;
    let upload =
        RegistrationUpload::<Suite>::deserialize(&finish.message.serialize()).map_err(bad)?;
    Ok(Verifier {
        setup: setup.serialize().to_vec(),
        record: ServerRegistration::finish(upload).serialize().to_vec(),
    })
}

fn put(s: &mut TcpStream, data: &[u8]) -> io::Result<()> {
    let mut out = Vec::with_capacity(data.len() + 2);
    out.extend_from_slice(&(data.len() as u16).to_be_bytes());
    out.extend_from_slice(data);
    s.write_all(&out)
}

fn get(s: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut len = [0u8; 2];
    s.read_exact(&mut len)?;
    let len = u16::from_be_bytes(len) as usize;
    if len > MAX_HANDSHAKE {
        return Err(bad("oversized handshake"));
    }
    let mut buf = vec![0u8; len];
    s.read_exact(&mut buf)?;
    Ok(buf)
}

fn derive(session: &[u8]) -> io::Result<(Zeroizing<[u8; 32]>, Zeroizing<[u8; 32]>)> {
    let hk = Hkdf::<Sha256>::new(Some(CONTEXT), session);
    let (mut c2s, mut s2c) = (Zeroizing::new([0u8; 32]), Zeroizing::new([0u8; 32]));
    hk.expand(b"client to server", &mut *c2s).map_err(bad)?;
    hk.expand(b"server to client", &mut *s2c).map_err(bad)?;
    Ok((c2s, s2c))
}

pub fn client(
    mut s: TcpStream,
    password: &str,
) -> Result<(SecureReader<TcpStream>, SecureWriter<TcpStream>), AuthError> {
    let mut rng = OsRng;
    let start = ClientLogin::<Suite>::start(&mut rng, password.as_bytes()).map_err(bad)?;
    s.write_all(MAGIC)?;
    put(&mut s, &start.message.serialize())?;

    let mut magic = [0u8; 8];
    s.read_exact(&mut magic).map_err(|e| match e.kind() {
        // The receiver closes the connection without a word when an address is locked out.
        io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset => AuthError::NotLifeline,
        _ => AuthError::Io(e),
    })?;
    if &magic != MAGIC {
        return Err(AuthError::NotLifeline);
    }
    let reply = CredentialResponse::deserialize(&get(&mut s)?).map_err(bad)?;
    let params = ClientLoginFinishParameters {
        context: Some(CONTEXT),
        ..Default::default()
    };
    let done = start
        .state
        .finish(&mut rng, password.as_bytes(), reply, params)
        .map_err(|_| AuthError::BadPassword)?;
    put(&mut s, &done.message.serialize())?;
    let (c2s, s2c) = derive(&done.session_key)?;
    Ok((SecureReader::new(s.try_clone()?, &s2c), SecureWriter::new(s, &c2s)))
}

/// Read the client's opening message. An error here means a port scanner or
/// stray connection rather than a password guess.
pub fn server_hello(s: &mut TcpStream) -> io::Result<Vec<u8>> {
    let mut magic = [0u8; 8];
    s.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Err(bad("unknown protocol"));
    }
    get(s)
}

pub fn server(
    mut s: TcpStream,
    hello: &[u8],
    verifier: &Verifier,
) -> Result<(SecureReader<TcpStream>, SecureWriter<TcpStream>), AuthError> {
    let mut rng = OsRng;
    let setup = ServerSetup::<Suite>::deserialize(&verifier.setup).map_err(bad)?;
    let record = ServerRegistration::<Suite>::deserialize(&verifier.record).map_err(bad)?;
    let request = CredentialRequest::deserialize(hello).map_err(bad)?;
    let params = || ServerLoginParameters { context: Some(CONTEXT), ..Default::default() };
    let start = ServerLogin::start(&mut rng, &setup, Some(record), request, IDENTITY, params())
        .map_err(bad)?;
    s.write_all(MAGIC)?;
    put(&mut s, &start.message.serialize())?;
    // A client with the wrong password cannot build this message and hangs up instead.
    let last = get(&mut s).map_err(|_| AuthError::BadPassword)?;
    let last = CredentialFinalization::deserialize(&last).map_err(|_| AuthError::BadPassword)?;
    let done = start.state.finish(last, params()).map_err(|_| AuthError::BadPassword)?;
    let (c2s, s2c) = derive(&done.session_key)?;
    Ok((SecureReader::new(s.try_clone()?, &c2s), SecureWriter::new(s, &s2c)))
}
