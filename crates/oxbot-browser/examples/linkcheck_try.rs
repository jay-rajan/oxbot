//! Checks the links given on the command line, as the home does.
#![allow(clippy::print_stdout)]
#[tokio::main]
async fn main() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let http = oxbot_browser::linkcheck::client();
    for link in std::env::args().skip(1) {
        let r = oxbot_browser::linkcheck::check(&http, &link).await;
        println!("{r:?}\t{link}");
    }
}
