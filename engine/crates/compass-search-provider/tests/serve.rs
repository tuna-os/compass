//! The provider side against a real bus, driven by this crate's own client:
//! what is served, what is refused, and the shell's deadline.

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use compass_search_provider::serve::{self, Backend, Item, Provider};
use compass_search_provider::{ProviderInfo, SearchProviders, terms};
use support::bus;

#[derive(Clone, Default)]
struct Fake {
    calls: Arc<Mutex<Vec<String>>>,
    slow: bool,
}

impl Backend for Fake {
    async fn search(&self, terms: &[String]) -> Vec<Item> {
        if self.slow {
            tokio::time::sleep(serve::ANSWER_BUDGET + Duration::from_secs(1)).await;
        }
        vec![Item {
            id: "commands:lock".to_owned(),
            name: format!("Lock {}", terms.join(" ")),
            description: Some("Command".to_owned()),
        }]
    }

    async fn activate(&self, id: &str) {
        self.calls.lock().unwrap().push(format!("activate {id}"));
    }

    async fn launch_search(&self, terms: &[String]) {
        self.calls.lock().unwrap().push(format!("launch {terms:?}"));
    }
}

fn info() -> ProviderInfo {
    ProviderInfo {
        id: "org.tunaos.compass.search-provider".to_owned(),
        desktop_id: None,
        bus_name: "org.tunaos.compass.SearchProviderTest".to_owned(),
        object_path: "/org/tunaos/compass/SearchProvider".to_owned(),
        version: 2,
        default_disabled: false,
    }
}

async fn start(address: &str, fake: Fake) -> SearchProviders {
    let connection = zbus::connection::Builder::address(address)
        .unwrap()
        .build()
        .await
        .unwrap();
    serve::serve(
        &connection,
        Provider::new(fake, "org.tunaos.compass"),
        "/org/tunaos/compass/SearchProvider",
        "org.tunaos.compass.SearchProviderTest",
    )
    .await
    .unwrap();
    std::mem::forget(connection);
    let client = zbus::connection::Builder::address(address)
        .unwrap()
        .build()
        .await
        .unwrap();
    SearchProviders::new(client).with_timeout(Duration::from_secs(8))
}

#[tokio::test]
async fn it_serves_results_and_runs_only_what_it_served() {
    let Some(bus) = bus::start_or_skip("it_serves_results_and_runs_only_what_it_served") else {
        return;
    };
    let fake = Fake::default();
    let calls = Arc::clone(&fake.calls);
    let client = start(bus.address(), fake).await;

    let found = client
        .search_one(&info(), &terms("lock screen"), None)
        .await
        .unwrap();
    assert_eq!(found.results.len(), 1);
    assert_eq!(found.results[0].name, "Lock lock screen");
    assert_eq!(found.results[0].description.as_deref(), Some("Command"));
    assert!(found.results[0].icon.is_some());

    client
        .activate(&info(), "commands:never-served", &terms("x"), 0)
        .await
        .unwrap();
    client
        .activate(&info(), "commands:lock", &terms("lock"), 0)
        .await
        .unwrap();
    client
        .launch_search(&info(), &terms("lock"), 0)
        .await
        .unwrap();
    assert_eq!(
        *calls.lock().unwrap(),
        vec![
            "activate commands:lock".to_owned(),
            "launch [\"lock\"]".to_owned()
        ]
    );
}

#[tokio::test]
async fn a_slow_backend_is_answered_empty_before_the_shells_deadline() {
    let Some(bus) =
        bus::start_or_skip("a_slow_backend_is_answered_empty_before_the_shells_deadline")
    else {
        return;
    };
    let client = start(
        bus.address(),
        Fake {
            slow: true,
            ..Fake::default()
        },
    )
    .await;
    let started = std::time::Instant::now();
    let found = client
        .search_one(&info(), &terms("lock"), None)
        .await
        .unwrap();
    assert!(found.results.is_empty());
    assert!(started.elapsed() < Duration::from_secs(5));
}
