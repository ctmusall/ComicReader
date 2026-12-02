//! Network library folders: SMB shares, WebDAV servers (http/https) and FTP servers.
//! A comic on one is known by its URL ("smb://nas/comics/Saga 01.cbz"), which is also its library path until it is
//! downloaded. Credentials come from the registered folder whose URL the comic's URL starts with.
//! Everything here blocks: call it from worker threads.

use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Mutex;
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Folder {
    pub id: i64,
    pub url: String,
    pub user: String,
    pub password: String,
}

static FOLDERS: Mutex<Vec<Folder>> = Mutex::new(Vec::new());

/// The folders worker threads look credentials up in. The UI thread sets them from the database.
pub fn set_folders(folders: Vec<Folder>) {
    *FOLDERS.lock().unwrap() = folders;
}

const SCHEMES: &[&str] = &["smb", "ftp", "http", "https"];

pub fn is_remote(path: &str) -> bool {
    path.split_once("://").is_some_and(|(s, _)| SCHEMES.contains(&s.to_ascii_lowercase().as_str()))
}

fn scheme(url: &str) -> &str {
    url.split_once("://").map_or("", |(s, _)| s)
}

/// What the user typed as a folder address, as a folder URL: `\\nas\comics\Marvel`, `nas/comics` and
/// `smb://nas/comics/` are all SMB; ftp:// is FTP; http(s):// is WebDAV.
pub fn normalize(input: &str) -> Result<String, String> {
    let s = input.trim();
    let s = if s.contains("://") { s.to_string() } else { format!("smb://{}", s.replace('\\', "/").trim_start_matches('/')) };
    let (scheme, rest) = s.split_once("://").unwrap_or_default();
    let scheme = scheme.to_ascii_lowercase();
    if !SCHEMES.contains(&scheme.as_str()) {
        return Err(format!("{scheme}:// isn't supported. Use \\\\server\\share (SMB), ftp:// or https:// (WebDAV)."));
    }
    let rest = rest.trim_end_matches('/');
    let mut parts = rest.split('/');
    if parts.next().unwrap_or("").is_empty() {
        return Err("The address has no server name.".into());
    }
    if scheme == "smb" && parts.next().is_none_or(str::is_empty) {
        return Err("An SMB address needs a share name: \\\\server\\share.".into());
    }
    Ok(format!("{scheme}://{rest}"))
}

/// Folder name for downloads and the settings list: the last part of the address.
pub fn folder_name(url: &str) -> &str {
    url.rsplit('/').next().unwrap_or(url)
}

fn folder_for(url: &str) -> Result<Folder, String> {
    FOLDERS
        .lock()
        .unwrap()
        .iter()
        .filter(|f| url == f.url || url.starts_with(&format!("{}/", f.url)))
        .max_by_key(|f| f.url.len())
        .cloned()
        .ok_or_else(|| format!("{url} isn't in any of your network folders anymore."))
}

/// Where a remote book is downloaded to: `lib_dir/<folder name>/<path inside the folder>`.
pub fn download_path(url: &str, lib_dir: &Path) -> Result<PathBuf, String> {
    let f = folder_for(url)?;
    let mut p = lib_dir.join(crate::sources::download::sanitize(folder_name(&f.url)));
    for part in url[f.url.len()..].split('/').filter(|s| !s.is_empty()) {
        p.push(crate::sources::download::sanitize(part));
    }
    Ok(p)
}

/// Every book under a folder (recursive), as URLs.
pub fn list(f: &Folder) -> Result<Vec<String>, String> {
    let mut out = match scheme(&f.url) {
        "smb" => smb_list(f),
        "ftp" => ftp_list(f),
        _ => dav_list(f),
    }
    .map_err(|e| explain(&f.url, &e))?;
    out.retain(|u| crate::formats::is_book(Path::new(u)));
    Ok(out)
}

/// Read straight from the server (page by page) instead of fetching the whole file first: zip-based books over
/// SMB or WebDAV. FTP has no cheap random access, and RAR and PDF need a local file.
pub fn streamable(url: &str) -> bool {
    let ext = url.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    scheme(url) != "ftp" && ["cbz", "zip", "epub"].contains(&ext.as_str())
}

pub trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

