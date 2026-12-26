//! Shares the library with the Hush phone app over the home network.
//!
//! This is a small web server. Phones can change likes and playlists, but never songs. It is off
//! until the user turns it on, only answers devices on the same network, and only answers those
//! that send the pairing code.
//!
//! Connections are encrypted with TLS. The PC makes its own certificate, and the QR code holds the
//! certificate's fingerprint. The phone checks it before sending anything, so it only ever talks
//! to this PC.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hush_core::Db;
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::library::Library;

pub const PORT: u16 = 48710;
const ON_SETTING: &str = "phone_sharing";
const CODE_SETTING: &str = "phone_code";
const CERTIFICATE_SETTING: &str = "phone_certificate";
const KEY_SETTING: &str = "phone_certificate_key";
/// Leaves out letters and digits that look alike.
const CODE_LETTERS: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const CODE_LENGTH: usize = 12;
const MAX_CONNECTIONS: usize = 8;
const MAX_REQUEST_BYTES: u64 = 8 * 1024;
const TIMEOUT: Duration = Duration::from_secs(15);
/// Makes guessing the code hopeless.
const WRONG_CODE_DELAY: Duration = Duration::from_secs(1);

/// What the phone needs to connect.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhoneSharing {
    on: bool,
    /// Missing if the PC isn't on a network.
    address: Option<String>,
    /// Only present while sharing is on, because it lets a phone connect.
    qr: Option<QrImage>,
}

/// A QR code as an SVG path, one unit per square.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QrImage {
    size: usize,
    path: String,
}

type OnChange = Arc<dyn Fn() + Send + Sync>;

pub struct Sharing {
    library: Arc<Library>,
    /// Called after a phone changes the library.
    on_change: OnChange,
    port: u16,
    running: Mutex<Option<Server>>,
}

struct Server {
    address: SocketAddr,
    stopping: Arc<AtomicBool>,
}

impl Sharing {
    pub fn new(
        library: Arc<Library>,
        port: u16,
        on_change: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            library,
            on_change: Arc::new(on_change),
            port,
            running: Mutex::new(None),
        }
    }

    /// Starts sharing if it was on when Hush last closed.
    pub fn resume(&self) -> Result<()> {
        if self.library.db.setting(ON_SETTING)?.as_deref() == Some("1") {
            self.start()?;
        }
        Ok(())
    }

    pub fn status(&self) -> Result<PhoneSharing> {
        let running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let port = running.as_ref().map(|server| server.address.port());
        let address = local_address().map(|ip| format!("{ip}:{}", port.unwrap_or(self.port)));
        let qr = match &address {
            Some(address) if port.is_some() => Some(qr_image(&self.pairing_text(address)?)?),
            _ => None,
        };
        Ok(PhoneSharing {
            on: port.is_some(),
            address,
            qr,
        })
    }

    /// What the QR code says: where the PC is, the code, and how to recognize the PC.
    fn pairing_text(&self, address: &str) -> Result<String> {
        let db = &self.library.db;
        let fingerprint = Identity::load(db)?.fingerprint();
        Ok(format!("hush:1:{address}:{}:{fingerprint}", code(db)?))
    }

    pub fn set_on(&self, on: bool) -> Result<PhoneSharing> {
        if on {
            self.start()?;
        } else {
            self.stop();
        }
        let value = if on { "1" } else { "0" };
        self.library.db.set_setting(ON_SETTING, value)?;
        self.status()
    }

    /// Replaces the code, so phones that used the old one can't connect any more.
    pub fn new_code(&self) -> Result<PhoneSharing> {
        self.library.db.set_setting(CODE_SETTING, &random_code())?;
        self.status()
    }

    fn start(&self) -> Result<()> {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if running.is_some() {
            return Ok(());
        }
        // Makes sure there is a code before anything can connect.
        code(&self.library.db)?;
        let tls = Identity::load(&self.library.db)?.server_config()?;
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, self.port))
            .map_err(|e| Error::msg(format!("Hush couldn't start sharing with your phone. {e}")))?;
        let address = listener.local_addr()?;
        let stopping = Arc::new(AtomicBool::new(false));
        let (library, stop) = (self.library.clone(), stopping.clone());
        let on_change = self.on_change.clone();
        std::thread::Builder::new()
            .name("phone sharing".into())
            .spawn(move || serve(&listener, &tls, &library, &on_change, &stop))?;
        *running = Some(Server { address, stopping });
        Ok(())
    }

    fn stop(&self) {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(server) = running.take() {
            server.stopping.store(true, Ordering::SeqCst);
            // Wakes the thread that is waiting for a connection, so it can close the port.
            let own = SocketAddr::from((Ipv4Addr::LOCALHOST, server.address.port()));
            let _ = TcpStream::connect_timeout(&own, Duration::from_secs(1));
        }
    }
}

