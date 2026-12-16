mod draw;
mod drawer;
mod list;
mod notebook;
mod paper;
mod rows;
mod sync;
mod tabs;
mod tokens;
mod when;

use gpui::{App, AppContext, size};
use nova_stage::{Panel, Placement};

pub const NAME: &str = "notes";
const PANEL: &str = "notes.panel";

pub fn register(cx: &mut App) {
    nova_stage::panel(PANEL, cx, |screen, cx| {
        let drawer = cx.new(|cx| drawer::Drawer::new(screen, cx));
        let focus = drawer.read(cx).focus.clone();
        Panel::new(NAME, size(tokens::WIDTH, screen.size.height), drawer)
            .placement(Placement::RightEdge)
            .takes_typing(focus)
    });
}
