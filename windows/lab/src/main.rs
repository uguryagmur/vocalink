#[path = "../../../src/sandbox.rs"]
mod sandbox;

use std::{net::*, time::Duration};

fn show<T>(what: &str, r: std::io::Result<T>) {
    match r {
        Ok(_) => println!("  {what}: OK"),
        Err(e) => println!("  {what}: {:?} {e}", e.kind()),
    }
}

// A DNS question for example.com.
const QUERY: &[u8] = b"\x12\x34\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x07example\x03com\x00\x00\x01\x00\x01";

fn try_all() {
    let t = Duration::from_secs(3);
    show("tcp 1.1.1.1:443", TcpStream::connect_timeout(&"1.1.1.1:443".parse().unwrap(), t));
    show("udp send_to 1.1.1.1:443", UdpSocket::bind("0.0.0.0:0").and_then(|s| s.send_to(b"x", "1.1.1.1:443")));
    let s = UdpSocket::bind("0.0.0.0:0").unwrap();
    s.set_read_timeout(Some(t)).unwrap();
    show("udp connect 8.8.8.8:53", s.connect("8.8.8.8:53"));
    show("udp send connected", s.send(QUERY));
    let mut buf = [0; 512];
    show("udp ANSWER came back", s.recv(&mut buf));
    let s = UdpSocket::bind("0.0.0.0:0").unwrap();
    s.set_read_timeout(Some(t)).unwrap();
    show("udp unconnected send_to 8.8.8.8:53", s.send_to(QUERY, "8.8.8.8:53"));
    show("udp unconnected ANSWER came back", s.recv_from(&mut buf));
    show("resolve a name", "github.com:443".to_socket_addrs());
    show("udp6 send_to", UdpSocket::bind("[::]:0").and_then(|s| s.send_to(b"x", "[2606:4700:4700::1111]:443")));
}

fn main() {
    if let Ok(port) = std::env::var("VOCALINK_CONTAINED") {
        println!(" inside:");
        try_all();
        show("tcp to listener outside", TcpStream::connect_timeout(&format!("127.0.0.1:{port}").parse().unwrap(), Duration::from_secs(2)));
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("outside") {
        println!(" outside:");
        return try_all();
    }
    let dir = std::env::temp_dir().join("lab-grant");
    std::fs::create_dir_all(&dir).unwrap();
    println!("grant temp dir {}: {:?}", dir.display(), sandbox::allow_read(&dir).map_err(|e| format!("{e:#}")));
    if let Err(e) = sandbox::cut_network() {
        println!("{e:#}");
    }
}
