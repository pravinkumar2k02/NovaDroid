use std::cell::RefCell;
use std::rc::Rc;

use super::{TempFolder, read};
use crate::control::TouchPoint;
use crate::input::{
    BindingKind, KeyBinding, KeyMapEngine, KeyMapProfile, Rect, ScrollGesture, fit, point_to_panel, to_panel,
    to_picture,
};

fn touch(id: i32, x: i32, y: i32, down: bool) -> TouchPoint {
    TouchPoint { id, x, y, down }
}

// ---- Screen geometry ----

#[test]
fn picture_is_centred_without_distortion() {
    let area = fit(1000.0, 500.0, 720, 1280);
    assert!((area.height - 500.0).abs() < 0.001);
    assert!((area.width - 281.25).abs() < 0.001);
    assert!((area.x - 359.375).abs() < 0.001);
    assert!(area.y.abs() < 0.001);
    assert_eq!(fit(0.0, 500.0, 720, 1280), Rect::default());
}

#[test]
fn pointer_maps_to_picture_and_black_bars_are_outside() {
    let at = |x, y| to_picture(x, y, 1000.0, 500.0, 720, 1280);
    assert_eq!(at(500.0, 250.0), ((360, 640), true));
    let (bar, inside) = at(10.0, 250.0);
    assert!(!inside);
    assert_eq!(bar.0, 0); // clamped to the nearest edge so a drag can leave and return
    assert_eq!(at(5000.0, 5000.0).0, (719, 1279));
}

#[test]
fn portrait_needs_no_turning() {
    assert_eq!(to_panel(123, 456, 0, 720, 1280), (123, 456));
}

#[test]
fn landscape_matches_what_was_measured_on_the_engine() {
    // Measured: panel (200,600) arrived in a landscape app at display (600,520), within one pixel.
    assert_eq!(to_panel(600, 520, 1, 720, 1280), (199, 600));
}

#[test]
fn every_corner_of_the_turned_picture_lands_on_a_distinct_panel_corner() {
    for (rotation, width, height) in [(1, 1280, 720), (3, 1280, 720), (2, 720, 1280)] {
        let corners = [(0, 0), (width - 1, 0), (0, height - 1), (width - 1, height - 1)];
        let mapped: std::collections::HashSet<(i32, i32)> =
            corners.iter().map(|&(x, y)| to_panel(x, y, rotation, 720, 1280)).collect();
        assert_eq!(mapped.len(), 4);
        assert!(mapped.iter().all(|&(x, y)| (x == 0 || x == 719) && (y == 0 || y == 1279)), "{mapped:?}");
    }
}

#[test]
fn touch_keeps_its_identity_and_state() {
    assert_eq!(point_to_panel(touch(3, 600, 520, true), 1, 720, 1280), touch(3, 199, 600, true));
}

// ---- The wheel ----

type Sent = Rc<RefCell<Vec<TouchPoint>>>;

fn gesture() -> (ScrollGesture, Sent) {
    let sent = Sent::default();
    let sink = sent.clone();
    (ScrollGesture::new(7, move |point| sink.borrow_mut().push(point)), sent)
}

#[test]
fn first_notch_puts_a_finger_down_then_drags_it() {
    let (mut gesture, sent) = gesture();
    gesture.scroll(360, 640, 0.0, 1.0, 720, 1280);
    assert!(gesture.active());
    let sent = sent.borrow();
    assert_eq!(sent[0], touch(7, 360, 640, true));
    assert_eq!(*sent.last().unwrap(), touch(7, 360, 742, true)); // 8% of 1280 pixels, towards the bottom
    assert!(sent.iter().all(|p| p.down && p.id == 7));
}

#[test]
fn negative_notches_move_the_finger_up() {
    let (mut gesture, sent) = gesture();
    gesture.scroll(360, 640, 0.0, -1.0, 720, 1280);
    assert!(sent.borrow().last().unwrap().y < 640);
}

