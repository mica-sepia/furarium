use std::{
    env,
    error::Error,
    ffi::OsString,
    fs, io,
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};

use axum::{
    http::{header, HeaderValue},
    routing::get,
    Router,
};
use axum_server::tls_rustls::RustlsConfig;

const INDEX: &str = include_str!("../index.html");
const IMAGE: &[u8] = include_bytes!("../images.png");
const LETS_ENCRYPT_LIVE: &str = "/etc/letsencrypt/live";

fn certificate_paths(args: &[OsString], live_dir: &Path) -> Result<(PathBuf, PathBuf), io::Error> {
    let cert_dir = match args {
        [] => {
            let entries = fs::read_dir(live_dir).map_err(|error| {
                io::Error::new(
                    error.kind(),
                    format!(
                        "Cannot read {}: {error}. Obtain a Let's Encrypt certificate or provide PEM paths.",
                        live_dir.display()
                    ),
                )
            })?;
            let mut directories = Vec::new();
            for entry in entries {
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    directories.push(entry.path());
                }
            }
            match directories.len() {
                0 => return Err(io::Error::other("No Let's Encrypt certificates found; obtain one or provide PEM paths.")),
                1 => directories.remove(0),
                _ => return Err(io::Error::other("Multiple Let's Encrypt certificates found; specify the certificate name as an argument.")),
            }
        }
        [name] => {
            let name = name.to_str().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Certificate name must be UTF-8.",
                )
            })?;
            if name.is_empty()
                || name.starts_with('.')
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'-')
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Invalid Let's Encrypt certificate name.",
                ));
            }
            live_dir.join(name)
        }
        [cert, key] => return Ok((PathBuf::from(cert), PathBuf::from(key))),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Usage: furarium [certificate-name | certificate-chain.pem private-key.pem]",
            ))
        }
    };
    Ok((cert_dir.join("fullchain.pem"), cert_dir.join("privkey.pem")))
}

fn app() -> Router {
    Router::new()
        .route("/", get(index))
        .route("/index.html", get(index))
        .route(
            "/images.png",
            get(|| async {
                (
                    [(header::CONTENT_TYPE, HeaderValue::from_static("image/png"))],
                    IMAGE,
                )
            }),
        )
}

async fn index() -> ([(header::HeaderName, HeaderValue); 1], &'static str) {
    (
        [(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/html; charset=utf-8"),
        )],
        INDEX,
    )
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let (cert, key) = certificate_paths(&args, Path::new(LETS_ENCRYPT_LIVE))?;
    let config = RustlsConfig::from_pem_file(&cert, &key)
        .await
        .map_err(|error| {
            io::Error::other(format!(
                "Cannot load TLS certificate {} and key {}: {error}",
                cert.display(),
                key.display()
            ))
        })?;

    let reload_config = config.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(3600));
        interval.tick().await;
        loop {
            interval.tick().await;
            if let Err(error) = reload_config.reload_from_pem_file(&cert, &key).await {
                eprintln!("Failed to reload TLS certificate: {error}");
            }
        }
    });

    let address = SocketAddr::from(([0, 0, 0, 0], 6767));
    println!("Serving Furarium at https://0.0.0.0:6767");
    axum_server::bind_rustls(address, config)
        .serve(app().into_make_service())
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    #[test]
    fn discovers_and_selects_certificates() {
        let live = tempfile::tempdir().unwrap();
        assert!(certificate_paths(&[], live.path()).is_err());
        let first = live.path().join("example.com");
        fs::create_dir(&first).unwrap();
        assert_eq!(
            certificate_paths(&[], live.path()).unwrap(),
            (first.join("fullchain.pem"), first.join("privkey.pem"))
        );
        fs::create_dir(live.path().join("other.com")).unwrap();
        assert!(certificate_paths(&[], live.path()).is_err());
        assert_eq!(
            certificate_paths(&["example.com".into()], live.path()).unwrap(),
            (first.join("fullchain.pem"), first.join("privkey.pem"))
        );
        assert!(certificate_paths(&["../other".into()], live.path()).is_err());
        assert_eq!(
            certificate_paths(&["cert.pem".into(), "key.pem".into()], live.path()).unwrap(),
            (PathBuf::from("cert.pem"), PathBuf::from("key.pem"))
        );
    }

    #[tokio::test]
    async fn serves_site_assets_and_rejects_unknown_paths() {
        for (path, content_type, expected) in [
            ("/", "text/html; charset=utf-8", INDEX.as_bytes()),
            ("/index.html", "text/html; charset=utf-8", INDEX.as_bytes()),
            ("/images.png", "image/png", IMAGE),
        ] {
            let response = app()
                .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.headers()[header::CONTENT_TYPE], content_type);
            assert_eq!(
                to_bytes(response.into_body(), usize::MAX).await.unwrap(),
                expected
            );
        }

        let response = app()
            .oneshot(
                Request::builder()
                    .uri("/missing")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}
