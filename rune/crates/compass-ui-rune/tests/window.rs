//! The window's view on Rune's runtime, with no display.

mod support;

use compass_extension_api::View;
use compass_extension_api::view::Detail;
use compass_ui::backend::{
    ApplicationBackend, BackendFuture, DmenuList, ExtensionStart, ExtensionViewState,
    ScriptOutputState, StoreDetail, StoreRow,
};
use compass_ui::design::{Appearance, GEOMETRY, Rgb, SHADOW_PADDING};
use compass_ui::semantics::{FieldKind, MAX_QUOTE_DEPTH};
use compass_ui::{
    AppFlags, AppearanceLink, ClockSettings, Message, PanelModel, RootBody, UiCommand, UiOutcome,
    ViewBody, ViewModel,
};
use compass_ui_rune::window::{
    Backing, CARD, DETAIL, PANEL, PANEL_FIELD, PANEL_SELECTED, PREVIEW_TEXT, QUESTION,
    SEARCH_FIELD, SELECTED,
};
use rune::PointerButton;
use rune::runtime::ElementInfo;
use rune::{Key, KeyEvent, Mods};
use support::{OUTPUT, World};

fn press(world: &mut World, key: Key) {
    world.runtime.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    world.runtime.frame(0.1);
    world.deliver();
}

fn shown() -> World {
    let mut world = World::alone(AppFlags::default());
    world.compositor.catch_up(&mut world.runtime.state);
    world.runtime.frame(0.1);
    world
}

fn titles(world: &World) -> Vec<String> {
    match world.runtime.state.app().root_body() {
        Some(RootBody::Rows(rows)) => rows.into_iter().map(|row| row.title).collect(),
        _ => Vec::new(),
    }
}

#[test]
fn typing_reaches_the_launcher_without_a_click_and_brings_up_its_rows() {
    let mut world = shown();
    press(&mut world, Key::Text("reload".into()));
    assert_eq!(world.runtime.state.app().query(), "reload");
    world.until("a command matching the query", |world| {
        titles(world)
            .iter()
            .any(|title| title.to_lowercase().contains("reload"))
    });
    assert!(world.runtime.find(SELECTED).is_some());
}

#[test]
fn down_moves_the_selection() {
    let mut world = shown();
    press(&mut world, Key::Text("s".into()));
    world.until("two rows", |world| titles(world).len() > 1);
    let selected = |world: &World| match world.runtime.state.app().root_body() {
        Some(RootBody::Rows(rows)) => rows.iter().position(|row| row.selected),
        _ => None,
    };
    let before = selected(&world);
    press(&mut world, Key::Down);
    assert_eq!(selected(&world), before.map(|at| at + 1));
}

#[test]
fn the_card_is_in_the_middle_of_the_output() {
    let world = shown();
    let (x, y) = world.runtime.find(CARD).expect("the card is drawn");
    assert!((x - OUTPUT.0 / 2.0).abs() <= 1.0, "x is {x}");
    assert!((y - OUTPUT.1 / 2.0).abs() <= 1.0, "y is {y}");
    assert!(world.runtime.find(SEARCH_FIELD).is_some());
}

#[test]
fn escape_hides_the_launcher_and_the_next_summon_starts_empty() {
    let mut world = World::driven(
        AppFlags {
            pop_to_root_on_close: true,
            ..AppFlags::default()
        },
        true,
    );
    world.runtime.state.command(UiCommand::Show);
    world.until("shown", |world| world.runtime.state.app().is_visible());
    assert_eq!(world.outcomes.try_recv(), Ok(UiOutcome::Shown));

    world.runtime.frame(0.1);
    press(&mut world, Key::Text("fire".into()));
    // As in the Iced launcher: the first Escape empties the field, the
    // second dismisses.
    press(&mut world, Key::Escape);
    assert_eq!(world.runtime.state.app().query(), "");
    assert!(world.runtime.state.app().is_visible());
    press(&mut world, Key::Escape);
    world.until("hidden", |world| !world.runtime.state.app().is_visible());
    assert!(!world.compositor.overlay().on_screen);
    assert_eq!(world.runtime.state.app().query(), "");
    assert!(
        world.outcomes.try_recv().is_err(),
        "the engine asked for nothing"
    );
}

/// The field is read after it is edited by a post to the event thread. Were
/// the view to count as an edit, every frame would post the next one.
#[test]
fn an_idle_launcher_posts_nothing() {
    let mut world = shown();
    press(&mut world, Key::Text("s".into()));
    world.until("rows", |world| !titles(world).is_empty());
    for _ in 0..50 {
        world.deliver();
    }
    for _ in 0..5 {
        world.runtime.frame(0.5);
        assert_eq!(world.deliver(), 0);
    }
}

#[test]
fn the_clock_is_read_while_it_is_on_screen_and_not_after() {
    let mut world = World::driven(
        AppFlags {
            clock: Some(ClockSettings {
                format: "HH:mm".to_owned(),
                interval: 60,
            }),
            ..AppFlags::default()
        },
        false,
    );
    world.until("the clock's text", |world| {
        world
            .runtime
            .state
            .app()
            .root_footer()
            .is_some_and(|footer| footer.title.is_some())
    });
    world.escape();
    world.until("the window to go", |world| {
        !world.runtime.state.is_on_screen()
    });
    // Longer than a tick: a ticker left running would post in it.
    world.deliver();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert_eq!(world.deliver(), 0);
}

#[test]
fn a_change_of_appearance_reaches_the_card() {
    let (link, changes) = AppearanceLink::new();
    let mut world = World::alone(AppFlags {
        appearance: Appearance::Light,
        appearance_link: Some(link),
        ..AppFlags::default()
    });
    let light = world.runtime.state.app().card_palette();
    changes.send(Appearance::Dark).expect("followed");
    world.until("the dark card", |world| {
        world.runtime.state.app().card_palette() != light
    });
}

fn actions(world: &World) -> Option<String> {
    match world.runtime.state.app().panel_model() {
        Some(PanelModel::Actions { filter, .. }) => Some(filter),
        _ => None,
    }
}

#[test]
fn the_action_panel_takes_the_typing_and_escape_gives_it_back() {
    let mut world = shown();
    press(&mut world, Key::Text("reload".into()));
    world.until("a selected row", |world| !titles(world).is_empty());
    world.runtime.key(KeyEvent {
        key: Key::Command('b'),
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    });
    world.deliver();
    world.redraw();
    assert!(actions(&world).is_some(), "Ctrl+B opens the panel");
    assert!(world.runtime.find(PANEL_FIELD).is_some());
    assert!(world.runtime.find(PANEL_SELECTED).is_some());

    press(&mut world, Key::Text("z".into()));
    world.until("the filter to hear it", |world| {
        actions(world).is_some_and(|filter| filter == "z")
    });
    assert_eq!(world.runtime.state.app().query(), "reload");

    press(&mut world, Key::Escape);
    world.redraw();
    assert!(actions(&world).is_none());
    assert!(world.runtime.find(PANEL_FIELD).is_none());
    assert!(world.runtime.state.is_on_screen());
    press(&mut world, Key::Text("x".into()));
    assert_eq!(world.runtime.state.app().query(), "reloadx");
}

#[test]
fn a_power_command_asks_on_the_card_before_anything_runs() {
    let mut world = shown();
    press(&mut world, Key::Text("reboot".into()));
    world.until("the power command", |world| {
        titles(world)
            .first()
            .is_some_and(|title| title.to_lowercase().contains("reboot"))
    });
    press(&mut world, Key::Enter);
    world.redraw();
    assert!(
        world.runtime.state.app().question().is_some(),
        "Enter asks first"
    );
    assert!(world.runtime.find(QUESTION).is_some());

    press(&mut world, Key::Escape);
    world.redraw();
    assert!(world.runtime.state.app().question().is_none());
    assert!(world.runtime.find(QUESTION).is_none());
    assert!(world.runtime.state.is_on_screen());
}

#[test]
fn a_view_is_drawn_with_its_own_field_and_rows_and_escape_leaves_it() {
    let mut world = shown();
    press(&mut world, Key::Text("set theme".into()));
    world.until("the theme command", |world| {
        titles(world)
            .first()
            .is_some_and(|title| title.contains("Theme"))
    });
    press(&mut world, Key::Enter);
    let rows = |world: &World| match world.runtime.state.app().view_model() {
        Some(ViewModel {
            body: ViewBody::Rows {
                items, selected, ..
            },
            ..
        }) => Some((items.len(), selected)),
        _ => None,
    };
    world.until("the themes", |world| rows(world).is_some());
    world.redraw();
    let (all, first) = rows(&world).expect("rows");
    assert_eq!(world.runtime.state.app().field().1, "", "its own field");
    assert!(world.runtime.find(SELECTED).is_some());

    press(&mut world, Key::Down);
    assert_eq!(rows(&world).expect("rows").1, first.map(|at| at + 1));

    press(&mut world, Key::Text("nord".into()));
    world.until("fewer rows", |world| {
        rows(world).is_some_and(|(left, _)| left < all)
    });
    assert_eq!(world.runtime.state.app().field().1, "nord");

    press(&mut world, Key::Escape);
    press(&mut world, Key::Escape);
    world.until("the root again", |world| {
        world.runtime.state.app().root_body().is_some()
    });
}

