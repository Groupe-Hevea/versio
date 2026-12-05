//! `versio template` fetching a template over https.

mod common;

use common::Sandbox;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

/// Makes a certificate authority and a certificate it signs for 127.0.0.1, in `dir`; false if openssl can't.
fn make_certificates(dir: &Path) -> bool {
  let openssl =
    |args: &[&str]| Command::new("openssl").current_dir(dir).args(args).output().is_ok_and(|o| o.status.success());
  let ec = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes"];
  std::fs::write(dir.join("leaf.ext"), "subjectAltName=IP:127.0.0.1\nbasicConstraints=CA:FALSE\n").unwrap();
  openssl(
    &[&["req", "-x509"][..], &ec, &["-keyout", "ca.key", "-out", "ca.pem", "-days", "1", "-subj", "/CN=test ca"]]
      .concat()
  ) && openssl(&[&["req"][..], &ec, &["-keyout", "leaf.key", "-out", "leaf.csr", "-subj", "/CN=127.0.0.1"]].concat())
    && openssl(&[
      "x509",
      "-req",
      "-in",
      "leaf.csr",
      "-CA",
      "ca.pem",
      "-CAkey",
      "ca.key",
      "-CAcreateserial",
      "-days",
      "1",
      "-extfile",
      "leaf.ext",
      "-out",
      "leaf.pem"
    ])
}

/// Serves each connection over TLS with `response`, whatever the request; returns its port.
fn serve_https(dir: &Path, response: &'static str) -> u16 {
  let certs = CertificateDer::pem_file_iter(dir.join("leaf.pem")).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
  let key = PrivateKeyDer::from_pem_file(dir.join("leaf.key")).unwrap();
  let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
  let config = rustls::ServerConfig::builder_with_provider(provider)
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(certs, key)
    .unwrap();
  let config = Arc::new(config);
  let listener = TcpListener::bind("127.0.0.1:0").unwrap();
  let port = listener.local_addr().unwrap().port();
  std::thread::spawn(move || {
    for socket in listener.incoming().flatten() {
      let conn = rustls::ServerConnection::new(config.clone()).unwrap();
      let mut tls = rustls::StreamOwned::new(conn, socket);
      let mut reader = BufReader::new(&mut tls);
      let mut line = String::new();
      while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
        line.clear();
      }
      let _ = tls.write_all(response.as_bytes());
      let _ = tls.flush();
    }
  });
  port
}

/// A template fetched over https is read, but not when the server redirects to plain http: it could be altered on the
/// way there.
///
/// Linux only: the test trusts its own authority through `SSL_CERT_FILE`, which the platform verifier reads on Linux.
/// On macOS it asks the keychain instead, and the unit tests of the template cover the refusal of plain http there.
#[cfg(target_os = "linux")]
#[test]
fn https_template_redirected_to_http_is_refused() {
  let sb = Sandbox::plain();
  if !make_certificates(&sb.home) {
    eprintln!("openssl is not available: skipping");
    return;
  }
  // Only the test authority is trusted.
  let ca = sb.home.join("ca.pem");
  let env = [("SSL_CERT_FILE", ca.to_str().unwrap())];
  let fetch =
    |port: u16| sb.run_with(&["template", "-t", &format!("https://127.0.0.1:{}/changelog.liquid", port)], &env);

  let ok = serve_https(&sb.home, "HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\ntemplate!");
  let out = fetch(ok);
  assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
  assert_eq!(String::from_utf8_lossy(&out.stdout), "template!\n");

  let redirect = serve_https(
    &sb.home,
    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:9/changelog.liquid\r\nContent-Length: 0\r\nConnection: \
     close\r\n\r\n"
  );
  let out = fetch(redirect);
  assert!(!out.status.success(), "a redirect to http must be refused");
  let stderr = String::from_utf8_lossy(&out.stderr);
  assert!(stderr.contains("URL scheme is not allowed"), "{}", stderr);
}