#[test]
fn end_lifts_the_finger_once_at_the_last_position() {
    let (mut gesture, sent) = gesture();
    gesture.scroll(360, 640, 0.0, 1.0, 720, 1280);
    gesture.end();
    gesture.end();
    assert!(!gesture.active());
    assert_eq!(sent.borrow().iter().filter(|p| !p.down).count(), 1);
    assert_eq!(*sent.borrow().last().unwrap(), touch(7, 360, 742, false));
}

#[test]
fn further_notches_continue_the_same_drag() {
    let (mut gesture, sent) = gesture();
    gesture.scroll(360, 640, 0.0, 1.0, 720, 1280);
    gesture.scroll(100, 100, 0.0, 1.0, 720, 1280); // the pointer position no longer matters
    let sent = sent.borrow();
    assert!(sent.iter().all(|p| p.down));
    assert_eq!(sent.iter().filter(|&&p| p == touch(7, 360, 640, true)).count(), 1);
    assert!(sent.last().unwrap().y > 742);
}

#[test]
fn a_drag_that_would_leave_the_screen_is_restarted_from_the_pointer() {
    let (mut gesture, sent) = gesture();
    gesture.scroll(360, 1250, 0.0, 1.0, 720, 1280);
    gesture.scroll(360, 600, 0.0, 1.0, 720, 1280);
    let sent = sent.borrow();
    let lift = sent.iter().position(|p| !p.down).unwrap();
    assert!(lift > 0);
    assert_eq!(sent[lift + 1], touch(7, 360, 600, true));
    assert!(sent.iter().all(|p| (0..=1279).contains(&p.y)));
}

#[test]
fn no_movement_sends_nothing() {
    let (mut gesture, sent) = gesture();
    gesture.scroll(360, 640, 0.0, 0.0, 720, 1280);
    gesture.scroll(360, 640, 1.0, 1.0, 0, 0);
    assert!(sent.borrow().is_empty());
    assert!(!gesture.active());
}

// ---- Key maps ----

fn engine(profile: KeyMapProfile) -> (KeyMapEngine, Sent) {
    let sent = Sent::default();
    let sink = sent.clone();
    (KeyMapEngine::new(profile, move |point| sink.borrow_mut().push(point), || (1000, 1000)), sent)
}

fn preset() -> (KeyMapEngine, Sent) {
    engine(KeyMapProfile::game_preset())
}

fn last(sent: &Sent) -> TouchPoint {
    *sent.borrow().last().unwrap()
}

#[test]
fn tap_holds_a_finger_for_as_long_as_the_key_is_held() {
    let (mut engine, sent) = preset();
    assert!(engine.key_down("Space"));
    engine.key_down("Space"); // Windows auto-repeat
    assert_eq!(*sent.borrow(), [touch(1, 850, 750, true)]);
    assert!(engine.key_up("Space"));
    assert_eq!(last(&sent), touch(1, 850, 750, false));
}

#[test]
fn unmapped_keys_are_left_alone() {
    let (mut engine, sent) = preset();
    assert!(!engine.is_mapped("Q"));
    assert!(!engine.key_down("Q"));
    assert!(!engine.key_up("Q"));
    assert!(sent.borrow().is_empty());
}

#[test]
fn joystick_keys_push_the_stick_in_their_direction() {
    let (mut engine, sent) = preset();
    engine.key_down("D");
    assert_eq!(sent.borrow()[0], touch(0, 180, 720, true)); // finger goes down at the stick's centre
    assert_eq!(last(&sent), touch(0, 300, 720, true)); // then 12% of the screen to the right

    engine.key_down("W");
    assert_eq!(last(&sent), touch(0, 265, 635, true)); // diagonal, same reach

    engine.key_up("D");
    assert_eq!(last(&sent), touch(0, 180, 600, true)); // only up remains

    engine.key_up("W");
    assert_eq!(last(&sent), touch(0, 180, 600, false)); // stick released
}