#[test]
fn a_form_takes_typing_in_its_own_fields_and_tab_moves_between_them() {
    let mut world = shown();
    press(&mut world, Key::Text("create extension".into()));
    world.until("the create command", |world| {
        titles(world)
            .first()
            .is_some_and(|title| title == "Create Extension")
    });
    press(&mut world, Key::Enter);
    world.redraw();
    let form = |world: &World| match world.runtime.state.app().view_model() {
        Some(ViewModel {
            body: ViewBody::Form(form),
            ..
        }) => form,
        other => panic!("no form: {other:?}"),
    };
    let texts = |world: &World| {
        form(world)
            .fields
            .into_iter()
            .filter_map(|field| match field.kind {
                FieldKind::Text { value, .. } => Some(value),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let first = form(&world).focused.expect("a field has the keyboard");
    assert!(world.runtime.find(SELECTED).is_some());

    press(&mut world, Key::Text("octo".into()));
    world.runtime.state.read_field();
    world.redraw();
    assert!(
        texts(&world).iter().any(|text| text.ends_with("octo")),
        "typed into the form: {:?}",
        texts(&world)
    );

    press(&mut world, Key::Tab);
    world.redraw();
    assert_ne!(form(&world).focused, Some(first), "Tab moves on");

    press(&mut world, Key::Escape);
    world.until("the root again", |world| {
        world.runtime.state.app().root_body().is_some()
    });
}

#[test]
fn the_engines_dmenu_request_opens_its_view() {
    let mut world = World::driven(AppFlags::default(), true);
    world.runtime.state.command(UiCommand::Dmenu(5));
    world.until("the window", |world| world.runtime.state.is_on_screen());
    world.redraw();
    // With no engine behind it the view says what is missing.
    let status = world
        .runtime
        .state
        .app()
        .view_model()
        .and_then(|model| model.status);
    assert!(
        status
            .as_deref()
            .is_some_and(|status| status.contains("dmenu")),
        "{status:?}"
    );
}

#[test]
fn the_first_run_flow_is_what_a_new_launcher_shows() {
    // Nothing is written until the flow is finished, which this does not do.
    let record = std::env::temp_dir().join("compass-rune-first-run-never-written.json");
    let world = World::alone(AppFlags {
        onboarding: Some(record),
        ..AppFlags::default()
    });
    let body = world
        .runtime
        .state
        .app()
        .view_model()
        .map(|model| model.body);
    assert!(matches!(body, Some(ViewBody::Form(_))), "{body:?}");
}

#[test]
fn copying_an_answer_puts_the_hud_up_until_its_time_is_out() {
    // Only a launcher that stays resident has anything to show one from.
    let mut world = World::driven(AppFlags::default(), true);
    world.runtime.state.command(UiCommand::Show);
    world.until("shown", |world| world.runtime.state.app().is_visible());
    world.runtime.frame(0.1);
    press(&mut world, Key::Text("6*7".into()));
    world.until("the answer", |world| !titles(world).is_empty());
    press(&mut world, Key::Enter);
    world.until("the HUD", |world| world.compositor.overlay().hud.is_some());
    assert_eq!(
        world.compositor.overlay().hud.as_deref(),
        Some("Answer copied to clipboard")
    );
    assert!(!world.runtime.state.app().is_visible());
    world.until("the HUD to go", |world| {
        world.compositor.overlay().hud.is_none()
    });
}

#[test]
fn the_copied_hud_carries_its_builtin_icon() {
    let icons = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../extra/builtin-icons")
        .canonicalize()
        .expect("the builtin icon set is in the repository");
    let mut world = World::driven(
        AppFlags {
            builtin_icons: Some(icons.clone()),
            // The icon theme of the machine that runs the test stays out of it.
            icon_lookup: compass_ui::app::IconLookup::new(|_| None),
            ..AppFlags::default()
        },
        true,
    );
    world.runtime.state.command(UiCommand::Show);
    world.until("shown", |world| world.runtime.state.app().is_visible());
    world.runtime.frame(0.1);
    press(&mut world, Key::Text("6*7".into()));
    world.until("the answer", |world| !titles(world).is_empty());
    press(&mut world, Key::Enter);
    world.until("the HUD", |world| world.compositor.overlay().hud.is_some());
    let (emoji, file) = world.compositor.overlay().hud_icon.clone();
    assert_eq!(emoji, None, "a builtin icon is not text");
    assert_eq!(file, Some(icons.join("copy-clipboard.svg")));
}

fn shown_closing_on_focus_loss_on(close_on_focus_loss: bool, backing: Backing) -> World {
    let mut world = World::driven_on(
        AppFlags {
            close_on_focus_loss,
            ..AppFlags::default()
        },
        true,
        backing,
    );
    world.runtime.state.command(UiCommand::Show);
    world.until("shown", |world| world.runtime.state.app().is_visible());
    world.runtime.frame(0.1);
    world
}

fn shown_closing_on_focus_loss(close_on_focus_loss: bool) -> World {
    shown_closing_on_focus_loss_on(close_on_focus_loss, Backing::Layer)
}

fn click(world: &mut World, x: f32, y: f32, button: PointerButton) {
    world.runtime.pointer_move(x, y);
    world.runtime.frame(0.1);
    world.runtime.button_down(x, y, button);
    world.runtime.frame(0.1);
    world.runtime.button_up(x, y, button);
    // A secondary or middle press runs on a frame after its release.
    world.runtime.frame(0.1);
    world.runtime.frame(0.1);
    world.compositor.catch_up(&mut world.runtime.state);
    world.deliver();
}

/// The laid-out rectangle of the live element keyed `key`: x, y, width, height.
fn rect(world: &World, key: &str) -> [f32; 4] {
    world
        .runtime
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(key) && !element.exiting)
        .unwrap_or_else(|| panic!("no {key}"))
        .rect
}

/// A point on the element's own padding, a few points inside its left edge,
/// where none of its children are.
fn on_the_padding(world: &World, key: &str) -> (f32, f32) {
    let [x, y, _, height] = rect(world, key);
    (x + 3.0, y + height / 2.0)
}

/// A point in the action panel's top-left corner. The panel floats above the
/// card's top edge, so the card is not under the click: what keeps the click
/// from the backdrop is the panel alone.
fn on_the_panel_above_the_card(world: &World) -> (f32, f32) {
    let [x, y, ..] = rect(world, PANEL);
    let card = rect(world, CARD);
    assert!(
        y + 3.0 < card[1],
        "the panel starts above the card: {y} {card:?}"
    );
    (x + 3.0, y + 3.0)
}

fn open_the_action_panel(world: &mut World) {
    press(world, Key::Text("reload".into()));
    world.until("a selected row", |world| !titles(world).is_empty());
    world.runtime.key(KeyEvent {
        key: Key::Command('b'),
        mods: Mods {
            ctrl: true,
            ..Mods::default()
        },
    });
    world.deliver();
    world.redraw();
    assert!(actions(world).is_some(), "Ctrl+B opens the panel");
}

#[test]
fn a_click_beside_the_card_closes_the_launcher_and_one_on_it_does_not() {
    let mut world = shown_closing_on_focus_loss(true);
    let (width, height) = support::OUTPUT;
    click(
        &mut world,
        width / 2.0,
        height / 2.0,
        PointerButton::Primary,
    );
    assert!(world.runtime.state.app().is_visible(), "on the card");
    click(&mut world, 200.0, height / 2.0, PointerButton::Primary);
    world.until("hidden", |world| !world.runtime.state.app().is_visible());
}

#[test]
fn a_click_on_the_cards_own_padding_leaves_the_launcher_up() {
    let mut world = shown_closing_on_focus_loss(true);
    let (x, y) = on_the_padding(&world, CARD);
    click(&mut world, x, y, PointerButton::Primary);
    assert!(world.runtime.state.app().is_visible());
}

#[test]
fn a_click_on_the_action_panel_leaves_the_launcher_up_and_one_beside_the_card_closes_it() {
    let mut world = shown_closing_on_focus_loss(true);
    open_the_action_panel(&mut world);
    let (x, y) = on_the_panel_above_the_card(&world);
    click(&mut world, x, y, PointerButton::Primary);
    assert!(world.runtime.state.app().is_visible(), "on the panel");
    let (_, height) = support::OUTPUT;
    click(&mut world, 200.0, height / 2.0, PointerButton::Primary);
    world.until("hidden", |world| !world.runtime.state.app().is_visible());
}

#[test]
fn a_right_or_middle_click_decides_like_a_left_one() {
    let (_, height) = support::OUTPUT;
    for button in [PointerButton::Secondary, PointerButton::Middle] {
        let mut world = shown_closing_on_focus_loss(true);
        let (x, y) = on_the_padding(&world, CARD);
        click(&mut world, x, y, button);
        assert!(
            world.runtime.state.app().is_visible(),
            "{button:?} on the card"
        );
        click(&mut world, 200.0, height / 2.0, button);
        world.until(&format!("hidden by {button:?}"), |world| {
            !world.runtime.state.app().is_visible()
        });

        let mut world = shown_closing_on_focus_loss(true);
        open_the_action_panel(&mut world);
        let (x, y) = on_the_panel_above_the_card(&world);
        click(&mut world, x, y, button);
        assert!(
            world.runtime.state.app().is_visible(),
            "{button:?} on the panel"
        );
    }
}

#[test]
fn a_click_beside_the_card_leaves_the_launcher_up_when_focus_loss_does_not_close_it() {
    let mut world = shown_closing_on_focus_loss(false);
    let (_, height) = support::OUTPUT;
    for button in [
        PointerButton::Primary,
        PointerButton::Secondary,
        PointerButton::Middle,
    ] {
        click(&mut world, 200.0, height / 2.0, button);
        world.runtime.frame(0.1);
        world.deliver();
        assert!(world.runtime.state.app().is_visible(), "{button:?}");
    }
}

#[test]
fn the_press_handlers_do_not_make_the_card_or_the_backdrop_buttons() {
    let mut world = shown_closing_on_focus_loss(true);
    open_the_action_panel(&mut world);
    for key in [CARD, "around", PANEL] {
        let element = world
            .runtime
            .elements()
            .into_iter()
            .find(|element| element.key.as_deref() == Some(key) && !element.exiting)
            .unwrap_or_else(|| panic!("no {key}"));
        assert_ne!(element.role, "button", "{key}");
        assert!(!element.focusable, "{key} takes no keyboard focus");
    }
}

#[test]
fn losing_window_focus_closes_only_the_toplevel_launcher() {
    let mut toplevel = shown_closing_on_focus_loss_on(true, Backing::Toplevel);
    toplevel.runtime.window_focus(true);
    toplevel.runtime.frame(0.1);
    toplevel.runtime.window_focus(false);
    toplevel.runtime.frame(0.1);
    toplevel.until("hidden on focus loss", |world| {
        !world.runtime.state.app().is_visible()
    });

    let mut layer = shown_closing_on_focus_loss_on(true, Backing::Layer);
    layer.runtime.window_focus(true);
    layer.runtime.frame(0.1);
    layer.runtime.window_focus(false);
    layer.runtime.frame(0.1);
    layer.deliver();
    assert!(
        layer.runtime.state.app().is_visible(),
        "layer surface ignores window focus loss"
    );
}

#[test]
fn toggling_a_refocused_toplevel_launcher_hides_it() {
    let mut world = shown_closing_on_focus_loss_on(false, Backing::Toplevel);
    world.until("opened", |world| {
        world.compositor.overlay().on_screen && !world.runtime.state.app().is_awaiting()
    });
    assert_eq!(world.outcomes.try_recv(), Ok(UiOutcome::Shown));

    world.runtime.window_focus(true);
    world.runtime.frame(0.1);
    world.runtime.window_focus(false);
    world.runtime.frame(0.1);
    world.runtime.window_focus(true);
    world.runtime.frame(0.1);
    world.deliver();

    world.runtime.state.command(UiCommand::Toggle);
    world.until("toggle answered", |world| {
        !world.runtime.state.app().is_awaiting()
    });
    assert!(!world.compositor.overlay().on_screen);
    assert_eq!(world.outcomes.try_recv(), Ok(UiOutcome::Hidden));
}

#[test]
fn a_copy_on_the_toplevel_backing_shows_no_hud() {
    let mut world = shown_closing_on_focus_loss_on(false, Backing::Toplevel);
    press(&mut world, Key::Text("6*7".into()));
    world.until("the answer", |world| !titles(world).is_empty());
    press(&mut world, Key::Enter);
    world.until("hidden after the copy", |world| {
        !world.runtime.state.app().is_visible()
    });
    assert_eq!(world.compositor.overlay().hud, None);
}

#[test]
fn the_engines_hud_is_refused_on_the_toplevel_backing() {
    // A refusal is what makes the engine send a notification instead.
    let mut world = World::driven_on(AppFlags::default(), true, Backing::Toplevel);
    world.runtime.state.command(UiCommand::Hud {
        text: "Saved".into(),
        icon: None,
    });
    world.deliver();
    assert!(matches!(
        world.outcomes.try_recv(),
        Ok(UiOutcome::Failed(_))
    ));
    assert_eq!(world.compositor.overlay().hud, None);
}

/// Lets a change of the card's size finish moving.
fn settle(world: &mut World) {
    for _ in 0..30 {
        world.redraw();
    }
}

/// The window a card of `width` by `height` needs, shadow and all.
fn window_for(width: u16, height: u16) -> (f32, f32) {
    let padding = 2 * SHADOW_PADDING;
    (f32::from(width + padding), f32::from(height + padding))
}

fn default_window() -> (f32, f32) {
    window_for(GEOMETRY.card_width, GEOMETRY.card_max_height)
}

fn ask_dmenu(world: &mut World, width: Option<u32>, height: Option<u32>) {
    world.runtime.state.command(UiCommand::Dmenu(5));
    world.until("the window", |world| world.runtime.state.app().is_visible());
    world.runtime.state.send(Message::DmenuLoaded {
        token: 5,
        result: Ok(DmenuList {
            content: "one\ntwo".into(),
            width,
            height,
            ..DmenuList::default()
        }),
    });
    settle(world);
}

#[test]
fn the_toplevel_window_follows_the_size_a_dmenu_list_asks_for() {
    let mut world = World::driven_on(AppFlags::default(), true, Backing::Toplevel);
    ask_dmenu(&mut world, Some(1000), Some(700));
    assert_eq!(world.compositor.overlay().size, Some(window_for(1000, 700)));
    assert_eq!(rect(&world, CARD)[2], 1000.0);

    ask_dmenu(&mut world, None, None);
    assert_eq!(world.compositor.overlay().size, Some(default_window()));

    ask_dmenu(&mut world, Some(400), None);
    press(&mut world, Key::Escape);
    world.until("hidden", |world| !world.runtime.state.app().is_visible());
    world.runtime.state.command(UiCommand::Show);
    world.until("shown", |world| world.runtime.state.app().is_visible());
    assert_eq!(world.compositor.overlay().size, Some(default_window()));
}

#[test]
fn the_toplevel_window_and_its_card_fit_a_small_monitor() {
    let mut world = World::driven_on(AppFlags::default(), true, Backing::Toplevel);
    world.compositor.overlay().monitor = Some((640.0, 400.0));
    world.runtime.state.command(UiCommand::Show);
    world.until("shown", |world| world.runtime.state.app().is_visible());
    settle(&mut world);
    let (width, height) = (624.0, 384.0);
    assert_eq!(world.compositor.overlay().size, Some((width, height)));
    let [_, _, card_width, card_height] = rect(&world, CARD);
    let padding = f32::from(2 * SHADOW_PADDING);
    assert_eq!(card_width, width - padding);
    assert!(card_height <= height - padding, "{card_height}");
}

#[test]
fn the_layer_overlay_is_never_resized() {
    let mut world = World::driven(AppFlags::default(), true);
    world.compositor.overlay().monitor = Some((640.0, 400.0));
    ask_dmenu(&mut world, Some(1000), Some(700));
    assert_eq!(world.compositor.overlay().size, None);
    assert_eq!(rect(&world, CARD)[2], 1000.0);
}

#[test]
fn the_action_panel_stays_inside_a_small_toplevel_window() {
    let mut world = World::driven_on(AppFlags::default(), true, Backing::Toplevel);
    world.compositor.overlay().monitor = Some((640.0, 256.0));
    world.runtime.state.command(UiCommand::Show);
    world.until("shown", |world| world.runtime.state.app().is_visible());
    let size = world.compositor.overlay().size.expect("a sized window");
    world.runtime.set_viewport(size, 1.0);
    open_the_action_panel(&mut world);
    settle(&mut world);
    let [_, y, _, height] = rect(&world, PANEL);
    assert!(y >= 0.0 && y + height <= size.1, "{y} {height} in {size:?}");
}

/// Takes the window away as the window manager's close request does, once a
/// frame of it is on screen.
fn close_the_window(world: &mut World) {
    world.compositor.catch_up(&mut world.runtime.state);
    world.compositor.overlay().gone();
    world.compositor.catch_up(&mut world.runtime.state);
}

#[test]
fn a_closed_toplevel_is_hidden_and_one_toggle_brings_it_back() {
    let mut world = World::driven_on(AppFlags::default(), true, Backing::Toplevel);
    world.runtime.state.command(UiCommand::Show);
    world.until("shown", |world| world.runtime.state.app().is_visible());
    close_the_window(&mut world);
    assert!(!world.runtime.state.app().is_visible());
    world.runtime.state.command(UiCommand::Toggle);
    world.until("shown", |world| world.runtime.state.app().is_visible());
}

#[test]
fn closing_a_toplevel_launcher_with_no_engine_ends_it_without_an_error() {
    let mut world = World::alone_on(AppFlags::default(), Backing::Toplevel);
    close_the_window(&mut world);
    assert!(world.compositor.overlay().quit);
    assert_eq!(world.runtime.state.failure(), None);
}

#[test]
fn a_layer_surface_that_goes_from_a_launcher_with_no_engine_is_an_error() {
    let mut world = World::alone(AppFlags::default());
    close_the_window(&mut world);
    assert!(world.compositor.overlay().quit);
    assert!(world.runtime.state.failure().is_some());
}

/// Where the card's scrollable is, after the frames a request takes.
fn offset(world: &mut World) -> f64 {
    settle(world);
    world
        .runtime
        .scroll_offset_f64("results")
        .expect("the card scrolls")
        .1
}

fn pressed_to(world: &mut World, key: Key) -> f64 {
    press(world, key);
    offset(world)
}

/// The full output of a script, far longer than the card.
fn reading_a_long_output() -> World {
    let mut world = shown();
    world.runtime.state.send(Message::ScriptStarted {
        id: "long".into(),
        arguments: Vec::new(),
        result: Ok(Some(1)),
    });
    world.runtime.state.send(Message::ScriptPolled {
        session: 1,
        result: Ok(ScriptOutputState {
            output: (0..300).map(|line| format!("line {line}\n")).collect(),
            finished: true,
            exit_code: Some(0),
            elapsed_ms: 1,
        }),
    });
    world.redraw();
    world
}

#[test]
fn the_reading_keys_scroll_a_text_view_and_stop_at_both_ends() {
    let mut world = reading_a_long_output();
    let query = world.runtime.state.app().field().1.to_owned();
    assert_eq!(offset(&mut world), 0.0);
    assert_eq!(pressed_to(&mut world, Key::Up), 0.0, "stops at the top");
    assert_eq!(pressed_to(&mut world, Key::PageUp), 0.0, "stops at the top");

    let line = pressed_to(&mut world, Key::Down);
    assert!(line > 0.0, "Down moves down");
    assert_eq!(pressed_to(&mut world, Key::Up), 0.0, "Up moves back");
    let page = pressed_to(&mut world, Key::PageDown);
    assert!(page > line, "a page is more than a line: {page} {line}");
    assert_eq!(pressed_to(&mut world, Key::PageUp), 0.0);

    let end = pressed_to(&mut world, Key::End);
    assert!(end > page, "End goes past a page: {end}");
    assert_eq!(pressed_to(&mut world, Key::Down), end, "stops at the end");
    assert_eq!(
        pressed_to(&mut world, Key::PageDown),
        end,
        "stops at the end"
    );
    assert_eq!(pressed_to(&mut world, Key::Home), 0.0);
    assert_eq!(world.runtime.state.app().field().1, query);
}

fn in_the_settings() -> World {
    let mut world = shown();
    press(&mut world, Key::Text("settings".into()));
    world.until("the settings command", |world| {
        titles(world)
            .first()
            .is_some_and(|title| title.contains("Settings"))
    });
    press(&mut world, Key::Enter);
    world.until("the settings", |world| {
        matches!(
            world.runtime.state.app().view_model(),
            Some(ViewModel {
                body: ViewBody::Settings { .. },
                ..
            })
        )
    });
    // Short enough that the page is longer than the card.
    world.compositor.overlay().monitor = Some((800.0, 320.0));
    world
}

#[test]
fn the_reading_keys_scroll_a_settings_page_and_stop_at_both_ends() {
    let mut world = in_the_settings();
    assert_eq!(offset(&mut world), 0.0);
    assert_eq!(pressed_to(&mut world, Key::PageUp), 0.0, "stops at the top");
    let page = pressed_to(&mut world, Key::PageDown);
    assert!(page > 0.0, "PageDown moves down");
    assert_eq!(pressed_to(&mut world, Key::PageUp), 0.0);

    let end = pressed_to(&mut world, Key::End);
    assert!(end > 0.0, "End moves down");
    assert_eq!(
        pressed_to(&mut world, Key::PageDown),
        end,
        "stops at the end"
    );
    assert_eq!(pressed_to(&mut world, Key::Home), 0.0);
    assert_eq!(world.runtime.state.app().field().1, "");
}

#[test]
fn home_and_end_stay_the_fields_while_it_is_being_edited() {
    for mut world in [shown(), in_the_settings()] {
        press(&mut world, Key::Text("ab".into()));
        world.redraw();
        press(&mut world, Key::Home);
        press(&mut world, Key::Text("x".into()));
        world.runtime.state.read_field();
        assert_eq!(world.runtime.state.app().field().1, "xab");
        press(&mut world, Key::End);
        press(&mut world, Key::Text("y".into()));
        world.runtime.state.read_field();
        assert_eq!(world.runtime.state.app().field().1, "xaby");
    }
}

/// An extension's Detail view showing `markdown`.
fn reading_markdown(markdown: &str) -> World {
    let mut world = shown();
    show_markdown(&mut world, markdown);
    world
}

fn show_markdown(world: &mut World, markdown: &str) {
    world.runtime.state.send(Message::ExtensionCommandStarted {
        id: "readme".into(),
        title: "Readme".into(),
        result: Ok(ExtensionStart::View(1)),
    });
    world.runtime.state.send(Message::ExtensionViewLoaded {
        session: 1,
        result: Ok(ExtensionViewState {
            version: 1,
            view: Some(Box::new(View::Detail(Detail {
                markdown: Some(markdown.to_owned()),
                ..Detail::default()
            }))),
            depth: 1,
            ..ExtensionViewState::default()
        }),
    });
    world.redraw();
    settle(world);
}

/// What the text element keyed `key` shows.
fn shows(world: &World, key: &str) -> String {
    world
        .runtime
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(key) && !element.exiting)
        .and_then(|element| element.text)
        .unwrap_or_else(|| panic!("no text in {key}"))
}

#[test]
fn a_heading_is_taller_than_body_text_and_lists_and_code_are_marked_and_indented() {
    let world = reading_markdown(
        "# Title\n\n### Small\n\nBody\n\n- one\n  1. two\n\n```\nfirst\n    second\n```\n",
    );
    let [title, small, body] = ["block-0", "block-1", "block-2"].map(|key| rect(&world, key));
    assert!(
        title[3] > small[3] && small[3] >= body[3],
        "{title:?} {small:?} {body:?}"
    );
    assert!(title[3] > body[3], "{title:?} {body:?}");

    assert_eq!(shows(&world, "marker-3"), "•");
    assert_eq!(shows(&world, "marker-4"), "1.");
    let [outer, inner] = ["block-3", "block-4"].map(|key| rect(&world, key));
    assert!(outer[0] > body[0], "a list item is indented");
    assert!(inner[0] > outer[0], "a nested item is indented further");

    assert_eq!(shows(&world, "block-5"), "first");
    assert_eq!(shows(&world, "block-6"), "    second");
    // One filled box holds both lines, set in from the body text.
    let code = rect(&world, "code-5");
    let [first, second] = ["block-5", "block-6"].map(|key| rect(&world, key));
    assert!(first[0] > code[0] && code[0] >= body[0]);
    assert!(
        second[1] + second[3] <= code[1] + code[3],
        "{second:?} {code:?}"
    );
}

#[test]
fn code_in_a_list_is_indented_with_its_item_and_marked_when_it_opens_it() {
    let world = reading_markdown("Body\n\n- x\n\n  ```\n  inside\n  ```\n- ```\n  opens\n  ```\n");
    let [body, x] = ["block-0", "block-1"].map(|key| rect(&world, key));
    for (code, line) in [("code-2", "block-2"), ("code-3", "block-3")] {
        let [boxed, line] = [code, line].map(|key| rect(&world, key));
        assert!(boxed[0] > body[0], "{code} is inside the list");
        assert!((boxed[0] - x[0]).abs() < 0.5, "{boxed:?} {x:?}");
        assert!(line[0] > boxed[0]);
    }
    assert_eq!(shows(&world, "marker-3"), "•");
    let [marker, opened] = ["marker-3", "code-3"].map(|key| rect(&world, key));
    assert!(marker[0] < opened[0] && marker[1] < opened[1] + opened[3]);
    assert!(marker[1] >= opened[1], "{marker:?} {opened:?}");
}

#[test]
fn a_tab_in_code_is_drawn_as_spaces() {
    let world = reading_markdown("```\n\tone\nab\ttwo\n```\n");
    assert_eq!(shows(&world, "block-0"), "    one");
    assert_eq!(shows(&world, "block-1"), "ab  two");
}

/// What is painted inside the element keyed `key`, placed from its corner.
fn painted(world: &World, key: &str) -> Vec<String> {
    let [x, y, width, height] = rect(world, key);
    world
        .runtime
        .instances()
        .iter()
        .filter(|instance| {
            let [left, top, w, h] = instance.rect;
            let (cx, cy) = (left + w / 2.0, top + h / 2.0);
            // The element's own glyphs and lines, not the card behind it.
            w <= width + 8.0
                && h <= height + 8.0
                && (x..=x + width).contains(&cx)
                && (y..=y + height).contains(&cy)
        })
        .map(|instance| {
            let [left, top, w, h] = instance.rect;
            let placed = [left - x, top - y, w, h].map(|v| (v * 4.0).round() / 4.0);
            format!("{placed:?} {:?} {:?}", instance.fill, instance.uv)
        })
        .collect()
}

#[test]
fn a_styled_paragraph_draws_each_of_its_styles() {
    let plain = painted(&reading_markdown("some marked words"), "block-0");
    assert!(!plain.is_empty());
    for markdown in [
        "some *marked* words",
        "some **marked** words",
        "some ~~marked~~ words",
        "some `marked` words",
        "some [marked](https://example.com) words",
    ] {
        let world = reading_markdown(markdown);
        assert_eq!(shows(&world, "block-0"), "some marked words", "{markdown}");
        assert_ne!(painted(&world, "block-0"), plain, "{markdown}");
    }
}

#[test]
fn a_long_styled_paragraph_wraps_as_one_flow_of_text() {
    let markdown = "word **bold** *leaning* `code` [link](https://example.com) ".repeat(20);
    let world = reading_markdown(&format!("short\n\n{markdown}"));
    let [short, long] = ["block-0", "block-1"].map(|key| rect(&world, key));
    // One text element, several lines high and no wider than the others.
    assert_eq!(
        shows(&world, "block-1"),
        "word bold leaning code link ".repeat(20).trim_end()
    );
    assert!(long[3] > 2.5 * short[3], "{long:?} {short:?}");
    assert!((long[2] - short[2]).abs() < 0.5, "{long:?} {short:?}");
}

/// An engine that keeps the addresses it is asked to open.
#[derive(Debug, Default)]
struct Browser(std::sync::Mutex<Vec<String>>);

impl ApplicationBackend for Browser {
    fn search(&self, _: String) -> BackendFuture<'_, Vec<String>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn record_launch(&self, _: String) -> BackendFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }

    /// The view's next state never comes: the one sent stays up.
    fn extension_view(&self, _: u64, _: u64) -> BackendFuture<'_, ExtensionViewState> {
        Box::pin(std::future::pending())
    }

    fn open_url(&self, url: String) -> BackendFuture<'_, ()> {
        self.0.lock().expect("the addresses").push(url);
        // Refused, so the launcher stays up to be typed into.
        Box::pin(async { Err("no browser".to_owned()) })
    }
}

