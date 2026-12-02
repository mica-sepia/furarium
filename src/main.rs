use std::{env, error::Error, net::SocketAddr, path::PathBuf, time::Duration};

use axum::{
    http::{header, HeaderValue},
    routing::get,
    Router,
};
use axum_server::tls_rustls::RustlsConfig;

const INDEX: &str = include_str!("../index.html");
const IMAGE: &[u8] = include_bytes!("../images.png");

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
    let args: Vec<_> = env::args_os().collect();
    if args.len() != 3 {
        return Err("Usage: furarium <certificate-chain.pem> <private-key.pem>".into());
    }

    let cert = PathBuf::from(&args[1]);
    let key = PathBuf::from(&args[2]);
    let config = RustlsConfig::from_pem_file(&cert, &key).await?;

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
