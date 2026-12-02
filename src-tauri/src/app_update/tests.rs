use super::*;
use axum::{routing::get, Router};
use tokio::net::TcpListener;

async fn responses(items: Vec<(&'static str, &'static str, &'static str)>) -> String {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    let app = items
        .into_iter()
        .fold(Router::new(), |app, (path, status, body)| {
            let status = StatusCode::from_bytes(status.as_bytes()).unwrap();
            app.route(path, get(move || async move { (status, body) }))
        });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{address}")
}

#[tokio::test]
async fn empty_github_releases_are_distinct_from_repository_and_rate_limit_errors() {
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    for (latest, list, body, expected) in [
        ("404", "200", "[]", Some(false)),
        ("404", "404", "{}", None),
        ("404", "200", "[{}]", None),
        (
            "404",
            "200",
            r#"[{"tag_name":"v0.2.0-rc.1","draft":false,"prerelease":true,"assets":[]}]"#,
            Some(false),
        ),
    ] {
        let base = responses(vec![("/latest", latest, "{}"), ("/list", list, body)]).await;
        let result = fetch_release(&client, &format!("{base}/latest"), &format!("{base}/list"))
            .await
            .map(|release| release.is_some());
        assert_eq!(
            result.as_ref().ok().copied(),
            expected,
            "{latest} {list} {body}: {result:?}"
        );
    }
    let base = responses(vec![("/latest", "429", "{}")]).await;
    let error = fetch_release(&client, &format!("{base}/latest"), &format!("{base}/list"))
        .await
        .err()
        .unwrap();
    assert_eq!(
        error
            .downcast_ref::<reqwest::Error>()
            .and_then(reqwest::Error::status),
        Some(StatusCode::TOO_MANY_REQUESTS)
    );
}

#[test]
fn only_newer_stable_releases_and_complete_uploaded_assets_are_eligible() {
    let current = Version::parse("1.2.9").unwrap();
    assert!(stable_version("v1.2.10").unwrap() > current);
    assert!(stable_version("1.2.9").unwrap() <= current);
    assert!(stable_version("v1.1.100").unwrap() < current);
    assert!(stable_version("v1.3.0-rc.1").is_none());
    assert!(stable_version("../v1.3.0").is_none());
    let fixture = || GitHubRelease {
        tag_name: "v1.2.10".into(),
        name: None,
        body: None,
        draft: false,
        prerelease: false,
        assets: [
            ("Desktop-Alchemy-Windows-x64-v1.2.10-setup.exe", 42),
            ("Desktop-Alchemy-Windows-x64-v1.2.10-setup.exe.sig", 50),
            ("latest.json", 400),
        ]
        .into_iter()
        .enumerate()
        .map(|(id, (name, size))| GitHubAsset {
            id: id as u64 + 1,
            name: name.into(),
            size,
            state: "uploaded".into(),
        })
        .collect(),
    };
    let original = fixture().published_release().unwrap().unwrap();
    assert_eq!(original.size, Some(42));
    let mut replaced = fixture();
    replaced.assets[0].id = 9;
    assert!(!original.same_package(&replaced.published_release().unwrap().unwrap()));
    let mut incomplete = fixture();
    incomplete.assets[2].state = "starter".into();
    assert!(incomplete
        .published_release()
        .unwrap()
        .unwrap()
        .size
        .is_none());
    let mut draft = fixture();
    draft.draft = true;
    assert!(draft.published_release().unwrap().is_none());
}

#[tokio::test]
async fn installer_reader_bounds_and_rejects_truncated_responses() {
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(2))
        .build()
        .unwrap();
    let base = responses(vec![("/large", "200", "long payload")]).await;
    let large = client.get(format!("{base}/large")).send().await.unwrap();
    assert!(
        read_response(large, 5, |_| panic!("oversize did not stream"))
            .await
            .is_err()
    );

    let base = responses(vec![("/short", "200", "short")]).await;
    let truncated = client.get(format!("{base}/short")).send().await.unwrap();
    assert!(read_package(truncated, 16, |_| {}).await.is_err());
}

#[test]
fn automatic_download_requires_allowed_network_cost() {
    let mut preferences = UpdatePreferences::default();
    assert!(permits_auto_download(preferences, Some(false)));
    assert!(!permits_auto_download(preferences, Some(true)));
    assert!(!permits_auto_download(preferences, None));
    preferences.auto_download_on_metered = true;
    assert!(permits_auto_download(preferences, Some(true)));
    preferences.auto_download = false;
    assert!(!permits_auto_download(preferences, Some(false)));
    assert!(!permits_auto_download(preferences, Some(true)));
}