#[test]
fn pressing_a_link_delivers_its_address_and_leaves_the_keys_with_the_launcher() {
    let browser = std::sync::Arc::new(Browser::default());
    let mut world = World::alone(AppFlags {
        backend: Some(browser.clone()),
        ..AppFlags::default()
    });
    world.compositor.catch_up(&mut world.runtime.state);
    show_markdown(
        &mut world,
        "- read [the **whole** guide](https://example.com/guide) first",
    );

    let (x, y) = world
        .runtime
        .find("https://example.com/guide")
        .expect("the link is drawn");
    click(&mut world, x, y, PointerButton::Primary);
    world.until("the address", |_| {
        !browser.0.lock().expect("them").is_empty()
    });
    assert_eq!(
        *browser.0.lock().expect("the addresses"),
        ["https://example.com/guide"]
    );

    press(&mut world, Key::Escape);
    world.until("the root again", |world| {
        world.runtime.state.app().root_body().is_some()
    });
}

/// The element with `key`.
fn element(world: &World, key: &str) -> ElementInfo {
    world
        .runtime
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(key) && !element.exiting)
        .unwrap_or_else(|| panic!("no {key}"))
}

fn same_color(drawn: rune::Color, expected: Rgb) -> bool {
    [
        (drawn.r, expected.r),
        (drawn.g, expected.g),
        (drawn.b, expected.b),
    ]
    .into_iter()
    .all(|(drawn, expected)| (drawn * 255.0 - f32::from(expected)).abs() < 0.5)
}

