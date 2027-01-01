//! The stand-in NAS of tests/devices.rs as a program, for the browser tests. Prints its port and its fingerprint.
mod common {
    pub fn free_port() -> u16 {
        std::env::args().nth(1).and_then(|p| p.parse().ok()).unwrap_or_else(|| std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port())
    }
}
#[path = "../common/dsm.rs"]
mod dsm;

#[tokio::main]
async fn main() {
    let d = dsm::Dsm::start().await;
    println!("{} {}", d.port, d.fingerprint);
    std::future::pending::<()>().await;
}
