//! SearchProvider2 against a real bus and mock providers: parallel search,
//! a slow provider that is left out, and activation.

mod support;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use compass_search_provider::{Icon, ProviderInfo, SearchProviders, terms};
use support::bus;
use zbus::zvariant::{OwnedValue, Value};

struct Mock {
    hits: Vec<&'static str>,
    delay: Duration,
    calls: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "org.gnome.Shell.SearchProvider2")]
impl Mock {
    async fn get_initial_result_set(&self, terms: Vec<String>) -> Vec<String> {
        tokio::time::sleep(self.delay).await;
        self.calls
            .lock()
            .unwrap()
            .push(format!("initial {terms:?}"));
        self.hits.iter().map(|hit| (*hit).to_owned()).collect()
    }

    fn get_subsearch_result_set(&self, previous: Vec<String>, _terms: Vec<String>) -> Vec<String> {
        previous.into_iter().take(1).collect()
    }

    fn get_result_metas(&self, ids: Vec<String>) -> Vec<HashMap<String, OwnedValue>> {
        ids.into_iter()
            .map(|id| {
                let mut meta = HashMap::new();
                for (key, value) in [
                    ("id", id.clone()),
                    ("name", format!("Doc {id}")),
                    ("gicon", ". GThemedIcon x-office-document".to_owned()),
                ] {
                    meta.insert(
                        key.to_owned(),
                        OwnedValue::try_from(Value::from(value)).unwrap(),
                    );
                }
                meta
            })
            .collect()
    }

    async fn activate_result(&self, id: String, terms: Vec<String>, _timestamp: u32) {
        tokio::time::sleep(self.delay).await;
        self.calls
            .lock()
            .unwrap()
            .push(format!("activate {id} {terms:?}"));
    }

    fn launch_search(&self, terms: Vec<String>, _timestamp: u32) {
        self.calls.lock().unwrap().push(format!("launch {terms:?}"));
    }
}

fn info(id: &str, bus_name: &str) -> ProviderInfo {
    ProviderInfo {
        id: id.to_owned(),
        desktop_id: None,
        bus_name: bus_name.to_owned(),
        object_path: "/mock/SearchProvider".to_owned(),
        version: 2,
        default_disabled: false,
    }
}

async fn serve(
    address: &str,
    name: &str,
    hits: Vec<&'static str>,
    delay: Duration,
) -> Arc<Mutex<Vec<String>>> {
    let calls = Arc::default();
    let connection = zbus::connection::Builder::address(address)
        .unwrap()
        .name(name)
        .unwrap()
        .serve_at(
            "/mock/SearchProvider",
            Mock {
                hits,
                delay,
                calls: Arc::clone(&calls),
            },
        )
        .unwrap()
        .build()
        .await
        .unwrap();
    std::mem::forget(connection);
    calls
}

async fn client(address: &str) -> SearchProviders {
    let connection = zbus::connection::Builder::address(address)
        .unwrap()
        .build()
        .await
        .unwrap();
    SearchProviders::new(connection).with_timeout(Duration::from_millis(400))
}

#[tokio::test]
async fn a_slow_or_absent_provider_does_not_hold_back_the_others() {
    let Some(bus) = bus::start_or_skip("a_slow_or_absent_provider_does_not_hold_back_the_others")
    else {
        return;
    };
    serve(
        bus.address(),
        "org.mock.Fast",
        vec!["a", "b"],
        Duration::ZERO,
    )
    .await;
    serve(
        bus.address(),
        "org.mock.Slow",
        vec!["c"],
        Duration::from_secs(5),
    )
    .await;
    let providers = [
        info("slow", "org.mock.Slow"),
        info("fast", "org.mock.Fast"),
        info("gone", "org.mock.NotRunning"),
    ];

    let started = std::time::Instant::now();
    let answers = client(bus.address())
        .await
        .search(&providers, &terms("doc"))
        .await;

    assert!(
        started.elapsed() < Duration::from_secs(3),
        "the slow provider was waited for"
    );
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].provider.id, "fast");
    let names: Vec<_> = answers[0].results.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["Doc a", "Doc b"]);
    assert_eq!(
        answers[0].results[0].icon,
        Some(Icon::Themed("x-office-document".into()))
    );
}

