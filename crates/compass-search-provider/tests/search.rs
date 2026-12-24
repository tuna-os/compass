//! SearchProvider2 against a real bus and mock providers: parallel search,
//! a slow provider that is left out, and activation.

mod support;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use compass_search_provider::{Icon, ProviderAnswer, ProviderInfo, SearchProviders, terms};
use futures_util::StreamExt;
use support::bus;
use zbus::zvariant::{OwnedValue, Value};

/// Longer than any test runs.
const NEVER: Duration = Duration::from_secs(3600);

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
        self.calls
            .lock()
            .unwrap()
            .push(format!("activate {id} {terms:?}"));
        tokio::time::sleep(self.delay).await;
    }

    async fn launch_search(&self, terms: Vec<String>, _timestamp: u32) {
        self.calls.lock().unwrap().push(format!("launch {terms:?}"));
        tokio::time::sleep(self.delay).await;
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

/// An answer is yielded without waiting for a provider that never gives one.
/// The timeout is as long as that provider's delay, so nothing but the other
/// provider's own answer can end the wait.
#[tokio::test]
async fn an_answer_arrives_while_a_provider_that_never_answers_is_still_asked() {
    let Some(bus) =
        bus::start_or_skip("an_answer_arrives_while_a_provider_that_never_answers_is_still_asked")
    else {
        return;
    };
    serve(bus.address(), "org.mock.Never", vec!["a"], NEVER).await;
    serve(bus.address(), "org.mock.Fast", vec!["b"], Duration::ZERO).await;
    let providers = [
        info("never", "org.mock.Never"),
        info("fast", "org.mock.Fast"),
        info("gone", "org.mock.NotRunning"),
    ];
    let client = client(bus.address()).await.with_timeout(NEVER);
    let (q, previous) = (terms("doc"), HashMap::new());

    let answers = client.search_stream(&providers, &q, &previous).take(2);
    let mut answers = tokio::time::timeout(Duration::from_secs(30), answers.collect::<Vec<_>>())
        .await
        .expect("the answers waited for the provider that never gives one");
    answers.sort_by_key(|(position, _)| *position);

    let [
        (1, ProviderAnswer::Results { results, ids }),
        (2, ProviderAnswer::Unknown),
    ] = answers.as_slice()
    else {
        panic!("{answers:?}");
    };
    assert_eq!(results.provider.id, "fast");
    assert_eq!(results.results[0].name, "Doc b");
    assert_eq!(ids, &["b"]);
}

/// An application that takes longer to start than a search may take has still
/// been asked to open the result: only a refusal is a failure.
#[tokio::test]
async fn opening_an_app_slower_than_the_search_timeout_is_not_a_failure() {
    let Some(bus) =
        bus::start_or_skip("opening_an_app_slower_than_the_search_timeout_is_not_a_failure")
    else {
        return;
    };
    let calls = serve(bus.address(), "org.mock.Slow", vec!["a"], NEVER).await;
    let slow = info("slow", "org.mock.Slow");
    let client = client(bus.address()).await;
    let q = terms("doc");

    client.activate(&slow, "a", &q, 0).await.unwrap();
    client.launch_search(&slow, &q, 0).await.unwrap();
    assert_eq!(
        *calls.lock().unwrap(),
        [r#"activate a ["doc"]"#, r#"launch ["doc"]"#]
    );

    let gone = info("gone", "org.mock.NotRunning");
    let refused = client.activate(&gone, "a", &q, 0).await.unwrap_err();
    assert!(refused.is_service_unknown(), "{refused}");
}
