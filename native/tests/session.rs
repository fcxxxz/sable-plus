use sable_core::{
    api::session::RestoreParams,
    protocol::{CoreEvent, RpcCode},
};
use sable_plus_native::client::Client;
use tokio::time::{Duration, timeout};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn empty_profile_events_exclusivity_and_reopening() {
    let dir = tempfile::tempdir().unwrap();
    sable_core::secrets::install_file_secrets(dir.path());
    let mut client = Client::open(dir.path()).unwrap();
    assert!(client.restore().await.unwrap().is_none());
    assert!(client.accounts().await.unwrap().is_empty());
    assert!(Client::open(dir.path()).is_err());
    client.core.emit(CoreEvent::SessionTokensRefreshed);
    timeout(Duration::from_secs(2), async {
        while let Some(event) = client.events.recv().await {
            if matches!(event, CoreEvent::SessionTokensRefreshed) {
                return;
            }
        }
        panic!("event channel disconnected");
    })
    .await
    .unwrap();
    let old = client.core.clone();
    client.shutdown().await;
    let error = old.run(RestoreParams {}).await.unwrap_err();
    assert!(matches!(error.code, RpcCode::Unavailable));
    drop(old);
    let reopened = Client::open(dir.path()).unwrap();
    assert!(
        timeout(Duration::from_secs(3), reopened.restore())
            .await
            .unwrap()
            .unwrap()
            .is_none()
    );
    reopened.shutdown().await;
}