/// The PC's address on the home network. Nothing is sent: choosing a destination only makes
/// Windows pick which network it would use.
fn local_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}

/// The certificate that proves to phones that this is the same PC they were paired with.
struct Identity {
    certificate: Vec<u8>,
    key: Vec<u8>,
}

impl Identity {
    /// Makes the certificate the first time, then keeps using it.
    fn load(db: &Db) -> Result<Self> {
        let saved = |name| Ok::<_, Error>(db.setting(name)?.as_deref().and_then(from_hex));
        if let (Some(certificate), Some(key)) = (saved(CERTIFICATE_SETTING)?, saved(KEY_SETTING)?) {
            return Ok(Self { certificate, key });
        }
        let made = rcgen::generate_simple_self_signed(vec!["hush".to_string()])
            .map_err(|e| Error::msg(format!("Hush couldn't set up encryption. {e}")))?;
        let identity = Self {
            certificate: made.cert.der().to_vec(),
            key: made.signing_key.serialize_der(),
        };
        db.set_setting(KEY_SETTING, &to_hex(&identity.key))?;
        db.set_setting(CERTIFICATE_SETTING, &to_hex(&identity.certificate))?;
        Ok(identity)
    }

    fn fingerprint(&self) -> String {
        to_hex(ring::digest::digest(&ring::digest::SHA256, &self.certificate).as_ref())
    }

    fn server_config(self) -> Result<Arc<ServerConfig>> {
        let provider = Arc::new(crypto());
        let config = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .and_then(|builder| {
                builder.with_no_client_auth().with_single_cert(
                    vec![CertificateDer::from(self.certificate)],
                    PrivatePkcs8KeyDer::from(self.key).into(),
                )
            })
            .map_err(|e| Error::msg(format!("Hush couldn't set up encryption. {e}")))?;
        Ok(Arc::new(config))
    }
}

/// `rustls` recommends a different library that also protects against future quantum computers.
/// That protects secrets that must last for decades, which isn't needed for a music library.
#[allow(deprecated)]
fn crypto() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.is_ascii() || text.is_empty() || !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

fn qr_image(text: &str) -> Result<QrImage> {
    let qr = qrcode::QrCode::new(text).map_err(|e| Error::msg(e.to_string()))?;
    let size = qr.width();
    let mut path = String::new();
    for (i, color) in qr.to_colors().into_iter().enumerate() {
        if color == qrcode::Color::Dark {
            path.push_str(&format!("M{} {}h1v1h-1z", i % size, i / size));
        }
    }
    Ok(QrImage { size, path })
}

fn code(db: &Db) -> Result<String> {
    if let Some(code) = db.setting(CODE_SETTING)? {
        return Ok(code);
    }
    let code = random_code();
    db.set_setting(CODE_SETTING, &code)?;
    Ok(code)
}

/// A code such as `7KQP-2MXA-94TD`. Its randomness comes from Windows, through `uuid`.
fn random_code() -> String {
    let (first, second) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
    let mut code = String::new();
    // Skips the bytes that say which kind of UUID it is, because they aren't random.
    let random = first.as_bytes()[..6].iter().chain(&second.as_bytes()[..6]);
    for (index, byte) in random.take(CODE_LENGTH).enumerate() {
        if index > 0 && index % 4 == 0 {
            code.push('-');
        }
        code.push(char::from(CODE_LETTERS[usize::from(byte % 32)]));
    }
    code
}

