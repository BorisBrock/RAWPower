//! Sends photos to Immich (<https://immich.app>), a server for photos.
//!
//! Everything here waits for the network, so none of it belongs on the thread of the window.
//! The interface is described at <https://api.immich.app>; what is used is the same in the
//! versions 3 and 4.

use std::{
    fs::{self, File},
    io::{self, Cursor, Read, Write},
    net::IpAddr,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    thread,
    time::Duration,
};

use chrono::{DateTime, Local, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use eframe::egui::Context;
use serde_json::{Value, json};
use sha1::{Digest, Sha1};
use ureq::{Agent, SendBody, http};

use crate::network;

/// Before this one, uploads were different.
const OLDEST_VERSION: u64 = 3;
/// Needed for every export.
const UPLOAD: &str = "asset.upload";
/// All the rights a key needs, so that albums work as well.
pub const RIGHTS: [&str; 4] = [UPLOAD, "album.read", "album.create", "albumAsset.create"];
/// A connection may be gone for a moment, above all over Wi-Fi.
const ATTEMPTS: u32 = 3;
const PAUSE: Duration = Duration::from_secs(2);

/// Where the server is, and the key for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Connection {
    /// As typed.
    pub address: String,
    pub key: String,
}

impl Connection {
    pub fn load(file: &Path) -> Self {
        let json = fs::read(file).ok();
        let json: Option<Value> = json.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        let text = |key| Some(json.as_ref()?.get(key)?.as_str()?.to_owned());
        Self {
            address: text("address").unwrap_or_default(),
            key: text("api_key").unwrap_or_default(),
        }
    }

    /// The key is a secret, so only the user can read the file.
    pub fn save(&self, file: &Path) -> io::Result<()> {
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        let temporary = file.with_extension("tmp");
        // One that is left over might be readable for others.
        let _ = fs::remove_file(&temporary);
        let mut options = File::options();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let json = json!({"address": self.address, "api_key": self.key});
        options
            .open(&temporary)?
            .write_all(format!("{json:#}\n").as_bytes())?;
        fs::rename(&temporary, file)
    }

    /// The start of all addresses of the server, without a slash at the end.
    pub fn url(&self) -> Option<String> {
        let address = self.address.trim().trim_end_matches('/');
        let address = address.strip_suffix("/api").unwrap_or(address);
        let address = address.trim_end_matches('/');
        // Only the start of an address.
        if address.ends_with(':') {
            return None;
        }
        let url = match address.split_once("://") {
            Some(_) => address.to_owned(),
            None if is_at_home(address) => format!("http://{address}"),
            None => format!("https://{address}"),
        };
        let uri: http::Uri = url.parse().ok()?;
        let is_web = matches!(uri.scheme_str(), Some("http" | "https"));
        let has_host = uri.host().is_some_and(|host| !host.is_empty());
        (is_web && has_host && uri.query().is_none()).then_some(url)
    }

    pub fn is_complete(&self) -> bool {
        self.url().is_some() && !self.key.trim().is_empty()
    }
}