/// A family that is installed and is not Rune's sans, which is what a family
/// it cannot find is drawn in.
fn installed_family() -> &'static str {
    let mut fonts = fontdb::Database::new();
    fonts.load_system_fonts();
    ["DejaVu Sans", "Liberation Sans", "Droid Sans"]
        .into_iter()
        .find(|name| {
            fonts
                .faces()
                .any(|face| face.families.iter().any(|(family, _)| family == name))
        })
        .expect("this test needs DejaVu Sans, Liberation Sans or Droid Sans installed")
}

#[test]
fn a_font_preview_draws_every_specimen_line_in_its_family_size_weight_and_slant() {
    let family = installed_family();
    let mut world = shown();
    world.runtime.state.send(Message::FontSpecimenLoaded {
        name: family.into(),
        family: family.into(),
        result: Ok("# Large\n\nPlain\n\n**Heavy**\n\n*Leaning*\n\n---\n\nAfter\n".into()),
    });
    world.redraw();
    settle(&mut world);
    let palette = world.runtime.state.app().card_palette();

    let title = element(&world, "specimen-title");
    assert!(title.text.as_deref().is_some_and(|t| t.ends_with(family)));
    assert_eq!(
        title.text_style.as_ref().map(|style| style.size),
        Some(12.0)
    );
    assert!(
        title
            .text_color
            .is_some_and(|c| same_color(c, palette.muted))
    );

    let expected = [
        ("Large", (28.0, 400.0, false)),
        ("Plain", (16.0, 400.0, false)),
        ("Heavy", (16.0, 700.0, false)),
        ("Leaning", (16.0, 400.0, true)),
    ];
    let mut below = title.rect[1] + title.rect[3];
    for (position, (sample, style)) in expected.into_iter().enumerate() {
        let line = element(&world, &format!("specimen-{position}"));
        assert_eq!(line.text.as_deref(), Some(sample));
        assert!(line.text_color.is_some_and(|c| same_color(c, palette.text)));
        let drawn = line.text_style.expect("a text style");
        assert_eq!((drawn.size, drawn.weight, drawn.italic), style, "{sample}");
        assert_eq!(drawn.family.as_deref(), Some(family), "{sample}");
        assert!(line.rect[1] >= below, "{sample} comes after the line above");
        below = line.rect[1] + line.rect[3];
    }
    let rule = element(&world, "specimen-4");
    assert!(rule.rect[1] >= below && rule.rect[3] == 1.0, "{rule:?}");
    assert!(same_color(rule.fill, palette.border));
    assert_eq!(shows(&world, "specimen-5"), "After");
    assert!(element(&world, "results").scroll_axes[1], "it scrolls");
}

