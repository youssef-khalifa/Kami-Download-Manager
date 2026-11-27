//! The test server's own checks (plan T9): it does what the transfer tests rely on.

mod support;

use std::time::{Duration, Instant};

use support::{Fault, Resource, Server, pattern};

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

fn header(response: &reqwest::Response, name: &str) -> Option<String> {
    response
        .headers()
        .get(name)
        .map(|value| value.to_str().unwrap().to_owned())
}

async fn get(server: &Server, path: &str, headers: &[(&str, &str)]) -> reqwest::Response {
    let mut request = client().get(server.url(path));
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request.send().await.unwrap()
}

#[tokio::test]
async fn a_whole_body_comes_with_its_validators() {
    let server = Server::start().await;
    let body = pattern(5000, 1);
    server.serve("/a.bin", Resource::new(body.clone()));
    let response = get(&server, "/a.bin", &[]).await;
    assert_eq!(response.status(), 200);
    assert_eq!(header(&response, "accept-ranges").as_deref(), Some("bytes"));
    assert_eq!(header(&response, "etag").as_deref(), Some("\"v1\""));
    assert_eq!(response.content_length(), Some(5000));
    assert_eq!(response.bytes().await.unwrap(), body);
}

#[tokio::test]
async fn ranges_and_a_416_past_the_end() {
    let server = Server::start().await;
    let body = pattern(5000, 2);
    server.serve("/a.bin", Resource::new(body.clone()));

    let piece = get(&server, "/a.bin", &[("Range", "bytes=10-19")]).await;
    assert_eq!(piece.status(), 206);
    assert_eq!(
        header(&piece, "content-range").as_deref(),
        Some("bytes 10-19/5000")
    );
    assert_eq!(piece.bytes().await.unwrap(), &body[10..20]);

    let rest = get(&server, "/a.bin", &[("Range", "bytes=4990-")]).await;
    assert_eq!(
        header(&rest, "content-range").as_deref(),
        Some("bytes 4990-4999/5000")
    );
    assert_eq!(rest.bytes().await.unwrap(), &body[4990..]);

    let past = get(&server, "/a.bin", &[("Range", "bytes=5000-")]).await;
    assert_eq!(past.status(), 416);
    assert_eq!(
        header(&past, "content-range").as_deref(),
        Some("bytes */5000")
    );
}

#[tokio::test]
async fn an_empty_file_answers_a_range_with_416() {
    let server = Server::start().await;
    server.serve("/empty", Resource::new(Vec::new()));
    let response = get(&server, "/empty", &[("Range", "bytes=0-1023")]).await;
    assert_eq!(response.status(), 416);
    assert_eq!(
        header(&response, "content-range").as_deref(),
        Some("bytes */0")
    );
}

#[tokio::test]
async fn a_server_without_ranges_sends_everything() {
    let server = Server::start().await;
    let body = pattern(5000, 3);
    server.serve("/a.bin", Resource::new(body.clone()).without_ranges());
    let response = get(&server, "/a.bin", &[("Range", "bytes=10-19")]).await;
    assert_eq!(response.status(), 200);
    assert_eq!(header(&response, "accept-ranges"), None);
    assert_eq!(response.bytes().await.unwrap(), body);
}

#[tokio::test]
async fn if_range_with_an_old_validator_gets_the_new_file() {
    let server = Server::start().await;
    let new = pattern(5000, 5);
    server.serve("/a.bin", Resource::new(new.clone()).etag(Some("\"v2\"")));
    let stale = get(
        &server,
        "/a.bin",
        &[("Range", "bytes=10-19"), ("If-Range", "\"v1\"")],
    )
    .await;
    assert_eq!(stale.status(), 200);
    assert_eq!(stale.bytes().await.unwrap(), new);
    let current = get(
        &server,
        "/a.bin",
        &[("Range", "bytes=10-19"), ("If-Range", "\"v2\"")],
    )
    .await;
    assert_eq!(current.status(), 206);
    let by_date = get(
        &server,
        "/a.bin",
        &[
            ("Range", "bytes=10-19"),
            ("If-Range", "Wed, 21 Oct 2015 07:28:00 GMT"),
        ],
    )
    .await;
    assert_eq!(by_date.status(), 206, "Last-Modified matches too");
}