/// Such servers rarely have a certificate, and the key does not leave the local network.
fn is_at_home(address: &str) -> bool {
    let host = address.split('/').next().unwrap_or(address);
    let host = host.rsplit_once(':').map_or(host, |(host, _)| host);
    match host.trim_matches(['[', ']']).parse() {
        Ok(IpAddr::V4(ip)) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        Ok(IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unique_local(),
        Err(_) => {
            let local = [".local", ".lan", ".home.arpa", ".internal"];
            !host.contains('.') || local.iter().any(|end| host.ends_with(end))
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// Nothing else would work either, such as without a connection.
    Server(String),
    /// Only this request failed.
    Request(String),
}

impl Error {
    pub fn text(self) -> String {
        match self {
            Self::Server(text) | Self::Request(text) => text,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Album {
    pub id: String,
    pub name: String,
    pub count: u64,
}

/// The album with this name.
pub fn find<'a>(albums: &'a [Album], name: &str) -> Option<&'a Album> {
    albums.iter().find(|album| album.name.trim() == name.trim())
}

/// A photo that is in Immich.
#[derive(Debug, PartialEq)]
pub struct Uploaded {
    pub id: String,
    /// Otherwise, exactly this file was there already.
    pub is_new: bool,
}

type Stop = Box<dyn Fn() -> bool + Send>;

pub struct Client {
    url: String,
    key: String,
    agent: Agent,
    /// Whether to give up.
    stop: Stop,
    attempts: u32,
}

impl Client {
    pub fn new(
        connection: &Connection,
        stop: impl Fn() -> bool + Send + 'static,
    ) -> Result<Self, String> {
        let url = connection
            .url()
            .ok_or("The address of Immich is not valid")?;
        let key = connection.key.trim().to_owned();
        if key.is_empty() {
            return Err("The API key for Immich is missing".to_owned());
        }
        let config = Agent::config_builder()
            .http_status_as_error(false)
            // A forwarded upload would lose its content, and others could get the key.
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_per_read(Some(Duration::from_secs(60)))
            .timeout_per_write(Some(Duration::from_secs(60)))
            .timeout_recv_response(Some(Duration::from_secs(120)))
            .tls_config(network::tls())
            .build();
        Ok(Self {
            url,
            key,
            agent: config.into(),
            stop: Box::new(stop),
            attempts: ATTEMPTS,
        })
    }

    /// For dialogs, where the user waits for the answer and can try again.
    pub fn for_dialog(connection: &Connection) -> Result<Self, String> {
        let client = Self::new(connection, || false)?;
        Ok(Self {
            attempts: 1,
            ..client
        })
    }

    /// Where the photos can be seen in the browser.
    pub fn page(&self, album: Option<&str>) -> String {
        match album {
            Some(id) => format!("{}/albums/{id}", self.url),
            None => format!("{}/photos", self.url),
        }
    }

    /// Whether the server can be used. Returns its version.
    pub fn check(&self, with_albums: bool) -> Result<String, Error> {
        let server = |text: String| Error::Server(text);
        let none = || server("There is no Immich at this address".to_owned());
        let version = self.get("server/version").map_err(|error| match error {
            Error::Request(_) => none(),
            error => error,
        })?;
        let part = |name| version.get(name).and_then(Value::as_u64);
        let (Some(major), Some(minor), Some(patch)) = (part("major"), part("minor"), part("patch"))
        else {
            return Err(none());
        };
        let version = format!("{major}.{minor}.{patch}");
        if major < OLDEST_VERSION {
            return Err(server(format!(
                "Immich {OLDEST_VERSION} or newer is needed, but this is {version}"
            )));
        }
        let key = self
            .get("api-keys/me")
            .map_err(|error| server(error.text()))?;
        let rights = key.get("permissions").and_then(Value::as_array);
        let has = |right: &str| {
            let mut rights = rights.into_iter().flatten().filter_map(Value::as_str);
            rights.any(|given| given == right || given == "all")
        };
        let needed = if with_albums { &RIGHTS[..] } else { &[UPLOAD] };
        let missing: Vec<&str> = (needed.iter().copied()).filter(|r| !has(r)).collect();
        match missing.is_empty() {
            true => Ok(version),
            false => Err(server(format!("The API key lacks: {}", missing.join(", ")))),
        }
    }

    /// Those of the user, without the ones others share.
    pub fn albums(&self) -> Result<Vec<Album>, Error> {
        let json = self.get("albums?isOwned=true")?;
        let album = |json: &Value| {
            Some(Album {
                id: json.get("id")?.as_str()?.to_owned(),
                name: json.get("albumName")?.as_str()?.to_owned(),
                count: json.get("assetCount").and_then(Value::as_u64).unwrap_or(0),
            })
        };
        let albums = json.as_array().ok_or_else(unexpected)?;
        Ok(albums.iter().filter_map(album).collect())
    }

    /// Returns the ID of the new album.
    pub fn create_album(&self, name: &str, photo: &str) -> Result<String, Error> {
        let body = json!({"albumName": name.trim(), "assetIds": [photo]});
        id(&self.send("POST", "albums", &body)?)
    }

    pub fn add_to_album(&self, album: &str, photo: &str) -> Result<(), Error> {
        let path = format!("albums/{album}/assets");
        let answer = self.send("PUT", &path, &json!({"ids": [photo]}))?;
        let result = answer.get(0).ok_or_else(unexpected)?;
        let error = result.get("error").and_then(Value::as_str);
        let is_in = result.get("success") == Some(&Value::Bool(true)) || error == Some("duplicate");
        is_in.then_some(()).ok_or_else(|| {
            let reason = error.unwrap_or("unknown reason");
            Error::Request(format!("Not added to the album: {reason}"))
        })
    }

    /// Sends the content of a file, unless it is there already. `taken` is in the form of
    /// `date`.
    pub fn upload(
        &self,
        name: &str,
        content: &[u8],
        taken: Option<String>,
    ) -> Result<Uploaded, Error> {
        let hash: String = (Sha1::digest(content).iter())
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let body = json!({"assets": [{"id": "photo", "checksum": hash}]});
        let known = self.send("POST", "assets/bulk-upload-check", &body)?;
        let known = known.pointer("/results/0").ok_or_else(unexpected)?;
        if known.get("action").and_then(Value::as_str) == Some("reject") {
            if known.get("isTrashed") == Some(&Value::Bool(true)) {
                let text = "It is in the trash of Immich. Restore it there, or empty the trash";
                return Err(Error::Request(text.to_owned()));
            }
            if let Some(id) = known.get("assetId").and_then(Value::as_str) {
                return Ok(Uploaded {
                    id: id.to_owned(),
                    is_new: false,
                });
            }
        }
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let taken = taken.unwrap_or_else(|| now.clone());
        // The hash of the content cannot be a part of the content.
        let boundary = format!("raw-power-{hash}");
        let body = form(&boundary, name, content, [&taken, &now]);
        let kind = format!("multipart/form-data; boundary={boundary}");
        let answer = self.request("POST", "assets", &kind, body.into())?;
        Ok(Uploaded {
            id: id(&answer)?,
            is_new: answer.get("status").and_then(Value::as_str) != Some("duplicate"),
        })
    }

    fn get(&self, path: &str) -> Result<Value, Error> {
        self.request("GET", path, "", Vec::new().into())
    }

    fn send(&self, method: &'static str, path: &str, body: &Value) -> Result<Value, Error> {
        let body = body.to_string().into_bytes();
        self.request(method, path, "application/json", body.into())
    }

    fn request(
        &self,
        method: &'static str,
        path: &str,
        kind: &str,
        body: Arc<[u8]>,
    ) -> Result<Value, Error> {
        let mut attempt = 1;
        loop {
            let (error, may_pass) = match self.attempt(method, path, kind, body.clone()) {
                Ok((status, answer)) if (200..300).contains(&status) => {
                    return serde_json::from_str(&answer).map_err(|_| unexpected());
                }
                Ok((status, answer)) => (
                    refusal(status, &answer, &self.url),
                    matches!(status, 502..=504),
                ),
                Err(error) => (
                    Error::Server(format!("Immich cannot be reached: {error}")),
                    true,
                ),
            };
            if !may_pass || attempt == self.attempts || !self.wait(PAUSE) {
                return Err(error);
            }
            attempt += 1;
        }
    }

    /// Returns false if the user does not want to wait.
    fn wait(&self, time: Duration) -> bool {
        const STEP: Duration = Duration::from_millis(50);
        for _ in 0..time.as_millis() / STEP.as_millis() {
            if (self.stop)() {
                return false;
            }
            thread::sleep(STEP);
        }
        !(self.stop)()
    }

    /// Returns the status and the content of the answer. On a thread of its own, as only that can
    /// be left behind when the user cancels while the server does not answer.
    fn attempt(
        &self,
        method: &'static str,
        path: &str,
        kind: &str,
        body: Arc<[u8]>,
    ) -> Result<(u16, String), String> {
        let request = http::Request::builder()
            .method(method)
            .uri(format!("{}/api/{path}", self.url))
            .header("x-api-key", &self.key)
            .header("accept", "application/json");
        let request = match method {
            "GET" => request,
            _ => request
                .header("content-type", kind)
                .header("content-length", body.len()),
        };
        let (agent, is_get) = (self.agent.clone(), method == "GET");
        let stopped = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = mpsc::channel();
        thread::spawn({
            let stopped = stopped.clone();
            move || {
                let run = || {
                    let response = if is_get {
                        agent.run(request.body(())?)
                    } else {
                        let body = Body {
                            content: Cursor::new(body),
                            stopped,
                        };
                        agent.run(request.body(SendBody::from_owned_reader(body))?)
                    };
                    let mut response = response?;
                    let content = response.body_mut().read_to_string()?;
                    Ok((response.status().as_u16(), content))
                };
                // Nobody listens any more if the user has cancelled.
                let _ = sender.send(run().map_err(|error: ureq::Error| error.to_string()));
            }
        });
        loop {
            match receiver.recv_timeout(Duration::from_millis(50)) {
                Ok(result) => return result,
                Err(RecvTimeoutError::Disconnected) => return Err("unknown reason".to_owned()),
                Err(RecvTimeoutError::Timeout) if (self.stop)() => {
                    stopped.store(true, Ordering::Relaxed);
                    return Err("cancelled".to_owned());
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

/// What is sent, until the user cancels.
struct Body {
    content: Cursor<Arc<[u8]>>,
    stopped: Arc<AtomicBool>,
}

impl Read for Body {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.stopped.load(Ordering::Relaxed) {
            return Err(io::Error::other("cancelled"));
        }
        self.content.read(buffer)
    }
}

fn unexpected() -> Error {
    Error::Request("Immich gave an unexpected answer".to_owned())
}

fn id(json: &Value) -> Result<String, Error> {
    let id = json.get("id").and_then(Value::as_str);
    id.map(str::to_owned).ok_or_else(unexpected)
}

/// Why the server did not do what was asked.
fn refusal(status: u16, answer: &str, url: &str) -> Error {
    let json: Option<Value> = serde_json::from_str(answer).ok();
    let message = json.as_ref().and_then(|json| json.get("message"));
    let message = match message {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(all)) => {
            let all: Vec<&str> = all.iter().filter_map(Value::as_str).collect();
            all.join(", ")
        }
        _ => format!("error {status}"),
    };
    match status {
        300..=399 if url.starts_with("http://") => Error::Server(
            "The address forwards to another one. Try it with https:// in the settings".to_owned(),
        ),
        300..=399 => Error::Server(
            "The address forwards to another one. Enter that one in the settings".to_owned(),
        ),
        401 => Error::Server("Immich does not accept the API key".to_owned()),
        403 => Error::Server(format!("Immich does not allow this: {message}")),
        413 => Error::Request("The file is too large for the server".to_owned()),
        502..=504 => Error::Server(format!("Immich cannot be reached: error {status}")),
        _ => Error::Request(format!("Immich refused it: {message}")),
    }
}

/// The content of an upload. The dates are when the photo was taken and changed.
fn form(boundary: &str, name: &str, content: &[u8], [taken, changed]: [&str; 2]) -> Vec<u8> {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    // Only `filename` can have any character. The other one needs the right ending.
    let extension = name
        .rsplit_once('.')
        .map_or("jpg", |(_, extension)| extension);
    let mut form = Vec::with_capacity(content.len() + 1000);
    // The server wants to know the name before the file arrives.
    let fields = [
        ("filename", name.as_str()),
        ("fileCreatedAt", taken),
        ("fileModifiedAt", changed),
    ];
    for (field, value) in fields {
        let part = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n"
        );
        form.extend(part.as_bytes());
    }
    let start = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"assetData\"; \
         filename=\"photo.{extension}\"\r\nContent-Type: application/octet-stream\r\n\r\n"
    );
    form.extend(start.as_bytes());
    form.extend(content);
    form.extend(format!("\r\n--{boundary}--\r\n").as_bytes());
    form
}

/// What a camera has saved as the time, such as "2026:05:01 12:30:00" and "+02:00", for `upload`.
/// Without an offset, the camera is assumed to be where the computer is.
pub fn date(time: &str, offset: Option<&str>) -> Option<String> {
    let time = NaiveDateTime::parse_from_str(time.trim(), "%Y:%m:%d %H:%M:%S").ok()?;
    let with_offset = offset.and_then(|offset| {
        let text = format!("{}{}", time.format("%Y-%m-%dT%H:%M:%S"), offset.trim());
        DateTime::parse_from_rfc3339(&text).ok()
    });
    let time = match with_offset {
        Some(time) => time.to_utc(),
        None => Local.from_local_datetime(&time).earliest()?.to_utc(),
    };
    Some(time.to_rfc3339_opts(SecondsFormat::Millis, true))
}

/// Runs `work` on its own thread, and draws the window again when its result is there.
pub fn in_background<T: Send + 'static>(
    ctx: &Context,
    work: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (sender, receiver) = mpsc::channel();
    let ctx = ctx.clone();
    thread::spawn(move || {
        // Fails only if nobody wants to know it any more.
        let _ = sender.send(work());
        ctx.request_repaint();
    });
    receiver
}

/// A server that behaves like Immich, as far as it is used here.
#[cfg(test)]
pub mod fake {
    use std::{
        io::{BufRead, BufReader},
        net::{TcpListener, TcpStream},
        sync::{Mutex, MutexGuard, PoisonError},
    };

    use super::*;

    #[derive(Default)]
    pub struct State {
        pub major: u64,
        pub rights: Vec<&'static str>,
        /// Requests with their content, but without `/api/` and those of `check`.
        pub requests: Vec<(String, Vec<u8>)>,
        /// Name and photos.
        pub albums: Vec<(String, Vec<String>)>,
        /// Their hashes.
        pub photos: Vec<String>,
        pub trashed: bool,
        /// Uploads that are answered with this error.
        pub refuse: Option<u16>,
        /// Does not answer uploads.
        pub hang: bool,
    }

    #[derive(Clone)]
    pub struct Server {
        pub connection: Connection,
        state: Arc<Mutex<State>>,
    }

    impl Server {
        pub fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let server = Self {
                connection: Connection {
                    address: listener.local_addr().unwrap().to_string(),
                    key: "secret".to_owned(),
                },
                state: Arc::new(Mutex::new(State {
                    major: 4,
                    rights: RIGHTS.to_vec(),
                    ..Default::default()
                })),
            };
            thread::spawn({
                let server = server.clone();
                move || {
                    for stream in listener.incoming() {
                        let (server, stream) = (server.clone(), stream.unwrap());
                        thread::spawn(move || server.answer(stream));
                    }
                }
            });
            server
        }

        pub fn state(&self) -> MutexGuard<'_, State> {
            self.state.lock().unwrap_or_else(PoisonError::into_inner)
        }

        fn answer(&self, stream: TcpStream) -> Option<()> {
            let mut reader = BufReader::new(stream);
            let mut lines = Vec::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).ok()?;
                match line.trim_end() {
                    "" => break,
                    line => lines.push(line.to_owned()),
                }
            }
            let header = |name: &str| {
                let mut all = lines.iter().filter_map(|line| line.split_once(": "));
                all.find(|(key, _)| key.eq_ignore_ascii_case(name))
                    .map(|(_, value)| value.to_owned())
            };
            let length = header("content-length").and_then(|value| value.parse().ok());
            let mut body = vec![0; length.unwrap_or(0)];
            reader.read_exact(&mut body).ok()?;
            let request = lines
                .first()?
                .strip_suffix(" HTTP/1.1")?
                .replace("/api/", "");
            let (status, answer) = match header("x-api-key").as_deref() {
                Some("secret") => self.result(&request, body),
                _ => (401, json!({"message": "Invalid API key"})),
            };
            let answer = answer.to_string();
            let length = answer.len();
            let head = format!(
                "HTTP/1.1 {status} X\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
            );
            let stream = reader.get_mut();
            stream.write_all(head.as_bytes()).ok()?;
            stream.write_all(answer.as_bytes()).ok()
        }

        fn result(&self, request: &str, body: Vec<u8>) -> (u16, Value) {
            let mut state = self.state();
            let json: Value = serde_json::from_slice(&body).unwrap_or_default();
            match request {
                "GET server/version" => {
                    return (200, json!({"major": state.major, "minor": 1, "patch": 2}));
                }
                "GET api-keys/me" => return (200, json!({"permissions": state.rights})),
                _ => state.requests.push((request.to_owned(), body.clone())),
            }
            match request {
                "GET albums?isOwned=true" => {
                    let albums = state.albums.iter().enumerate().map(|(i, (name, photos))| {
                        json!({"id": format!("album-{i}"), "albumName": name,
                               "assetCount": photos.len()})
                    });
                    (200, albums.collect())
                }
                "POST albums" => {
                    let photos = json["assetIds"].as_array().unwrap();
                    let photos = photos.iter().map(|id| id.as_str().unwrap().to_owned());
                    let album = (
                        json["albumName"].as_str().unwrap().to_owned(),
                        photos.collect(),
                    );
                    state.albums.push(album);
                    (
                        201,
                        json!({"id": format!("album-{}", state.albums.len() - 1)}),
                    )
                }
                "POST assets/bulk-upload-check" => {
                    let hash = json["assets"][0]["checksum"].as_str().unwrap();
                    let known = state.photos.iter().position(|photo| photo == hash);
                    let result = match known {
                        Some(index) => json!({"action": "reject", "reason": "duplicate",
                            "assetId": format!("photo-{index}"), "isTrashed": state.trashed}),
                        None => json!({"action": "accept"}),
                    };
                    (200, json!({"results": [result]}))
                }
                "POST assets" => {
                    if state.hang {
                        drop(state);
                        thread::sleep(Duration::from_secs(30));
                        return (500, Value::Null);
                    }
                    if let Some(status) = state.refuse {
                        return (status, json!({"message": "Quota has been exceeded!"}));
                    }
                    let content = file(&body);
                    let hash = Sha1::digest(content);
                    let hash = hash.iter().map(|byte| format!("{byte:02x}")).collect();
                    state.photos.push(hash);
                    let id = format!("photo-{}", state.photos.len() - 1);
                    (201, json!({"id": id, "status": "created"}))
                }
                _ => {
                    let album = request.strip_prefix("PUT albums/album-").unwrap();
                    let index: usize = album.strip_suffix("/assets").unwrap().parse().unwrap();
                    let photo = json["ids"][0].as_str().unwrap().to_owned();
                    let photos = &mut state.albums[index].1;
                    if photos.contains(&photo) {
                        return (
                            200,
                            json!([{"id": photo, "success": false, "error": "duplicate"}]),
                        );
                    }
                    photos.push(photo.clone());
                    (200, json!([{"id": photo, "success": true}]))
                }
            }
        }
    }

    /// The file in the content of an upload.
    pub fn file(body: &[u8]) -> &[u8] {
        let find = |text: &[u8]| body.windows(text.len()).position(|part| part == text);
        let start = b"Content-Type: application/octet-stream\r\n\r\n";
        let end = find(b"\r\n").unwrap() + 6;
        &body[find(start).unwrap() + start.len()..body.len() - end]
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    fn client(connection: &Connection) -> Client {
        Client::new(connection, || false).unwrap()
    }

    #[test]
    fn addresses_can_be_typed_in_many_ways() {
        let url = |address: &str| {
            let address = address.to_owned();
            let key = String::new();
            Connection { address, key }.url()
        };
        for (typed, expected) in [
            ("photos.example.org", "https://photos.example.org"),
            (" https://a.org/api/ ", "https://a.org"),
            ("a.org/immich/", "https://a.org/immich"),
            ("http://a.org", "http://a.org"),
            ("192.168.1.5:2283", "http://192.168.1.5:2283"),
            ("[::1]:2283", "http://[::1]:2283"),
            ("nas:2283/api", "http://nas:2283"),
            ("nas.local", "http://nas.local"),
            ("8.8.8.8", "https://8.8.8.8"),
        ] {
            assert_eq!(url(typed).as_deref(), Some(expected), "{typed}");
        }
        for bad in ["", " ", "/", "ftp://a.org", "a b", "https://", "a.org/?x=1"] {
            assert_eq!(url(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_key_is_kept_but_not_readable_for_others() {
        let folder = std::env::temp_dir().join(format!("raw-power-immich-{}", std::process::id()));
        let file = folder.join("new/immich.json");
        assert_eq!(Connection::load(&file), Connection::default());
        let mut connection = Connection {
            address: "nas".to_owned(),
            key: "secret".to_owned(),
        };
        connection.save(&file).unwrap();
        connection.key += "2";
        connection.save(&file).unwrap();
        assert_eq!(Connection::load(&file), connection);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn problems_with_the_server_are_found_before_the_export() {
        let server = fake::Server::start();
        let check = |albums| client(&server.connection).check(albums);
        assert_eq!(check(true), Ok("4.1.2".to_owned()));
        server.state().rights = vec!["asset.upload", "album.read"];
        assert!(check(false).is_ok());
        let error = check(true).unwrap_err().text();
        assert_eq!(error, "The API key lacks: album.create, albumAsset.create");
        server.state().rights = vec!["all"];
        assert!(check(true).is_ok());
        server.state().major = 2;
        assert!(check(true).unwrap_err().text().contains("2.1.2"));
        let mut wrong = server.connection.clone();
        wrong.key = "wrong".to_owned();
        let error = client(&wrong).check(true).unwrap_err();
        assert_eq!(
            error,
            Error::Server("Immich does not accept the API key".to_owned())
        );
    }

    #[test]
    fn photos_are_sent_once_and_into_an_album() {
        let server = fake::Server::start();
        let client = client(&server.connection);
        // Like the end of a form.
        let content = b"\r\n--raw-power\r\n\0\xff\r\n";
        let send = || {
            client.upload(
                "Käse \"1\".jpg",
                content,
                Some("2026-05-01T10:30:00.000Z".into()),
            )
        };
        let photo = send().unwrap();
        assert!(photo.is_new);
        {
            let state = server.state();
            let body = &state.requests.last().unwrap().1;
            assert_eq!(fake::file(body), content);
            let text = String::from_utf8_lossy(body);
            assert!(text.contains("name=\"filename\"\r\n\r\nKäse \"1\".jpg\r\n"));
            assert!(text.contains("name=\"fileCreatedAt\"\r\n\r\n2026-05-01T10:30:00.000Z\r\n"));
        }
        let album = client.create_album(" Trip ", &photo.id).unwrap();
        let again = send().unwrap();
        assert_eq!((&again.id, again.is_new), (&photo.id, false));
        client.add_to_album(&album, &again.id).unwrap();
        client.add_to_album(&album, "other").unwrap();
        let albums = client.albums().unwrap();
        assert_eq!(find(&albums, "Trip").unwrap().count, 2);
        assert_eq!(find(&albums, "trip"), None);

        server.state().trashed = true;
        assert!(send().unwrap_err().text().contains("trash"));
        server.state().refuse = Some(400);
        let error = client.upload("b.jpg", b"b", None).unwrap_err();
        let expected = "Immich refused it: Quota has been exceeded!";
        assert_eq!(error, Error::Request(expected.to_owned()));
        server.state().refuse = Some(301);
        let error = client.upload("b.jpg", b"b", None).unwrap_err();
        assert!(matches!(error, Error::Server(text) if text.contains("https://")));
    }

    #[test]
    fn cancelling_does_not_wait_for_the_server() {
        let server = fake::Server::start();
        server.state().hang = true;
        let start = Instant::now();
        let stop = move || start.elapsed() > Duration::from_millis(300);
        let client = Client::new(&server.connection, stop).unwrap();
        assert!(client.upload("a.jpg", b"a", None).is_err());
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    /// Needs a server for tests, as it adds photos: set `IMMICH_URL` and `IMMICH_KEY`.
    #[test]
    #[ignore]
    fn a_real_server_accepts_photos() {
        let variable = |name| std::env::var(name).ok();
        let (Some(address), Some(key)) = (variable("IMMICH_URL"), variable("IMMICH_KEY")) else {
            return;
        };
        let client = client(&Connection { address, key });
        println!("Immich {}", client.check(true).unwrap());
        // Unique, so that it is new.
        let now = Utc::now().timestamp_micros();
        let name = format!("Reise {now}");
        let mut content = Vec::new();
        let color = now.to_le_bytes();
        let image =
            image::RgbImage::from_fn(64, 48, |x, _| image::Rgb([color[x as usize / 8], 100, 100]));
        let encoder = image::codecs::jpeg::JpegEncoder::new(&mut content);
        image.write_with_encoder(encoder).unwrap();
        let taken = date("2020:02:03 12:00:00", Some("+01:00"));
        let send = || client.upload("Käse \"1\".jpg", &content, taken.clone());
        let photo = send().unwrap();
        assert!(photo.is_new);
        let album = client.create_album(&name, &photo.id).unwrap();
        let again = send().unwrap();
        assert_eq!((&again.id, again.is_new), (&photo.id, false));
        client.add_to_album(&album, &photo.id).unwrap();
        let albums = client.albums().unwrap();
        assert_eq!(find(&albums, &name).unwrap().count, 1);
        assert!(client.add_to_album(&album, &album).is_err(), "not a photo");
        println!("{} {}", photo.id, client.page(Some(&album)));
    }

    #[test]
    fn dates_of_cameras_are_understood() {
        let date = |time, offset| super::date(time, offset);
        let expected = Some("2026-05-01T10:30:00.000Z".to_owned());
        assert_eq!(date("2026:05:01 12:30:00", Some("+02:00")), expected);
        assert!(date("2026:05:01 12:30:00", None).is_some());
        assert!(date("2026:05:01 12:30:00", Some("  ")).is_some());
        assert_eq!(date("0000:00:00 00:00:00", None), None);
    }
}