#[test]
fn a_theme_with_swatches_draws_eight_round_dots_at_the_right_of_its_row() {
    let themes = tempfile::tempdir().expect("a theme directory");
    std::fs::write(
        themes.path().join("paper-dots.toml"),
        "[meta]\nname = \"Paper Dots\"\ndescription = \"Plain\"\nvariant = \"light\"\n",
    )
    .expect("a theme file");
    let mut world = World::alone(AppFlags {
        theme_dirs: vec![themes.path().to_path_buf()],
        ..AppFlags::default()
    });
    press(&mut world, Key::Text("set theme".into()));
    world.until("the theme command", |world| {
        titles(world)
            .first()
            .is_some_and(|title| title.contains("Theme"))
    });
    press(&mut world, Key::Enter);
    press(&mut world, Key::Text("paper dots".into()));
    world.until("the theme", |world| {
        matches!(
            world.runtime.state.app().view_model(),
            Some(ViewModel {
                body: ViewBody::Rows { ref items, .. },
                ..
            }) if items.len() == 1
        )
    });
    settle(&mut world);

    let Some(ViewBody::Rows { art, .. }) = world
        .runtime
        .state
        .app()
        .view_model()
        .map(|model| model.body)
    else {
        panic!("expected rows");
    };
    let swatches = art[0].swatches.expect("the theme's swatches");
    let heading = art[0].heading.clone().expect("a section heading");
    let row = rect(&world, SELECTED);
    assert!(
        world.runtime.elements().iter().any(|element| {
            element.text.as_deref() == Some(heading.as_str()) && element.rect[1] < row[1]
        }),
        "{heading} is over the row"
    );
    let mut right_of = row[0] + row[2] / 2.0;
    for (dot, swatch) in swatches.into_iter().enumerate() {
        let element = element(&world, &format!("swatch-0-{dot}"));
        assert!(same_color(element.fill, swatch), "{element:?}");
        let [x, y, width, height] = element.rect;
        assert_eq!((width, height, element.radius), (10.0, 10.0, 5.0));
        assert!(x >= right_of && x + width <= row[0] + row[2], "{element:?}");
        assert!(y >= row[1] && y + height <= row[1] + row[3]);
        right_of = x + width;
    }
    assert!(row[0] + row[2] - right_of <= 20.0, "at the right edge");
}

/// A dmenu list of one file, whose quick look is the file's text.
fn previewing(world: &mut World, name: &str, text: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a directory");
    let file = dir.path().join(name);
    std::fs::write(&file, text).expect("the file");
    world.runtime.state.command(UiCommand::Dmenu(5));
    world.until("the window", |world| world.runtime.state.app().is_visible());
    world.runtime.state.send(Message::DmenuLoaded {
        token: 5,
        result: Ok(DmenuList {
            content: file.to_string_lossy().into_owned(),
            ..DmenuList::default()
        }),
    });
    settle(world);
    dir
}

