//! With fades off (Settings › Appearance), a notice goes at once at its
//! end; with them on, it fades out over the last moment.

use super::Editor;
use crate::design::motion;
use gpui::{AppContext, TestAppContext};
use learning_skills_core::Document;
use std::time::Duration;

#[gpui::test]
fn a_notice_goes_at_once_with_fades_off(cx: &mut TestAppContext) {
    let _guard = motion::FADES_HELD.lock().unwrap_or_else(|e| e.into_inner());
    if motion::system_reduced() {
        return;
    }
    for on in [true, false] {
        motion::set_fades(on);
        let cx = cx.add_empty_window();
        let ed = cx.update(|_, cx| cx.new(|cx| Editor::with_doc(cx, Document::default())));
        ed.update(cx, |ed, cx| ed.show_notice("Saved".into(), cx));
        cx.executor().advance_clock(Duration::from_millis(6000) - motion::FADE);
        cx.run_until_parked();
        assert_eq!(ed.read_with(cx, |ed, _| (ed.notice.is_some(), ed.notice_leaving)), (true, on), "fades {on}: fading out");
        cx.executor().advance_clock(motion::FADE);
        cx.run_until_parked();
        assert!(ed.read_with(cx, |ed, _| ed.notice.is_none()), "gone at its end");
    }
    motion::set_fades(true);
}

/// The switch in a window turns fades off at once and is saved; the next
/// start reads it.
#[gpui::test]
fn the_switch_works_at_once_and_after_a_restart(cx: &mut TestAppContext) {
    use crate::settings::Change;
    use crate::settings_overlay::SettingsHost;
    let _guard = motion::FADES_HELD.lock().unwrap_or_else(|e| e.into_inner());
    let _dir = crate::persistence::TestDir::new("fades-switch");
    crate::persistence::write_meta(crate::update_check::CHECKED_KEY, &crate::persistence::now().to_string());
    cx.update(|cx| {
        crate::app::init(cx);
        super::init(cx);
    });
    let (ws, cx) = cx.add_window_view(|window, cx| crate::app::Workspace::new_in(window, cx));
    for on in [false, true, false] {
        ws.update_in(cx, |ws, window, cx| { ws.store_setting(&Change::Fades(on), window, cx); });
        assert_eq!(motion::reduced(), !on || motion::system_reduced());
    }
    // As after quitting: on, until the start reads it off again.
    motion::set_fades(true);
    cx.update(|_, cx| crate::app::init(cx));
    assert!(motion::reduced(), "off after a restart");
    motion::set_fades(true);
}
