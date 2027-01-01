//! The stand-in in front of vcsim as a program, for the browser tests: `mock-esxi <port of vcsim> [VNC server]`.
//! Prints its port, and then what the person at a screen does.
#[path = "../common/esx.rs"]
#[allow(dead_code)]
mod front;

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let screen = front::Screen { vnc: args.get(2).map(|a| a.parse().unwrap()), ..Default::default() };
    front::start(port, args[1].parse().unwrap(), 0, screen.clone()).await;
    println!("{port}");
    loop {
        for s in std::mem::take(&mut *screen.said.lock().unwrap()) {
            println!("{s}");
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}