/// Random-access reader over a remote file (SMB or WebDAV), buffered in chunks.
pub fn open(url: &str) -> Result<Box<dyn ReadSeek>, String> {
    let src: Box<dyn Source> = match scheme(url) {
        "smb" => Box::new(SmbFile::open(url).map_err(|e| explain(url, &e))?),
        "ftp" => return Err("FTP files can't be read in place".into()),
        _ => Box::new(DavFile::open(url).map_err(|e| explain(url, &e))?),
    };
    Ok(Box::new(Chunked { len: src.len(), src, pos: 0, buf: Vec::new(), buf_at: 0 }))
}

/// Local copy of a remote book in the cache, fetched first if needed (books that can't be streamed).
pub fn cached(url: &str, progress: &mut dyn FnMut(u64, u64) -> bool) -> Result<PathBuf, String> {
    let path = cache_path(url);
    if !path.exists() {
        fetch(url, &path, progress)?;
    }
    Ok(path)
}

pub fn cache_path(url: &str) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut h);
    let ext = url.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    crate::app_dir().join("remotecache").join(format!("{:016x}.{ext}", h.finish()))
}

/// Keep the cache under `max` bytes, dropping the least recently fetched files.
// ponytail: whole-file cache with a size cap by modified time; per-page caching if people stream huge CBRs.
pub fn trim_cache(max: u64) {
    let Ok(dir) = std::fs::read_dir(crate::app_dir().join("remotecache")) else { return };
    let mut files: Vec<_> = dir.flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.metadata().ok()?.len(), e.path()))).collect();
    files.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut total = 0;
    for (_, len, path) in files {
        total += len;
        if total > max {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Copy a remote file to `dest` (through `dest.part`). `progress(done, total)` returning false cancels.
pub fn fetch(url: &str, dest: &Path, progress: &mut dyn FnMut(u64, u64) -> bool) -> Result<(), String> {
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let part = dest.with_extension("part");
    let res = (|| {
        let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        if scheme(url) == "ftp" {
            ftp_fetch(url, &mut out, progress).map_err(|e| explain(url, &e))
        } else {
            let mut src = open(url)?;
            let total = src.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
            src.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
            copy(&mut src, &mut out, total, progress).map_err(|e| explain(url, &e))
        }
    })();
    match res {
        Ok(()) => std::fs::rename(&part, dest).map_err(|e| e.to_string()),
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

fn copy(src: &mut dyn Read, out: &mut dyn Write, total: u64, progress: &mut dyn FnMut(u64, u64) -> bool) -> Result<(), String> {
    let mut buf = vec![0u8; 1 << 20];
    let mut done = 0u64;
    loop {
        let n = src.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Ok(());
        }
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        if !progress(done, total) {
            return Err(crate::sources::download::CANCELLED.into());
        }
    }
}

/// Connection errors in words people use.
fn explain(url: &str, e: &str) -> String {
    let host = url.split_once("://").map_or(url, |(_, r)| r.split('/').next().unwrap_or(r));
    let l = e.to_lowercase();
    if l.contains("logon") || l.contains("login") || l.contains("401") || l.contains("530") || l.contains("access_denied") || l.contains("access denied") {
        format!("{host} refused the user name or password.")
    } else if l.contains("refused") || l.contains("unreachable") || l.contains("timed out") || l.contains("lookup") || l.contains("no such host") || l.contains("error sending request") {
        format!("Can't reach {host}. Check that it's on and on the same network.")
    } else {
        format!("{host}: {e}")
    }
}

/// Positional reads of one remote file.
trait Source {
    fn len(&self) -> u64;
    fn read_at(&mut self, buf: &mut [u8], at: u64) -> Result<usize, String>;
}

/// Read + Seek over a `Source`, fetching 1 MB at a time: zip reads come in small pieces.
struct Chunked {
    src: Box<dyn Source>,
    len: u64,
    pos: u64,
    buf: Vec<u8>,
    buf_at: u64,
}

const CHUNK: usize = 1 << 20;

impl Read for Chunked {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.len || out.is_empty() {
            return Ok(0);
        }
        let in_buf = self.pos >= self.buf_at && self.pos < self.buf_at + self.buf.len() as u64;
        if !in_buf {
            let want = CHUNK.min((self.len - self.pos) as usize);
            self.buf.resize(want, 0);
            let mut got = 0;
            while got < want {
                let n = self.src.read_at(&mut self.buf[got..], self.pos + got as u64).map_err(io::Error::other)?;
                if n == 0 {
                    break;
                }
                got += n;
            }
            self.buf.truncate(got);
            self.buf_at = self.pos;
            if got == 0 {
                return Ok(0);
            }
        }
        let start = (self.pos - self.buf_at) as usize;
        let n = out.len().min(self.buf.len() - start);
        out[..n].copy_from_slice(&self.buf[start..start + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for Chunked {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(p) => p as i64,
            SeekFrom::End(d) => self.len as i64 + d,
            SeekFrom::Current(d) => self.pos as i64 + d,
        };
        if pos < 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "seek before start"));
        }
        self.pos = pos as u64;
        Ok(self.pos)
    }
}

// ---- SMB ----

/// `smb://host/share/a/b` as (`\\host\share`, `a\b`).
fn smb_split(url: &str) -> Result<(smb::UncPath, String), String> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let mut it = rest.splitn(3, '/');
    let (host, share) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
    let unc = smb::UncPath::from_str(&format!(r"\\{host}\{share}")).map_err(|e| e.to_string())?;
    Ok((unc, it.next().unwrap_or("").replace('/', "\\")))
}

