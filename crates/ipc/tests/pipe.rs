//! Real named pipes: exchange, absence, squatting, ownership and access list.

use std::os::windows::io::AsRawHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sluice_ipc::{ConnectError, PipeName, PipeServer, connect, read_frame, security, write_frame};

fn unique(tag: &str) -> PipeName {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    PipeName::new(format!(
        r"\\.\pipe\sluice-test-{tag}-{}-{nanos}",
        std::process::id()
    ))
    .unwrap()
}

#[tokio::test]
async fn client_and_server_exchange_frames() {
    let name = unique("exchange");
    let mut server = PipeServer::bind(name.clone()).unwrap();
    let app = tokio::spawn(async move {
        let mut conn = server.accept().await.unwrap();
        let frame = read_frame(&mut conn, 1024).await.unwrap().unwrap();
        let reversed: Vec<u8> = frame.iter().rev().copied().collect();
        write_frame(&mut conn, &reversed, 1024).await.unwrap();
        conn
    });
    let mut client = connect(&name, Duration::from_secs(2)).await.unwrap();
    write_frame(&mut client, b"hello", 1024).await.unwrap();
    assert_eq!(
        read_frame(&mut client, 1024).await.unwrap().unwrap(),
        b"olleh"
    );
    drop(app.await.unwrap());
}

#[tokio::test]
async fn a_missing_pipe_means_the_app_is_not_running() {
    let name = unique("missing");
    assert!(matches!(
        connect(&name, Duration::from_millis(100)).await,
        Err(ConnectError::NotRunning(_))
    ));
}

#[tokio::test]
async fn a_name_already_owned_is_refused() {
    let name = unique("squat");
    let _first = PipeServer::bind(name.clone()).unwrap();
    assert!(PipeServer::bind(name).is_err());
}

#[tokio::test]
async fn the_pipe_belongs_to_and_is_open_only_to_the_current_user() {
    let name = unique("acl");
    let mut server = PipeServer::bind(name.clone()).unwrap();
    let app = tokio::spawn(async move { server.accept().await.unwrap() });
    let client = connect(&name, Duration::from_secs(2)).await.unwrap();
    let sid = security::current_user_sid().unwrap();

    let dacl = security::dacl_sddl(client.as_raw_handle()).unwrap();
    assert!(
        dacl.starts_with("D:P("),
        "the access list must not inherit entries: {dacl}"
    );
    assert_eq!(
        dacl.matches("(A;").count(),
        1,
        "exactly one allow entry: {dacl}"
    );
    assert!(
        dacl.contains(&sid),
        "the entry is for the current user: {dacl}"
    );
    assert_eq!(security::owner_sid(client.as_raw_handle()).unwrap(), sid);
    drop(app.await.unwrap());
}