#[test]
fn swipe_flicks_from_the_spot_in_one_key_press() {
    let profile = KeyMapProfile {
        bindings: vec![KeyBinding {
            kind: BindingKind::Swipe,
            key: "Q".into(),
            x: 0.5,
            y: 0.6,
            swipe_x: 0.0,
            swipe_y: -0.2,
            ..Default::default()
        }],
        ..Default::default()
    };
    let (mut engine, sent) = engine(profile);
    engine.key_down("Q");
    let sent = sent.borrow();
    assert_eq!(sent.len(), 8);
    assert_eq!(sent[0], touch(0, 500, 600, true));
    assert_eq!(*sent.last().unwrap(), touch(0, 500, 400, false));
    assert!(sent.windows(2).all(|pair| pair[1].y <= pair[0].y));
}

#[test]
fn mouse_look_only_runs_when_enabled_and_keeps_turning_at_the_edge() {
    let (mut disabled, nothing) = preset();
    disabled.start_mouse_look();
    assert!(nothing.borrow().is_empty());

    let mut profile = KeyMapProfile::game_preset();
    profile.mouse_look.enabled = true;
    let (mut engine, sent) = engine(profile);
    engine.start_mouse_look();
    assert!(engine.mouse_look_active());
    assert_eq!(sent.borrow()[0], touch(9, 700, 500, true));

    engine.mouse_move(0.05, 0.0);
    assert_eq!(last(&sent), touch(9, 750, 500, true));

    sent.borrow_mut().clear();
    engine.mouse_move(0.3, 0.0); // far enough that the finger is lifted and put back in the middle
    assert!(sent.borrow().iter().any(|p| !p.down));
    assert_eq!(last(&sent), touch(9, 700, 500, true));

    engine.stop_mouse_look();
    assert!(!engine.mouse_look_active());
    assert!(!last(&sent).down);
}

#[test]
fn release_all_lifts_every_finger() {
    let mut profile = KeyMapProfile::game_preset();
    profile.mouse_look.enabled = true;
    let (mut engine, sent) = engine(profile);
    engine.key_down("Space");
    engine.key_down("D");
    engine.start_mouse_look();
    sent.borrow_mut().clear();

    engine.release_all();
    let mut lifted: Vec<i32> = sent.borrow().iter().filter(|p| !p.down).map(|p| p.id).collect();
    lifted.sort();
    assert_eq!(lifted, [0, 1, 9]);
    assert!(!engine.mouse_look_active());

    sent.borrow_mut().clear();
    engine.key_down("Space"); // a clean slate: not mistaken for auto-repeat
    assert_eq!(sent.borrow().len(), 1);
}

#[test]
fn only_nine_fingers_can_be_bound() {
    let profile = KeyMapProfile {
        bindings: (0..10).map(|i| KeyBinding { key: format!("F{i}"), ..Default::default() }).collect(),
        ..Default::default()
    };
    let (engine, _) = engine(profile);
    assert!(engine.is_mapped("F8"));
    assert!(!engine.is_mapped("F9"));
}

#[test]
fn profiles_survive_saving_and_loading() {
    let temp = TempFolder::new();
    let file = temp.join("maps/nova1.json");
    let mut profile = KeyMapProfile::game_preset();
    profile.mouse_look.enabled = true;
    profile.mouse_look.sensitivity = 2.5;
    profile.bindings.push(KeyBinding {
        kind: BindingKind::Swipe,
        key: "Q".into(),
        swipe_x: 0.1,
        swipe_y: -0.3,
        ..Default::default()
    });
    profile.save(&file).unwrap();

    let loaded = KeyMapProfile::load(&file);
    assert_eq!(loaded, profile);
    assert!(read(&file).contains("\"kind\": \"Swipe\""));
}

#[test]
fn a_missing_profile_falls_back_to_the_preset() {
    let temp = TempFolder::new();
    assert_eq!(KeyMapProfile::load(&temp.join("none.json")).bindings.len(), 2);
}
