//! Shares the library with the Hush phone app over the home network.
//!
//! This is a small, read-only web server. It is off until the user turns it on, only answers
//! devices on the same network, and only answers those that send the pairing code. Traffic isn't
//! encrypted, so it's meant for a home network, not public Wi-Fi.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hush_core::Db;
use serde::Serialize;

use crate::error::{Error, Result};
use crate::library::Library;

const PORT: u16 = 48710;
const ON_SETTING: &str = "phone_sharing";
const CODE_SETTING: &str = "phone_code";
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
    code: String,
}

pub struct Sharing {
    library: Arc<Library>,
    port: u16,
    running: Mutex<Option<Server>>,
}

struct Server {
    address: SocketAddr,
    stopping: Arc<AtomicBool>,
}

impl Sharing {
    pub fn new(library: Arc<Library>) -> Self {
        Self::on_port(library, PORT)
    }

    fn on_port(library: Arc<Library>, port: u16) -> Self {
        Self {
            library,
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
        Ok(PhoneSharing {
            on: port.is_some(),
            address: local_address().map(|ip| format!("{ip}:{}", port.unwrap_or(self.port))),
            code: code(&self.library.db)?,
        })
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
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, self.port))
            .map_err(|e| Error::msg(format!("Hush couldn't start sharing with your phone. {e}")))?;
        let address = listener.local_addr()?;
        let stopping = Arc::new(AtomicBool::new(false));
        let (library, stop) = (self.library.clone(), stopping.clone());
        std::thread::Builder::new()
            .name("phone sharing".into())
            .spawn(move || serve(&listener, &library, &stop))?;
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

/// Ignores dashes, spaces and capitalization, which are easy to get wrong when typing a code.
fn same_code(a: &str, b: &str) -> bool {
    let clean = |code: &str| -> Vec<u8> {
        code.bytes()
            .filter(u8::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_uppercase())
            .collect()
    };
    let (a, b) = (clean(a), clean(b));
    // Always compares every character, so the time taken doesn't hint at the answer.
    a.len() == b.len() && a.iter().zip(&b).fold(0, |diff, (x, y)| diff | (x ^ y)) == 0
}

fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        IpAddr::V6(_) => false,
    }
}

fn serve(listener: &TcpListener, library: &Arc<Library>, stopping: &AtomicBool) {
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
        std::thread::spawn(move || {
            let _count = count;
            // Phones often disconnect partway through, so errors here are normal.
            let _ = answer(stream, &library);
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
}

fn read_request(stream: &TcpStream) -> io::Result<Request> {
    let mut lines = BufReader::new(stream.take(MAX_REQUEST_BYTES));
    let mut line = String::new();
    lines.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let mut next = || parts.next().unwrap_or_default().to_string();
    let (method, path) = (next(), next());
    let mut code = String::new();
    loop {
        line.clear();
        if lines.read_line(&mut line)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let header = line.trim_end();
        if header.is_empty() {
            return Ok(Request { method, path, code });
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("x-hush-code") {
                code = value.trim().to_string();
            }
        }
    }
}

fn answer(stream: TcpStream, library: &Library) -> io::Result<()> {
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let request = read_request(&stream)?;
    // Reads the code each time, so a new one takes effect at once.
    let expected = library.db.setting(CODE_SETTING).ok().flatten();
    if !expected.is_some_and(|expected| same_code(&expected, &request.code)) {
        std::thread::sleep(WRONG_CODE_DELAY);
        return reply(&stream, "401 Unauthorized", "text/plain", b"Wrong code");
    }
    if request.method != "GET" {
        return reply(&stream, "405 Method Not Allowed", "text/plain", b"");
    }
    let parts: Vec<&str> = request.path.trim_start_matches('/').split('/').collect();
    match parts[..] {
        ["v1", "library"] => match library_json(library) {
            Ok(json) => reply(&stream, "200 OK", "application/json", &json),
            // The phone must not think the library is empty, or it would remove its songs.
            Err(error) => reply(
                &stream,
                "503 Service Unavailable",
                "text/plain",
                error.to_string().as_bytes(),
            ),
        },
        // `track_file` only accepts IDs that are in the library, so a request can't reach any
        // other file.
        ["v1", "tracks", id, "audio"] => match library.track_file(id) {
            Ok((_, path)) => send_file(&stream, &path, "audio/mpeg"),
            Err(_) => not_found(&stream),
        },
        ["v1", "tracks", id, "cover"] => match library.db.track(id) {
            Ok(track) => send_file(&stream, &library.art_path(&track.id), "image/jpeg"),
            Err(_) => not_found(&stream),
        },
        _ => not_found(&stream),
    }
}

fn not_found(stream: &TcpStream) -> io::Result<()> {
    reply(stream, "404 Not Found", "text/plain", b"Not found")
}

fn reply(mut stream: &TcpStream, status: &str, kind: &str, body: &[u8]) -> io::Result<()> {
    stream.write_all(head(status, kind, body.len() as u64).as_bytes())?;
    stream.write_all(body)
}

fn send_file(mut stream: &TcpStream, path: &std::path::Path, kind: &str) -> io::Result<()> {
    // The open file stays the same even if the song is edited while it's being sent.
    let Ok(file) = std::fs::File::open(path) else {
        return not_found(stream);
    };
    let size = file.metadata()?.len();
    stream.write_all(head("200 OK", kind, size).as_bytes())?;
    io::copy(&mut file.take(size), &mut stream)?;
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
            track_ids: entries.into_iter().map(|entry| entry.track_id).collect(),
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

    struct Setup {
        dir: tempfile::TempDir,
        sharing: Sharing,
        code: String,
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
        // Port 0 lets Windows choose a free port, so tests can run at the same time.
        let sharing = Sharing::on_port(library, 0);
        let code = sharing.set_on(true).unwrap().code;
        Setup { dir, sharing, code }
    }

    fn port(sharing: &Sharing) -> u16 {
        let running = sharing.running.lock().unwrap();
        running.as_ref().unwrap().address.port()
    }

    /// Returns the status code and body.
    fn request(sharing: &Sharing, code: &str, line: &str) -> (u16, String) {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port(sharing))).unwrap();
        write!(stream, "{line} HTTP/1.1\r\nX-Hush-Code: {code}\r\n\r\n").unwrap();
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
    fn an_unavailable_folder_does_not_look_like_an_empty_library() {
        let s = setup();
        std::fs::rename(s.dir.path().join("Library"), s.dir.path().join("Offline")).unwrap();
        let (status, _) = request(&s.sharing, &s.code, "GET /v1/library");
        assert_eq!(status, 503);
    }

    #[test]
    fn a_new_code_replaces_the_old_one() {
        let s = setup();
        let new = s.sharing.new_code().unwrap().code;
        assert_eq!(request(&s.sharing, &s.code, "GET /v1/library").0, 401);
        let typed = new.replace('-', " ").to_lowercase();
        assert_eq!(request(&s.sharing, &typed, "GET /v1/library").0, 200);
    }

    #[test]
    fn turning_it_off_closes_the_port() {
        let s = setup();
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port(&s.sharing)));
        assert!(!s.sharing.set_on(false).unwrap().on);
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