fn same_code(a: &str, b: &str) -> bool {
    // Always compares every character, so the time taken doesn't hint at the answer.
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0, |diff, (x, y)| diff | (x ^ y))
            == 0
}

fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(_) => false,
    }
}

fn serve(
    listener: &TcpListener,
    tls: &Arc<ServerConfig>,
    library: &Arc<Library>,
    on_change: &OnChange,
    stopping: &AtomicBool,
) {
    let open = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        if stopping.load(Ordering::SeqCst) {
            return;
        }
        let Ok(stream) = stream else {
            // Avoids using a whole processor core if this keeps failing.
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        if !stream.peer_addr().is_ok_and(|peer| is_local(peer.ip())) {
            continue;
        }
        if open.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            open.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let (library, count) = (library.clone(), Closing(open.clone()));
        let (tls, on_change) = (tls.clone(), on_change.clone());
        std::thread::spawn(move || {
            let _count = count;
            // Phones often disconnect partway through, so errors here are normal.
            let _ = connect(stream, tls, &library, &on_change);
        });
    }
}

/// Counts a connection as closed when dropped, even if its thread panics.
struct Closing(Arc<AtomicUsize>);

impl Drop for Closing {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Request {
    method: String,
    path: String,
    code: String,
    body: Vec<u8>,
}

fn read_request(stream: &mut impl Read) -> io::Result<Request> {
    let mut lines = BufReader::new(stream.take(MAX_REQUEST_BYTES));
    let mut line = String::new();
    lines.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let mut next = || parts.next().unwrap_or_default().to_string();
    let (method, path) = (next(), next());
    let mut code = String::new();
    let mut length = 0_u64;
    loop {
        line.clear();
        if lines.read_line(&mut line)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let header = line.trim_end();
        if header.is_empty() {
            // Requests are small, so anything longer than the limit is cut short and refused.
            let mut body = Vec::new();
            lines.take(length).read_to_end(&mut body)?;
            if body.len() as u64 != length {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            return Ok(Request {
                method,
                path,
                code,
                body,
            });
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("x-hush-code") {
                code = value.trim().to_string();
            } else if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().map_err(io::Error::other)?;
            }
        }
    }
}

/// Encrypts the connection, then answers one request.
fn connect(
    stream: TcpStream,
    tls: Arc<ServerConfig>,
    library: &Library,
    on_change: &OnChange,
) -> io::Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let connection = ServerConnection::new(tls).map_err(io::Error::other)?;
    let mut stream = StreamOwned::new(connection, stream);
    answer(&mut stream, library, on_change)?;
    // Tells the phone that this is the real end, not a dropped connection.
    stream.conn.send_close_notify();
    stream.flush()
}

fn answer(
    stream: &mut (impl Read + Write),
    library: &Library,
    on_change: &OnChange,
) -> io::Result<()> {
    let request = read_request(stream)?;
    // Reads the code each time, so a new one takes effect at once.
    let expected = library.db.setting(CODE_SETTING).ok().flatten();
    if !expected.is_some_and(|expected| same_code(&expected, &request.code)) {
        std::thread::sleep(WRONG_CODE_DELAY);
        return reply(stream, "401 Unauthorized", "text/plain", b"Wrong code");
    }
    let parts: Vec<&str> = request.path.trim_start_matches('/').split('/').collect();
    if request.method == "POST" {
        if let ["v1", "tracks", id, change @ ("like" | "unlike")] = parts[..] {
            if library.db.set_liked(id, change == "like").is_err() {
                return not_found(stream);
            }
            on_change();
            return reply(stream, "200 OK", "text/plain", b"");
        }
        if let ["v1", "playlists", id, action] = parts[..] {
            return match change_playlist(&library.db, id, action, &request.body) {
                Ok(()) => {
                    on_change();
                    reply(stream, "200 OK", "text/plain", b"")
                }
                Err(hush_core::Error::NotFound) => not_found(stream),
                Err(hush_core::Error::Invalid(problem)) => {
                    reply(stream, "400 Bad Request", "text/plain", problem.as_bytes())
                }
                // The phone keeps the change and tries again later.
                Err(_) => reply(stream, "500 Internal Server Error", "text/plain", b""),
            };
        }
    }
    if request.method != "GET" {
        return reply(stream, "405 Method Not Allowed", "text/plain", b"");
    }
    match parts[..] {
        ["v1", "library"] => match library_json(library) {
            Ok(json) => reply(stream, "200 OK", "application/json", &json),
            // The phone must not think the library is empty, or it would remove its songs.
            Err(error) => reply(
                stream,
                "503 Service Unavailable",
                "text/plain",
                error.to_string().as_bytes(),
            ),
        },
        // `track_file` only accepts IDs that are in the library, so a request can't reach any
        // other file.
        ["v1", "tracks", id, "audio"] => match library.track_file(id) {
            Ok((_, path)) => send_file(stream, &path, "audio/mpeg"),
            Err(_) => not_found(stream),
        },
        ["v1", "tracks", id, "cover"] => match library.db.track(id) {
            Ok(track) => send_file(stream, &library.art_path(&track.id), "image/jpeg"),
            Err(_) => not_found(stream),
        },
        _ => not_found(stream),
    }
}

