//! Pixels painted by Rune's CPU renderer, measured against Rune's layout.

mod support;

use compass_ui::design::{Appearance, Rgb};
use compass_ui::{AppFlags, RootBody};
use compass_ui_rune::window::{CARD, SELECTED};
use rune::compose::CpuFrame;
use rune::render::cpu_boot::CpuPainter;
use rune::runtime::ElementInfo;
use rune::{Key, KeyEvent, Mods};
use support::{OUTPUT, World};

const TOLERANCE: i16 = 8;

struct Frame {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Frame {
    fn pixel(&self, x: u32, y: u32) -> [u8; 3] {
        let index = ((y * self.width + x) * 4) as usize;
        [self.rgba[index], self.rgba[index + 1], self.rgba[index + 2]]
    }

    fn matches(pixel: [u8; 3], colour: Rgb) -> bool {
        let channel = |value: u8| {
            let linear = f32::from(value) / 255.0;
            let encoded = if linear <= 0.003_130_8 {
                linear * 12.92
            } else {
                1.055 * linear.powf(1.0 / 2.4) - 0.055
            };
            (encoded * 255.0).round() as u8
        };
        [
            (pixel[0], channel(colour.r)),
            (pixel[1], channel(colour.g)),
            (pixel[2], channel(colour.b)),
        ]
        .into_iter()
        .all(|(actual, expected)| (i16::from(actual) - i16::from(expected)).abs() <= TOLERANCE)
    }

    fn share(&self, rect: [f32; 4], colour: Rgb) -> f32 {
        let x0 = rect[0].floor().max(0.0) as u32;
        let y0 = rect[1].floor().max(0.0) as u32;
        let x1 = (rect[0] + rect[2]).ceil().min(self.width as f32) as u32;
        let y1 = (rect[1] + rect[3]).ceil().min(self.height as f32) as u32;
        let (mut matching, mut total) = (0_u32, 0_u32);
        for y in y0..y1 {
            for x in x0..x1 {
                total += 1;
                if Self::matches(self.pixel(x, y), colour) {
                    matching += 1;
                }
            }
        }
        if total == 0 {
            0.0
        } else {
            matching as f32 / total as f32
        }
    }

