//! The repository's own page, `pkg/page/`, which starts the renderer from the package's build as
//! tetera2's `viewport/` will. xtask serves it on a port the system picks, so two runs never
//! contend for one: `cargo xtask page` opens it in the browser, and `cargo xtask e2e` has
//! Playwright drive it in Edge.
//!
//! - **xtask's server is std's,** on 127.0.0.1 only, and serves only `pkg/page/` and `pkg/dist/`.
//! - **The pinned core serves the page too,** for the page to follow its scene: the core answers
//!   only its own pages and the desktop app's. Its web root is a copy of those two folders, since
//!   it serves all of one. `cargo xtask page --core` opens the page on it, and the specs that
//!   follow a core start one of their own, with its server and the web root that xtask names.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::exec;
use crate::fetch;
use crate::package;

/// The variable that tells Playwright's configuration where the page is.
const PAGE_URL: &str = "TETERA2_RENDER_PAGE";

/// The variable that tells the specs where the pinned core's server is.
const CORE: &str = "TETERA2_RENDER_CORE";

/// The variable that tells the specs which folder the core serves the page from.
const WEB_ROOT: &str = "TETERA2_RENDER_WEB_ROOT";

/// The folders of `pkg/` that are served: the page, and the package's build.
const SERVED: [&str; 2] = ["page", "dist"];

/// Builds the package, serves the page, and opens it in the default browser, until Ctrl+C.
pub fn open(root: &Path) -> Result<(), String> {
    package::build(root)?;
    let page = Page::serve(&root.join("pkg"))?;
    let url = page.url();
    println!("==> the page, at {url}: Ctrl+C stops it");
    // `start` takes its first quoted argument for a window's title, so the empty one.
    if let Err(e) = Command::new("cmd").args(["/C", "start", "", &url]).status() {
        println!("==> couldn't open the browser ({e}): open {url}");
    }
    page.wait()
}

/// Builds the package, then starts the pinned core on a port the system picks, with the page in
/// its web root and a data root of its own, and opens the page following it, until Ctrl+C.
pub fn open_on_core(root: &Path) -> Result<(), String> {
    package::build(root)?;
    let server = fetch::core(root)?;
    let web = web_root(root)?;
    let data = std::env::temp_dir().join(format!("tetera2-render-page-{}", std::process::id()));
    std::fs::create_dir_all(&data).map_err(|e| format!("{}: {e}", data.display()))?;
    let mut core = Command::new(&server)
        .args(["--listen", "127.0.0.1:0", "--web-root"])
        .arg(&web)
        .arg("--data-root")
        .arg(&data)
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("couldn't start {}: {e}", server.display()))?;
    let mut lines = BufReader::new(core.stdout.take().expect("its stdout is piped")).lines();
    let url = loop {
        match lines.next() {
            Some(Ok(line)) => {
                println!("{line}");
                if let Some(url) = served_at(&line) {
                    break url.to_owned();
                }
            }
            _ => return Err("the core stopped before it served".into()),
        }
    };
    // The rest of what it prints, which mustn't fill the pipe.
    std::thread::spawn(move || lines.map_while(Result::ok).for_each(|l| println!("{l}")));
    let page = format!("{url}page/?connect");
    println!("==> the page, following the core, at {page}: Ctrl+C stops both");
    println!("==> the core keeps its data in {}", data.display());
    println!("==> a mesh to import, whose entity the page's log shows, and its chunks' fetch:");
    println!("    curl.exe --data-binary \"@cube.ply\" {url}content/upload");
    println!(
        "    curl.exe -X POST {url}document/import -H \"Content-Type: application/json\" \
         --data-binary \"@import.json\""
    );
    println!(
        "    with import.json {{\"key\": \"cube\", \"base\": 0, \"upload\": \"<the handle>\", \
         \"format\": \"ply\"}}"
    );
    if let Err(e) = Command::new("cmd")
        .args(["/C", "start", "", &page])
        .status()
    {
        println!("==> couldn't open the browser ({e}): open {page}");
    }
    let status = core.wait().map_err(|e| e.to_string())?;
    Err(format!("the core stopped: {status}"))
}

/// The address a core on `--listen` serves at, from the line it prints once it does:
/// `tetera2-server 0.2.0 serving on http://127.0.0.1:5000/`.
fn served_at(line: &str) -> Option<&str> {
    let url = line.split_once(" serving on ")?.1.trim();
    (url.starts_with("http://") && url.ends_with('/')).then_some(url)
}

/// Serves the page, and runs Playwright's specs against it and the pinned core.
pub fn e2e(root: &Path) -> Result<(), String> {
    let pkg = root.join("pkg");
    if !pkg.join("dist").join("index.js").is_file() {
        return Err("pkg/dist/ holds no build of the package: run `cargo xtask package`".into());
    }
    let core = fetch::core(root)?;
    let web = web_root(root)?;
    let page = Page::serve(&pkg)?;
    let mut specs = exec::npm();
    specs
        .current_dir(&pkg)
        .args(["run", "e2e"])
        .env(PAGE_URL, page.url())
        .env(CORE, &core)
        .env(WEB_ROOT, &web);
    exec::run(
        &mut specs,
        &format!("Playwright's specs, in Edge, on {}", page.url()),
    )
}

