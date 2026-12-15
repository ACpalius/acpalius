use super::*;
use acpalius_core::ipc::{ErrorCode, read_message, write_message};
use tokio::io::{AsyncWriteExt, BufReader};

struct Echo;

impl Handler for Echo {
    async fn handle(&self, _request: DaemonRequest) -> DaemonResponse {
        DaemonResponse::Pong {
            version: "test".into(),
        }
    }
}

async fn exchange(input: &[u8]) -> Vec<DaemonResponse> {
    let (client, server) = tokio::io::duplex(1024);
    let task =
        tokio::spawn(async move { serve_connection(server, &Echo, Duration::from_secs(5)).await });
    let (read, mut write) = tokio::io::split(client);
    write.write_all(input).await.unwrap();
    write.shutdown().await.unwrap();
    let mut reader = BufReader::new(read);
    let mut responses = Vec::new();
    while let Some(response) = read_message(&mut reader).await.unwrap() {
        responses.push(response);
    }
    task.await.unwrap().unwrap();
    responses
}

#[tokio::test]
async fn answers_every_request_in_order() {
    let mut input = Vec::new();
    write_message(&mut input, &DaemonRequest::Ping)
        .await
        .unwrap();
    write_message(&mut input, &DaemonRequest::Ping)
        .await
        .unwrap();
    assert_eq!(exchange(&input).await.len(), 2);
}

#[tokio::test]
async fn an_invalid_request_is_answered_and_ends_the_connection() {
    let responses = exchange(b"{\"op\":\"shell\"}\n{\"op\":\"ping\"}\n").await;
    assert!(matches!(
        responses.as_slice(),
        [DaemonResponse::Error {
            code: ErrorCode::BadRequest,
            ..
        }]
    ));
}

#[tokio::test(start_paused = true)]
async fn an_idle_peer_is_disconnected() {
    let (_client, server) = tokio::io::duplex(64);
    let started = tokio::time::Instant::now();
    serve_connection(server, &Echo, Duration::from_secs(30))
        .await
        .unwrap();
    assert_eq!(started.elapsed().as_secs(), 30);
}

async fn exchange_as(input: &[u8], root: bool) -> Vec<DaemonResponse> {
    let (client, server) = tokio::io::duplex(1024);
    let task =
        tokio::spawn(async move { serve_peer(server, &Echo, Duration::from_secs(5), root).await });
    let (read, mut write) = tokio::io::split(client);
    write.write_all(input).await.unwrap();
    write.shutdown().await.unwrap();
    let mut reader = BufReader::new(read);
    let mut responses = Vec::new();
    while let Some(response) = read_message(&mut reader).await.unwrap() {
        responses.push(response);
    }
    task.await.unwrap().unwrap();
    responses
}

#[tokio::test]
async fn a_rebuild_is_refused_for_anybody_but_root_and_the_connection_goes_on() {
    let mut input = Vec::new();
    write_message(&mut input, &DaemonRequest::RebuildAll)
        .await
        .unwrap();
    write_message(&mut input, &DaemonRequest::Ping)
        .await
        .unwrap();

    // The web process (a member of the group, not root), and a peer whose
    // credentials are not known (`serve_connection`).
    for responses in [exchange_as(&input, false).await, exchange(&input).await] {
        assert_eq!(responses.len(), 2);
        assert!(matches!(
            responses[0],
            DaemonResponse::Error {
                code: ErrorCode::Refused,
                ..
            }
        ));
        assert!(matches!(responses[1], DaemonResponse::Pong { .. }));
    }

    let responses = exchange_as(&input, true).await;
    assert!(
        responses
            .iter()
            .all(|response| matches!(response, DaemonResponse::Pong { .. }))
    );
}
