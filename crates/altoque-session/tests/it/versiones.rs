//! Una versión nueva que no termina de bajar.

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use altoque_core::releases::Releases;
use sha2::{Digest, Sha256};

use crate::comun::until;

/// Un GitHub de mentira que entrega la mitad del paquete y se calla, las primeras `silences` veces.
fn stingy(package: Vec<u8>, silences: usize) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let (address, asked) = (format!("http://{}", listener.local_addr().unwrap()), Arc::new(AtomicUsize::new(0)));
    let (here, count) = (address.clone(), asked.clone());
    let answer = move |mut stream: TcpStream| -> io::Result<()> {
        let mut request = [0; 4096];
        let read = stream.read(&mut request)?;
        let is_package = request[..read].starts_with(b"GET /paquete");
        let digest = hex::encode(Sha256::digest(&package));
        let release = format!(
            r#"{{"tag_name":"v99.0.0","assets":[{{"name":"p","size":{},"browser_download_url":"{here}/paquete","digest":"sha256:{digest}"}}]}}"#,
            package.len()
        );
        let body = if is_package { &package[..] } else { release.as_bytes() };
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())?;
        if is_package && count.fetch_add(1, Ordering::Relaxed) < silences {
            stream.write_all(&body[..body.len() / 2])?;
            // Sigue conectado, pero no dice nada más.
            std::thread::sleep(Duration::from_secs(20));
            return Ok(());
        }
        stream.write_all(body)
    };
    let answer = Arc::new(answer);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let answer = answer.clone();
            std::thread::spawn(move || answer(stream));
        }
    });
    (address, asked)
}

#[tokio::test(flavor = "multi_thread")]
async fn una_descarga_callada_se_da_por_fallida_y_se_puede_repetir() {
    let package = vec![7; 300_000];
    let (address, asked) = stingy(package.clone(), 1);
    let (dir, done) = (tempfile::tempdir().unwrap(), Arc::new(AtomicUsize::new(0)));
    let target = dir.path().join("p");
    let (finished, to) = (done.clone(), target.clone());
    std::thread::spawn(move || {
        let releases = Releases::with_patience(&address, Duration::from_secs(1));
        let release = releases.latest().unwrap().unwrap();
        let asset = release.asset("p").unwrap();
        let started = Instant::now();
        assert!(releases.download(asset, &to, |_| true).is_err());
        assert!(started.elapsed() < Duration::from_secs(5) && !to.exists());
        releases.download(asset, &to, |_| true).unwrap();
        finished.store(1, Ordering::Relaxed);
    });
    until("se descargó al segundo intento", || done.load(Ordering::Relaxed) == 1).await;
    assert_eq!((std::fs::read(target).unwrap(), asked.load(Ordering::Relaxed)), (package, 2));
}
