//! Property: whatever several browsers report, claim and disconnect, and in
//! whatever order, the engine holds exactly the last list each connected
//! browser was allowed to report, and a focus request reaches only its browser.

mod support;

use std::collections::BTreeMap;

use proptest::prelude::*;
use serde_json::json;
use support::{CHROMIUM_ARGS, FIREFOX_ARGS, FakeEngine, Host};

/// Two browsers with the same extension, and one with another.
const BROWSERS: [&[&str]; 3] = [CHROMIUM_ARGS, CHROMIUM_ARGS, FIREFOX_ARGS];

/// Which id a report names.
#[derive(Debug, Clone, Copy)]
enum Claim {
    Nothing,
    Own,
    /// The id of the browser this many places along.
    Other(usize),
}

#[derive(Debug, Clone)]
enum Step {
    Report {
        browser: usize,
        claim: Claim,
        tabs: Vec<i64>,
    },
    /// The engine asks for a tab, if it knows this browser.
    Focus { browser: usize, tab: i64 },
    /// The browser quits and starts again.
    Restart { browser: usize },
}

fn step() -> impl Strategy<Value = Step> {
    let browser = 0..BROWSERS.len();
    let claim = prop_oneof![
        Just(Claim::Nothing),
        Just(Claim::Own),
        (1..BROWSERS.len()).prop_map(Claim::Other),
    ];
    prop_oneof![
        4 => (browser.clone(), claim, prop::collection::vec(0_i64..4, 0..3))
            .prop_map(|(browser, claim, tabs)| Step::Report { browser, claim, tabs }),
        1 => (browser.clone(), 0_i64..4).prop_map(|(browser, tab)| Step::Focus { browser, tab }),
        1 => browser.prop_map(|browser| Step::Restart { browser }),
    ]
}

fn start(engine: &FakeEngine, args: &[&str]) -> (Host, String) {
    let mut host = Host::spawn(engine, args);
    let id = host.connect();
    (host, id)
}

proptest! {
    // Each case spawns real processes.
    #![proptest_config(ProptestConfig {
        cases: 16,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn the_engine_holds_each_connected_browsers_last_accepted_tabs(
        steps in prop::collection::vec(step(), 1..16),
    ) {
        let engine = FakeEngine::start();
        let mut hosts: Vec<(Host, String)> =
            BROWSERS.iter().map(|args| start(&engine, args)).collect();
        let mut model = BTreeMap::new();

        for step in steps {
            match step {
                Step::Report { browser, claim, tabs } => {
                    let own = hosts[browser].1.clone();
                    let named = match claim {
                        Claim::Nothing => None,
                        Claim::Own => Some(own.clone()),
                        Claim::Other(along) => {
                            Some(hosts[(browser + along) % hosts.len()].1.clone())
                        }
                    };
                    let reply = hosts[browser].0.report(named.as_deref(), &tabs);
                    if matches!(claim, Claim::Other(_)) {
                        prop_assert_eq!(&reply["type"], "error");
                    } else {
                        prop_assert_eq!(&reply["type"], "ok");
                        if tabs.is_empty() {
                            model.remove(&own);
                        } else {
                            model.insert(own, tabs);
                        }
                    }
                }
                // A frame sent to the wrong browser fails here, or as the
                // wrong answer to that browser's next report.
                Step::Focus { browser, tab } => {
                    let (host, id) = &hosts[browser];
                    if model.contains_key(id) {
                        engine.request_focus(id, tab);
                        prop_assert_eq!(host.next_frame(), json!({"type": "focus", "tabId": tab}));
                    }
                }
                Step::Restart { browser } => {
                    let replacement = start(&engine, BROWSERS[browser]);
                    let (host, id) = std::mem::replace(&mut hosts[browser], replacement);
                    host.close();
                    model.remove(&id);
                }
            }
            prop_assert_eq!(engine.browsers(), model.clone());
        }
        for (host, _) in hosts {
            host.close();
        }
        prop_assert_eq!(engine.browsers(), BTreeMap::new());
    }
}
