//! A certificate made at test time with the `openssl` of the system, and the
//! server side of TLS with it. No key lies in the repository.
#![allow(dead_code)]
use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub type Stream = rustls::StreamOwned<rustls::ServerConnection, TcpStream>;

pub struct Tls {
    /// The certificate of the authority, as a PEM file to trust.
    pub ca: PathBuf,
    config: Arc<rustls::ServerConfig>,
}

fn openssl(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("openssl")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("the tests need openssl");
    assert!(
        out.status.success(),
        "openssl {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

impl Tls {
    /// A new authority in `dir` and a certificate of it for `host`.
    pub fn new(dir: &Path, host: &str) -> Tls {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("openssl.cnf"),
            format!(
                "[req]\ndistinguished_name = name\nprompt = no\n[name]\nCN = Test\n\
                 [ca]\nbasicConstraints = critical,CA:TRUE\nkeyUsage = critical,keyCertSign\n\
                 [leaf]\nbasicConstraints = CA:FALSE\nextendedKeyUsage = serverAuth\nsubjectAltName = DNS:{host}\n"
            ),
        )
        .unwrap();
        let key = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1"];
        let common = ["-nodes", "-config", "openssl.cnf"];
        let ca = ["-x509", "-days", "2", "-extensions", "ca", "-keyout"];
        let files = ["ca.key", "-out", "ca.pem"];
        openssl(dir, &[&["req"], &key[..], &common, &ca, &files].concat());
        let files = ["-keyout", "leaf.key", "-out", "leaf.csr"];
        openssl(dir, &[&["req"], &key[..], &common, &files].concat());
        openssl(
            dir,
            &[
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
                "2",
                "-extfile",
                "openssl.cnf",
                "-extensions",
                "leaf",
                "-out",
                "leaf.pem",
            ],
        );
        let cert = CertificateDer::from_pem_file(dir.join("leaf.pem")).unwrap();
        let key = PrivateKeyDer::from_pem_file(dir.join("leaf.key")).unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .unwrap();
        Tls {
            ca: dir.join("ca.pem"),
            config: Arc::new(config),
        }
    }

    /// The server side on a connection; the handshake runs with the first read.
    pub fn accept(&self, stream: TcpStream) -> Stream {
        let session = rustls::ServerConnection::new(self.config.clone()).unwrap();
        rustls::StreamOwned::new(session, stream)
    }
}
