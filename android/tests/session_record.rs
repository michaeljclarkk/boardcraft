//! Non-UI persistence checks run on the host without compiling the Android shell.
#[path = "../src/session_record.rs"]
mod session_record;

#[test]
fn same_port_remote_origins_have_distinct_records_and_authenticated_data() {
    let work = tempfile::tempdir().unwrap();
    let loopback = "http://127.0.0.1:9001";
    let remote_a = "http://192.0.2.1:9001";
    let remote_b = "http://192.0.2.2:9001";
    let local = session_record::path(work.path(), loopback).unwrap();
    let a = session_record::path(work.path(), remote_a).unwrap();
    let b = session_record::path(work.path(), remote_b).unwrap();
    assert_ne!(local, a);
    assert_ne!(a, b);
    assert_eq!(a.file_name().unwrap(), "http-192.0.2.1-9001");
    assert_eq!(
        session_record::aad(remote_a).unwrap(),
        b"1 http://192.0.2.1:9001"
    );
    assert_ne!(
        session_record::aad(loopback).unwrap(),
        session_record::aad(remote_a).unwrap()
    );
    assert_ne!(
        session_record::aad(remote_a).unwrap(),
        session_record::aad(remote_b).unwrap()
    );
    let iv = [7; session_record::IV_BYTES];
    let sealed = [9; session_record::TOKEN_BYTES + session_record::TAG_BYTES];
    session_record::save(&local, &iv, &sealed).unwrap();
    session_record::save(&a, &iv, &sealed).unwrap();
    assert!(session_record::load(&b).unwrap().is_none());
    session_record::save(&b, &iv, &sealed).unwrap();
    session_record::forget(&a).unwrap();
    assert!(session_record::load(&a).unwrap().is_none());
    assert_eq!(
        session_record::load(&local).unwrap(),
        Some((iv.to_vec(), sealed.to_vec()))
    );
    assert_eq!(
        session_record::load(&b).unwrap(),
        Some((iv.to_vec(), sealed.to_vec()))
    );
}