/// The page and the package's build, copied afresh into `target/xtask/web/`, for a core to serve.
fn web_root(root: &Path) -> Result<PathBuf, String> {
    let web = exec::target_dir(root).join("xtask").join("web");
    if web.exists() {
        std::fs::remove_dir_all(&web).map_err(|e| format!("{}: {e}", web.display()))?;
    }
    for folder in SERVED {
        copy(&root.join("pkg").join(folder), &web.join(folder))?;
    }
    Ok(web)
}

/// Copies the folder `from`, and all it holds, to `to`.
fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let at = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    std::fs::create_dir_all(to).map_err(|e| at(to, e))?;
    for entry in std::fs::read_dir(from).map_err(|e| at(from, e))? {
        let entry = entry.map_err(|e| at(from, e))?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type().map_err(|e| at(&source, e))?.is_dir() {
            copy(&source, &target)?;
        } else {
            std::fs::copy(&source, &target).map_err(|e| at(&source, e))?;
        }
    }
    Ok(())
}

/// The page's server. It accepts until the process ends.
pub struct Page {
    addr: SocketAddr,
    accepting: JoinHandle<()>,
}

impl Page {
    /// Serves `pkg/page/` and `pkg/dist/` on 127.0.0.1, on a port the system picks.
    pub fn serve(pkg: &Path) -> Result<Page, String> {
        let listener =
            TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("the page's server: {e}"))?;
        let addr = listener.local_addr().map_err(|e| e.to_string())?;
        let pkg = pkg.to_owned();
        let accepting = std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let pkg = pkg.clone();
                std::thread::spawn(move || {
                    // A browser that hangs up early isn't the server's failure.
                    let _ = respond(&stream, &pkg);
                });
            }
        });
        Ok(Page { addr, accepting })
    }

    /// The page's address.
    pub fn url(&self) -> String {
        format!("http://{}/", self.addr)
    }

    /// Waits for the server, which runs until the process ends.
    fn wait(self) -> Result<(), String> {
        self.accepting
            .join()
            .map_err(|_| "the page's server stopped".into())
    }
}

/// Reads one request from `stream` and answers it.
fn respond(stream: &TcpStream, pkg: &Path) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    // The rest of the request's head, which the answer doesn't depend on.
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? <= 2 {
            break;
        }
    }
    let mut writer = stream;
    writer.write_all(&answer(&request, pkg).bytes())?;
    writer.flush()
}

/// An answer to a request.
#[derive(Debug)]
struct Response {
    status: &'static str,
    headers: Vec<(&'static str, String)>,
    body: Vec<u8>,
}

impl Response {
    fn text(status: &'static str, text: &str) -> Self {
        Self {
            status,
            headers: vec![("Content-Type", "text/plain; charset=utf-8".into())],
            body: text.as_bytes().to_vec(),
        }
    }

    /// The answer as it goes over the wire. Nothing is cached, so a new build shows at once.
    fn bytes(&self) -> Vec<u8> {
        let mut head = format!(
            "HTTP/1.1 {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
            self.status,
            self.body.len()
        );
        for (name, value) in &self.headers {
            head += &format!("{name}: {value}\r\n");
        }
        head += "\r\n";
        let mut bytes = head.into_bytes();
        bytes.extend_from_slice(&self.body);
        bytes
    }
}

/// The answer to a request's first line, such as `GET /page/ HTTP/1.1`.
fn answer(request: &str, pkg: &Path) -> Response {
    let mut parts = request.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    if method != "GET" {
        return Response::text("405 Method Not Allowed", "only GET");
    }
    let path = target.split(['?', '#']).next().unwrap_or("");
    if path == "/" {
        return Response {
            status: "302 Found",
            headers: vec![("Location", "/page/".into())],
            body: Vec::new(),
        };
    }
    match file_for(path, pkg).map(|file| (std::fs::read(&file), file)) {
        Some((Ok(body), file)) => Response {
            status: "200 OK",
            headers: vec![("Content-Type", content_type(&file).into())],
            body,
        },
        _ => Response::text("404 Not Found", "not found"),
    }
}

/// The file a request's path names, if it is one that is served: under `page/` or `dist/`, with
/// no empty, `.` or `..` segment, and nothing that Windows reads as more than a name.
fn file_for(path: &str, pkg: &Path) -> Option<PathBuf> {
    let path = path.strip_prefix('/')?;
    let path = if path.ends_with('/') {
        format!("{path}index.html")
    } else {
        path.to_owned()
    };
    let segments: Vec<&str> = path.split('/').collect();
    if !SERVED.contains(segments.first()?) {
        return None;
    }
    let plain =
        |s: &&str| !s.is_empty() && *s != "." && *s != ".." && !s.contains(['\\', ':', '%']);
    if !segments.iter().all(plain) {
        return None;
    }
    let file = segments.iter().fold(pkg.to_owned(), |file, s| file.join(s));
    file.is_file().then_some(file)
}

/// The type of a file the page loads. A worker's script must be JavaScript, and a wasm
/// `application/wasm` for the browser to compile it as it arrives.
fn content_type(file: &Path) -> &'static str {
    match file.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("json" | "map") => "application/json",
        Some("css") => "text/css; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    /// A `pkg/` of the test's own, with a page and a build.
    fn pkg(test: &str) -> PathBuf {
        let pkg = std::env::temp_dir().join(format!(
            "tetera2-render-xtask-page-{test}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&pkg);
        for dir in ["page", "dist/wasm", "node_modules"] {
            std::fs::create_dir_all(pkg.join(dir)).unwrap();
        }
        std::fs::write(pkg.join("page/index.html"), "<!doctype html>").unwrap();
        std::fs::write(pkg.join("dist/worker.js"), "postMessage(1)").unwrap();
        std::fs::write(pkg.join("dist/wasm/r_bg.wasm"), b"\0asm").unwrap();
        std::fs::write(pkg.join("package.json"), "{}").unwrap();
        std::fs::write(pkg.join("node_modules/x.js"), "").unwrap();
        pkg
    }

    fn get(path: &str, pkg: &Path) -> Response {
        answer(&format!("GET {path} HTTP/1.1\r\n"), pkg)
    }

    fn header<'a>(response: &'a Response, name: &str) -> Option<&'a str> {
        response
            .headers
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
    }