#[tokio::test]
async fn results_are_capped_activated_and_narrowed() {
    let Some(bus) = bus::start_or_skip("results_are_capped_activated_and_narrowed") else {
        return;
    };
    let calls = serve(
        bus.address(),
        "org.mock.Fast",
        vec!["a", "b", "c"],
        Duration::ZERO,
    )
    .await;
    let provider = info("fast", "org.mock.Fast");
    let client = client(bus.address()).await.with_max_results(2);
    let q = terms("my doc");

    let all = client.search_one(&provider, &q, None).await.unwrap();
    assert_eq!(all.results.len(), 2);

    let narrowed = client
        .search_one(&provider, &q, Some(&["a".to_owned(), "b".to_owned()]))
        .await
        .unwrap();
    assert_eq!(narrowed.results.len(), 1);

    client.activate(&provider, "b", &q, 7).await.unwrap();
    client.launch_search(&provider, &q, 7).await.unwrap();
    let calls = calls.lock().unwrap();
    assert!(
        calls.contains(&r#"activate b ["my", "doc"]"#.to_owned()),
        "{calls:?}"
    );
    assert!(
        calls.contains(&r#"launch ["my", "doc"]"#.to_owned()),
        "{calls:?}"
    );
}

#[tokio::test]
async fn search_with_previous_uses_subsearch_on_refinement() {
    let Some(bus) = bus::start_or_skip("search_with_previous_uses_subsearch_on_refinement") else {
        return;
    };
    let calls = serve(
        bus.address(),
        "org.mock.Fast",
        vec!["a", "b", "c"],
        Duration::ZERO,
    )
    .await;
    let provider = info("fast", "org.mock.Fast");
    let client = client(bus.address()).await.with_max_results(2);

    let first = client
        .search_with_previous(
            std::slice::from_ref(&provider),
            &terms("doc"),
            &HashMap::new(),
        )
        .await;
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].1, ["a", "b", "c"]);

    let mut previous = HashMap::new();
    previous.insert(first[0].0.provider.id.clone(), first[0].1.clone());
    let second = client
        .search_with_previous(&[provider], &terms("doc report"), &previous)
        .await;
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].1, ["a"]);
    assert_eq!(second[0].0.results.len(), 1);
    assert_eq!(calls.lock().unwrap().len(), 1, "second call used subsearch");
}

#[tokio::test]
async fn answers_are_reported_as_they_arrive() {
    let Some(bus) = bus::start_or_skip("answers_are_reported_as_they_arrive") else {
        return;
    };
    serve(bus.address(), "org.mock.Fast", vec!["a"], Duration::ZERO).await;
    serve(
        bus.address(),
        "org.mock.Slow",
        vec!["c"],
        Duration::from_secs(5),
    )
    .await;
    let providers = [info("slow", "org.mock.Slow"), info("fast", "org.mock.Fast")];
    let client = client(bus.address()).await;
    let started = std::time::Instant::now();
    let mut first_at = None;
    let mut ids = Vec::new();
    client
        .search_each(&providers, &terms("doc"), &HashMap::new(), |(answer, _)| {
            first_at.get_or_insert(started.elapsed());
            ids.push(answer.provider.id);
        })
        .await;
    assert_eq!(ids, ["fast"]);
    assert!(
        first_at.unwrap() < Duration::from_millis(300),
        "the fast answer waited for the slow provider: {first_at:?}"
    );
}

#[tokio::test]
async fn a_slow_activation_is_not_an_error() {
    let Some(bus) = bus::start_or_skip("a_slow_activation_is_not_an_error") else {
        return;
    };
    serve(
        bus.address(),
        "org.mock.Slow",
        vec!["c"],
        Duration::from_secs(2),
    )
    .await;
    let provider = info("slow", "org.mock.Slow");
    client(bus.address())
        .await
        .activate(&provider, "c", &terms("doc"), 0)
        .await
        .unwrap();
}
