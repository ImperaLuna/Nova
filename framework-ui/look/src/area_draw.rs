use crate::Theme;
use crate::area::TextArea;
use crate::area_layout::{Lines, Metrics, Shaped, Top};
use crate::tokens::{
    CARET_WIDTH, COMPOSING_UNDERLINE, LINE_HEIGHT_WRAPPED, SELECTED_BREAK_WIDTH, TEXT_SELECTION_OPACITY,
};
use gpui::{
    App, Bounds, ContentMask, Context, CursorStyle, ElementInputHandler, Hsla, InteractiveElement, IntoElement,
    MouseButton, MouseMoveEvent, MouseUpEvent, PaintQuad, ParentElement, Pixels, Point, Render, Styled, TextAlign,
    Window, canvas, div, fill, point, px, relative, size,
};

pub(crate) struct Frame {
    lines: Vec<(Point<Pixels>, Shaped)>,
    under: Vec<PaintQuad>,
    over: Vec<PaintQuad>,
    pub caret: Option<Bounds<Pixels>>,
}

struct Colors {
    selected: Hsla,
    caret: Hsla,
}

pub(crate) fn metrics(bounds: Bounds<Pixels>, window: &Window) -> Metrics {
    let style = window.text_style();
    Metrics {
        font: style.font(),
        color: style.color,
        font_size: style.font_size.to_pixels(window.rem_size()),
        line_height: window.line_height(),
        width: (bounds.size.width - CARET_WIDTH).max(px(1.0)),
        height: bounds.size.height,
    }
}

pub(crate) fn frame(lines: &Lines<'_>, top: Top, bounds: Bounds<Pixels>, placeholder: &str, cx: &App) -> Frame {
    let theme = Theme::of(cx);
    let colors = Colors { selected: theme.primary.alpha(TEXT_SELECTION_OPACITY), caret: theme.primary };
    let mut frame = Frame { lines: Vec::new(), under: Vec::new(), over: Vec::new(), caret: None };
    if lines.document.text().is_empty() {
        let dimmed = Metrics { color: theme.fg_dim(), ..lines.metrics.clone() };
        let hint = Lines { metrics: &dimmed, ..*lines };
        if let Some(shaped) = hint.shape_text(placeholder.to_owned(), 0..0, false) {
            frame.lines.push((bounds.origin, shaped));
        }
        let height = lines.metrics.line_height;
        let caret = Bounds::new(bounds.origin, size(CARET_WIDTH, height));
        frame.over.push(fill(caret, colors.caret));
        frame.caret = Some(caret);
        return frame;
    }
    let holding = lines.document.paragraphs.holding(lines.document.cursor());
    let mut y = bounds.top() - top.offset;
    for paragraph in top.paragraph..=lines.last() {
        if y >= bounds.bottom() {
            break;
        }
        let Some(shaped) = lines.shape(paragraph) else { break };
        let origin = point(bounds.left(), y);
        marks(lines, (paragraph, &shaped, origin), &colors, &mut frame);
        if paragraph == holding {
            let caret = Bounds::new(
                origin + shaped.caret(lines.document.cursor()),
                size(CARET_WIDTH, lines.metrics.line_height),
            );
            if lines.document.editing.selection().is_empty() {
                frame.over.push(fill(caret, colors.caret));
            }
            frame.caret = Some(caret);
        }
        y += shaped.height();
        frame.lines.push((origin, shaped));
    }
    frame
}

fn marks(lines: &Lines<'_>, drawn: (usize, &Shaped, Point<Pixels>), colors: &Colors, frame: &mut Frame) {
    let (paragraph, shaped, origin) = drawn;
    let height = lines.metrics.line_height;
    let place = |row: usize, from: Pixels, to: Pixels| {
        Bounds::new(origin + point(from, height * row as f32), size((to - from).max(px(0.0)), height))
    };
    let selected = lines.document.editing.selection();
    for (row, from, to) in shaped.spans(&selected) {
        frame.under.push(fill(place(row, from, to), colors.selected));
    }
    let break_selected = selected.start <= shaped.range.end && selected.end > shaped.range.end;
    if break_selected && lines.document.paragraphs.breaks_line(paragraph) {
        let end = shaped.caret(shaped.range.end).x;
        frame.under.push(fill(place(shaped.row_count() - 1, end, end + SELECTED_BREAK_WIDTH), colors.selected));
    }
    let Some(marked) = &lines.document.marked else { return };
    for (row, from, to) in shaped.spans(marked) {
        let row_box = place(row, from, to);
        let underline = Bounds::new(
            point(row_box.left(), row_box.bottom() - COMPOSING_UNDERLINE),
            size(row_box.size.width, COMPOSING_UNDERLINE),
        );
        frame.over.push(fill(underline, lines.metrics.color));
    }
}

fn paint(frame: Frame, focused: bool, window: &mut Window, cx: &mut App) {
    for quad in frame.under {
        window.paint_quad(quad);
    }
    let line_height = window.line_height();
    for (origin, shaped) in &frame.lines {
        if let Err(error) = shaped.line.paint(*origin, line_height, TextAlign::Left, None, window, cx) {
            eprintln!("WARN nova-ui: can't paint text: {error}");
        }
    }
    if focused {
        for quad in frame.over {
            window.paint_quad(quad);
        }
    }
}

impl Render for TextArea {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let area = cx.entity();
        let focus = self.focus.clone();
        let text = canvas(
            {
                let area = area.clone();
                move |bounds: Bounds<Pixels>, window, cx| area.update(cx, |area, cx| area.lay_out(bounds, window, cx))
            },
            move |bounds, frame, window, cx| {
                let Some(frame) = frame else { return };
                window.handle_input(&focus, ElementInputHandler::new(bounds, area.clone()), cx);
                let focused = focus.is_focused(window);
                window.with_content_mask(Some(ContentMask { bounds }), |window| paint(frame, focused, window, cx));
                let dragged = area.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase.capture() && dragged.read(cx).selecting {
                        dragged.update(cx, |area, cx| area.drag(event, window, cx));
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase.capture() && area.read(cx).selecting {
                        area.update(cx, |area, _| area.selecting = false);
                    }
                });
            },
        );
        div()
            .id("text-area")
            .size_full()
            .line_height(relative(LINE_HEIGHT_WRAPPED))
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_scroll(cx.listener(Self::wheeled))
            .child(text.size_full())
    }
}