/// A change to a playlist. Each action only uses some of these.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct PlaylistChange {
    name: String,
    entry_id: String,
    track_id: String,
}

fn change_playlist(db: &Db, id: &str, action: &str, body: &[u8]) -> hush_core::Result<()> {
    let change: PlaylistChange =
        serde_json::from_slice(body).map_err(|e| hush_core::Error::Invalid(e.to_string()))?;
    match action {
        "create" => db.create_phone_playlist(id, &change.name),
        "rename" => db.rename_playlist(id, &change.name),
        "delete" => db.delete_playlist(id),
        "add" => db.add_phone_entry(id, &change.entry_id, &change.track_id),
        "remove" => db.remove_playlist_entry(&change.entry_id),
        _ => Err(hush_core::Error::NotFound),
    }
}

fn not_found(stream: &mut impl Write) -> io::Result<()> {
    reply(stream, "404 Not Found", "text/plain", b"Not found")
}

fn reply(stream: &mut impl Write, status: &str, kind: &str, body: &[u8]) -> io::Result<()> {
    stream.write_all(head(status, kind, body.len() as u64).as_bytes())?;
    stream.write_all(body)
}

fn send_file(stream: &mut impl Write, path: &std::path::Path, kind: &str) -> io::Result<()> {
    // The open file stays the same even if the song is edited while it's being sent.
    let Ok(file) = std::fs::File::open(path) else {
        return not_found(stream);
    };
    let size = file.metadata()?.len();
    stream.write_all(head("200 OK", kind, size).as_bytes())?;
    io::copy(&mut file.take(size), stream)?;
    Ok(())
}

