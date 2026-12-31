//! The Rune launcher describes itself to assistive technology through the
//! tree the binary installs, and hears what it asks (ADR-0025 §5).
//!
//! `compass_ui::accessibility::install` keeps one tree for the process, so
//! this is a test binary of its own.

mod support;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use accesskit::{Action, ActionData, ActionRequest, NodeId, Role, TreeId, TreeUpdate};
use compass_platform::{AccessibilityTree, ActionSink};
use compass_ui::{AppFlags, RootBody};
use support::World;

/// The first result's node: items are numbered from `1 << 32` (`semantics`).
const FIRST_ITEM: u64 = 1 << 32;

#[derive(Default)]
struct Record {
    opened: Vec<TreeUpdate>,
    updates: Vec<TreeUpdate>,
    closed: usize,
    focused: Vec<bool>,
    sink: Option<ActionSink>,
}

#[derive(Clone, Default)]
struct Recording(Arc<Mutex<Record>>);

impl Recording {
    fn record(&self) -> MutexGuard<'_, Record> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What assistive technology would ask, said to the window.
    fn ask(&self, action: Action, node: u64, data: Option<ActionData>) {
        let mut record = self.record();
        let sink = record.sink.as_mut().expect("the tree was opened");
        sink(ActionRequest {
            action,
            target_tree: TreeId::ROOT,
            target_node: NodeId(node),
            data,
        });
    }
}

impl AccessibilityTree for Recording {
    fn open(&mut self, initial: TreeUpdate, actions: ActionSink) {
        let mut record = self.record();
        record.opened.push(initial);
        record.sink = Some(actions);
    }

    fn update(&mut self, update: TreeUpdate) {
        self.record().updates.push(update);
    }

    fn set_focused(&mut self, focused: bool) {
        self.record().focused.push(focused);
    }

    fn close(&mut self) {
        self.record().closed += 1;
    }
}

fn selected(world: &World) -> Option<usize> {
    match world.runtime.state.app().root_body() {
        Some(RootBody::Rows(rows)) => rows.iter().position(|row| row.selected),
        _ => None,
    }
}

#[test]
fn the_rune_launcher_opens_a_tree_with_its_search_field_and_hears_requests() {
    let tree = Recording::default();
    compass_ui::accessibility::install(Box::new(tree.clone()));

    let mut world = World::alone(AppFlags::default());
    world.compositor.catch_up(&mut world.runtime.state);
    world.runtime.frame(0.1);
    world.until("the tree opened", |_| !tree.record().opened.is_empty());

    {
        let record = tree.record();
        let initial = record.opened.last().expect("an opened tree");
        assert!(
            initial
                .nodes
                .iter()
                .any(|(_, node)| node.role() == Role::SearchInput),
            "the tree has no search field"
        );
        assert_eq!(record.closed, 0);
    }

    // Without the window's focus the tree has no active window and no
    // focused node, and Orca has nothing to read.
    world.until("the tree is focused", |_| {
        tree.record().focused.last() == Some(&true)
    });

    // Typed through the tree, as Orca's or a switch device's text entry is.
    tree.ask(Action::SetValue, 2, Some(ActionData::Value("s".into())));
    world.until("the request reached the app", |world| {
        world.runtime.state.app().query() == "s"
    });
    world.until("two rows", |world| {
        matches!(
            world.runtime.state.app().root_body(),
            Some(RootBody::Rows(rows)) if rows.len() > 1
        )
    });

    tree.ask(Action::Focus, FIRST_ITEM + 1, None);
    world.until("the second row selected", |world| {
        selected(world) == Some(1)
    });
}
