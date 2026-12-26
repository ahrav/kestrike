//! The EC2 instance id, read from the instance metadata service with an
//! IMDSv2 token.
//!
//! One lookup resolves the address text ahead of the two requests, outside
//! their deadlines. Each request sets a deadline [`TOTAL`] ahead before it
//! connects. Its connect and every write and read wait at most
//! [`WAIT`], clipped to the time left before that deadline, and the reply
//! is read up to [`BOUND`] bytes.

use std::io::{self, Read, Write};
use std::net::{self, TcpStream, ToSocketAddrs};
use std::os::linux::net::SocketAddrExt as _;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::time::{Duration, Instant};

/// The environment variable that names the metadata service address in
/// `host:port` form. Unset, the address is [`DEFAULT`], the EC2 service.
pub const METADATA: &str = "SIM_HOST_METADATA";
pub const DEFAULT: &str = "169.254.169.254:80";
const WAIT: Duration = Duration::from_secs(2);
const TOTAL: Duration = Duration::from_secs(6);
const BOUND: usize = 64 << 10;

pub fn address() -> String {
    std::env::var(METADATA).unwrap_or_else(|_| DEFAULT.to_owned())
}

pub fn instance_id() -> Result<String, String> {
    identified().map(|(id, _)| id)
}

/// The instance id with the socket address that gave it.
pub fn identified() -> Result<(String, net::SocketAddr), String> {
    identified_at(&address())
}

fn identified_at(text: &str) -> Result<(String, net::SocketAddr), String> {
    let answers = text
        .to_socket_addrs()
        .map_err(|error| format!("instance metadata at {text}: {error}"))?;
    identified_among(text, answers)
}

/// The instance id and the canonical service address together determine
/// the lock. The address of [`DEFAULT`] shares the lock of an unset
/// [`METADATA`], and an IPv4-mapped address shares the lock of its IPv4
/// form.
fn lock_name(instance: &str, service: net::SocketAddr) -> String {
    let service = match service {
        net::SocketAddr::V6(mapped) => mapped.ip().to_ipv4_mapped().map_or(service, |plain| {
            net::SocketAddr::new(plain.into(), mapped.port())
        }),
        plain => plain,
    };
    match DEFAULT.parse() == Ok(service) {
        true => format!("sim-host-run.{instance}"),
        false => format!("sim-host-run.{instance}.{service}"),
    }
}

/// The kernel keeps the abstract name taken, in this network namespace,
/// until the last reference to the socket closes. The socket is
/// close-on-exec.
///
/// # Errors
///
/// `another runner serves instance <instance>` when the name is taken, and
/// `the instance lock {name:?}: {error}` for address-construction errors
/// and all other bind errors.
pub fn lock(instance: &str, service: net::SocketAddr) -> Result<UnixDatagram, String> {
    let name = lock_name(instance, service);
    let failed = |error: io::Error| format!("the instance lock {name:?}: {error}");
    let address = SocketAddr::from_abstract_name(&name).map_err(failed)?;
    UnixDatagram::bind_addr(&address).map_err(|error| {
        if error.kind() == io::ErrorKind::AddrInUse {
            format!("another runner serves instance {instance}")
        } else {
            failed(error)
        }
    })
}

fn identified_among(
    address: &str,
    mut answers: impl Iterator<Item = net::SocketAddr>,
) -> Result<(String, net::SocketAddr), String> {
    let failed = |error: io::Error| format!("instance metadata at {address}: {error}");
    let service = answers
        .next()
        .ok_or_else(|| failed(io::Error::other("the address resolves to nothing")))?;
    let (token, _) = request(
        service,
        address,
        "PUT",
        "/latest/api/token",
        "X-aws-ec2-metadata-token-ttl-seconds: 60",
    )
    .map_err(failed)?;
    let header = format!("X-aws-ec2-metadata-token: {}", token.trim());
    let path = "/latest/meta-data/instance-id";
    let (id, peer) = request(service, address, "GET", path, &header).map_err(failed)?;
    let id = id.trim();
    if is_instance_id(id) {
        Ok((id.to_owned(), peer))
    } else {
        Err(format!(
            "instance metadata at {address} gave {id:?}, which is no instance id"
        ))
    }
}

pub fn is_instance_id(id: &str) -> bool {
    id.strip_prefix("i-")
        .is_some_and(|hex| (8..=17).contains(&hex.len()) && crate::file::is_hex(hex, hex.len()))
}