fn head(status: &str, kind: &str, length: u64) -> String {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\n\
         Connection: close\r\n\r\n"
    )
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SharedLibrary {
    /// Increases if a change would confuse older phone apps.
    version: u32,
    tracks: Vec<SharedTrack>,
    playlists: Vec<SharedPlaylist>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SharedTrack {
    id: String,
    title: String,
    artist: String,
    duration_ms: i64,
    liked: bool,
    /// Lets the phone balance the volume too.
    loudness: Option<f64>,
    peak: Option<f64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SharedPlaylist {
    id: String,
    name: String,
    track_ids: Vec<String>,
    /// One for each song above. Tells apart two copies of a song in the same playlist.
    entry_ids: Vec<String>,
}

fn library_json(library: &Library) -> Result<Vec<u8>> {
    // Fails if the music folder's drive is disconnected.
    library.folder.get()?;
    let tracks = library.db.tracks()?;
    let mut playlists = Vec::new();
    for playlist in library.db.playlists()? {
        let entries = library.db.playlist_entries(&playlist.id)?;
        playlists.push(SharedPlaylist {
            id: playlist.id,
            name: playlist.name,
            track_ids: entries.iter().map(|e| e.track_id.clone()).collect(),
            entry_ids: entries.into_iter().map(|e| e.id).collect(),
        });
    }
    let shared = SharedLibrary {
        version: 1,
        tracks: tracks
            .into_iter()
            .map(|track| SharedTrack {
                id: track.id,
                title: track.title,
                artist: track.artist,
                duration_ms: track.duration_ms,
                liked: track.liked,
                loudness: track.loudness,
                peak: track.peak,
            })
            .collect(),
        playlists,
    };
    serde_json::to_vec(&shared).map_err(|e| Error::msg(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::tools::tests::fake_tools;
    use crate::files::LibraryFolder;
    use hush_core::jobs::NewTrack;
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::pki_types::{ServerName, UnixTime};
    use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme};

    struct Setup {
        dir: tempfile::TempDir,
        sharing: Sharing,
        code: String,
        changes: Arc<AtomicUsize>,
    }

    /// Sharing is on, with one song, "t1".
    fn setup() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let db = Db::open_in_memory().unwrap();
        let folder_path = dir.path().join("Library");
        let folder = LibraryFolder::load(&db, Some(folder_path.clone())).unwrap();
        std::fs::write(folder_path.join("노래.mp3"), "the audio").unwrap();
        std::fs::write(dir.path().join("secret.txt"), "private").unwrap();
        let track = NewTrack {
            id: "t1".into(),
            title: "노래".into(),
            artist: "IU".into(),
            duration_ms: 2000,
            filename: "노래.mp3".into(),
            size: 9,
        };
        db.import_track(&track, None).unwrap();
        let playlist = db.create_playlist("Mix").unwrap();
        db.add_to_playlist(&playlist, &["t1".into(), "t1".into()])
            .unwrap();
        let library = Arc::new(Library::new(db, folder, fake_tools(&data), &data));
        std::fs::create_dir_all(&library.art_dir).unwrap();
        std::fs::write(library.art_path("t1"), "the cover").unwrap();
        let changes = Arc::new(AtomicUsize::new(0));
        let count = changes.clone();
        let on_change = move || {
            count.fetch_add(1, Ordering::SeqCst);
        };
        // Port 0 lets Windows choose a free port, so tests can run at the same time.
        let sharing = Sharing::new(library, 0, on_change);
        sharing.set_on(true).unwrap();
        let code = code(&sharing.library.db).unwrap();
        Setup {
            dir,
            sharing,
            code,
            changes,
        }
    }

    fn port(sharing: &Sharing) -> u16 {
        let running = sharing.running.lock().unwrap();
        running.as_ref().unwrap().address.port()
    }

    /// Accepts only the certificate with this fingerprint, like the phone does.
    #[derive(Debug)]
    struct Pinned(String);

    impl ServerCertVerifier for Pinned {
        fn verify_server_cert(
            &self,
            certificate: &CertificateDer<'_>,
            _: &[CertificateDer<'_>],
            _: &ServerName<'_>,
            _: &[u8],
            _: UnixTime,
        ) -> std::result::Result<ServerCertVerified, rustls::Error> {
            let found = ring::digest::digest(&ring::digest::SHA256, certificate);
            if to_hex(found.as_ref()) == self.0 {
                Ok(ServerCertVerified::assertion())
            } else {
                Err(rustls::Error::General("another PC".into()))
            }
        }

        fn verify_tls12_signature(
            &self,
            _: &[u8],
            _: &CertificateDer<'_>,
            _: &DigitallySignedStruct,
        ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
            unreachable!("only TLS 1.3 is allowed")
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            certificate: &CertificateDer<'_>,
            signature: &DigitallySignedStruct,
        ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
            let supported = crypto();
            rustls::crypto::verify_tls13_signature(
                message,
                certificate,
                signature,
                &supported.signature_verification_algorithms,
            )
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            crypto()
                .signature_verification_algorithms
                .supported_schemes()
        }
    }

    fn client(sharing: &Sharing, fingerprint: String) -> StreamOwned<ClientConnection, TcpStream> {
        let provider = Arc::new(crypto());
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Pinned(fingerprint)))
            .with_no_client_auth();
        let name = ServerName::try_from("hush").unwrap();
        let connection = ClientConnection::new(Arc::new(config), name).unwrap();
        let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port(sharing))).unwrap();
        StreamOwned::new(connection, stream)
    }

    /// Returns the status code and body.
    fn request(sharing: &Sharing, code: &str, line: &str) -> (u16, String) {
        send(sharing, code, line, "")
    }

    fn send(sharing: &Sharing, code: &str, line: &str, body: &str) -> (u16, String) {
        let fingerprint = Identity::load(&sharing.library.db).unwrap().fingerprint();
        let mut stream = client(sharing, fingerprint);
        write!(
            stream,
            "{line} HTTP/1.1\r\nX-Hush-Code: {code}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let mut text = String::new();
        stream.read_to_string(&mut text).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        (status, body.to_string())
    }

    #[test]
    fn a_paired_phone_gets_the_library_and_files() {
        let s = setup();
        let (status, body) = request(&s.sharing, &s.code, "GET /v1/library");
        let json: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(status, 200);
        assert_eq!(json["tracks"][0]["title"], "노래");
        assert_eq!(json["playlists"][0]["name"], "Mix");
        assert_eq!(
            json["playlists"][0]["trackIds"],
            serde_json::json!(["t1", "t1"])
        );
        let get = |path: &str| request(&s.sharing, &s.code, &format!("GET {path}"));
        assert_eq!(get("/v1/tracks/t1/audio"), (200, "the audio".into()));
        assert_eq!(get("/v1/tracks/t1/cover"), (200, "the cover".into()));
    }

    #[test]
    fn nothing_else_can_be_reached() {
        let s = setup();
        for code in ["", "AAAA-AAAA-AAAA"] {
            let (status, body) = request(&s.sharing, code, "GET /v1/tracks/t1/audio");
            assert_eq!((status, body.as_str()), (401, "Wrong code"));
        }
        for path in [
            "/",
            "/v1/tracks/nope/audio",
            "/v1/tracks/../../secret.txt",
            "/v1/tracks/..%2F..%2Fsecret/cover",
            "/v1/tracks/..\\..\\secret.txt/audio",
        ] {
            let (status, body) = request(&s.sharing, &s.code, &format!("GET {path}"));
            assert_eq!(status, 404, "{path}: {body}");
        }
        let (status, _) = request(&s.sharing, &s.code, "DELETE /v1/tracks/t1/audio");
        assert_eq!(status, 405);
    }

    #[test]
    fn a_paired_phone_can_change_likes() {
        let s = setup();
        let liked = || s.sharing.library.db.track("t1").unwrap().liked;
        let post = |code: &str, path: &str| request(&s.sharing, code, &format!("POST {path}")).0;
        assert_eq!(post("WRONG", "/v1/tracks/t1/like"), 401);
        assert!(!liked());
        assert_eq!(post(&s.code, "/v1/tracks/t1/like"), 200);
        assert!(liked());
        assert_eq!(post(&s.code, "/v1/tracks/t1/unlike"), 200);
        assert!(!liked());
        assert_eq!(post(&s.code, "/v1/tracks/nope/like"), 404);
        assert_eq!(post(&s.code, "/v1/library"), 405);
        assert_eq!(s.changes.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_paired_phone_can_change_playlists() {
        let s = setup();
        let db = &s.sharing.library.db;
        let id = uuid::Uuid::new_v4().to_string();
        let entry = uuid::Uuid::new_v4().to_string();
        let post = |code: &str, action: &str, body: &str| {
            let line = format!("POST /v1/playlists/{id}/{action}");
            send(&s.sharing, code, &line, body).0
        };
        let add = format!(r#"{{"entryId":"{entry}","trackId":"t1"}}"#);
        assert_eq!(post("WRONG", "create", r#"{"name":"여행"}"#), 401);
        assert_eq!(post(&s.code, "add", &add), 404);
        assert_eq!(post(&s.code, "create", r#"{"name":"여행"}"#), 200);
        assert_eq!(post(&s.code, "add", &add), 200);
        assert_eq!(db.playlists().unwrap()[1].name, "여행");
        assert_eq!(db.playlist_entries(&id).unwrap()[0].id, entry);
        let shared = request(&s.sharing, &s.code, "GET /v1/library").1;
        let shared: serde_json::Value = serde_json::from_str(&shared).unwrap();
        assert_eq!(
            shared["playlists"][1]["entryIds"],
            serde_json::json!([entry])
        );

        assert_eq!(post(&s.code, "rename", r#"{"name":"Trip"}"#), 200);
        assert_eq!(db.playlists().unwrap()[1].name, "Trip");
        assert_eq!(post(&s.code, "rename", r#"{"name":" "}"#), 400);
        assert_eq!(post(&s.code, "rename", "not json"), 400);
        assert_eq!(post(&s.code, "explode", "{}"), 404);
        assert_eq!(post(&s.code, "remove", &add), 200);
        assert_eq!(post(&s.code, "remove", &add), 404);
        assert!(db.playlist_entries(&id).unwrap().is_empty());
        assert_eq!(post(&s.code, "delete", "{}"), 200);
        assert_eq!(db.playlists().unwrap().len(), 1);
        // Songs themselves are never changed.
        assert_eq!(db.tracks().unwrap().len(), 1);
        assert_eq!(s.changes.load(Ordering::SeqCst), 5);
    }

    #[test]
    fn an_unavailable_folder_does_not_look_like_an_empty_library() {
        let s = setup();
        std::fs::rename(s.dir.path().join("Library"), s.dir.path().join("Offline")).unwrap();
        let (status, _) = request(&s.sharing, &s.code, "GET /v1/library");
        assert_eq!(status, 503);
    }

    #[test]
    fn a_new_code_replaces_the_old_one() {
        let s = setup();
        let before = s.sharing.status().unwrap().qr;
        let after = s.sharing.new_code().unwrap().qr;
        assert!(after.is_some() && before != after);
        assert_eq!(request(&s.sharing, &s.code, "GET /v1/library").0, 401);
        let new = code(&s.sharing.library.db).unwrap();
        assert_eq!(request(&s.sharing, &new, "GET /v1/library").0, 200);
    }

    #[test]
    fn unencrypted_requests_are_refused() {
        let s = setup();
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port(&s.sharing))).unwrap();
        let code = &s.code;
        write!(
            stream,
            "GET /v1/library HTTP/1.1\r\nX-Hush-Code: {code}\r\n\r\n"
        )
        .unwrap();
        let mut reply = Vec::new();
        let _ = stream.read_to_end(&mut reply);
        assert!(!String::from_utf8_lossy(&reply).contains("HTTP"));
    }

    #[test]
    fn a_phone_can_tell_another_pc_apart() {
        let (s, other) = (setup(), setup());
        let expected = Identity::load(&other.sharing.library.db).unwrap();
        let mut stream = client(&s.sharing, expected.fingerprint());
        assert!(stream.write_all(b"GET / HTTP/1.1\r\n\r\n").is_err());
    }

    #[test]
    fn the_certificate_stays_the_same() {
        let s = setup();
        let fingerprint = || Identity::load(&s.sharing.library.db).unwrap().fingerprint();
        let text = s.sharing.pairing_text("192.168.1.2:48710").unwrap();
        assert_eq!(fingerprint().len(), 64);
        assert_eq!(
            text,
            format!("hush:1:192.168.1.2:48710:{}:{}", s.code, fingerprint())
        );
    }

    #[test]
    fn turning_it_off_closes_the_port() {
        let s = setup();
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port(&s.sharing)));
        let off = s.sharing.set_on(false).unwrap();
        assert!(!off.on && off.qr.is_none());
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while TcpStream::connect_timeout(&address, Duration::from_millis(200)).is_ok() {
            assert!(std::time::Instant::now() < deadline, "still open");
        }
        // It stays off after a restart.
        s.sharing.resume().unwrap();
        assert!(!s.sharing.status().unwrap().on);
    }

    #[test]
    fn only_home_network_addresses_are_allowed() {
        for ip in ["192.168.1.20", "10.0.0.5", "172.16.3.4", "127.0.0.1"] {
            assert!(is_local(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "172.32.0.1", "2001:db8::1"] {
            assert!(!is_local(ip.parse().unwrap()), "{ip}");
        }
    }
}
