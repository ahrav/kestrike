//! Rendering of [`App`] with ratatui, one file per region or tab. Each
//! table builds rows only for the window
//! [`Viewport::place`](crate::state::Viewport::place) returns, and a table
//! that hides rows says which rows it shows.

mod findings;
mod footer;
mod header;
mod help;
mod jobs;
pub mod layout;
mod overview;
mod panes;
mod profiles;
mod signals;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Wrap};

pub use layout::{MIN_HEIGHT, MIN_WIDTH};

use crate::signals::Severity;
use crate::state::{App, Tab};
use crate::tui::keymap::Keymap;
use crate::tui::text::{clip, clip_left, sanitize};
use crate::tui::theme::{Theme, marker};
use layout::Body;

pub(crate) const VARIANT_WIDTH: u16 = 8;

pub const LEGEND: [&str; 2] = [
    "✓ pass  ✗ violation  ~ unsuccessful  ? inconclusive  ! failure",
    "k killed  ▶ running  … waiting  · queued",
];

/// Draws `app` into `frame`. Drawing a tab records the window of its list
/// in that tab's [`Viewport`](crate::state::Viewport), which [`App::update`]
/// reads to size paging moves, so the caller draws before it passes keys.
/// The minimum-size and waiting views record no window. Styles come from
/// `t`, and the drawn buffer is rewritten to its glyph set.
pub fn draw(frame: &mut Frame, app: &App, t: &Theme, keymap: &Keymap) {
    draw_views(frame, app, t, keymap);
    t.glyphs.apply(frame.buffer_mut());
}

fn draw_views(frame: &mut Frame, app: &App, t: &Theme, keymap: &Keymap) {
    let area = frame.area();
    let Some(areas) = layout::layout(area, app) else {
        tiny(frame, area, app, t);
        return;
    };
    header::header(frame, areas.header, app, t);
    match (areas.body, app.derived()) {
        (Body::Overview(panes), Some(d)) => overview::overview(frame, &panes, app, d, t),
        (Body::Split { list, detail }, Some(d)) => match app.tab {
            Tab::Signals => signals::signals(frame, list, detail, app, d, t),
            Tab::Jobs => jobs::jobs(frame, list, detail, app, d, t),
            _ => findings::findings(frame, list, detail, app, d, t),
        },
        (Body::Profiles(body), Some(d)) => profiles::profiles(frame, body, app, d, t),
        (Body::Waiting(_), _) | (_, None) => frame.render_widget(
            Paragraph::new(app.error.clone().unwrap_or_else(|| waiting(app)))
                .style(t.text)
                .wrap(Wrap { trim: false }),
            body_rect(areas.body),
        ),
    }
    frame.render_widget(
        Paragraph::new(footer::footer(app, keymap, areas.footer.width, t)).style(t.muted),
        areas.footer,
    );
    if app.help {
        help::help(frame, area, app, keymap, t);
    }
}

fn body_rect(body: Body) -> Rect {
    match body {
        Body::Waiting(rect) | Body::Profiles(rect) => rect,
        Body::Split { list, detail } => list.union(detail),
        Body::Overview(panes) => panes.facts.union(panes.signals),
    }
}

fn waiting(app: &App) -> String {
    if app.holding() {
        "a snapshot is held while paused; p shows it".to_owned()
    } else {
        let source = sanitize(&app.source);
        format!("waiting for the first snapshot from {source}")
    }
}

/// `cause` with the path that it opens with, the saved snapshot or the
/// program, cut from the left to `room` columns, so that a long path leaves
/// place for what failed.
fn short_path(app: &App, cause: &str, room: usize) -> String {
    let program = app.source.split(' ').next().unwrap_or_default();
    let split = [app.source.as_str(), program].into_iter().find_map(|path| {
        let failure = cause.strip_prefix(path)?.strip_prefix(": ")?;
        Some((path, failure))
    });
    match split {
        Some((path, failure)) => format!("{}: {failure}", clip_left(path, room)),
        None => cause.to_owned(),
    }
}

/// The compact view. Ahead of the first snapshot nothing was counted, so it
/// opens with the fetch error, or with the wait, in the place of the counts.
/// A snapshot that is held because the monitor was paused ahead of the first
/// one is named behind an error too.
fn tiny(frame: &mut Frame, area: Rect, app: &App, t: &Theme) {
    let room = usize::from(area.width) * 2;
    let mut lines = Vec::new();
    if let Some(d) = app.derived() {
        let worst = d.signals.first();
        let style = worst.map_or(t.success, |signal| t.severity(signal.severity));
        lines.push(
            Line::from(format!(
                "{} {} critical · {} {} warning",
                marker(Severity::Critical),
                d.critical,
                marker(Severity::Warning),
                d.warnings
            ))
            .style(style),
        );
        if let Some(signal) = worst {
            lines.push(Line::from(clip(&signal.title, room)).style(style));
        }
    } else {
        let cause = header::cause(app);
        if let Some(cause) = cause {
            let cause = short_path(app, cause, usize::from(area.width) / 2);
            lines.push(Line::from(clip(&cause, room)).style(t.error));
        }
        if cause.is_none() || app.holding() {
            lines.push(Line::from(clip(&waiting(app), room)).style(t.text));
        }
    }
    let quits = if app.searching() {
        "a search is open; ctrl-c quits"
    } else if app.help {
        "help is open; ctrl-c quits"
    } else if app.pending().is_some() {
        "a key prefix is pending; ctrl-c quits"
    } else {
        "q quits"
    };
    lines.extend([
        Line::from(format!("enlarge the terminal to {MIN_WIDTH}x{MIN_HEIGHT}")),
        Line::from(quits).style(t.muted),
    ]);
    // Behind a snapshot the error follows the counts and hints, cut to twice
    // the width in characters, so the lines above it keep their place on a
    // small screen.
    if let (Some(error), Some(_)) = (&app.error, app.derived()) {
        lines.push(Line::from(clip(error, room)).style(t.error));
    }
    frame.render_widget(
        Paragraph::new(lines)
            .style(t.text)
            .wrap(Wrap { trim: true }),
        area,
    );
}

#[cfg(test)]
#[path = "view_tests.rs"]
mod tests;