fn request(
    target: net::SocketAddr,
    address: &str,
    method: &str,
    path: &str,
    header: &str,
) -> io::Result<(String, net::SocketAddr)> {
    let deadline = Instant::now() + TOTAL;
    let wait = || {
        deadline
            .checked_duration_since(Instant::now())
            .filter(|left| !left.is_zero())
            .map(|left| left.min(WAIT))
            .ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))
    };
    let mut stream = TcpStream::connect_timeout(&target, wait()?)?;
    let peer = stream.peer_addr()?;
    let text = format!(
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\n{header}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let mut unsent = text.as_bytes();
    while !unsent.is_empty() {
        stream.set_write_timeout(Some(wait()?))?;
        match stream.write(unsent) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => unsent = &unsent[written..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    let mut reply = vec![0; BOUND];
    let mut len = 0;
    while len < BOUND {
        stream.set_read_timeout(Some(wait()?))?;
        match stream.read(&mut reply[len..]) {
            Ok(0) => break,
            Ok(read) => len += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    body(&reply[..len])
        .map(|body| (body.to_owned(), peer))
        .map_err(|error| io::Error::other(format!("{method} {path}: {error}")))
}

fn body(reply: &[u8]) -> Result<&str, String> {
    let reply = std::str::from_utf8(reply).map_err(|_| "the reply is no text".to_owned())?;
    let (head, body) = reply
        .split_once("\r\n\r\n")
        .ok_or_else(|| "the reply has no header end".to_owned())?;
    let status = head.split_whitespace().nth(1).unwrap_or("");
    if status != "200" {
        return Err(format!("the reply has status {status}"));
    }
    let length = head.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case("content-length")
            .then(|| value.trim().to_owned())
    });
    match length {
        None => Ok(body),
        Some(length) if length.parse::<usize>().ok() == Some(body.len()) => Ok(body),
        Some(length) => Err(format!(
            "the reply declares {length} body bytes and holds {}",
            body.len()
        )),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    #[test]
    fn instance_ids_have_the_ec2_form() {
        assert!(super::is_instance_id("i-0c9d77352d2d68bfd"));
        assert!(super::is_instance_id("i-0123abcd"));
        assert!(!super::is_instance_id("i-0C9D77352D2D68BFD"));
        assert!(!super::is_instance_id("0c9d77352d2d68bfd"));
        assert!(!super::is_instance_id("i-"));
        assert!(!super::is_instance_id("i-0c9d77352d2d68bfd0"));
    }

    fn serving(id: &'static str, requests: usize) -> std::net::SocketAddr {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("its address");
        std::thread::spawn(move || {
            for stream in listener.incoming().take(requests) {
                let Ok(mut stream) = stream else { return };
                let mut request = Vec::new();
                let mut byte = [0u8; 1];
                while !request.ends_with(b"\r\n\r\n") {
                    match stream.read(&mut byte) {
                        Ok(1) => request.push(byte[0]),
                        _ => break,
                    }
                }
                let request = String::from_utf8_lossy(&request);
                let token = format!("token-{id}");
                let ok = |body: &str| {
                    let length = body.len();
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n{body}")
                };
                let reply = if request.starts_with("PUT") {
                    ok(&token)
                } else if request.contains(&format!("X-aws-ec2-metadata-token: {token}\r\n")) {
                    ok(id)
                } else {
                    "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n".to_owned()
                };
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        address
    }

    fn bound(name: &str) -> std::io::Result<super::UnixDatagram> {
        use std::os::linux::net::SocketAddrExt as _;
        let address = super::SocketAddr::from_abstract_name(name)?;
        super::UnixDatagram::bind_addr(&address)
    }

    #[test]
    fn the_lock_stands_under_the_address_that_gave_the_id_in_either_order_of_the_answers() {
        let ids = ["i-0000000a", "i-0000000b"];
        let services = ids.map(|id| serving(id, 2));
        let name =
            |at: usize| format!("sim-host-run.{}.127.0.0.1:{}", ids[at], services[at].port());
        for (first, other) in [(0, 1), (1, 0)] {
            let answers = [services[first], services[other]].into_iter();
            let (id, peer) = super::identified_among("metadata.test:80", answers)
                .expect("the first answer gives its token and its id");
            assert_eq!(id, ids[first]);
            let held = super::lock(&id, peer).expect("a free lock");
            let taken = bound(&name(first)).expect_err("the lock holds the first answer's name");
            assert_eq!(taken.kind(), std::io::ErrorKind::AddrInUse);
            drop(bound(&name(other)).expect("the other answer's name is free"));
            drop(held);
        }
        let none = super::identified_among("metadata.test:80", std::iter::empty());
        assert_eq!(
            none,
            Err(
                "instance metadata at metadata.test:80: the address resolves to nothing".to_owned()
            )
        );
    }

    #[test]
    fn a_destination_that_the_kernel_connects_to_the_same_service_names_the_same_lock() {
        let id = "i-0000000c";
        let service = serving(id, 4);
        let read = |to: std::net::SocketAddr| {
            super::identified_among("metadata.test:80", [to].into_iter())
        };
        assert_eq!(read(service), Ok((id.to_owned(), service)));
        let _held = super::lock(id, service).expect("a free lock");
        let unspecified = std::net::Ipv4Addr::UNSPECIFIED.into();
        let any = std::net::SocketAddr::new(unspecified, service.port());
        let (again, peer) = read(any).expect("a connect to 0.0.0.0 reaches the loopback service");
        assert_eq!((again.as_str(), peer), (id, service));
        assert_eq!(
            super::lock(&again, peer).err(),
            Some(format!("another runner serves instance {id}"))
        );
    }

    #[test]
    fn the_default_address_and_an_ipv4_mapped_address_name_the_locks_of_their_plain_forms() {
        let name = |service: &str| super::lock_name("i-0123abcd", service.parse().unwrap());
        assert_eq!(name(super::DEFAULT), "sim-host-run.i-0123abcd");
        assert_eq!(
            name("[::ffff:169.254.169.254]:80"),
            "sim-host-run.i-0123abcd"
        );
        let loopback = "sim-host-run.i-0123abcd.127.0.0.1:8080";
        assert_eq!(name("127.0.0.1:8080"), loopback);
        assert_eq!(name("[::ffff:127.0.0.1]:8080"), loopback);
        assert_eq!(name("[::1]:8080"), "sim-host-run.i-0123abcd.[::1]:8080");
        assert_eq!(
            name("[fe80::1%2]:8080"),
            "sim-host-run.i-0123abcd.[fe80::1%2]:8080"
        );
        assert_eq!(
            name("[fe80::1%3]:8080"),
            "sim-host-run.i-0123abcd.[fe80::1%3]:8080"
        );
        assert_eq!(
            name("127.0.0.1:8081"),
            "sim-host-run.i-0123abcd.127.0.0.1:8081"
        );
    }

    #[test]
    fn a_body_must_have_its_declared_length() {
        let reply = |head: &str, body: &str| format!("HTTP/1.1 200 OK\r\n{head}\r\n\r\n{body}");
        let id = "i-0123abcd";
        let exact = reply(&format!("Content-Length: {}", id.len()), id);
        assert_eq!(super::body(exact.as_bytes()), Ok(id));
        assert_eq!(super::body(reply("Server: x", id).as_bytes()), Ok(id));
        for refused in [
            reply("Content-Length: 20", id),
            reply("Content-Length: 6", id),
            reply("Content-Length: 1", "\u{e9}"),
            reply("Content-Length: many", id),
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_owned(),
            format!("HTTP/1.1 200 OK\r\n{id}"),
        ] {
            assert!(super::body(refused.as_bytes()).is_err(), "{refused:?}");
        }
    }

    #[test]
    fn a_truncated_reply_to_either_request_yields_no_id() {
        for truncated in ["token", "id"] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
            let address = listener.local_addr().expect("its address").to_string();
            std::thread::spawn(move || {
                for stream in listener.incoming().take(2) {
                    let Ok(mut stream) = stream else { return };
                    let mut request = Vec::new();
                    let mut byte = [0u8; 1];
                    while !request.ends_with(b"\r\n\r\n") {
                        match stream.read(&mut byte) {
                            Ok(1) => request.push(byte[0]),
                            _ => break,
                        }
                    }
                    let token = request.starts_with(b"PUT");
                    let body = if token { "a-token" } else { "i-0123abcd" };
                    let length = if (truncated == "token") == token {
                        body.len() + 4
                    } else {
                        body.len()
                    };
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n{body}"
                    );
                }
            });
            let result = super::identified_at(&address);
            assert!(result.is_err(), "a truncated {truncated} reply: {result:?}");
        }
    }

    #[test]
    fn a_reply_that_trickles_ends_at_the_request_deadline() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = listener.local_addr().expect("its address").to_string();
        std::thread::spawn(move || {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            for _ in 0..150 {
                if stream.write_all(b"H").is_err() {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        });
        let (sent, received) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = sent.send(super::identified_at(&address));
        });
        let result = received
            .recv_timeout(std::time::Duration::from_secs(9))
            .expect("the request ends within its 6 seconds and a margin");
        assert!(result.is_err(), "a trickled reply: {result:?}");
    }
}
