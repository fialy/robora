//! Keyboard focus and window-chrome placement. Just the traffic-light offset
//! for now; the focus stack and action dispatchers grow here later.

use crate::app::HEADER_H;
use gpui::{Pixels, Point, point, px};

/// Where macOS traffic lights sit: the middle of the header row, 20pt in.
pub fn lights_at() -> Point<Pixels> {
    point(px(20.), px(HEADER_H / 2. - 7.))
}