#[test]
fn a_text_preview_is_monospace_with_its_blank_lines_indentation_and_wrapping() {
    let mut world = World::driven(AppFlags::default(), true);
    let long = "x".repeat(400);
    let text = format!("one\r\n\r\n\r\n\r\n\tindented\r\niiiiiiiiii\nMMMMMMMMMM\n{long}\n");
    let _dir = previewing(&mut world, "notes.txt", &text);

    let drawn = shows(&world, PREVIEW_TEXT);
    assert_eq!(
        drawn,
        format!("one\n\n\n\n    indented\niiiiiiiiii\nMMMMMMMMMM\n{long}\n")
    );
    let preview = element(&world, PREVIEW_TEXT);
    let style = preview.text_style.expect("a text style");
    let family = style.family.expect("a resolved family");
    let mut fonts = fontdb::Database::new();
    fonts.load_system_fonts();
    assert!(
        fonts
            .faces()
            .any(|face| face.monospaced && face.families.iter().any(|(name, _)| *name == family)),
        "{family} is not monospace"
    );
    assert_eq!(style.size, 12.0);
    let [_, _, width, height] = preview.rect;
    let pane = element(&world, DETAIL).rect;
    assert!(width <= pane[2], "{width} in {pane:?}");
    // Eight lines as written, and more for the one that wraps.
    assert!(height > 12.0 * 10.0, "{height}");
    assert!(world.runtime.find("block-0").is_none());
}

#[test]
fn a_translucent_card_asks_for_its_own_rectangle_and_an_opaque_one_for_none() {
    let tinted = |tint| {
        let mut world = World::alone(AppFlags {
            appearance_preset: compass_ui::preset::resolve(None, None, Some(tint)),
            ..AppFlags::default()
        });
        world.compositor.catch_up(&mut world.runtime.state);
        world.redraw();
        world
    };

    // Rune snaps the region to whole pixels.
    let asks_for_the_card = |world: &World| {
        let asked = world.runtime.system_materials();
        assert_eq!(asked.len(), 1, "{asked:?}");
        let card = rect(world, CARD);
        assert!(
            asked[0]
                .rect
                .iter()
                .zip(card)
                .all(|(asked, card)| (asked - card).abs() <= 0.5),
            "{:?} is not {card:?}",
            asked[0].rect
        );
    };
    let mut world = tinted(true);
    asks_for_the_card(&world);
    assert!(element(&world, CARD).fill.a < 1.0);
    // It follows the card as its rows change its size.
    let before = rect(&world, CARD);
    press(&mut world, Key::Text("reload".into()));
    world.until("matching rows", |world| !titles(world).is_empty());
    settle(&mut world);
    assert_ne!(rect(&world, CARD), before);
    asks_for_the_card(&world);

    let world = tinted(false);
    assert!(world.runtime.system_materials().is_empty());
    assert_eq!(element(&world, CARD).fill.a, 1.0);
}

const LOGO: &str = "http://127.0.0.1:1/logo.png";

#[test]
fn whatever_an_image_opens_in_an_item_it_has_the_marker_beside_it_once_it_is_drawn() {
    let dir = tempfile::tempdir().expect("a directory");
    let path = png(&dir, "logo.png", 40, 20);
    let quoted = format!("> ![]({LOGO})");
    let plain = format!("![]({LOGO})");
    // Each item's image, what follows it, and the key of what follows.
    for (first, rest, key) in [
        (&quoted, "text", "block-0"),
        (&quoted, "***", "rule-0"),
        (&plain, "***", "rule-0"),
        (&plain, "| a |\n   |---|\n   | b |", "table-0"),
        (&plain, "> q", "quote-bar-0"),
        (&plain, "```\n   code\n   ```", "code-0"),
        (&plain, "> ![]({LOGO})\n\n   text", "image-1"),
    ] {
        let rest = rest.replace("{LOGO}", LOGO);
        // Shown outside the list too, so that it is asked for.
        let markdown = format!("1. {first}\n\n   {rest}\n\nend\n\n![]({LOGO})\n");
        let mut world = reading_markdown(&markdown);
        // Not fetched yet: the marker is beside what is drawn.
        let marker = marker_rect(&world, "1.");
        if key != "image-1" {
            assert!(
                beside(marker, rect(&world, key)) || key == "code-0",
                "{markdown:?}"
            );
        }
        let image = arrive(&mut world, LOGO, path.clone(), "image-0");
        let marker = marker_rect(&world, "1.");
        assert!(beside(marker, image), "{markdown:?} {marker:?} {image:?}");
        assert_eq!(markers(&world, "1."), 1, "{markdown:?}");
        assert!(rect(&world, key)[1] >= image[1] + image[3], "{markdown:?}");
    }
}

#[test]
fn a_quote_nested_without_end_is_drawn_to_a_depth_and_keeps_its_text() {
    // The stack of the launcher's main thread, not a test thread's quarter of
    // it: Iced's parser, which the shared state runs, recurses on depth too.
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(draw_very_deep_quotes)
        .expect("a thread")
        .join()
        .expect("the quotes are drawn");
}

fn draw_very_deep_quotes() {
    for markdown in [
        format!("{} deep", ">".repeat(20_000)),
        format!("{}deep", "> - ".repeat(2_000)),
    ] {
        let world = reading_markdown(&markdown);
        let shown = world.runtime.elements();
        assert!(
            shown
                .iter()
                .any(|element| element.text.as_deref() == Some("deep")),
            "the deepest text is drawn"
        );
        let bars = shown
            .iter()
            .filter(|element| {
                let key = element.key.as_deref();
                key.is_some_and(|key| key.starts_with("quote-bar-"))
            })
            .count();
        assert_eq!(bars, MAX_QUOTE_DEPTH);
    }
}

/// A PNG file of `width` by `height` in `dir`.
fn png(dir: &tempfile::TempDir, name: &str, width: u32, height: u32) -> std::path::PathBuf {
    let path = dir.path().join(name);
    image::RgbaImage::from_pixel(width, height, image::Rgba([200, 40, 40, 255]))
        .save(&path)
        .expect("the image is written");
    path
}

/// Has the image at `url` arrive in `path`, and waits for it to be drawn in
/// the element `key` with no key pressed.
fn arrive(world: &mut World, url: &str, path: std::path::PathBuf, key: &str) -> [f32; 4] {
    world.runtime.state.send(Message::ExtensionImageFetched {
        url: url.to_owned(),
        result: Ok(path),
    });
    world.redraw();
    world.until("the image", |world| drawn(world, key));
    settle(world);
    rect(world, key)
}

fn drawn(world: &World, key: &str) -> bool {
    world
        .runtime
        .elements()
        .iter()
        .any(|element| element.key.as_deref() == Some(key) && !element.exiting)
}

#[test]
fn a_fetched_image_is_drawn_in_its_place_no_wider_than_the_pane() {
    let dir = tempfile::tempdir().expect("a directory");
    let mut world = reading_markdown(&format!("before\n\n![a wide one]({LOGO})\n\nafter"));
    let [x, _, width, _] = rect(&world, "block-0");

    let image = arrive(
        &mut world,
        LOGO,
        png(&dir, "wide.png", 1600, 400),
        "image-0",
    );
    assert!(image[2] <= width + 0.5, "{image:?} in {width}");
    assert!(image[2] > width * 0.9, "{image:?} in {width}");
    assert!((image[2] / image[3] - 4.0).abs() < 0.05, "{image:?}");
    assert!(image[0] >= x - 0.5);
    let [before, after] = ["block-0", "block-2"].map(|key| rect(&world, key));
    assert!(
        before[1] + before[3] <= image[1] + 0.5,
        "{before:?} {image:?}"
    );
    assert!(image[1] + image[3] <= after[1] + 0.5, "{image:?} {after:?}");
    assert!(
        !drawn(&world, "block-1"),
        "the alternative text is replaced"
    );
}

#[test]
fn a_small_raster_keeps_its_size_and_a_vector_fills_the_pane() {
    let dir = tempfile::tempdir().expect("a directory");
    let vector = "http://127.0.0.1:1/mark.svg";
    let mut world = reading_markdown(&format!("![]({LOGO})\n\n![]({vector})\n\nafter"));

    let small = arrive(&mut world, LOGO, png(&dir, "small.png", 40, 20), "image-0");
    assert_eq!((small[2], small[3]), (40.0, 20.0));

    let svg = dir.path().join("mark.svg");
    std::fs::write(
        &svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="#0a0"/></svg>"##,
    )
    .expect("the image is written");
    let wide = arrive(&mut world, vector, svg, "image-1");
    let after = rect(&world, "block-0");
    assert!((wide[2] - after[2]).abs() < 0.5, "{wide:?} {after:?}");
    assert!((wide[2] / wide[3] - 2.0).abs() < 0.05, "{wide:?}");
}

#[test]
fn an_image_not_fetched_or_not_drawable_shows_its_alternative_text() {
    let dir = tempfile::tempdir().expect("a directory");
    let markdown = format!("see ![the logo]({LOGO}) here");
    let mut world = reading_markdown(&markdown);
    assert_eq!(shows(&world, "block-0"), "see the logo here");
    assert!(!drawn(&world, "image-0"));

    let broken = dir.path().join("broken.png");
    std::fs::write(&broken, "not an image").expect("the file");
    world.runtime.state.send(Message::ExtensionImageFetched {
        url: LOGO.to_owned(),
        result: Ok(broken),
    });
    world.redraw();
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        world.deliver();
    }
    world.redraw();
    assert_eq!(shows(&world, "block-0"), "see the logo here");
    assert!(!drawn(&world, "image-0"));
}

