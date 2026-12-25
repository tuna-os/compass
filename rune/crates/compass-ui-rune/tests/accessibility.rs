//! What a screen reader is told and can ask for, through a stand-in for the
//! AT-SPI tree. A file of its own: the tree is installed once per process.

mod support;

use std::sync::{Arc, Mutex};

use accesskit::{Action, ActionRequest, Node, TreeId, TreeUpdate};
use compass_platform::{AccessibilityTree, ActionSink};
use compass_ui::AppFlags;
use support::World;

#[derive(Default)]
struct Heard {
    latest: Option<TreeUpdate>,
    actions: Option<ActionSink>,
    focused: bool,
}

struct Tree(Arc<Mutex<Heard>>);

impl AccessibilityTree for Tree {
    fn open(&mut self, initial: TreeUpdate, actions: ActionSink) {
        let mut heard = self.0.lock().expect("unpoisoned");
        heard.latest = Some(initial);
        heard.actions = Some(actions);
    }

    fn update(&mut self, update: TreeUpdate) {
        self.0.lock().expect("unpoisoned").latest = Some(update);
    }

    fn set_focused(&mut self, focused: bool) {
        self.0.lock().expect("unpoisoned").focused = focused;
    }

    fn close(&mut self) {
        let mut heard = self.0.lock().expect("unpoisoned");
        *heard = Heard::default();
    }
}

fn said(node: &Node, text: &str) -> bool {
    [node.label(), node.value()]
        .into_iter()
        .flatten()
        .any(|said| said == text)
}

#[test]
fn the_launcher_is_described_and_does_what_a_screen_reader_asks() {
    let heard: Arc<Mutex<Heard>> = Arc::default();
    compass_ui::accessibility::install(Box::new(Tree(Arc::clone(&heard))));
    let mut world = World::alone(AppFlags::default());
    world.compositor.catch_up(&mut world.runtime.state);
    world.runtime.frame(0.1);
    world.until("a focused tree", |_| {
        let heard = heard.lock().expect("unpoisoned");
        heard.latest.is_some() && heard.focused
    });

    let field = {
        let heard = heard.lock().expect("unpoisoned");
        let update = heard.latest.as_ref().expect("a tree");
        let field = update
            .nodes
            .iter()
            .find(|(_, node)| node.supports_action(Action::SetValue))
            .map(|(id, _)| *id)
            .expect("a search field");
        field
    };
    let mut actions = heard
        .lock()
        .expect("unpoisoned")
        .actions
        .take()
        .expect("a way to ask");
    actions(ActionRequest {
        action: Action::SetValue,
        target_tree: TreeId::ROOT,
        target_node: field,
        data: Some(accesskit::ActionData::Value("reload".into())),
    });
    world.until("the text typed", |world| {
        world.runtime.state.app().query() == "reload"
    });
    world.until("the tree to say it", |_| {
        let heard = heard.lock().expect("unpoisoned");
        heard
            .latest
            .as_ref()
            .is_some_and(|update| update.nodes.iter().any(|(_, node)| said(node, "reload")))
    });
}