fn smb_connect(url: &str) -> Result<(smb::Client, smb::UncPath, String), String> {
    let f = folder_for(url)?;
    let (unc, rel) = smb_split(url)?;
    let mut config = smb::ClientConfig::default();
    // Straight to SMB2: SMB1 is off on current Windows and NAS boxes, and some servers fumble the SMB1 hello.
    config.connection.smb2_only_negotiate = true;
    // ponytail: opening a streamed book waits on the UI thread; a dead server stalls it up to this long.
    config.connection.timeout = Some(Duration::from_secs(10));
    let client = smb::Client::new(config);
    let user = if f.user.is_empty() { "Guest" } else { &f.user };
    client.share_connect(&unc, user, f.password.clone()).map_err(|e| e.to_string())?;
    Ok((client, unc, rel))
}

fn smb_list(f: &Folder) -> Result<Vec<String>, String> {
    let (client, unc, rel) = smb_connect(&f.url)?;
    let mut out = Vec::new();
    let mut dirs = vec![(rel, f.url.clone())];
    while let Some((rel, url)) = dirs.pop() {
        let access = smb::DirAccessMask::new().with_list_directory(true).with_synchronize(true);
        let dir = client
            .create_file(&unc.clone().with_path(&rel), &smb::FileCreateArgs::make_open_existing(access.into()))
            .map_err(|e| e.to_string())?
            .unwrap_dir();
        for entry in smb::Directory::query::<smb::FileDirectoryInformation>(&dir, "*").map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let name = entry.file_name.to_string();
            if name == "." || name == ".." || name.starts_with('.') {
                continue;
            }
            let child = format!("{url}/{name}");
            if entry.file_attributes.directory() {
                dirs.push((if rel.is_empty() { name } else { format!("{rel}\\{name}") }, child));
            } else {
                out.push(child);
            }
        }
        let _ = dir.close();
    }
    let _ = client.close();
    Ok(out)
}

struct SmbFile {
    file: smb::File,
    len: u64,
    /// Largest read the server accepted; halved when it refuses one (old servers cap reads at 64 KB).
    max_read: usize,
    // Dropped after `file`: the file's connection lives in the client.
    _client: smb::Client,
}

impl SmbFile {
    fn open(url: &str) -> Result<SmbFile, String> {
        use smb::GetLen;
        let (client, unc, rel) = smb_connect(url)?;
        let args = smb::FileCreateArgs::make_open_existing(smb::FileAccessMask::new().with_generic_read(true));
        let file = client.create_file(&unc.with_path(&rel), &args).map_err(|e| e.to_string())?.unwrap_file();
        let len = file.get_len().map_err(|e| e.to_string())?;
        Ok(SmbFile { file, len, max_read: CHUNK, _client: client })
    }
}