#[test]
fn an_image_that_arrives_later_replaces_its_words_and_the_links_around_it_work() {
    let dir = tempfile::tempdir().expect("a directory");
    let browser = std::sync::Arc::new(Browser::default());
    let mut world = World::alone(AppFlags {
        backend: Some(browser.clone()),
        ..AppFlags::default()
    });
    world.compositor.catch_up(&mut world.runtime.state);
    show_markdown(
        &mut world,
        // The fetcher does not look inside list items, so the address is also
        // written outside one.
        &format!("![]({LOGO})\n\n- **see** ![the logo]({LOGO}) [there](https://example.com/after)"),
    );
    assert_eq!(shows(&world, "block-0"), "see the logo there");

    let image = arrive(&mut world, LOGO, png(&dir, "logo.png", 60, 30), "image-1");
    assert_eq!(shows(&world, "block-0"), "see");
    assert_eq!(shows(&world, "block-0-1"), "there");
    assert_eq!(shows(&world, "marker-0"), "•");
    let [first, last] = ["block-0", "block-0-1"].map(|key| rect(&world, key));
    assert!(first[1] + first[3] <= image[1] + 0.5, "{first:?} {image:?}");
    assert!(image[1] + image[3] <= last[1] + 0.5, "{image:?} {last:?}");

    let (x, y) = world
        .runtime
        .find("https://example.com/after")
        .expect("the link is drawn");
    click(&mut world, x, y, PointerButton::Primary);
    world.until("the address", |_| {
        !browser.0.lock().expect("them").is_empty()
    });
    assert_eq!(
        *browser.0.lock().expect("the addresses"),
        ["https://example.com/after"]
    );
}

#[test]
fn a_store_screenshot_is_drawn_under_the_readme() {
    let dir = tempfile::tempdir().expect("a directory");
    let shot = "http://127.0.0.1:1/shot.png";
    let mut world = shown();
    press(&mut world, Key::Text("raycast store".into()));
    world.until("the store command", |world| {
        titles(world)
            .first()
            .is_some_and(|title| title.contains("Store"))
    });
    press(&mut world, Key::Enter);
    // The store's introduction comes first.
    press(&mut world, Key::Enter);
    world
        .runtime
        .state
        .send(Message::StoreDetailLoaded(Ok(StoreDetail {
            row: StoreRow {
                title: "Thing".into(),
                ..StoreRow::default()
            },
            markdown: "the readme".into(),
            screenshots: vec![shot.into()],
            ..StoreDetail::default()
        })));
    world.redraw();
    settle(&mut world);
    assert_eq!(shows(&world, "block-0"), "the readme");
    assert!(!drawn(&world, "screenshot-0"));

    let image = arrive(
        &mut world,
        shot,
        png(&dir, "shot.png", 200, 100),
        "screenshot-0",
    );
    let readme = rect(&world, "block-0");
    assert!((image[2] - readme[2]).abs() < 0.5, "{image:?} {readme:?}");
    assert!((image[2] / image[3] - 2.0).abs() < 0.05, "{image:?}");
    assert!(
        readme[1] + readme[3] <= image[1] + 0.5,
        "{readme:?} {image:?}"
    );
}

#[test]
fn a_raster_decoded_smaller_than_it_is_keeps_its_own_width() {
    let dir = tempfile::tempdir().expect("a directory");
    let mut world = reading_markdown(&format!("![]({LOGO})"));
    // Taller than the side it is decoded at, and narrower than the pane.
    let tall = arrive(
        &mut world,
        LOGO,
        png(&dir, "tall.png", 600, 4096),
        "image-0",
    );
    assert!((tall[2] - 600.0).abs() < 1.0, "{tall:?}");
}

#[test]
fn a_quote_is_indented_and_barred_and_a_nested_one_further() {
    let world = reading_markdown("plain\n\n> quoted\n>\n> - item\n>\n> > deeper\n\nafter");
    let [plain, quoted, deeper, after] =
        ["block-0", "block-1", "block-3", "block-4"].map(|key| rect(&world, key));
    assert!(quoted[0] > plain[0] + 8.0, "{plain:?} {quoted:?}");
    assert!(deeper[0] > quoted[0] + 8.0, "{quoted:?} {deeper:?}");
    assert!((after[0] - plain[0]).abs() < 0.5, "{plain:?} {after:?}");
    // The outer bar runs beside all that is quoted, the inner beside its own.
    let [outer, inner] = ["quote-bar-0", "quote-bar-1"].map(|key| rect(&world, key));
    assert!(outer[0] + outer[2] <= quoted[0], "{outer:?} {quoted:?}");
    assert!(outer[1] <= quoted[1] + 0.5, "{outer:?} {quoted:?}");
    assert!(
        outer[1] + outer[3] >= deeper[1] + deeper[3] - 0.5,
        "{outer:?} {deeper:?}"
    );
    assert!(inner[0] > outer[0], "{outer:?} {inner:?}");
    assert!((inner[3] - deeper[3]).abs() < 0.5, "{inner:?} {deeper:?}");
    assert!(!painted(&world, "quote-bar-0").is_empty());
}

#[test]
fn a_rule_is_drawn_as_a_thin_line_across_the_pane() {
    let world = reading_markdown("above\n\n---\n\nbelow");
    let [above, rule, below] = ["block-0", "rule-0", "block-1"].map(|key| rect(&world, key));
    assert!(rule[3] > 0.0 && rule[3] <= 1.5, "{rule:?}");
    assert!((rule[2] - above[2]).abs() < 0.5, "{above:?} {rule:?}");
    assert!(above[1] + above[3] <= rule[1] + 0.5, "{above:?} {rule:?}");
    assert!(rule[1] + rule[3] <= below[1] + 0.5, "{rule:?} {below:?}");
    assert!(!painted(&world, "rule-0").is_empty());

    let alone = reading_markdown("***");
    assert!(drawn(&alone, "rule-0"));
}

#[test]
fn a_tables_columns_line_up_across_rows_and_its_cells_wrap() {
    let long = "many words that cannot fit on one line ".repeat(8);
    let world = reading_markdown(&format!(
        "before\n\n| Name | Count | Notes |\n|:--|--:|---|\n| a | 1 | {long} |\n|  | 22222 |\n\nafter"
    ));
    let pane = rect(&world, "block-0");
    for column in 0..3 {
        let [head, first, second] =
            [0, 1, 2].map(|row| rect(&world, &format!("cell-0-{row}-{column}")));
        for cell in [first, second] {
            assert!((cell[0] - head[0]).abs() < 0.5, "{head:?} {cell:?}");
            assert!((cell[2] - head[2]).abs() < 0.5, "{head:?} {cell:?}");
        }
        assert!(head[1] + head[3] <= first[1] + 0.5, "{head:?} {first:?}");
        assert!(head[0] + head[2] <= pane[0] + pane[2] + 0.5, "{head:?}");
    }
    let [short, wrapped] = ["cell-0-0-2", "cell-0-1-2"].map(|key| rect(&world, key));
    assert!(wrapped[3] > 2.0 * short[3], "{short:?} {wrapped:?}");
    // The header is set apart, and the rows are not drawn again as lines.
    assert!(drawn(&world, "table-header-0"));
    assert!(!drawn(&world, "block-1"));
    assert_eq!(shows(&world, "block-4"), "after");
}

#[test]
fn a_tables_columns_are_aligned_as_the_markdown_says() {
    let world =
        reading_markdown("| wwwwwwwwww | wwwwwwwwww | wwwwwwwwww |\n|:--|:-:|--:|\n|i|i|i|");
    // Where the glyph of the one letter starts in its cell.
    let [left, middle, right] = [0, 1, 2].map(|column| {
        let key = format!("cell-0-1-{column}");
        let [x, y, width, height] = rect(&world, &key);
        world
            .runtime
            .instances()
            .iter()
            .filter_map(|instance| {
                let [at, top, w, h] = instance.rect;
                let inside = w < width / 2.0
                    && h <= height
                    && (x..x + width).contains(&(at + w / 2.0))
                    && (y..y + height).contains(&(top + h / 2.0));
                inside.then_some((at - x) / width)
            })
            .next()
            .expect("a glyph")
    });
    assert!(left < 0.25, "{left}");
    assert!((0.3..0.7).contains(&middle), "{middle}");
    assert!(right > 0.65, "{right}");
}

#[test]
fn a_link_in_a_quoted_table_cell_still_opens() {
    let browser = std::sync::Arc::new(Browser::default());
    let mut world = World::alone(AppFlags {
        backend: Some(browser.clone()),
        ..AppFlags::default()
    });
    world.compositor.catch_up(&mut world.runtime.state);
    show_markdown(
        &mut world,
        "> | a | b |\n> |---|---|\n> | x | see [the **guide**](https://example.com/cell) |",
    );

    let (x, y) = world
        .runtime
        .find("https://example.com/cell")
        .expect("the link is drawn");
    click(&mut world, x, y, PointerButton::Primary);
    world.until("the address", |_| {
        !browser.0.lock().expect("them").is_empty()
    });
    assert_eq!(
        *browser.0.lock().expect("the addresses"),
        ["https://example.com/cell"]
    );
}