    fn whole(&self) -> [f32; 4] {
        [0.0, 0.0, self.width as f32, self.height as f32]
    }
}

fn launcher(appearance: Appearance) -> World {
    let mut world = World::alone(AppFlags {
        appearance,
        ..AppFlags::default()
    });
    world.runtime.key(KeyEvent {
        key: Key::Text("s".into()),
        mods: Mods::default(),
    });
    world.until("two search results", |world| {
        matches!(
            world.runtime.state.app().root_body(),
            Some(RootBody::Rows(rows)) if rows.len() > 1
        )
    });
    for _ in 0..30 {
        world.redraw();
    }
    world
}

fn rect(world: &World, key: &str) -> [f32; 4] {
    element(world, key).rect
}

fn card_padding_pixel(world: &World, card: [f32; 4]) -> [u32; 2] {
    let radius = f32::from(world.runtime.state.app().card_geometry().card_radius);
    let elements = world.runtime.elements();
    let x0 = (card[0] + radius + 3.0).ceil() as u32;
    let x1 = (card[0] + card[2] - radius - 3.0).floor() as u32;
    let y0 = (card[1] + 3.0).ceil() as u32;

    for y in y0..y0 + 5 {
        for x in x0..x1 {
            let point = [x as f32 + 0.5, y as f32 + 0.5];
            let covered_by_child = elements
                .iter()
                .filter(|child| {
                    let rect = child.rect;
                    child.key.as_deref() != Some(CARD)
                        && !(rect[0] <= card[0]
                            && rect[1] <= card[1]
                            && rect[0] + rect[2] >= card[0] + card[2]
                            && rect[1] + rect[3] >= card[1] + card[3])
                })
                .any(|child| {
                    point[0] >= child.rect[0]
                        && point[0] < child.rect[0] + child.rect[2]
                        && point[1] >= child.rect[1]
                        && point[1] < child.rect[1] + child.rect[3]
                });
            if !covered_by_child {
                return [x, y];
            }
        }
    }

    panic!("no unoccupied card padding pixel near its top edge");
}

fn element(world: &World, key: &str) -> ElementInfo {
    world
        .runtime
        .elements()
        .into_iter()
        .find(|element| element.key.as_deref() == Some(key) && !element.exiting)
        .unwrap_or_else(|| panic!("no live element keyed {key:?}"))
}

fn paint(world: &mut World) -> Frame {
    let (width, height) = (OUTPUT.0 as u32, OUTPUT.1 as u32);
    let mut bgra = vec![0; (width * height * 4) as usize];
    let mut painter = CpuPainter::new(1);
    let mut cpu_frame = CpuFrame::new(
        &mut painter,
        &mut bgra,
        (width, height),
        width as usize * 4,
        false,
        false,
        0.0,
        0.0,
        &mut world.runtime,
    );
    cpu_frame
        .draw_ui()
        .expect("Rune paints the launcher on the CPU");

    let mut rgba = Vec::with_capacity(bgra.len());
    for pixel in bgra.as_chunks::<4>().0 {
        let [blue, green, red, alpha] = *pixel;
        let straight = |channel: u8| {
            if alpha == 0 {
                0
            } else {
                u8::try_from((u16::from(channel) * 255 + u16::from(alpha) / 2) / u16::from(alpha))
                    .expect("unpremultiplied channel stays within 8-bit range")
            }
        };
        rgba.extend_from_slice(&[straight(red), straight(green), straight(blue), alpha]);
    }
    Frame {
        width,
        height,
        rgba,
    }
}

#[test]
fn rune_paints_the_card_inside_its_layout_bounds_in_each_appearance() {
    let mut frames = Vec::new();
    let mut card_colours = Vec::new();
    let mut cards = Vec::new();
    for appearance in [Appearance::Light, Appearance::Dark] {
        let mut world = launcher(appearance);
        let palette = world.runtime.state.app().card_palette();
        let card = rect(&world, CARD);
        let padding_pixel = card_padding_pixel(&world, card);
        let frame = paint(&mut world);
        let share = frame.share(card, palette.card());
        assert!(
            share > 0.5,
            "{appearance:?}: only {share:.3} of the laid-out card has its card fill"
        );
        assert!(
            Frame::matches(
                frame.pixel(padding_pixel[0], padding_pixel[1]),
                palette.card()
            ),
            "{appearance:?}: card padding pixel {padding_pixel:?} does not have the card fill"
        );
        cards.push(card);
        card_colours.push(palette.card());
        frames.push(frame);
    }

    assert_ne!(card_colours[0], card_colours[1]);
    for ((frame, card), (own, other)) in frames.iter().zip(&cards).zip([
        (card_colours[0], card_colours[1]),
        (card_colours[1], card_colours[0]),
    ]) {
        let card_area_share = card[2] * card[3] / (frame.width as f32 * frame.height as f32);
        assert!(
            frame.share(frame.whole(), own) > 0.5 * card_area_share,
            "the frame does not paint enough of its own appearance's card colour"
        );
        assert!(
            frame.share(frame.whole(), other) < 0.05,
            "the frame also paints the other appearance's card colour"
        );
    }
}

#[test]
fn rune_paints_selection_and_visible_text_at_the_selected_row_bounds() {
    let mut world = launcher(Appearance::Light);
    let palette = world.runtime.state.app().card_palette();
    let rows = match world.runtime.state.app().root_body() {
        Some(RootBody::Rows(rows)) => rows,
        _ => panic!("search results are visible"),
    };
    let selected_title = rows
        .iter()
        .find(|row| row.selected)
        .expect("the first result is selected")
        .title
        .clone();
    let selected = rect(&world, SELECTED);
    let unselected = rect(&world, "row-1");
    let label = world
        .runtime
        .elements()
        .into_iter()
        .find(|element| element.text.as_deref() == Some(selected_title.as_str()))
        .expect("the selected row title has layout bounds")
        .rect;
    let frame = paint(&mut world);

    let selected_share = frame.share(selected, palette.selection);
    assert!(
        selected_share > 0.5,
        "only {selected_share:.3} of the selected row has the selection fill"
    );
    let unselected_share = frame.share(unselected, palette.selection);
    assert!(
        unselected_share < 0.05,
        "{unselected_share:.3} of the unselected row has the selection fill"
    );
    let visible_text = frame.share(label, palette.selection_text);
    assert!(
        visible_text > 0.005,
        "only {visible_text:.3} of the selected title has its text colour"
    );
}
