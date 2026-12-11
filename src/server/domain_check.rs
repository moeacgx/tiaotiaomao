use std::sync::OnceLock;

use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use rand::distributions::Alphanumeric;
use rand::{rngs::OsRng, Rng, RngCore};
use sha2::{Digest, Sha256};

const PATH_PREFIX: &str = "/.well-known/tiaotiaomao-domain-check/";
pub(crate) const PROOF_HEADER: &str = "x-tiaotiaomao-domain-proof";
const NONCE_LEN: usize = 32;

pub(crate) fn nonce() -> String {
    OsRng
        .sample_iter(Alphanumeric)
        .take(NONCE_LEN)
        .map(char::from)
        .collect()
}

pub(crate) fn path(nonce: &str) -> String {
    format!("{PATH_PREFIX}{nonce}")
}

pub(crate) fn proof(host: &str, nonce: &str) -> String {
    static KEY: OnceLock<[u8; 32]> = OnceLock::new();
    let key = KEY.get_or_init(|| {
        let mut bytes = [0; 32];
        OsRng.fill_bytes(&mut bytes);
        bytes
    });
    // Host 和随机挑战都参与计算，避免通用健康页、缓存响应或改写 Host 的反代误通过。
    let mut hash = Sha256::new();
    hash.update(host);
    hash.update([0]);
    hash.update(nonce);
    hash.update(key);
    format!("{:x}", hash.finalize())
}

pub(super) fn respond(host: &str, path: &str) -> Option<Response> {
    let nonce = path.strip_prefix(PATH_PREFIX)?;
    if nonce.len() != NONCE_LEN || !nonce.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response.headers_mut().insert(
        PROOF_HEADER,
        HeaderValue::from_str(&proof(host, nonce)).ok()?,
    );
    Some(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_check_proof_binds_host_and_nonce() {
        let nonce = nonce();
        let response = respond("go.example.com", &path(&nonce)).unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let returned = &response.headers()[PROOF_HEADER];
        assert_eq!(returned, proof("go.example.com", &nonce).as_str());
        assert_ne!(returned, proof("wrong.example.com", &nonce).as_str());
        assert_ne!(returned, proof("go.example.com", &"z".repeat(32)).as_str());
        assert!(respond("go.example.com", &path("missing")).is_none());
    }
}