/// How many elements are keyed `marker-…` and show `said`.
fn markers(world: &World, said: &str) -> usize {
    world
        .runtime
        .elements()
        .iter()
        .filter(|element| {
            let keyed = element.key.as_deref();
            keyed.is_some_and(|key| key.starts_with("marker-"))
                && !element.exiting
                && element.text.as_deref() == Some(said)
        })
        .count()
}

/// Where the first marker showing `said` is.
fn marker_rect(world: &World, said: &str) -> [f32; 4] {
    let key = world
        .runtime
        .elements()
        .into_iter()
        .filter(|element| !element.exiting && element.text.as_deref() == Some(said))
        .filter_map(|element| element.key)
        .find(|key| key.starts_with("marker-"))
        .unwrap_or_else(|| panic!("no marker {said}"));
    rect(world, &key)
}

/// Whether two elements' tops are level.
fn beside(marker: [f32; 4], element: [f32; 4]) -> bool {
    (marker[1] - element[1]).abs() < 1.0
}

#[test]
fn a_quote_in_a_list_item_is_barred_inside_the_item() {
    let world = reading_markdown("- item\n\n  > note\n\n  after");
    let [item, note, after] = ["block-0", "block-1", "block-2"].map(|key| rect(&world, key));
    let bar = rect(&world, "quote-bar-0");
    assert!((bar[0] - item[0]).abs() < 0.5, "{bar:?} {item:?}");
    assert!(note[0] > item[0] + 8.0, "{note:?} {item:?}");
    assert!((after[0] - item[0]).abs() < 0.5, "{after:?} {item:?}");
    assert_eq!(markers(&world, "•"), 1);
}

#[test]
fn an_item_opening_a_quote_is_marked_outside_its_bar_and_a_quoted_item_inside() {
    let item = reading_markdown("- > q");
    let quote = reading_markdown("> - q");
    let bar = rect(&item, "quote-bar-0");
    let marker = marker_rect(&item, "•");
    assert!(marker[0] + marker[2] <= bar[0] + 0.5, "{marker:?} {bar:?}");
    assert!(beside(marker, rect(&item, "block-0")));
    let bar = rect(&quote, "quote-bar-0");
    let marker = marker_rect(&quote, "•");
    assert!(bar[0] + bar[2] <= marker[0] + 0.5, "{bar:?} {marker:?}");

    // A quote in a nested item, with a list of its own.
    let world = reading_markdown("- a\n  - > > - b\n");
    let bar = rect(&world, "quote-bar-0");
    let [outer, deep] = ["block-0", "block-2"].map(|key| rect(&world, key));
    assert!(bar[0] > outer[0], "{bar:?} {outer:?}");
    assert!(deep[0] > rect(&world, "quote-bar-1")[0], "{deep:?}");
    assert_eq!(markers(&world, "•"), 3);
}

#[test]
fn a_rule_or_a_table_that_opens_an_item_has_its_marker_beside_it() {
    let empty = "|  |  |\n   |---|---|\n   |  |  |";
    let full = "| a |\n   |---|\n   | b |";
    for (first, key) in [
        ("***", "rule-0"),
        (empty, "table-0"),
        (full, "table-0"),
        ("> ***", "rule-0"),
        ("***\n\n   text", "rule-0"),
        ("***\n   - nested", "rule-0"),
    ] {
        let world = reading_markdown(&format!("1. {first}\n2. next"));
        let marker = marker_rect(&world, "1.");
        let element = rect(&world, key);
        assert!(beside(marker, element), "{first:?} {marker:?} {element:?}");
        assert!(marker[0] + marker[2] <= element[0] + 0.5, "{first:?}");
        assert_eq!(markers(&world, "1."), 1, "{first:?}");
        // No line is left between the element and what follows it.
        if !first.contains("text") && !first.contains("nested") {
            let next = marker_rect(&world, "2.");
            let gap = next[1] - (element[1] + element[3]).max(marker[1] + marker[3]);
            assert!(gap < marker[3], "{first:?} {element:?} {next:?}");
        }
    }
}

#[test]
fn an_image_in_a_table_cell_is_drawn_under_its_table_with_its_quote_and_indent() {
    let dir = tempfile::tempdir().expect("a directory");
    let table = format!("| a |\n|---|\n| ![logo]({LOGO}) |");

    // Only in a cell, it is not asked for, and its words stay in the cell.
    let mut world = reading_markdown(&table);
    world.runtime.state.send(Message::ExtensionImageFetched {
        url: LOGO.to_owned(),
        result: Ok(png(&dir, "cell.png", 40, 20)),
    });
    world.redraw();
    settle(&mut world);
    assert!(!drawn(&world, "image-0"));

    // Shown outside a table too, it is drawn for both.
    let indented = table.replace('\n', "\n  ");
    let mut world = reading_markdown(&format!(
        "![]({LOGO})\n\n- item\n\n  {indented}\n\n> {}",
        table.replace('\n', "\n> ")
    ));
    arrive(&mut world, LOGO, png(&dir, "logo.png", 40, 20), "image-1");
    for (table, image) in [("table-0", "image-1"), ("table-1", "image-2")] {
        let [table, image] = [table, image].map(|key| rect(&world, key));
        assert!((image[0] - table[0]).abs() < 0.5, "{image:?} {table:?}");
        assert!(table[1] + table[3] <= image[1] + 0.5, "{image:?} {table:?}");
    }
}

#[test]
fn an_image_standing_alone_in_a_list_item_keeps_the_items_indent_and_marker() {
    let dir = tempfile::tempdir().expect("a directory");
    let mut world = reading_markdown(&format!(
        "![]({LOGO})\n\n- item\n\n  ![]({LOGO})\n\nafter\n\n1. > ![]({LOGO})\n"
    ));
    let image = arrive(&mut world, LOGO, png(&dir, "logo.png", 40, 20), "image-2");
    let item = rect(&world, "block-0");
    let first = rect(&world, "image-1");
    assert!((first[0] - item[0]).abs() < 0.5, "{first:?} {item:?}");
    let marker = marker_rect(&world, "1.");
    let bar = rect(&world, "quote-bar-0");
    assert!(beside(marker, image), "{marker:?} {image:?}");
    assert!(marker[0] + marker[2] <= bar[0] + 0.5, "{marker:?} {bar:?}");
    assert_eq!(markers(&world, "1."), 1);
}

#[test]
fn a_highlighted_code_block_draws_its_keywords_apart_from_its_names() {
    use compass_ui::highlight::{FILL, highlight};

    let code = "fn answer() {}";
    let runs = highlight(&[code], "rust");
    let colour_of = |word: &str| {
        let run = runs[0].iter().find(|run| run.text.contains(word));
        run.and_then(|run| run.color).expect("coloured")
    };
    let (keyword, name) = (colour_of("fn"), colour_of("answer"));
    assert_ne!(keyword, name);
    let glyphs = |world: &World, expected: Rgb| {
        let [x, y, width, height] = rect(world, "block-0");
        world
            .runtime
            .instances()
            .iter()
            .filter(|instance| {
                let [left, top, w, h] = instance.rect;
                (x..x + width).contains(&(left + w / 2.0))
                    && (y..y + height).contains(&(top + h / 2.0))
                    && {
                        let [r, g, b, a] = instance.fill;
                        same_color(rune::Color { r, g, b, a }, expected)
                    }
            })
            .count()
    };

    // Iced's box, as Rune takes a colour: linear.
    let filled = rune::Color::srgb_u8(FILL.r, FILL.g, FILL.b);
    // In a list item and a quote as on its own.
    for markdown in [
        format!("```rust\n{code}\n```\n"),
        format!("- ```rust\n  {code}\n  ```\n"),
        format!("> ```rust\n> {code}\n> ```\n"),
    ] {
        let world = reading_markdown(&markdown);
        assert_eq!(shows(&world, "block-0"), code, "{markdown}");
        assert!(glyphs(&world, keyword) > 0, "{markdown}");
        assert!(glyphs(&world, name) > 0, "{markdown}");
        assert_eq!(element(&world, "code-0").fill, filled, "{markdown}");
    }

    let plain = reading_markdown(&format!("```nothing-known\n{code}\n```\n"));
    assert_eq!(glyphs(&plain, keyword), 0);
    assert_ne!(element(&plain, "code-0").fill, filled);
}

#[test]
fn a_highlighted_block_keeps_its_blank_lines_indentation_and_tabs() {
    let world = reading_markdown("```rust\nfn a() {\n\n\tlet b = 1;\n}\n```\n");
    assert_eq!(shows(&world, "block-0"), "fn a() {");
    assert_eq!(shows(&world, "block-1"), "\n    let b = 1;");
    assert_eq!(shows(&world, "block-2"), "}");
}
