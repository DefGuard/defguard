use axum::{
    extract::FromRequestParts,
    http::{HeaderValue, Request},
};

use super::{FORWARDED_PROTO, ForwardAuthHeaders, is_forwarded_authority, is_host_allowed};

#[tokio::test]
async fn test_invalid_forwarded_proto_is_not_treated_as_missing() {
    let mut request = Request::new(());
    request
        .headers_mut()
        .insert(FORWARDED_PROTO, HeaderValue::from_bytes(&[0xff]).unwrap());
    let (mut parts, ()) = request.into_parts();
    let headers = ForwardAuthHeaders::from_request_parts(&mut parts, &())
        .await
        .unwrap();

    assert_eq!(headers.forwarded_proto.as_deref(), Some(""));
}

#[test]
fn test_host_allowed_by_cookie_domain() {
    assert!(is_host_allowed("example.com", "example.com"));
    assert!(is_host_allowed("app.example.com", "example.com"));
    assert!(is_host_allowed("APP.Example.COM", ".example.com"));
    assert!(!is_host_allowed("otherexample.com", "example.com"));
    assert!(!is_host_allowed("evilexample.com", "example.com"));
    assert!(!is_host_allowed("evil.example.net", "example.com"));
    assert!(!is_host_allowed("example.com", ""));
}

#[test]
fn test_ip_cookie_domain_requires_exact_match() {
    assert!(is_host_allowed("127.0.0.1", "127.0.0.1"));
    assert!(!is_host_allowed("app.127.0.0.1", "127.0.0.1"));
    assert!(is_host_allowed("[2001:db8::1]", "[2001:db8::1]"));
    assert!(is_host_allowed("[2001:db8::1]", "2001:db8::1"));
    assert!(!is_host_allowed("[2001:db8::2]", "[2001:db8::1]"));
}

#[test]
fn test_forwarded_authority_rejects_non_authority_parts() {
    assert!(is_forwarded_authority("example.com"));
    assert!(is_forwarded_authority("example.com:8443"));
    assert!(!is_forwarded_authority("example.com/path"));
    assert!(!is_forwarded_authority("user@example.com"));
    assert!(!is_forwarded_authority("example.com?next=evil"));
}