    #[test]
    fn the_page_and_the_build_are_served_with_their_types() {
        let pkg = pkg("served");
        let page = get("/page/", &pkg);
        assert_eq!(page.status, "200 OK");
        assert_eq!(
            header(&page, "Content-Type"),
            Some("text/html; charset=utf-8")
        );
        let worker = get("/dist/worker.js?v=2", &pkg);
        assert_eq!(worker.body, b"postMessage(1)");
        assert_eq!(
            header(&worker, "Content-Type"),
            Some("text/javascript; charset=utf-8")
        );
        let wasm = get("/dist/wasm/r_bg.wasm", &pkg);
        assert_eq!(header(&wasm, "Content-Type"), Some("application/wasm"));
        let root = get("/", &pkg);
        assert_eq!(root.status, "302 Found");
        assert_eq!(header(&root, "Location"), Some("/page/"));
        std::fs::remove_dir_all(&pkg).unwrap();
    }

    #[test]
    fn nothing_else_of_the_repository_is_served() {
        let pkg = pkg("outside");
        for path in [
            "/package.json",
            "/node_modules/x.js",
            "/page/../package.json",
            "/dist/..%2Fpackage.json",
            "/dist//worker.js",
            "/dist/C:/Windows/win.ini",
            "/page",
            "/dist/missing.js",
        ] {
            assert_eq!(get(path, &pkg).status, "404 Not Found", "{path}");
        }
        let post = answer("POST /page/ HTTP/1.1\r\n", &pkg);
        assert_eq!(post.status, "405 Method Not Allowed");
        std::fs::remove_dir_all(&pkg).unwrap();
    }

    #[test]
    fn the_core_is_found_at_the_address_it_serves_at() {
        assert_eq!(
            served_at("tetera2-server 0.2.0 serving on http://127.0.0.1:61234/"),
            Some("http://127.0.0.1:61234/")
        );
        assert_eq!(served_at("tetera2-server 0.2.0 starting"), None);
        assert_eq!(served_at("x serving on 127.0.0.1:5000"), None);
    }

    #[test]
    fn the_web_root_is_a_copy_of_the_page_and_the_build() {
        let pkg = pkg("web");
        let web = pkg.join("web");
        copy(&pkg.join("dist"), &web.join("dist")).unwrap();
        assert_eq!(
            std::fs::read(web.join("dist/wasm/r_bg.wasm")).unwrap(),
            b"\0asm"
        );
        assert_eq!(
            std::fs::read_to_string(web.join("dist/worker.js")).unwrap(),
            "postMessage(1)"
        );
        std::fs::remove_dir_all(&pkg).unwrap();
    }

    #[test]
    fn the_server_answers_on_a_port_of_its_own() {
        let pkg = pkg("socket");
        let page = Page::serve(&pkg).unwrap();
        let url = page.url();
        let addr = url
            .strip_prefix("http://")
            .and_then(|a| a.strip_suffix('/'))
            .unwrap();
        assert!(
            addr.starts_with("127.0.0.1:") && !addr.ends_with(":0"),
            "{url}"
        );
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .write_all(b"GET /dist/worker.js HTTP/1.1\r\nHost: test\r\n\r\n")
            .unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 200 OK\r\n"), "{reply}");
        assert!(reply.contains("\r\nContent-Length: 14\r\n"), "{reply}");
        assert!(reply.ends_with("\r\n\r\npostMessage(1)"), "{reply}");
        std::fs::remove_dir_all(&pkg).unwrap();
    }
}