impl Source for SmbFile {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&mut self, buf: &mut [u8], at: u64) -> Result<usize, String> {
        use smb::ReadAt;
        loop {
            let n = buf.len().min(self.max_read);
            match self.file.read_at(&mut buf[..n], at) {
                Ok(got) => return Ok(got),
                Err(_) if self.max_read > 64 * 1024 => self.max_read /= 2,
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

// ---- WebDAV ----

/// The URL with each path segment percent-encoded, as HTTP wants it.
fn http_url(url: &str) -> String {
    let (scheme, rest) = url.split_once("://").unwrap_or(("https", url));
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let path: Vec<String> = path.split('/').map(crate::sources::encode).collect();
    format!("{scheme}://{host}/{}", path.join("/"))
}

fn dav_request(method: reqwest::Method, url: &str) -> Result<reqwest::blocking::RequestBuilder, String> {
    let f = folder_for(url)?;
    let req = crate::sources::client().request(method, http_url(url)).timeout(Duration::from_secs(60));
    Ok(if f.user.is_empty() { req } else { req.basic_auth(&f.user, Some(&f.password)) })
}

fn dav_list(f: &Folder) -> Result<Vec<String>, String> {
    let origin = {
        let (scheme, rest) = f.url.split_once("://").unwrap_or_default();
        format!("{scheme}://{}", rest.split('/').next().unwrap_or(""))
    };
    let propfind = reqwest::Method::from_bytes(b"PROPFIND").expect("method");
    let body = r#"<?xml version="1.0"?><d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/></d:prop></d:propfind>"#;
    let mut out = Vec::new();
    let mut dirs = vec![f.url.clone()];
    let mut seen = 0;
    while let Some(dir) = dirs.pop() {
        seen += 1;
        if seen > 10_000 {
            break; // a server that lists a folder inside itself
        }
        let resp = dav_request(propfind.clone(), &format!("{dir}/"))?
            .header("Depth", "1")
            .header(reqwest::header::CONTENT_TYPE, "application/xml")
            .body(body)
            .send()
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        let xml = resp.text().map_err(|e| e.to_string())?;
        for (href, is_dir) in dav_entries(&xml) {
            let path = href.strip_prefix(&origin).unwrap_or(&href);
            let url = format!("{origin}{}", crate::sources::percent_decode(path).trim_end_matches('/'));
            if url == dir || !url.starts_with(&format!("{dir}/")) {
                continue; // the folder itself
            }
            if is_dir { dirs.push(url) } else { out.push(url) }
        }
    }
    Ok(out)
}

/// (href, is a folder) of each `<response>` in a PROPFIND reply.
fn dav_entries(xml: &str) -> Vec<(String, bool)> {
    elements(xml, "response")
        .into_iter()
        .filter_map(|r| {
            let href = elements(r, "href").first()?.trim().to_string();
            Some((href, !elements(r, "collection").is_empty()))
        })
        .collect()
}

/// Contents of each `<tag>` element, namespace prefix ignored ("" for `<d:tag/>`). Enough for DAV replies.
fn elements<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(lt) = rest.find('<') {
        rest = &rest[lt + 1..];
        let end = rest.find(|c: char| c == '>' || c == '/' || c.is_whitespace()).unwrap_or(rest.len());
        let name = &rest[..end];
        if name.is_empty() || !name.rsplit(':').next().unwrap_or(name).eq_ignore_ascii_case(tag) {
            continue;
        }
        let Some(gt) = rest.find('>') else { break };
        if rest[..gt].ends_with('/') {
            out.push("");
            rest = &rest[gt + 1..];
            continue;
        }
        let body = &rest[gt + 1..];
        let close = format!("</{name}>");
        let Some(i) = body.find(&close) else { break };
        out.push(&body[..i]);
        rest = &body[i + close.len()..];
    }
    out
}

struct DavFile {
    url: String,
    len: u64,
}

impl DavFile {
    fn open(url: &str) -> Result<DavFile, String> {
        let resp = dav_request(reqwest::Method::GET, url)?.header(reqwest::header::RANGE, "bytes=0-0").send().map_err(|e| e.to_string())?;
        if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(format!("the server can't send parts of files (HTTP {})", resp.status()));
        }
        let len = resp
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit('/').next()?.parse().ok())
            .ok_or("the server didn't say how big the file is")?;
        Ok(DavFile { url: url.to_string(), len })
    }
}