#[tokio::test]
async fn a_status_fault_answers_once() {
    let server = Server::start().await;
    server.serve("/a.bin", Resource::new(pattern(5000, 6)));
    server.fault(
        "/a.bin",
        Fault::Status {
            status: 503,
            retry_after: Some("1".into()),
        },
    );
    let busy = get(&server, "/a.bin", &[]).await;
    assert_eq!(busy.status(), 503);
    assert_eq!(header(&busy, "retry-after").as_deref(), Some("1"));
    assert_eq!(get(&server, "/a.bin", &[]).await.status(), 200);
}

#[tokio::test]
async fn a_fault_can_wait_for_a_later_request() {
    let server = Server::start().await;
    server.serve("/a.bin", Resource::new(pattern(5000, 14)));
    server.fault_nth(
        "/a.bin",
        2,
        Fault::Status {
            status: 503,
            retry_after: None,
        },
    );
    let statuses = [
        get(&server, "/a.bin", &[]).await.status(),
        get(&server, "/a.bin", &[]).await.status(),
        get(&server, "/a.bin", &[]).await.status(),
    ];
    assert_eq!(statuses, [200, 503, 200]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn requests_answered_at_the_same_time_are_counted() {
    let server = Server::start().await;
    server.serve(
        "/a.bin",
        Resource::new(pattern(64 * 1024, 15)).rate(256 * 1024),
    );
    let start = Instant::now();
    let (one, two) = tokio::join!(
        async { get(&server, "/a.bin", &[]).await.bytes().await.unwrap() },
        async { get(&server, "/a.bin", &[]).await.bytes().await.unwrap() },
    );
    assert_eq!(one.len() + two.len(), 128 * 1024);
    // One more, after both: never at the same time as them.
    get(&server, "/a.bin", &[("Range", "bytes=0-9")])
        .await
        .bytes()
        .await
        .unwrap();
    assert_eq!(server.max_in_flight(), 2);
    let log = server.log();
    assert!(log.iter().all(|request| request.finished.is_some()));
    let both = start..log[0].finished.unwrap().min(log[1].finished.unwrap());
    assert_eq!(server.most_in_flight(both), 2);
    let after = log[2].at..Instant::now();
    assert_eq!(server.most_in_flight(after), 1);
}

#[tokio::test]
async fn a_dropped_connection_ends_the_body_early() {
    let server = Server::start().await;
    server.serve("/a.bin", Resource::new(pattern(50_000, 7)));
    server.fault("/a.bin", Fault::DropAfter(1000));
    let response = get(&server, "/a.bin", &[]).await;
    assert_eq!(response.content_length(), Some(50_000));
    assert!(response.bytes().await.is_err());
}

#[tokio::test]
async fn a_stalled_answer_stops_sending() {
    let server = Server::start().await;
    server.serve("/a.bin", Resource::new(pattern(50_000, 8)));
    server.fault("/a.bin", Fault::StallAfter(1000));
    let mut response = get(&server, "/a.bin", &[]).await;
    let mut received = 0;
    loop {
        match tokio::time::timeout(Duration::from_millis(300), response.chunk()).await {
            Ok(Ok(Some(chunk))) => received += chunk.len(),
            Ok(other) => panic!("the body should stall, not end: {other:?}"),
            Err(_) => break,
        }
    }
    assert_eq!(received, 1000);
}

#[tokio::test]
async fn an_overrun_sends_more_than_the_range_says() {
    let server = Server::start().await;
    server.serve("/a.bin", Resource::new(pattern(5000, 9)));
    server.fault("/a.bin", Fault::Overrun(100));
    let response = get(&server, "/a.bin", &[("Range", "bytes=0-999")]).await;
    assert_eq!(response.status(), 206);
    assert_eq!(
        header(&response, "content-range").as_deref(),
        Some("bytes 0-999/5000")
    );
    assert_eq!(response.bytes().await.unwrap().len(), 1100);
}

#[tokio::test]
async fn a_lying_server_sends_another_range_than_asked() {
    let server = Server::start().await;
    let body = pattern(5000, 10);
    server.serve("/a.bin", Resource::new(body.clone()).lying_about_ranges());
    let response = get(&server, "/a.bin", &[("Range", "bytes=0-999")]).await;
    assert_eq!(response.status(), 206);
    assert_eq!(
        header(&response, "content-range").as_deref(),
        Some("bytes 1-1000/5000")
    );
    assert_eq!(response.bytes().await.unwrap(), &body[1..1001]);
}

#[tokio::test]
async fn a_huge_announced_size_needs_no_memory() {
    let server = Server::start().await;
    server.serve("/huge.bin", Resource::zeros(1 << 50));
    let response = get(&server, "/huge.bin", &[("Range", "bytes=0-99")]).await;
    assert_eq!(
        header(&response, "content-range").as_deref(),
        Some("bytes 0-99/1125899906842624")
    );
    assert_eq!(response.bytes().await.unwrap(), vec![0u8; 100]);
}

#[tokio::test]
async fn redirects_point_elsewhere() {
    let server = Server::start().await;
    server.redirect("/old", 302, "/a.bin");
    let response = get(&server, "/old", &[]).await;
    assert_eq!(response.status(), 302);
    assert_eq!(header(&response, "location").as_deref(), Some("/a.bin"));
    assert_eq!(get(&server, "/nothing", &[]).await.status(), 404);
}

#[tokio::test]
async fn content_disposition_is_sent_when_set() {
    let server = Server::start().await;
    server.serve(
        "/get",
        Resource::new(pattern(10, 11)).content_disposition("attachment; filename=\"report.pdf\""),
    );
    let response = get(&server, "/get?id=3", &[]).await;
    assert_eq!(
        header(&response, "content-disposition").as_deref(),
        Some("attachment; filename=\"report.pdf\"")
    );
}

#[tokio::test]
async fn throttled_bodies_take_their_time() {
    let server = Server::start().await;
    server.serve(
        "/a.bin",
        Resource::new(pattern(64 * 1024, 12)).rate(256 * 1024),
    );
    let start = Instant::now();
    let body = get(&server, "/a.bin", &[]).await.bytes().await.unwrap();
    assert_eq!(body.len(), 64 * 1024);
    assert!(
        start.elapsed() >= Duration::from_millis(200),
        "{:?}",
        start.elapsed()
    );
}

#[tokio::test]
async fn the_log_records_what_the_transfer_tests_check() {
    let server = Server::start().await;
    server.serve("/a.bin", Resource::new(pattern(5000, 13)));
    // One client, so both requests can share its keep-alive connection.
    let client = client();
    client
        .get(server.url("/a.bin"))
        .header("Range", "bytes=0-99")
        .header("If-Range", "\"v1\"")
        .header("User-Agent", "Sluice-test")
        .header("Referer", "https://example.org/page")
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    client
        .get(server.url("/a.bin"))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    let log = server.requests_to("/a.bin");
    assert_eq!(log.len(), 2);
    let first = &log[0];
    assert_eq!(first.method, "GET");
    assert_eq!(first.status, 206);
    assert_eq!(first.range.as_deref(), Some("bytes=0-99"));
    assert_eq!(first.if_range.as_deref(), Some("\"v1\""));
    assert_eq!(first.user_agent.as_deref(), Some("Sluice-test"));
    assert_eq!(first.referer.as_deref(), Some("https://example.org/page"));
    assert_eq!(first.cookie, None);
    assert_eq!(log[1].range, None);
    assert_eq!(server.max_open(), 1, "one keep-alive connection for both");
    assert_eq!(log[0].connection, log[1].connection);
}