impl Source for DavFile {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&mut self, buf: &mut [u8], at: u64) -> Result<usize, String> {
        let last = (at + buf.len() as u64).min(self.len).saturating_sub(1);
        let range = format!("bytes={at}-{last}");
        let mut resp = dav_request(reqwest::Method::GET, &self.url)?.header(reqwest::header::RANGE, range).send().map_err(|e| e.to_string())?;
        if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(format!("HTTP {}", resp.status()));
        }
        let mut got = 0;
        while got < buf.len() {
            let n = resp.read(&mut buf[got..]).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            got += n;
        }
        Ok(got)
    }
}

// ---- FTP ----

/// Logged-in connection and the path part of the URL ("/comics/Saga 01.cbz").
fn ftp_connect(url: &str) -> Result<(suppaftp::FtpStream, String), String> {
    let f = folder_for(url)?;
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let addr = if host.contains(':') { host.to_string() } else { format!("{host}:21") };
    let mut ftp = suppaftp::FtpStream::connect(addr).map_err(|e| e.to_string())?;
    let user = if f.user.is_empty() { "anonymous" } else { &f.user };
    ftp.login(user, &f.password).map_err(|e| e.to_string())?;
    ftp.transfer_type(suppaftp::types::FileType::Binary).map_err(|e| e.to_string())?;
    Ok((ftp, format!("/{path}")))
}

fn ftp_list(f: &Folder) -> Result<Vec<String>, String> {
    let (mut ftp, root) = ftp_connect(&f.url)?;
    let mut out = Vec::new();
    let mut dirs = vec![(root, f.url.clone())];
    while let Some((path, url)) = dirs.pop() {
        for line in ftp.list(Some(&path)).map_err(|e| e.to_string())? {
            let Ok(entry) = suppaftp::list::File::from_str(&line) else { continue };
            let name = entry.name();
            if name == "." || name == ".." || name.starts_with('.') {
                continue;
            }
            let child = format!("{url}/{name}");
            if entry.is_directory() {
                dirs.push((format!("{}/{name}", path.trim_end_matches('/')), child));
            } else {
                out.push(child);
            }
        }
    }
    let _ = ftp.quit();
    Ok(out)
}

fn ftp_fetch(url: &str, out: &mut dyn Write, progress: &mut dyn FnMut(u64, u64) -> bool) -> Result<(), String> {
    let (mut ftp, path) = ftp_connect(url)?;
    let total = ftp.size(&path).unwrap_or(0) as u64;
    let mut stream = ftp.retr_as_stream(&path).map_err(|e| e.to_string())?;
    copy(&mut stream, out, total, progress)?;
    stream.finish().map_err(|e| e.to_string())?;
    let _ = ftp.quit();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_normalize_to_folder_urls() {
        assert_eq!(normalize(r"\\nas\comics\Marvel\").unwrap(), "smb://nas/comics/Marvel");
        assert_eq!(normalize("nas/comics").unwrap(), "smb://nas/comics");
        assert_eq!(normalize("SMB://nas/comics/").unwrap(), "smb://nas/comics");
        assert_eq!(normalize("https://cloud.example/remote.php/dav/files/me/Comics").unwrap(), "https://cloud.example/remote.php/dav/files/me/Comics");
        assert_eq!(normalize("ftp://10.0.0.5:2121/pub").unwrap(), "ftp://10.0.0.5:2121/pub");
        assert!(normalize(r"\\nas").is_err(), "SMB needs a share");
        assert!(normalize("sftp://nas/x").is_err());
        assert!(normalize("ftp:///x").is_err());
    }

    #[test]
    fn remote_paths_are_told_from_local_ones() {
        assert!(is_remote("smb://nas/comics/a.cbz"));
        assert!(is_remote("HTTPS://x/a.cbz"));
        assert!(!is_remote(r"C:\Comics\a.cbz"));
        assert!(!is_remote("/storage/emulated/0/Comics/a.cbz"));
        assert!(streamable("smb://nas/c/a.CBZ"));
        assert!(!streamable("smb://nas/c/a.cbr"));
        assert!(!streamable("ftp://nas/c/a.cbz"));
    }

    #[test]
    fn credentials_and_download_paths_come_from_the_longest_matching_folder() {
        set_folders(vec![
            Folder { id: 1, url: "smb://nas/comics".into(), user: "a".into(), ..Default::default() },
            Folder { id: 2, url: "smb://nas/comics/Manga".into(), user: "b".into(), ..Default::default() },
        ]);
        assert_eq!(folder_for("smb://nas/comics/Manga/x.cbz").unwrap().id, 2);
        assert_eq!(folder_for("smb://nas/comics/Saga/x.cbz").unwrap().id, 1);
        assert!(folder_for("smb://nas/comicsX/x.cbz").is_err());
        let p = download_path("smb://nas/comics/Saga/Saga: 01.cbz", Path::new("L")).unwrap();
        assert_eq!(p, Path::new("L").join("comics").join("Saga").join("Saga_ 01.cbz"));
    }

    #[test]
    fn webdav_replies_are_parsed() {
        let xml = r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:">
            <d:response><d:href>/dav/Comics/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
            <d:response><d:href>/dav/Comics/Saga%2001.cbz</d:href><d:propstat><d:prop><d:resourcetype/></d:prop></d:propstat></d:response>
            <D:response xmlns:D="DAV:"><D:href>https://h/dav/Comics/Manga/</D:href><D:propstat><D:prop><D:resourcetype><D:collection></D:collection></D:resourcetype></D:prop></D:propstat></D:response>
            </d:multistatus>"#;
        assert_eq!(
            dav_entries(xml),
            vec![("/dav/Comics/".into(), true), ("/dav/Comics/Saga%2001.cbz".into(), false), ("https://h/dav/Comics/Manga/".into(), true)]
        );
        assert_eq!(http_url("https://h/dav/My Comics/a#1.cbz"), "https://h/dav/My%20Comics/a%231.cbz");
    }

    #[test]
    fn chunked_reader_seeks_and_reads_across_chunks() {
        struct Mem(Vec<u8>);
        impl Source for Mem {
            fn len(&self) -> u64 {
                self.0.len() as u64
            }
            fn read_at(&mut self, buf: &mut [u8], at: u64) -> Result<usize, String> {
                let at = at as usize;
                let n = buf.len().min(self.0.len() - at).min(1000); // short reads, like a server
                buf[..n].copy_from_slice(&self.0[at..at + n]);
                Ok(n)
            }
        }
        let data: Vec<u8> = (0..(CHUNK * 2 + 77)).map(|i| (i % 251) as u8).collect();
        let mut r = Chunked { len: data.len() as u64, src: Box::new(Mem(data.clone())), pos: 0, buf: Vec::new(), buf_at: 0 };
        let mut all = Vec::new();
        r.read_to_end(&mut all).unwrap();
        assert_eq!(all, data);
        r.seek(SeekFrom::End(-10)).unwrap();
        let mut tail = Vec::new();
        r.read_to_end(&mut tail).unwrap();
        assert_eq!(tail, &data[data.len() - 10..]);
        r.seek(SeekFrom::Start(CHUNK as u64 - 3)).unwrap();
        let mut six = [0u8; 6];
        r.read_exact(&mut six).unwrap();
        assert_eq!(six, data[CHUNK - 3..CHUNK + 3]);
    }

    /// Needs a server: PP_REMOTE=<folder address>, optional PP_REMOTE_USER / PP_REMOTE_PASS.
    #[test]
    #[ignore]
    fn live_list_open_and_fetch() {
        let url = normalize(&std::env::var("PP_REMOTE").unwrap()).unwrap();
        let env = |k| std::env::var(k).unwrap_or_default();
        let f = Folder { id: 1, url, user: env("PP_REMOTE_USER"), password: env("PP_REMOTE_PASS") };
        set_folders(vec![f.clone()]);
        let books = list(&f).unwrap();
        println!("{books:#?}");
        assert!(!books.is_empty());
        for b in &books {
            let t = std::time::Instant::now();
            let book = crate::formats::Book::open(Path::new(b)).unwrap();
            println!("{b}: {} pages, opened in {:?} (streamed: {})", book.page_count(), t.elapsed(), streamable(b));
        }
        let dest = std::env::temp_dir().join("pp_remote_fetch.cbz");
        let mut last = (0, 0);
        fetch(&books[0], &dest, &mut |d, t| { last = (d, t); true }).unwrap();
        assert_eq!(std::fs::metadata(&dest).unwrap().len(), last.0);
        println!("fetched {} of {} bytes", last.0, last.1);
        let _ = std::fs::remove_file(dest);
    }
}
