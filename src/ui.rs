use std::collections::{HashMap, HashSet};

use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph},
    Frame,
};

use crate::{
    discussion::DiscussionActivity,
    types::{
        Action, CiStatus, MergeStateStatus, MyPullRequest, Notification, ReviewStatus, Subject,
        SubjectStatus,
    },
    AppState, DiscussionInboxUpdate, Screen,
};

const COMMANDS_FULL: &str =
    "Commands: o open/read  v view PR  y pretty yank  Y yank  r read  d done  q unsub/ignore  p Codex review  b branch  U undo";
const COMMANDS_COMPACT: &str =
    "Cmds: o open/read  v view  y pretty  Y yank  r read  d done  q unsub/ign  p review  b branch  U undo";
const COMMANDS_SHORT: &str = "Cmds o/v/y/Y/r/d/q/p/b/U";
const COMMANDS_TINY: &str = "o v y Y r d q p b U";

const TARGETS_FULL: &str =
    "Targets: 1-3, 1 2 3, u unread, ? pending review, a approved, x changes requested, ! conflicts, w approved+CI pending, m merged, c closed, f draft";
const TARGETS_COMPACT: &str =
    "Targets: 1-3/1 2 3, u unread, ? review, a appr, x chg, ! conf, w appr+CI pend, m merged, c closed, f draft";
const TARGETS_SHORT: &str = "Tgt 1-3/1 2 3 u ? a x ! w m c f";
const TARGETS_TINY: &str = "1-3 u ? a x ! w m c f";
const MAX_KIND_WIDTH: usize = 14;
const MAX_TIME_WIDTH: usize = 6;
const MIN_KIND_WIDTH: usize = 3;
const MIN_TIME_WIDTH: usize = 2;
const NUMBER_MARKER_GAP: usize = 2;
const MARKER_REPO_GAP: usize = 2;
const MAX_CI_WIDTH: usize = 1;
const MAX_REVIEW_WIDTH: usize = 1;
const READ_NOTIFICATION_COLOR: Color = Color::Gray;
const REPO_META_GAP: usize = 2;
const REPO_AUTHOR_SEPARATOR: &str = " · ";
const MIN_AUTHOR_WIDTH: usize = 4;
const MAX_AUTHOR_WIDTH: usize = 18;
const MAX_ACTIVITY_PREVIEW_LINES: usize = 5;
const CI_REVIEW_GAP: usize = 1;
const INDICATOR_KIND_GAP: usize = 1;

#[derive(Clone, Copy)]
struct LegendVariant {
    commands: &'static str,
    targets: &'static str,
}

const LEGEND_VARIANTS: [LegendVariant; 4] = [
    LegendVariant {
        commands: COMMANDS_FULL,
        targets: TARGETS_FULL,
    },
    LegendVariant {
        commands: COMMANDS_COMPACT,
        targets: TARGETS_COMPACT,
    },
    LegendVariant {
        commands: COMMANDS_SHORT,
        targets: TARGETS_SHORT,
    },
    LegendVariant {
        commands: COMMANDS_TINY,
        targets: TARGETS_TINY,
    },
];

trait ListItemLike {
    fn unread(&self) -> bool;
    fn subject(&self) -> &Subject;
    fn repo_full_name(&self) -> &str;
}

impl ListItemLike for Notification {
    fn unread(&self) -> bool {
        self.unread
    }

    fn subject(&self) -> &Subject {
        &self.subject
    }

    fn repo_full_name(&self) -> &str {
        &self.repository.full_name
    }
}

impl ListItemLike for MyPullRequest {
    fn unread(&self) -> bool {
        false
    }

    fn subject(&self) -> &Subject {
        &self.subject
    }

    fn repo_full_name(&self) -> &str {
        &self.repository.full_name
    }
}

enum BucketItem<'a> {
    Notification(&'a Notification),
    MyPullRequest(&'a MyPullRequest),
}

impl ListItemLike for BucketItem<'_> {
    fn unread(&self) -> bool {
        match self {
            Self::Notification(notification) => notification.unread,
            Self::MyPullRequest(_) => false,
        }
    }

    fn subject(&self) -> &Subject {
        match self {
            Self::Notification(notification) => &notification.subject,
            Self::MyPullRequest(pr) => &pr.subject,
        }
    }

    fn repo_full_name(&self) -> &str {
        match self {
            Self::Notification(notification) => &notification.repository.full_name,
            Self::MyPullRequest(pr) => &pr.repository.full_name,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayEntryKey {
    Notification(usize),
    MyPullRequest(usize),
}

pub fn draw(f: &mut Frame, app: &mut AppState) {
    if matches!(app.screen, Screen::Discussion { .. }) {
        draw_discussion(f, app);
        return;
    }
    let size = f.area();
    let status_lines = build_status_lines(size.width, app.status.as_deref());
    let status_height = status_lines.len().max(1) as u16;
    let chunks = layout_chunks(size, status_height);

    app.inbox_page = draw_lists(f, chunks[0], app);
    app.visible_indices = app.inbox_page.indices().collect();
    draw_status(f, chunks[1], status_lines);
    draw_command(f, chunks[2], app);
}

fn draw_discussion(f: &mut Frame, app: &AppState) {
    let size = f.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(4),
            Constraint::Length(2),
        ])
        .split(size);
    let Screen::Discussion { pr_url, selected } = &app.screen else {
        return;
    };
    let Some(update) = app.discussions.get(pr_url) else {
        f.render_widget(
            Paragraph::new("Discussion data is not loaded yet. Press R to retry or Esc to return.")
                .block(
                    Block::default()
                        .title("PR Discussion")
                        .borders(Borders::ALL),
                ),
            size,
        );
        return;
    };
    let snapshot = &update.snapshot;
    let threads: Vec<_> = snapshot.relevant_threads(&update.viewer_login).collect();
    let unresolved = threads.iter().filter(|thread| !thread.is_resolved).count();
    let header = Paragraph::new(format!(
        "{}/{} #{}  {} relevant threads · {} unresolved · head {}",
        snapshot.owner,
        snapshot.repository,
        snapshot.number,
        threads.len(),
        unresolved,
        short_oid(&snapshot.head_oid)
    ))
    .block(
        Block::default()
            .title("PR Discussion")
            .borders(Borders::ALL),
    );
    f.render_widget(header, chunks[0]);

    let items: Vec<ListItem> = threads
        .iter()
        .map(|thread| {
            let state = if thread.is_resolved {
                "✓ resolved"
            } else if thread.is_outdated {
                "◌ outdated"
            } else {
                "● unresolved"
            };
            let location = match thread.location.line {
                Some(line) => format!("{}:{line}", thread.location.path),
                None => thread.location.path.clone(),
            };
            let mut lines = vec![Line::from(vec![
                Span::styled(state, Style::default().add_modifier(Modifier::BOLD)),
                Span::raw("  "),
                Span::styled(location, Style::default().fg(Color::Cyan)),
            ])];
            for comment in &thread.comments {
                let author = comment
                    .author
                    .as_ref()
                    .map(|actor| actor.login.as_str())
                    .unwrap_or("unknown");
                let prefix = if comment.reply_to.is_some() {
                    "  ↳ "
                } else {
                    "  "
                };
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{prefix}{author}: "),
                        Style::default().fg(Color::Yellow),
                    ),
                    Span::raw(comment.body.replace('\n', " ")),
                ]));
            }
            ListItem::new(lines)
        })
        .collect();
    if items.is_empty() {
        f.render_widget(
            Paragraph::new("No review threads relevant to you.")
                .block(Block::default().borders(Borders::ALL)),
            chunks[1],
        );
    } else {
        let list = List::new(items)
            .block(Block::default().borders(Borders::ALL))
            .highlight_symbol("▶ ")
            .highlight_style(Style::default().bg(Color::DarkGray));
        let mut state =
            ListState::default().with_selected(Some((*selected).min(threads.len() - 1)));
        f.render_stateful_widget(list, chunks[1], &mut state);
    }
    f.render_widget(
        Paragraph::new("j/k navigate  R refresh  p review  Esc back")
            .style(Style::default().fg(Color::Gray)),
        chunks[2],
    );
}

fn layout_chunks(size: Rect, status_height: u16) -> std::rc::Rc<[Rect]> {
    Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(8),
            Constraint::Length(status_height),
            Constraint::Length(2),
        ])
        .split(size)
}

#[derive(Clone, Copy, Default)]
pub struct InboxPage {
    first: usize,
    last: usize,
    previous: Option<usize>,
    next: Option<usize>,
}

impl InboxPage {
    pub fn indices(self) -> std::ops::RangeInclusive<usize> {
        self.first.max(1)..=self.last
    }

    pub fn turn(&mut self, forward: bool) {
        if let Some(first) = if forward { self.next } else { self.previous } {
            self.first = first;
        }
    }
}

pub fn inbox_page(size: Rect, app: &AppState) -> InboxPage {
    let status_height = build_status_lines(size.width, app.status.as_deref()).len() as u16;
    let area = layout_chunks(size, status_height)[0];
    layout_page(
        area,
        &inbox_sections(app),
        &app.discussions,
        app.inbox_page.first,
    )
    .0
}

fn inbox_sections(app: &AppState) -> Vec<BucketSection<'_>> {
    build_bucket_sections(
        &app.notifications,
        &app.relative_times,
        &app.my_prs,
        &app.my_pr_relative_times,
    )
}

fn draw_lists(f: &mut Frame, area: Rect, app: &AppState) -> InboxPage {
    let total_count = app.notifications.len() + app.my_prs.len();
    let layout_max = collect_layout_max(
        &app.notifications,
        &app.relative_times,
        &app.my_prs,
        &app.my_pr_relative_times,
    );
    let sections = inbox_sections(app);
    let (page, slices) = layout_page(area, &sections, &app.discussions, app.inbox_page.first);
    for (section_index, slice) in slices {
        draw_bucket_section(
            f,
            &sections[section_index],
            slice,
            app,
            total_count,
            &layout_max,
        );
    }
    page
}

struct BucketSection<'a> {
    bucket: NotificationBucket,
    entries: Vec<BucketEntry<'a>>,
}

impl BucketSection<'_> {
    fn fit(
        &self,
        start: usize,
        area: Rect,
        discussions: &HashMap<String, DiscussionInboxUpdate>,
    ) -> SectionSlice {
        let mut remaining = usize::from(area.height.saturating_sub(2));
        let mut activity_limits = Vec::new();
        for (idx, entry) in self.entries.iter().enumerate().skip(start) {
            let row_height = entry.row_height();
            if remaining < row_height {
                // This section continues on the next page.
                remaining = 0;
                break;
            }
            // Preserve the PR header and title even when its activity cannot fit.
            let activity = if entry.depth == 0 {
                activity_line_count(&entry.item, discussions).min(remaining - row_height)
            } else {
                0
            };
            activity_limits.push(activity);
            remaining = remaining
                .saturating_sub(row_height + activity + usize::from(self.spacer_after(idx)));
        }
        SectionSlice {
            start,
            area: Rect {
                height: area.height - remaining as u16,
                ..area
            },
            activity_limits,
        }
    }

    fn spacer_after(&self, index: usize) -> bool {
        self.entries
            .get(index + 1)
            .is_some_and(|next| next.depth == 0)
    }
}

struct BucketEntry<'a> {
    depth: usize,
    index: usize,
    item: BucketItem<'a>,
    relative_time: &'a str,
}

impl BucketEntry<'_> {
    fn row_height(&self) -> usize {
        if self.depth == 0 {
            2
        } else {
            1
        }
    }
}

struct SectionSlice {
    start: usize,
    area: Rect,
    activity_limits: Vec<usize>,
}

fn draw_bucket_section(
    f: &mut Frame,
    section: &BucketSection<'_>,
    slice: SectionSlice,
    app: &AppState,
    total_count: usize,
    layout_max: &LayoutMax,
) {
    let SectionSlice {
        start,
        area,
        activity_limits,
    } = slice;
    let visible_count = activity_limits.len();
    let title = Line::from(Span::styled(
        if matches!(
            section.bucket,
            NotificationBucket::MyDraftPrs | NotificationBucket::MyPrs
        ) {
            format!(
                "{} · {visible_count} of {} shown · / find all",
                section.bucket.title(),
                section.entries.len()
            )
        } else {
            format!("{} ({})", section.bucket.title(), section.entries.len())
        },
        section.bucket.header_style(),
    ));
    let block = Block::default().title(title).borders(Borders::ALL);
    let inner_area = block.inner(area);
    let widths = layout_widths(inner_area.width, total_count, layout_max);

    let items: Vec<ListItem> = section.entries[start..]
        .iter()
        .zip(activity_limits)
        .enumerate()
        .map(|(idx, (entry, activity_limit))| {
            let add_spacer = idx + 1 < visible_count && section.spacer_after(start + idx);
            if entry.depth > 0 {
                return build_stack_item(
                    entry,
                    &app.pending,
                    &app.executing,
                    &app.discussions,
                    &widths,
                    add_spacer,
                );
            }
            build_list_item(
                entry.index,
                &entry.item,
                entry.relative_time,
                &app.pending,
                &app.executing,
                activity_lines(&entry.item, &app.discussions, activity_limit),
                &widths,
                add_spacer,
            )
        })
        .collect();

    let list = List::new(items).block(block);
    f.render_widget(list, area);
}

// Rebuild page boundaries up to the requested row so a resize or removal
// always lands on a real page, with a matching previous page.
fn layout_page(
    area: Rect,
    sections: &[BucketSection<'_>],
    discussions: &HashMap<String, DiscussionInboxUpdate>,
    requested: usize,
) -> (InboxPage, Vec<(usize, SectionSlice)>) {
    let total: usize = sections.iter().map(|s| s.entries.len()).sum();
    let mut first = 1usize;
    let mut previous = None;
    loop {
        let mut space = area;
        let mut slices = Vec::new();
        let mut count = 0;
        for (idx, section) in sections.iter().enumerate() {
            let Some(entry) = section.entries.first() else {
                continue;
            };
            let start = first.saturating_sub(entry.index);
            if start >= section.entries.len() {
                continue;
            }
            if space.height == 0 {
                break;
            }
            let slice = section.fit(start, space, discussions);
            count += slice.activity_limits.len();
            space.y = space.y.saturating_add(slice.area.height);
            space.height -= slice.area.height;
            slices.push((idx, slice));
        }
        let last = first + count - 1;
        let next = (count > 0 && last < total).then_some(last + 1);
        if let Some(next) = next.filter(|&next| next <= requested) {
            previous = Some(first);
            first = next;
        } else {
            return (
                InboxPage {
                    first,
                    last,
                    previous,
                    next,
                },
                slices,
            );
        }
    }
}

fn activity_line_count(
    item: &BucketItem<'_>,
    discussions: &HashMap<String, DiscussionInboxUpdate>,
) -> usize {
    discussions
        .get(&item.subject().url)
        .map(|discussion| discussion.activity.len().min(MAX_ACTIVITY_PREVIEW_LINES))
        .unwrap_or(0)
}

fn activity_lines(
    item: &BucketItem<'_>,
    discussions: &HashMap<String, DiscussionInboxUpdate>,
    limit: usize,
) -> Vec<(String, Style)> {
    if limit == 0 {
        return Vec::new();
    }
    let Some(discussion) = discussions.get(&item.subject().url) else {
        return Vec::new();
    };
    let truncated = discussion.activity.len() > limit;
    let shown = if truncated {
        limit - 1
    } else {
        discussion.activity.len()
    };
    let mut lines: Vec<_> = ordered_activity(&discussion.activity)
        .into_iter()
        .take(shown)
        .map(|activity| activity_line(activity, discussion))
        .collect();
    if truncated {
        lines.push((
            format!("└ … {} more updates", discussion.activity.len() - shown),
            Style::default().fg(Color::DarkGray),
        ));
    }
    lines
}

fn ordered_activity(activity: &[DiscussionActivity]) -> Vec<&DiscussionActivity> {
    let mut ordered: Vec<_> = activity.iter().collect();
    ordered.sort_by_key(|activity| match activity {
        DiscussionActivity::ReplyAdded { .. }
        | DiscussionActivity::ThreadReopened { .. }
        | DiscussionActivity::RelevantThreadAdded { .. } => 0,
        DiscussionActivity::ThreadResolved { .. } => 1,
        DiscussionActivity::CommentEdited { .. } => 2,
        DiscussionActivity::ThreadBecameOutdated { .. } => 3,
        DiscussionActivity::HeadUpdated { .. } => 4,
    });
    ordered
}

fn activity_line(
    activity: &DiscussionActivity,
    discussion: &DiscussionInboxUpdate,
) -> (String, Style) {
    let find_thread = |id: &str| {
        discussion
            .snapshot
            .threads
            .iter()
            .find(|thread| thread.id == id)
    };
    let location = |id: &str| {
        find_thread(id)
            .map(|thread| match thread.location.line {
                Some(line) => format!("{}:{line}", thread.location.path),
                None => thread.location.path.clone(),
            })
            .unwrap_or_else(|| "review thread".to_string())
    };
    let comment_preview = |thread_id: &str, comment_id: Option<&str>| {
        let thread = find_thread(thread_id)?;
        let comment = match comment_id {
            Some(comment_id) => thread
                .comments
                .iter()
                .find(|comment| comment.id == comment_id),
            None => thread
                .comments
                .iter()
                .max_by_key(|comment| comment.created_at),
        }?;
        let author = comment
            .author
            .as_ref()
            .map(|actor| actor.login.as_str())
            .unwrap_or("unknown");
        let body = comment
            .body
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        Some(if body.is_empty() {
            author.to_string()
        } else {
            format!("{author}: {body}")
        })
    };
    match activity {
        DiscussionActivity::HeadUpdated { previous, current } => (
            format!(
                "└─ ↑ Head updated {} → {}",
                short_oid(previous),
                short_oid(current)
            ),
            Style::default().fg(Color::DarkGray),
        ),
        DiscussionActivity::RelevantThreadAdded { thread_id } => {
            let thread_is_resolved =
                find_thread(thread_id).is_some_and(|thread| thread.is_resolved);
            let (marker, label, color) = if thread_is_resolved {
                ("✓", "Resolved thread", Color::Green)
            } else {
                ("●", "New thread", Color::Yellow)
            };
            let preview = comment_preview(thread_id, None)
                .map(|preview| format!(" · {preview}"))
                .unwrap_or_default();
            (
                format!("└─ {marker} {label} · {}{preview}", location(thread_id)),
                Style::default().fg(color),
            )
        }
        DiscussionActivity::ReplyAdded {
            thread_id,
            comment_id,
        } => {
            let preview = comment_preview(thread_id, Some(comment_id))
                .map(|preview| format!(" · {preview}"))
                .unwrap_or_default();
            (
                format!("└─ ● New reply · {}{preview}", location(thread_id)),
                Style::default().fg(Color::Yellow),
            )
        }
        DiscussionActivity::ThreadResolved {
            thread_id,
            resolved_by,
        } => (
            format!(
                "└─ ✓ Thread resolved · {} · {}",
                location(thread_id),
                resolved_by
                    .as_ref()
                    .map(|actor| actor.login.as_str())
                    .unwrap_or("unknown")
            ),
            Style::default().fg(Color::Green),
        ),
        DiscussionActivity::ThreadReopened { thread_id } => (
            format!("└─ ! Thread reopened · {}", location(thread_id)),
            Style::default().fg(Color::Red),
        ),
        DiscussionActivity::ThreadBecameOutdated { thread_id } => (
            format!("└─ ◌ Thread outdated · {}", location(thread_id)),
            Style::default().fg(Color::DarkGray),
        ),
        DiscussionActivity::CommentEdited {
            thread_id,
            comment_id,
        } => {
            let preview = comment_preview(thread_id, Some(comment_id))
                .map(|preview| format!(" · {preview}"))
                .unwrap_or_default();
            (
                format!("└─ ~ Comment edited · {}{preview}", location(thread_id)),
                Style::default().fg(Color::Magenta),
            )
        }
    }
}

fn short_oid(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

fn bucket_item<'a>(
    key: DisplayEntryKey,
    notifications: &'a [Notification],
    my_prs: &'a [MyPullRequest],
) -> Option<BucketItem<'a>> {
    match key {
        DisplayEntryKey::Notification(idx) => notifications.get(idx).map(BucketItem::Notification),
        DisplayEntryKey::MyPullRequest(idx) => my_prs.get(idx).map(BucketItem::MyPullRequest),
    }
}

fn relative_time_for_key<'a>(
    key: DisplayEntryKey,
    notification_times: &'a [String],
    my_pr_times: &'a [String],
) -> &'a str {
    match key {
        DisplayEntryKey::Notification(idx) => notification_times.get(idx).map(String::as_str),
        DisplayEntryKey::MyPullRequest(idx) => my_pr_times.get(idx).map(String::as_str),
    }
    .unwrap_or("?")
}

#[allow(clippy::too_many_arguments)]
fn build_list_item<T: ListItemLike>(
    index: usize,
    item: &T,
    relative_time: &str,
    pending: &HashMap<usize, Vec<Action>>,
    executing: &HashSet<String>,
    activity: Vec<(String, Style)>,
    widths: &LayoutWidths,
    add_spacer: bool,
) -> ListItem<'static> {
    let pending = pending.get(&index);
    let subject = item.subject();
    let executing = executing.contains(subject.url.as_str());
    let base_style = base_notification_style(item.unread());
    let style = base_style.patch(pending_style(pending));

    let marker = action_marker(item.unread(), executing);
    let indent = " ".repeat(widths.prefix);
    let index_cell = pad_left(&index.to_string(), widths.index);
    let status_prefixes = status_prefixes(subject);
    let kind_cell = pad_left(
        &truncate_with_suffix(&subject.kind, widths.kind),
        widths.kind,
    );
    let time_cell = pad_left(
        &truncate_with_suffix(relative_time, widths.time),
        widths.time,
    );

    let mut header_spans = vec![
        Span::styled(index_cell, Style::default().add_modifier(Modifier::BOLD)),
        Span::raw(" ".repeat(NUMBER_MARKER_GAP)),
        Span::styled(marker.text, marker.style),
        Span::raw(" ".repeat(MARKER_REPO_GAP)),
    ];

    let mut remaining = widths.repo;
    for prefix in status_prefixes {
        if remaining == 0 {
            break;
        }
        let prefix_text = truncate_with_suffix(&prefix.text, remaining);
        let prefix_len = prefix_text.chars().count();
        remaining = remaining.saturating_sub(prefix_len);
        header_spans.push(Span::styled(prefix_text, prefix.style));
    }
    let number = subject_number_label(subject);
    // Keep the complete GitHub number visible when a long repository needs truncating.
    let number = number.filter(|number| number.len() + 1 < remaining);
    let number_width = number.as_ref().map_or(0, |number| number.len() + 1);
    let (repo_text, author_text, used) = render_repo_and_author(
        item.repo_full_name(),
        subject.author.as_deref(),
        remaining.saturating_sub(number_width),
    );
    let used = used + number_width;
    header_spans.push(Span::styled(
        repo_text,
        Style::default().add_modifier(Modifier::BOLD),
    ));
    if let Some(number) = number {
        header_spans.push(Span::styled(
            format!(" {number}"),
            Style::default().fg(Color::DarkGray),
        ));
    }
    if let Some(author_text) = author_text {
        header_spans.push(Span::styled(
            REPO_AUTHOR_SEPARATOR,
            Style::default().fg(Color::DarkGray),
        ));
        header_spans.push(Span::styled(
            author_text,
            Style::default().fg(Color::DarkGray),
        ));
    }
    if remaining > used {
        header_spans.push(Span::raw(" ".repeat(remaining - used)));
    }
    header_spans.push(Span::raw(" ".repeat(widths.repo_meta_gap)));

    if widths.ci > 0 {
        let indicator = ci_indicator(subject);
        let ci_cell = indicator.as_ref().map(|value| value.text).unwrap_or("");
        let padded = pad_right(&truncate_with_suffix(ci_cell, widths.ci), widths.ci);
        if let Some(indicator) = indicator {
            header_spans.push(Span::styled(padded, indicator.style));
        } else {
            header_spans.push(Span::raw(padded));
        }
    }

    if widths.ci_review_gap > 0 {
        header_spans.push(Span::raw(" ".repeat(widths.ci_review_gap)));
    }

    if widths.review > 0 {
        let indicator = review_indicator(subject);
        let review_cell = indicator.as_ref().map(|value| value.text).unwrap_or("");
        let padded = pad_right(
            &truncate_with_suffix(review_cell, widths.review),
            widths.review,
        );
        if let Some(indicator) = indicator {
            header_spans.push(Span::styled(padded, indicator.style));
        } else {
            header_spans.push(Span::raw(padded));
        }
    }

    if widths.indicator_kind_gap > 0 {
        header_spans.push(Span::raw(" ".repeat(widths.indicator_kind_gap)));
    }

    header_spans.push(Span::styled(
        kind_cell,
        Style::default().fg(kind_color(&subject.kind)),
    ));
    header_spans.push(Span::raw(" "));
    header_spans.push(Span::styled(
        time_cell,
        Style::default().fg(Color::DarkGray),
    ));

    let header = Line::from(header_spans);
    let title_text = truncate_with_suffix(&subject.title, widths.title);
    let title = Line::from(vec![Span::raw(indent.clone()), Span::raw(title_text)]);

    let mut lines = vec![header, title];
    lines.extend(activity.into_iter().map(|(text, style)| {
        Line::from(vec![Span::raw(indent.clone()), Span::styled(text, style)])
    }));
    if add_spacer {
        lines.push(Line::from(Span::raw(" ")));
    }

    ListItem::new(lines).style(style)
}

#[derive(Debug, Default)]
struct LayoutMax {
    max_kind: usize,
    max_time: usize,
    max_title: usize,
    max_repo: usize,
    max_ci: usize,
    max_review: usize,
}

fn update_layout_max<T: ListItemLike>(layout_max: &mut LayoutMax, items: &[T], times: &[String]) {
    layout_max.max_time = layout_max.max_time.max(
        times
            .iter()
            .map(|time| time.chars().count())
            .max()
            .unwrap_or(0),
    );
    layout_max.max_kind = layout_max.max_kind.max(
        items
            .iter()
            .map(|item| item.subject().kind.chars().count())
            .max()
            .unwrap_or(0),
    );
    layout_max.max_title = layout_max.max_title.max(
        items
            .iter()
            .map(|item| item.subject().title.chars().count())
            .max()
            .unwrap_or(0),
    );
    layout_max.max_repo = layout_max.max_repo.max(
        items
            .iter()
            .map(|item| {
                repo_label_width(item.repo_full_name(), item.subject().author.as_deref())
                    + status_prefix_len(item.subject())
                    + subject_number_label(item.subject()).map_or(0, |number| number.len() + 1)
            })
            .max()
            .unwrap_or(0),
    );
    if items
        .iter()
        .any(|item| ci_indicator(item.subject()).is_some())
    {
        layout_max.max_ci = MAX_CI_WIDTH;
    }
    if items
        .iter()
        .any(|item| effective_review_indicator_status(item.subject()).is_some())
    {
        layout_max.max_review = MAX_REVIEW_WIDTH;
    }
}

fn collect_layout_max(
    notifications: &[Notification],
    notification_times: &[String],
    my_prs: &[MyPullRequest],
    my_pr_times: &[String],
) -> LayoutMax {
    let mut layout_max = LayoutMax::default();
    update_layout_max(&mut layout_max, notifications, notification_times);
    update_layout_max(&mut layout_max, my_prs, my_pr_times);
    layout_max
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotificationBucket {
    MyDraftPrs,
    MyPrs,
    NeedsReview,
    NeedsAction,
    WaitingOnCi,
    ReadyToMerge,
    Other,
    Draft,
}

impl NotificationBucket {
    fn title(self) -> &'static str {
        match self {
            Self::MyDraftPrs => "My Draft PRs",
            Self::MyPrs => "My PRs",
            Self::NeedsReview => "Needs Review",
            Self::NeedsAction => "Needs Action",
            Self::WaitingOnCi => "Waiting on CI",
            Self::ReadyToMerge => "Ready to Merge",
            Self::Other => "Other",
            Self::Draft => "Draft",
        }
    }

    fn header_style(self) -> Style {
        let color = match self {
            Self::MyDraftPrs => Color::Gray,
            Self::MyPrs => Color::Cyan,
            Self::NeedsReview => Color::Yellow,
            Self::NeedsAction => Color::Red,
            Self::WaitingOnCi => Color::LightBlue,
            Self::ReadyToMerge => Color::Green,
            Self::Other => Color::DarkGray,
            Self::Draft => Color::Gray,
        };

        Style::default().fg(color).add_modifier(Modifier::BOLD)
    }
}

fn build_stack_item(
    entry: &BucketEntry<'_>,
    pending: &HashMap<usize, Vec<Action>>,
    executing: &HashSet<String>,
    discussions: &HashMap<String, DiscussionInboxUpdate>,
    widths: &LayoutWidths,
    add_spacer: bool,
) -> ListItem<'static> {
    let subject = entry.item.subject();
    let marker = action_marker(false, executing.contains(&subject.url));
    let mut spans = vec![
        Span::styled(
            pad_left(&entry.index.to_string(), widths.index),
            Style::default().add_modifier(Modifier::BOLD),
        ),
        Span::raw(" ".repeat(NUMBER_MARKER_GAP)),
        Span::styled(marker.text, marker.style),
        Span::raw(" ".repeat(MARKER_REPO_GAP)),
    ];
    let mut content = vec![Span::styled(
        format!(
            "{}↳ {} ",
            "  ".repeat(entry.depth.min(3)),
            subject_number_label(subject).unwrap_or_default()
        ),
        Style::default().fg(Color::DarkGray),
    )];
    if let Some(indicator) = ci_indicator(subject) {
        content.push(Span::styled(
            format!("{} ", indicator.text),
            indicator.style,
        ));
    }
    if let Some(indicator) = review_indicator(subject) {
        content.push(Span::styled(
            format!("{} ", indicator.text),
            indicator.style,
        ));
    }
    for prefix in status_prefixes(subject) {
        content.push(Span::styled(prefix.text, prefix.style));
    }
    if let Some(update) = discussions
        .get(&subject.url)
        .filter(|update| !update.activity.is_empty())
    {
        content.push(Span::styled(
            format!("[{} updates] ", update.activity.len()),
            Style::default().fg(Color::Yellow),
        ));
    }
    content.push(Span::raw(subject.title.clone()));
    let mut remaining = widths.title;
    for span in content {
        let text = truncate_with_suffix(&span.content, remaining);
        remaining = remaining.saturating_sub(text.chars().count());
        spans.push(Span::styled(text, span.style));
        if remaining == 0 {
            break;
        }
    }
    let mut lines = vec![Line::from(spans)];
    if add_spacer {
        lines.push(Line::from(" "));
    }
    ListItem::new(lines)
        .style(base_notification_style(false).patch(pending_style(pending.get(&entry.index))))
}

fn build_bucket_sections<'a>(
    notifications: &'a [Notification],
    notification_times: &'a [String],
    my_prs: &'a [MyPullRequest],
    my_pr_times: &'a [String],
) -> Vec<BucketSection<'a>> {
    let mut next_index = 1usize;
    let mut sections = Vec::new();

    for (bucket, keys) in build_bucket_key_sections(notifications, my_prs) {
        let mine: Vec<_> = keys
            .iter()
            .filter_map(|key| match key {
                DisplayEntryKey::MyPullRequest(idx) => Some(*idx),
                _ => None,
            })
            .collect();
        let depths: HashMap<_, _> = stack_order(&mine, my_prs).into_iter().collect();
        let entries: Vec<BucketEntry<'a>> = keys
            .into_iter()
            .filter_map(|key| {
                let item = bucket_item(key, notifications, my_prs)?;
                let entry = BucketEntry {
                    depth: match key {
                        DisplayEntryKey::MyPullRequest(idx) => depths[&idx],
                        _ => 0,
                    },
                    index: next_index,
                    item,
                    relative_time: relative_time_for_key(key, notification_times, my_pr_times),
                };
                next_index += 1;
                Some(entry)
            })
            .collect();

        sections.push(BucketSection { bucket, entries });
    }

    sections
}

// Only connect branches in the same repository; identical fork branch names are unrelated.
fn stack_order(indices: &[usize], prs: &[MyPullRequest]) -> Vec<(usize, usize)> {
    let mut parents = HashMap::new();
    for &child in indices {
        let Some(base) = prs[child].base_ref.as_deref() else {
            continue;
        };
        let candidates: Vec<_> = indices
            .iter()
            .copied()
            .filter(|&parent| {
                parent != child
                    && prs[parent].repository.full_name == prs[child].repository.full_name
                    && prs[parent].head_repository.as_deref()
                        == Some(prs[child].repository.full_name.as_str())
                    && prs[parent].subject.head_ref.as_deref() == Some(base)
            })
            .collect();
        if let [parent] = candidates.as_slice() {
            parents.insert(child, *parent);
        }
    }
    fn append(
        index: usize,
        depth: usize,
        indices: &[usize],
        parents: &HashMap<usize, usize>,
        seen: &mut HashSet<usize>,
        result: &mut Vec<(usize, usize)>,
    ) {
        if !seen.insert(index) {
            return;
        }
        result.push((index, depth));
        for &child in indices {
            if parents.get(&child) == Some(&index) {
                append(child, depth + 1, indices, parents, seen, result);
            }
        }
    }
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for &index in indices {
        let mut root = index;
        let mut path = HashSet::new();
        while let Some(&parent) = parents.get(&root) {
            if !path.insert(root) {
                break;
            }
            root = parent;
        }
        append(root, 0, indices, &parents, &mut seen, &mut result);
    }
    result
}

fn build_bucket_key_sections(
    notifications: &[Notification],
    my_prs: &[MyPullRequest],
) -> Vec<(NotificationBucket, Vec<DisplayEntryKey>)> {
    let mut needs_review = Vec::new();
    let mut needs_action = Vec::new();
    let mut waiting_on_ci = Vec::new();
    let mut ready_to_merge = Vec::new();
    let mut other = Vec::new();
    let mut draft = Vec::new();

    for (idx, notification) in notifications.iter().enumerate() {
        let entry = DisplayEntryKey::Notification(idx);

        match notification_bucket(&BucketItem::Notification(notification)) {
            NotificationBucket::MyDraftPrs | NotificationBucket::MyPrs => {
                unreachable!("notifications use status buckets")
            }
            NotificationBucket::NeedsReview => needs_review.push(entry),
            NotificationBucket::NeedsAction => needs_action.push(entry),
            NotificationBucket::WaitingOnCi => waiting_on_ci.push(entry),
            NotificationBucket::ReadyToMerge => ready_to_merge.push(entry),
            NotificationBucket::Other => other.push(entry),
            NotificationBucket::Draft => draft.push(entry),
        }
    }

    let mut mine: Vec<_> = (0..my_prs.len()).collect();
    mine.sort_by(|&a, &b| {
        let a = &my_prs[a];
        let b = &my_prs[b];
        let a_approved = matches!(a.subject.review_status, Some(ReviewStatus::Approved));
        let b_approved = matches!(b.subject.review_status, Some(ReviewStatus::Approved));
        b_approved
            .cmp(&a_approved)
            .then_with(|| a.repository.full_name.cmp(&b.repository.full_name))
            .then_with(|| pr_number(b).cmp(&pr_number(a)))
    });

    let (my_drafts, mine): (Vec<_>, Vec<_>) = mine
        .into_iter()
        .partition(|&idx| is_draft_pull_request(&my_prs[idx].subject));
    let mine = stack_order(&mine, my_prs).into_iter().map(|(idx, _)| idx);
    let my_drafts: Vec<_> = stack_order(&my_drafts, my_prs)
        .into_iter()
        .map(|(idx, _)| idx)
        .collect();
    let mut sections = vec![(
        NotificationBucket::MyPrs,
        mine.map(DisplayEntryKey::MyPullRequest).collect(),
    )];
    if !my_drafts.is_empty() {
        sections.push((
            NotificationBucket::MyDraftPrs,
            my_drafts
                .into_iter()
                .map(DisplayEntryKey::MyPullRequest)
                .collect(),
        ));
    }
    sections.extend([
        (NotificationBucket::ReadyToMerge, ready_to_merge),
        (NotificationBucket::NeedsAction, needs_action),
        (NotificationBucket::WaitingOnCi, waiting_on_ci),
        (NotificationBucket::NeedsReview, needs_review),
    ]);
    if !other.is_empty() {
        sections.push((NotificationBucket::Other, other));
    }
    sections.push((NotificationBucket::Draft, draft));

    sections
}

pub fn display_order(
    notifications: &[Notification],
    my_prs: &[MyPullRequest],
) -> Vec<DisplayEntryKey> {
    build_bucket_key_sections(notifications, my_prs)
        .into_iter()
        .flat_map(|(_, entries)| entries)
        .collect()
}

pub fn display_entry_key(
    index: usize,
    notifications: &[Notification],
    my_prs: &[MyPullRequest],
) -> Option<DisplayEntryKey> {
    if index == 0 {
        return None;
    }

    display_order(notifications, my_prs).get(index - 1).copied()
}

fn pr_number(pr: &MyPullRequest) -> u64 {
    pr.url
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .and_then(|number| number.parse().ok())
        .unwrap_or(0)
}

pub fn my_pr_search_items(
    app: &AppState,
    results: &[(usize, usize)],
    width: u16,
) -> Vec<ListItem<'static>> {
    let layout_max = collect_layout_max(&[], &[], &app.my_prs, &app.my_pr_relative_times);
    let widths = layout_widths(
        width,
        app.notifications.len() + app.my_prs.len(),
        &layout_max,
    );
    results
        .iter()
        .enumerate()
        .map(|(position, &(index, pr_index))| {
            let item = BucketItem::MyPullRequest(&app.my_prs[pr_index]);
            build_list_item(
                index,
                &item,
                app.my_pr_relative_times
                    .get(pr_index)
                    .map(String::as_str)
                    .unwrap_or("?"),
                &app.pending,
                &app.executing,
                activity_lines(&item, &app.discussions, MAX_ACTIVITY_PREVIEW_LINES),
                &widths,
                position + 1 < results.len(),
            )
        })
        .collect()
}

fn notification_bucket(item: &BucketItem<'_>) -> NotificationBucket {
    let subject = item.subject();
    if !subject.kind.eq_ignore_ascii_case("pullrequest") || is_terminal_pull_request(subject) {
        return NotificationBucket::Other;
    }

    if is_draft_pull_request(subject) {
        return NotificationBucket::Draft;
    }

    if matches!(subject.ci_status, Some(CiStatus::Failure)) {
        return NotificationBucket::NeedsAction;
    }

    if is_waiting_on_ci(item) {
        return NotificationBucket::WaitingOnCi;
    }

    if matches!(subject.review_status, Some(ReviewStatus::Approved))
        && subject
            .merge_state_status
            .is_some_and(|state| state.is_ready_to_merge())
    {
        return NotificationBucket::ReadyToMerge;
    }

    if !matches!(subject.review_status, Some(ReviewStatus::Approved)) {
        return NotificationBucket::NeedsReview;
    }

    NotificationBucket::Other
}

fn is_terminal_pull_request(subject: &Subject) -> bool {
    subject
        .status
        .iter()
        .any(|status| matches!(status, SubjectStatus::Merged | SubjectStatus::Closed))
}

fn is_draft_pull_request(subject: &Subject) -> bool {
    subject.status.contains(&SubjectStatus::Draft) && !is_terminal_pull_request(subject)
}

fn is_waiting_on_ci(item: &BucketItem<'_>) -> bool {
    item.subject().kind.eq_ignore_ascii_case("pullrequest")
        && !is_terminal_pull_request(item.subject())
        && !is_draft_pull_request(item.subject())
        && matches!(item.subject().review_status, Some(ReviewStatus::Approved))
        && matches!(item.subject().ci_status, Some(CiStatus::Pending))
}

fn draw_command(f: &mut Frame, area: Rect, app: &AppState) {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(2), Constraint::Min(1)])
        .split(area);

    let prompt = Paragraph::new("> ").style(Style::default().bg(Color::DarkGray));
    f.render_widget(prompt, chunks[0]);
    f.render_widget(&app.input, chunks[1]);
    let page = app.inbox_page;
    let mut hints = Vec::new();
    if app.command_draft.is_some() {
        hints.push("Targets locked · Esc clear".to_string());
    }
    if page.previous.is_some() || page.next.is_some() {
        let total = app.my_prs.len() + app.notifications.len();
        hints.push(format!("{}–{} of {total}", page.first, page.last));
        if page.previous.is_some() {
            hints.push("[ prev".into());
        }
        if page.next.is_some() {
            hints.push("] next".into());
        }
    }
    if !hints.is_empty() && area.height > 1 {
        f.render_widget(
            Paragraph::new(hints.join(" · ")).style(Style::default().fg(Color::Gray)),
            Rect::new(area.x, area.y + 1, area.width, 1),
        );
    }
}

fn draw_status(f: &mut Frame, area: Rect, lines: Vec<String>) {
    let lines: Vec<Line> = lines.into_iter().map(Line::from).collect();
    let paragraph = Paragraph::new(lines).block(Block::default());
    f.render_widget(paragraph, area);
}

fn build_status_lines(width: u16, status: Option<&str>) -> Vec<String> {
    let width = (width as usize).max(1);
    let mut lines = Vec::new();

    let status = status.map(str::trim).filter(|text| !text.is_empty());
    if let Some(status) = status {
        lines.push(truncate_with_suffix(status, width));
    } else {
        lines.push(String::new());
    }

    lines.extend(select_legend_lines(width));
    lines
}

fn select_legend_lines(width: usize) -> Vec<String> {
    // Prefer the most descriptive legend that fits the width, even if it needs multiple lines.
    for variant in LEGEND_VARIANTS {
        let single = format!("{}  |  {}", variant.commands, variant.targets);
        if single.chars().count() <= width {
            return vec![single];
        }
        if variant.commands.chars().count() <= width && variant.targets.chars().count() <= width {
            return vec![variant.commands.to_string(), variant.targets.to_string()];
        }
    }

    vec![
        truncate_with_suffix(COMMANDS_TINY, width),
        truncate_with_suffix(TARGETS_TINY, width),
    ]
}

struct StatusLabel {
    text: String,
    style: Style,
}

struct Marker {
    text: &'static str,
    style: Style,
}

struct CiIndicator {
    text: &'static str,
    style: Style,
}

struct ReviewIndicator {
    text: &'static str,
    style: Style,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReviewIndicatorStatus {
    Conflicts,
    Approved,
    ReviewRequired,
    ChangesRequested,
}

impl ReviewIndicatorStatus {
    fn text(self) -> &'static str {
        match self {
            Self::Conflicts => "!",
            Self::Approved => "A",
            Self::ReviewRequired => "?",
            Self::ChangesRequested => "X",
        }
    }

    fn color(self) -> Color {
        match self {
            Self::Conflicts | Self::ChangesRequested => Color::Red,
            Self::Approved => Color::Green,
            Self::ReviewRequired => Color::Yellow,
        }
    }

    fn target(self) -> char {
        match self {
            Self::Conflicts => '!',
            Self::Approved => 'a',
            Self::ReviewRequired => '?',
            Self::ChangesRequested => 'x',
        }
    }
}

// Keep Draft first so draft+closed/merged states stay visible in the prefix.
const STATUS_ORDER: [SubjectStatus; 3] = [
    SubjectStatus::Draft,
    SubjectStatus::Merged,
    SubjectStatus::Closed,
];

fn ordered_statuses(subject: &Subject) -> impl Iterator<Item = SubjectStatus> + '_ {
    STATUS_ORDER
        .iter()
        .copied()
        .filter(|status| subject.status.contains(status))
}

fn status_prefix_len(subject: &Subject) -> usize {
    ordered_statuses(subject)
        .map(|status| status.label().chars().count() + 3)
        .sum()
}

fn status_prefixes(subject: &Subject) -> Vec<StatusLabel> {
    ordered_statuses(subject)
        .map(|status| StatusLabel {
            text: format!("[{}] ", status.label()),
            style: Style::default()
                .fg(status_color(status))
                .add_modifier(Modifier::BOLD),
        })
        .collect()
}

fn status_color(status: SubjectStatus) -> Color {
    match status {
        SubjectStatus::Draft => Color::Gray,
        SubjectStatus::Merged => Color::Magenta,
        SubjectStatus::Closed => Color::Red,
    }
}

fn ci_indicator(subject: &Subject) -> Option<CiIndicator> {
    let status = subject.ci_status?;
    let (text, color) = match status {
        CiStatus::Success => ("✓", Color::Green),
        CiStatus::Pending => ("↻", Color::LightBlue),
        CiStatus::Failure => ("✗", Color::Red),
    };
    Some(CiIndicator {
        text,
        style: Style::default().fg(color).add_modifier(Modifier::BOLD),
    })
}

fn review_indicator(subject: &Subject) -> Option<ReviewIndicator> {
    let status = effective_review_indicator_status(subject)?;
    Some(ReviewIndicator {
        text: status.text(),
        style: Style::default()
            .fg(status.color())
            .add_modifier(Modifier::BOLD),
    })
}

fn effective_review_indicator_status(subject: &Subject) -> Option<ReviewIndicatorStatus> {
    if matches!(subject.merge_state_status, Some(MergeStateStatus::Dirty)) {
        return Some(ReviewIndicatorStatus::Conflicts);
    }

    let status = subject.review_status?;
    if status == ReviewStatus::ReviewRequired
        && subject.status.iter().any(|subject_status| {
            matches!(
                subject_status,
                SubjectStatus::Merged | SubjectStatus::Closed | SubjectStatus::Draft
            )
        })
    {
        // Draft/closed/merged PRs shouldn't display a pending review indicator.
        return None;
    }
    Some(match status {
        ReviewStatus::Approved => ReviewIndicatorStatus::Approved,
        ReviewStatus::ReviewRequired => ReviewIndicatorStatus::ReviewRequired,
        ReviewStatus::ChangesRequested => ReviewIndicatorStatus::ChangesRequested,
    })
}

fn pending_style(pending: Option<&Vec<Action>>) -> Style {
    let Some(actions) = pending else {
        return Style::default();
    };

    let color = actions
        .last()
        .copied()
        .map(action_color)
        .unwrap_or(Color::Reset);

    Style::default().fg(color)
}

fn action_color(action: Action) -> Color {
    match action {
        Action::Open => Color::Blue,
        Action::Yank => Color::Yellow,
        Action::PrettyYank => Color::Yellow,
        Action::Read => Color::DarkGray,
        Action::Done => Color::Green,
        Action::Unsubscribe => Color::Red,
        Action::ReviewCodex => Color::Cyan,
        Action::View => Color::Magenta,
        Action::Branch => Color::LightBlue,
    }
}

fn action_marker(unread: bool, executing: bool) -> Marker {
    if executing {
        return Marker {
            text: "↻",
            style: Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        };
    }

    let text = if unread { "*" } else { " " };
    Marker {
        text,
        style: unread_marker_style(unread),
    }
}

#[derive(Debug)]
struct LayoutWidths {
    index: usize,
    prefix: usize,
    repo: usize,
    ci: usize,
    review: usize,
    ci_review_gap: usize,
    indicator_kind_gap: usize,
    kind: usize,
    time: usize,
    title: usize,
    repo_meta_gap: usize,
}

fn layout_widths(area_width: u16, total_count: usize, layout_max: &LayoutMax) -> LayoutWidths {
    let total = area_width as usize;
    let index = total_count.max(1).to_string().len().max(2);
    let prefix = index + NUMBER_MARKER_GAP + 1 + MARKER_REPO_GAP;
    let available = total.saturating_sub(prefix).max(1);
    let mut repo_meta_gap = REPO_META_GAP;
    let mut time = layout_max.max_time.clamp(MIN_TIME_WIDTH, MAX_TIME_WIDTH);
    let mut kind = layout_max.max_kind.clamp(MIN_KIND_WIDTH, MAX_KIND_WIDTH);
    let mut ci = if layout_max.max_ci > 0 {
        MAX_CI_WIDTH
    } else {
        0
    };
    let mut review = if layout_max.max_review > 0 {
        MAX_REVIEW_WIDTH
    } else {
        0
    };
    let mut ci_review_gap = if ci > 0 && review > 0 {
        CI_REVIEW_GAP
    } else {
        0
    };
    let mut indicator_kind_gap = if ci > 0 || review > 0 {
        INDICATOR_KIND_GAP
    } else {
        0
    };
    let mut meta_width = kind + 1 + time + ci + review + ci_review_gap + indicator_kind_gap;
    let desired_header = layout_max
        .max_repo
        .saturating_add(repo_meta_gap)
        .saturating_add(meta_width);
    let title = layout_max
        .max_title
        .max(desired_header)
        .max(1)
        .min(available);

    if meta_width + repo_meta_gap > title && repo_meta_gap > 1 {
        repo_meta_gap = 1;
    }
    if meta_width + repo_meta_gap > title {
        let max_kind_allowed = title
            .saturating_sub(
                time + 1 + repo_meta_gap + ci + review + ci_review_gap + indicator_kind_gap,
            )
            .max(1);
        kind = kind.min(max_kind_allowed);
        meta_width = kind + 1 + time + ci + review + ci_review_gap + indicator_kind_gap;
    }
    if meta_width + repo_meta_gap > title {
        let max_time_allowed = title
            .saturating_sub(
                kind + 1 + repo_meta_gap + ci + review + ci_review_gap + indicator_kind_gap,
            )
            .max(1);
        time = time.min(max_time_allowed);
        meta_width = kind + 1 + time + ci + review + ci_review_gap + indicator_kind_gap;
    }
    if meta_width + repo_meta_gap > title && ci > 0 {
        ci = 0;
        ci_review_gap = 0;
        indicator_kind_gap = if review > 0 { INDICATOR_KIND_GAP } else { 0 };
        meta_width = kind + 1 + time + review + indicator_kind_gap;
    }
    if meta_width + repo_meta_gap > title && review > 0 {
        review = 0;
        indicator_kind_gap = 0;
        meta_width = kind + 1 + time;
    }

    let repo = title.saturating_sub(meta_width + repo_meta_gap).max(1);

    LayoutWidths {
        index,
        prefix,
        repo,
        ci,
        review,
        ci_review_gap,
        indicator_kind_gap,
        kind,
        time,
        title,
        repo_meta_gap,
    }
}

fn pad_left(value: &str, width: usize) -> String {
    format!("{value:>width$}", width = width)
}

fn pad_right(value: &str, width: usize) -> String {
    format!("{value:<width$}", width = width)
}

fn truncate_with_suffix(value: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }

    let chars: Vec<char> = value.chars().collect();
    if chars.len() <= max {
        return value.to_string();
    }

    if max <= 2 {
        return chars.into_iter().take(max).collect();
    }

    let cut = max - 2;
    let mut truncated: String = chars.iter().take(cut).collect();
    if let Some(space) = truncated.rfind(' ') {
        if space >= 4 {
            truncated.truncate(space);
        }
    }
    if truncated.chars().count() > cut {
        truncated = truncated.chars().take(cut).collect();
    }
    truncated.push_str("..");
    truncated
}

fn subject_number_label(subject: &Subject) -> Option<String> {
    if !subject.kind.eq_ignore_ascii_case("PullRequest")
        && !subject.kind.eq_ignore_ascii_case("Issue")
    {
        return None;
    }
    subject
        .url
        .trim_end_matches('/')
        .rsplit('/')
        .next()?
        .parse::<u64>()
        .ok()
        .map(|number| format!("#{number}"))
}

fn repo_label_width(repo: &str, author: Option<&str>) -> usize {
    let repo_width = repo.chars().count();
    let author_width = author
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| REPO_AUTHOR_SEPARATOR.chars().count() + value.chars().count())
        .unwrap_or(0);
    repo_width + author_width
}

fn render_repo_and_author(
    repo: &str,
    author: Option<&str>,
    max: usize,
) -> (String, Option<String>, usize) {
    if max == 0 {
        return (String::new(), None, 0);
    }

    let author = author.map(str::trim).filter(|value| !value.is_empty());
    if let Some(author) = author {
        let separator_width = REPO_AUTHOR_SEPARATOR.chars().count();
        let max_author = max
            .saturating_sub(separator_width + 1)
            .min(MAX_AUTHOR_WIDTH);
        if max_author >= MIN_AUTHOR_WIDTH {
            let author_text = truncate_with_suffix(author, max_author);
            let author_width = author_text.chars().count();
            if author_width >= MIN_AUTHOR_WIDTH {
                let repo_max = max.saturating_sub(separator_width + author_width).max(1);
                let repo_text = truncate_with_suffix(repo, repo_max);
                let used = repo_text.chars().count() + separator_width + author_width;
                return (repo_text, Some(author_text), used);
            }
        }
    }

    let repo_text = truncate_with_suffix(repo, max);
    let used = repo_text.chars().count();
    (repo_text, None, used)
}

fn unread_marker_style(unread: bool) -> Style {
    if unread {
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(READ_NOTIFICATION_COLOR)
    }
}

fn base_notification_style(unread: bool) -> Style {
    if unread {
        Style::default()
    } else {
        Style::default().fg(READ_NOTIFICATION_COLOR)
    }
}

fn kind_color(kind: &str) -> Color {
    match kind.to_ascii_lowercase().as_str() {
        "pullrequest" => Color::Cyan,
        "issue" => Color::Yellow,
        "release" => Color::Green,
        "discussion" => Color::Blue,
        _ => Color::Cyan,
    }
}

fn build_target_map(
    notifications: &[Notification],
    my_prs: &[MyPullRequest],
    indices: &HashSet<usize>,
) -> HashMap<char, Vec<usize>> {
    let mut targets: HashMap<char, Vec<usize>> = HashMap::new();

    for (display_idx, key) in display_order(notifications, my_prs).into_iter().enumerate() {
        let index = display_idx + 1;
        if !indices.contains(&index) {
            continue;
        }
        let Some(item) = bucket_item(key, notifications, my_prs) else {
            continue;
        };

        if matches!(item, BucketItem::Notification(notification) if notification.unread) {
            targets.entry('u').or_default().push(index);
        }

        if is_waiting_on_ci(&item) {
            targets.entry('w').or_default().push(index);
        }

        push_status_targets(&mut targets, index, item.subject());
    }

    targets
}

fn push_status_targets(targets: &mut HashMap<char, Vec<usize>>, index: usize, subject: &Subject) {
    for status in ordered_statuses(subject) {
        let key = match status {
            SubjectStatus::Merged => 'm',
            SubjectStatus::Closed => 'c',
            SubjectStatus::Draft => 'f',
        };
        targets.entry(key).or_default().push(index);
    }
    if let Some(review_status) = effective_review_indicator_status(subject) {
        targets
            .entry(review_status.target())
            .or_default()
            .push(index);
    }
}

#[cfg(test)]
pub fn build_pending_map(
    input: &str,
    notifications: &[Notification],
    my_prs: &[MyPullRequest],
) -> HashMap<usize, Vec<Action>> {
    build_visible_pending_map(
        input,
        notifications,
        my_prs,
        notifications.len() + my_prs.len(),
    )
}

#[cfg(test)]
pub fn build_visible_pending_map(
    input: &str,
    notifications: &[Notification],
    my_prs: &[MyPullRequest],
    visible_count: usize,
) -> HashMap<usize, Vec<Action>> {
    let indices = (1..=visible_count.min(notifications.len() + my_prs.len())).collect();
    build_pending_map_for_indices(input, notifications, my_prs, &indices)
}

pub fn build_pending_map_for_indices(
    input: &str,
    notifications: &[Notification],
    my_prs: &[MyPullRequest],
    indices: &HashSet<usize>,
) -> HashMap<usize, Vec<Action>> {
    let targets = build_target_map(notifications, my_prs, indices);
    let mut parsed = crate::commands::parse_commands(
        input,
        indices.iter().copied().max().unwrap_or(0),
        &targets,
    );
    parsed.retain(|index, _| indices.contains(index));
    filter_pending_actions(parsed, notifications, my_prs)
}

fn filter_pending_actions(
    parsed: HashMap<usize, Vec<Action>>,
    notifications: &[Notification],
    my_prs: &[MyPullRequest],
) -> HashMap<usize, Vec<Action>> {
    let mut filtered: HashMap<usize, Vec<Action>> = HashMap::new();

    for (index, actions) in parsed {
        let entry = match display_entry_key(index, notifications, my_prs) {
            Some(DisplayEntryKey::Notification(idx)) => {
                notifications
                    .get(idx)
                    .map(|notification| PendingEntry::Notification {
                        is_pull_request: notification
                            .subject
                            .kind
                            .eq_ignore_ascii_case("pullrequest"),
                    })
            }
            Some(DisplayEntryKey::MyPullRequest(idx)) => {
                my_prs.get(idx).map(|_| PendingEntry::MyPullRequest)
            }
            None => None,
        };

        let Some(entry) = entry else {
            continue;
        };

        let allowed: Vec<Action> = actions
            .into_iter()
            .filter(|action| action_allowed(action, &entry))
            .collect();
        if !allowed.is_empty() {
            filtered.insert(index, allowed);
        }
    }

    filtered
}

enum PendingEntry {
    Notification { is_pull_request: bool },
    MyPullRequest,
}

fn action_allowed(action: &Action, entry: &PendingEntry) -> bool {
    match entry {
        PendingEntry::Notification { is_pull_request } => {
            if matches!(action, Action::Branch | Action::PrettyYank | Action::View) {
                *is_pull_request
            } else {
                true
            }
        }
        // My PRs don't have notification semantics, so ignore read/done; q maps to ignore.
        PendingEntry::MyPullRequest => matches!(
            action,
            Action::Open
                | Action::Yank
                | Action::PrettyYank
                | Action::Unsubscribe
                | Action::ReviewCodex
                | Action::View
                | Action::Branch
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::DisplayEntryKey;
    use super::{
        action_marker, activity_line, base_notification_style, build_bucket_sections,
        build_pending_map, build_status_lines, build_visible_pending_map, ci_indicator,
        collect_layout_max, kind_color, layout_widths, notification_bucket, pending_style,
        render_repo_and_author, review_indicator, select_legend_lines, status_prefixes,
        truncate_with_suffix, BucketItem, LayoutMax, NotificationBucket, COMMANDS_FULL,
        READ_NOTIFICATION_COLOR, TARGETS_FULL,
    };
    use crate::discussion::{
        Actor, DiscussionActivity, DiscussionComment, PullRequestDiscussion, ReviewLocation,
        ReviewThread,
    };
    use crate::types::{
        Action, CiStatus, MergeStateStatus, MyPullRequest, Notification, Repository, ReviewStatus,
        Subject, SubjectStatus,
    };
    use crate::DiscussionInboxUpdate;
    use chrono::{TimeZone, Utc};
    use ratatui::layout::Rect;
    use ratatui::style::{Color, Modifier, Style};
    use std::collections::HashMap;
    use std::collections::HashSet;

    fn sample_bucket_notification(
        id: &str,
        reason: &str,
        kind: &str,
        status: Vec<SubjectStatus>,
        ci_status: Option<CiStatus>,
        review_status: Option<ReviewStatus>,
        merge_state_status: Option<MergeStateStatus>,
    ) -> Notification {
        let path = if kind.eq_ignore_ascii_case("pullrequest") {
            format!("pull/{id}")
        } else {
            format!("issues/{id}")
        };

        Notification {
            id: format!("thread-{id}"),
            node_id: format!("node-{id}"),
            subject_id: None,
            unread: true,
            reason: reason.to_string(),
            updated_at: "2024-01-01T00:00:00Z".to_string(),
            subject: Subject {
                title: format!("Notification {id}"),
                url: format!("https://github.com/acme/widgets/{path}"),
                kind: kind.to_string(),
                author: None,
                status,
                ci_status,
                review_status,
                merge_state_status,
                head_ref: None,
            },
            repository: Repository {
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                merge_settings: None,
            },
            url: format!("https://github.com/acme/widgets/{path}"),
        }
    }

    fn sample_bucket_my_pr(
        id: &str,
        ci_status: Option<CiStatus>,
        review_status: Option<ReviewStatus>,
        merge_state_status: Option<MergeStateStatus>,
    ) -> MyPullRequest {
        MyPullRequest {
            base_ref: None,
            head_repository: None,
            id: format!("pr-{id}"),
            updated_at: "2024-01-01T00:00:00Z".to_string(),
            subject: Subject {
                title: format!("My PR {id}"),
                url: format!("https://github.com/acme/widgets/pull/{id}"),
                kind: "PullRequest".to_string(),
                author: None,
                status: Vec::new(),
                ci_status,
                review_status,
                merge_state_status,
                head_ref: None,
            },
            repository: Repository {
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                merge_settings: None,
            },
            url: format!("https://github.com/acme/widgets/pull/{id}"),
        }
    }

    fn stacked_prs() -> Vec<MyPullRequest> {
        (1..=3)
            .map(|id| {
                let mut pr =
                    sample_bucket_my_pr(&id.to_string(), Some(CiStatus::Success), None, None);
                pr.subject.head_ref = Some(format!("rollout-{id}"));
                pr.base_ref = Some(if id == 1 {
                    "main".to_string()
                } else {
                    format!("rollout-{}", id - 1)
                });
                pr.head_repository = Some("acme/widgets".to_string());
                pr
            })
            .collect()
    }

    #[test]
    fn stacks_follow_dependency_order_and_keep_each_target() {
        let prs = stacked_prs();
        assert_eq!(
            super::stack_order(&[2, 1, 0], &prs),
            vec![(0, 0), (1, 1), (2, 2)]
        );
        assert_eq!(
            super::display_order(&[], &prs),
            vec![
                DisplayEntryKey::MyPullRequest(0),
                DisplayEntryKey::MyPullRequest(1),
                DisplayEntryKey::MyPullRequest(2),
            ]
        );
        let sections = build_bucket_sections(&[], &[], &prs, &[]);
        let section = &sections[0];
        assert_eq!(
            section
                .fit(0, Rect::new(0, 0, 100, 5), &HashMap::new())
                .activity_limits
                .len(),
            2
        );
        let mut app = crate::AppState::new(false, Default::default());
        app.my_prs = prs;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 6)).unwrap();
        terminal
            .draw(|frame| {
                super::draw_lists(frame, frame.area(), &app);
            })
            .unwrap();
        let buffer = terminal.backend().buffer();
        let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert!(text.contains("3 of 3 shown"));
        assert!(text.contains("↳ #2"));
        assert!(text.contains("↳ #3"));
        assert!(text.contains("My PR 3"));
    }

    #[test]
    fn stacks_require_unambiguous_repository_branches_and_handle_cycles() {
        let mut prs = stacked_prs();
        prs[0].head_repository = Some("someone/widgets".to_string());
        assert_eq!(
            super::stack_order(&[2, 1, 0], &prs),
            vec![(1, 0), (2, 1), (0, 0)]
        );
        prs[0].head_repository = Some("acme/widgets".to_string());
        prs[0].base_ref = Some("rollout-3".to_string());
        let order = super::stack_order(&[2, 1, 0], &prs);
        assert_eq!(order.len(), 3);
        assert_eq!(
            order
                .iter()
                .map(|(idx, _)| idx)
                .collect::<HashSet<_>>()
                .len(),
            3
        );
        prs[0].base_ref = None;
        prs[2].subject.head_ref = prs[0].subject.head_ref.clone();
        assert!(super::stack_order(&[2, 1, 0], &prs).contains(&(1, 0)));
    }

    #[test]
    fn my_prs_order_is_stable_across_ci_changes_and_all_rows_fit() {
        let mut prs: Vec<_> = (1..=8)
            .map(|id| sample_bucket_my_pr(&id.to_string(), None, None, None))
            .collect();
        prs[0].repository.full_name = "acme/aaa".to_string();
        let before = super::display_order(&[], &prs);
        assert_eq!(before[0], super::DisplayEntryKey::MyPullRequest(0));
        assert_eq!(before[1], super::DisplayEntryKey::MyPullRequest(7));
        prs[7].subject.ci_status = Some(CiStatus::Failure);
        assert_eq!(before, super::display_order(&[], &prs));
        let sections = build_bucket_sections(&[], &[], &prs, &[]);
        let slice = sections[0].fit(0, Rect::new(0, 0, 100, 40), &HashMap::new());
        assert_eq!(slice.area.height, 25);
        assert_eq!(slice.activity_limits.len(), 8);
        assert!(sections
            .iter()
            .skip(1)
            .all(|section| section.entries.is_empty()));
    }

    #[test]
    fn approved_my_prs_come_first_with_drafts_last() {
        let mut prs: Vec<_> = (1..=6)
            .map(|id| sample_bucket_my_pr(&id.to_string(), None, None, None))
            .collect();
        prs[0].repository.full_name = "acme/aaa".into();
        prs[1].repository.full_name = "acme/zzz".into();
        prs[1].subject.review_status = Some(ReviewStatus::Approved);
        prs[1].subject.ci_status = Some(CiStatus::Failure);
        prs[1].subject.merge_state_status = Some(MergeStateStatus::Dirty);
        for pr in &mut prs[2..4] {
            pr.repository.full_name = "acme/bbb".into();
            pr.subject.review_status = Some(ReviewStatus::Approved);
        }
        prs[3].subject.ci_status = Some(CiStatus::Pending);
        prs[5].repository.full_name = "acme/aaa".into();
        prs[5].subject.review_status = Some(ReviewStatus::Approved);
        prs[5].subject.status = vec![SubjectStatus::Draft];

        let expected = [3, 2, 1, 0, 4, 5].map(super::DisplayEntryKey::MyPullRequest);
        assert_eq!(super::display_order(&[], &prs), expected);
        let sections = build_bucket_sections(&[], &[], &prs, &[]);
        assert_eq!(sections[0].bucket, NotificationBucket::MyPrs);
        assert_eq!(sections[0].entries.len(), 5);
        assert_eq!(sections[1].bucket, NotificationBucket::MyDraftPrs);
        for (offset, key) in expected.into_iter().enumerate() {
            assert_eq!(super::display_entry_key(offset + 1, &[], &prs), Some(key));
        }
        assert_eq!(sections[1].entries[0].index, 6);
    }

    #[test]
    fn my_draft_prs_follow_non_drafts_and_keep_action_indices() {
        let mut prs: Vec<_> = (1..=4)
            .map(|id| sample_bucket_my_pr(&id.to_string(), None, None, None))
            .collect();
        prs[0].subject.status = vec![SubjectStatus::Draft];
        prs[2].subject.status = vec![SubjectStatus::Draft];
        prs[3].subject.status = vec![SubjectStatus::Draft, SubjectStatus::Closed];
        let sections = build_bucket_sections(&[], &[], &prs, &[]);
        assert_eq!(sections[0].bucket, NotificationBucket::MyPrs);
        assert_eq!(sections[0].entries.len(), 2);
        assert_eq!(sections[1].bucket, NotificationBucket::MyDraftPrs);
        assert_eq!(sections[1].bucket.title(), "My Draft PRs");
        assert_eq!(sections[1].entries.len(), 2);

        let expected = [3, 1, 2, 0].map(super::DisplayEntryKey::MyPullRequest);
        assert_eq!(super::display_order(&[], &prs), expected);
        for (offset, key) in expected.into_iter().enumerate() {
            assert_eq!(super::display_entry_key(offset + 1, &[], &prs), Some(key));
        }
        assert_eq!(sections[1].entries[0].index, 3);
    }

    #[test]
    fn my_pr_rows_align_with_other_sections() {
        let mut app = crate::AppState::new(false, Default::default());
        let mut mine = sample_bucket_my_pr("1", None, None, None);
        mine.repository.full_name = "acme/long-repository".into();
        mine.subject.title = "Own title".into();
        let mut other =
            sample_bucket_notification("2", "mention", "PullRequest", Vec::new(), None, None, None);
        other.subject.title = "Other title".into();
        app.my_prs = vec![mine];
        app.notifications = vec![other];
        app.my_pr_relative_times = vec!["9m".into()];
        app.relative_times = vec!["2m".into()];
        for width in [80, 120] {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 30)).unwrap();
            terminal
                .draw(|frame| {
                    super::draw_lists(frame, frame.area(), &app);
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            let rows: Vec<String> = buffer
                .content
                .chunks(width as usize)
                .map(|row| row.iter().map(|cell| cell.symbol()).collect())
                .collect();
            let own_header = rows
                .iter()
                .find(|row| row.contains("acme/long-repository"))
                .unwrap();
            let other_header = rows
                .iter()
                .find(|row| row.contains("acme/widgets"))
                .unwrap();
            assert_eq!(
                own_header.find("PullRequest"),
                other_header.find("PullRequest")
            );
            assert!(own_header.contains("PullRequest"));
            assert!(own_header.contains("#1"));
            assert!(other_header.contains("#2"));
            assert_eq!(own_header.find("9m"), other_header.find("2m"));
            let own_title = rows
                .iter()
                .position(|row| row.contains("Own title"))
                .unwrap();
            let other_title = rows
                .iter()
                .position(|row| row.contains("Other title"))
                .unwrap();
            assert_eq!(
                rows[own_title].find("Own title"),
                rows[other_title].find("Other title")
            );
            assert!(rows[own_title - 1].contains("acme/long-repository"));
            assert!(rows[other_title - 1].contains("acme/widgets"));
        }
    }

    #[test]
    fn oversized_activity_keeps_review_rows_visible_and_targetable() {
        let mut app = crate::AppState::new(false, Default::default());
        app.notifications = (1..=3)
            .map(|id| {
                sample_bucket_notification(
                    &id.to_string(),
                    "review_requested",
                    "PullRequest",
                    Vec::new(),
                    None,
                    None,
                    None,
                )
            })
            .collect();
        let activity = DiscussionActivity::HeadUpdated {
            previous: "abcdef1".into(),
            current: "abcdef2".into(),
        };
        for notification in &app.notifications {
            let mut update = discussion_update(review_thread(false, Vec::new()), activity.clone());
            update.activity = vec![activity.clone(); 100];
            update.pr_url = notification.subject.url.clone();
            app.discussions.insert(update.pr_url.clone(), update);
        }

        for (height, expected_count) in [(3, 0), (4, 1), (5, 1), (25, 3)] {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, height)).unwrap();
            terminal
                .draw(|frame| {
                    super::draw_lists(frame, frame.area(), &app);
                })
                .unwrap();
            let rendered: String = terminal
                .backend()
                .buffer()
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            assert!(rendered.contains("Needs Review (3)"));
            assert_eq!(rendered.matches("Notification ").count(), expected_count);
            let sections = build_bucket_sections(&app.notifications, &[], &[], &[]);
            let section = sections
                .iter()
                .find(|section| section.bucket == NotificationBucket::NeedsReview)
                .unwrap();
            assert_eq!(
                section
                    .fit(0, Rect::new(0, 0, 100, height), &app.discussions)
                    .activity_limits
                    .len(),
                expected_count
            );
            if height == 5 {
                assert!(rendered.contains("100 more updates"));
            }
            if height == 25 {
                assert_eq!(rendered.matches("96 more updates").count(), 3);
            }
        }
        assert_eq!(
            super::inbox_page(Rect::new(0, 0, 100, 80), &app)
                .indices()
                .collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
    }

    #[test]
    fn my_pr_header_counts_rows_that_fit_the_terminal() {
        let mut app = crate::AppState::new(false, Default::default());
        app.my_prs = (1..=12)
            .map(|id| sample_bucket_my_pr(&id.to_string(), None, None, None))
            .collect();
        for (height, expected_count) in [(4, 1), (7, 2), (30, 9), (40, 12)] {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, height)).unwrap();
            terminal
                .draw(|frame| {
                    super::draw_lists(frame, frame.area(), &app);
                })
                .unwrap();
            let header: String = terminal.backend().buffer().content[..100]
                .iter()
                .map(|cell| cell.symbol())
                .collect();
            assert!(
                header.contains(&format!(
                    "My PRs · {expected_count} of 12 shown · / find all"
                )),
                "{header}"
            );
        }
    }

    #[test]
    fn github_number_survives_repository_truncation_and_is_distinct_from_action_number() {
        let mut app = crate::AppState::new(false, Default::default());
        let mut mine = sample_bucket_my_pr("1842", None, None, None);
        mine.repository.full_name = "acme/a-very-long-repository-name-that-needs-truncating".into();
        app.my_prs = vec![mine];
        for width in [40, 80, 120] {
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 10)).unwrap();
            terminal
                .draw(|frame| {
                    super::draw_lists(frame, frame.area(), &app);
                })
                .unwrap();
            let cells = &terminal.backend().buffer().content[width as usize..2 * width as usize];
            let header: String = cells.iter().map(|cell| cell.symbol()).collect();
            assert!(header.contains("#1842"), "{header}");
            let hash = cells.iter().position(|cell| cell.symbol() == "#").unwrap();
            assert_eq!(cells[hash].fg, Color::DarkGray);
            let action = cells[..hash]
                .iter()
                .find(|cell| cell.symbol() == "1")
                .unwrap();
            assert!(action.modifier.contains(Modifier::BOLD));
        }
    }

    #[test]
    fn status_colors_distinguish_progress_from_failures() {
        let mut pr = sample_bucket_my_pr(
            "1",
            Some(CiStatus::Pending),
            Some(ReviewStatus::Approved),
            None,
        );
        assert_eq!(
            ci_indicator(&pr.subject).unwrap().style.fg,
            Some(Color::LightBlue)
        );
        assert_eq!(
            super::review_indicator(&pr.subject).unwrap().style.fg,
            Some(Color::Green)
        );
        pr.subject.ci_status = Some(CiStatus::Failure);
        assert_eq!(
            ci_indicator(&pr.subject).unwrap().style.fg,
            Some(Color::Red)
        );
        pr.subject.review_status = Some(ReviewStatus::ChangesRequested);
        assert_eq!(
            super::review_indicator(&pr.subject).unwrap().style.fg,
            Some(Color::Red)
        );
        pr.subject.merge_state_status = Some(MergeStateStatus::Dirty);
        assert_eq!(
            super::review_indicator(&pr.subject).unwrap().style.fg,
            Some(Color::Red)
        );
        assert_eq!(super::status_color(SubjectStatus::Draft), Color::Gray);
    }

    #[test]
    fn paging_walks_every_rendered_row_and_keeps_commands_locked() {
        use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};

        let mut app = crate::AppState::new(true, Default::default());
        app.my_prs = stacked_prs();
        app.notifications = (10..=14)
            .map(|id| {
                sample_bucket_notification(
                    &id.to_string(),
                    "mention",
                    "Issue",
                    vec![],
                    None,
                    None,
                    None,
                )
            })
            .collect();
        let activity = DiscussionActivity::HeadUpdated {
            previous: "old".into(),
            current: "new".into(),
        };
        let mut discussion = discussion_update(review_thread(false, vec![]), activity.clone());
        discussion.activity = vec![activity; 5];
        app.discussions
            .insert(discussion.pr_url.clone(), discussion);

        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 13)).unwrap();
        let mut render = |app: &mut crate::AppState| -> String {
            terminal
                .draw(|f| super::draw(f, app))
                .unwrap()
                .buffer
                .content
                .iter()
                .map(|c| c.symbol())
                .collect()
        };
        let client = reqwest::Client::new();
        let (refresh, _) = tokio::sync::mpsc::channel(1);
        let (events, _) = tokio::sync::mpsc::channel(1);
        let press = |app: &mut crate::AppState, code| {
            crate::handle_input(
                Event::Key(KeyEvent::new(code, KeyModifiers::NONE)),
                app,
                &refresh,
                &events,
                &client,
                "unused",
            )
            .unwrap();
        };

        let first = render(&mut app);
        assert!(first.contains("1–1 of 8 · ] next"));
        assert!(first.contains("My PR 1"));
        press(&mut app, KeyCode::PageUp);
        assert_eq!(render(&mut app), first);

        press(&mut app, KeyCode::Char(']'));
        let second = render(&mut app);
        assert!(second.contains("2–4 of 8 · [ prev · ] next"));
        assert!(second.contains("↳ #2") && second.contains("↳ #3"));
        assert!(second.contains("Notification 10"));
        assert!(!second.contains("Notification 11"));
        for ch in "1-4Y".chars() {
            press(&mut app, KeyCode::Char(ch));
        }
        let targets = HashMap::from([
            (2, vec![Action::Yank]),
            (3, vec![Action::Yank]),
            (4, vec![Action::Yank]),
        ]);
        assert_eq!(app.pending, targets);
        press(&mut app, KeyCode::PageDown);
        assert!(render(&mut app).contains("5–6 of 8"));
        assert_eq!(app.resolve_command_targets().unwrap(), targets);
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::PageDown);
        let last = render(&mut app);
        assert!(last.contains("7–8 of 8 · [ prev") && !last.contains("] next"));
        assert!(last.contains("Notification 14"));
        press(&mut app, KeyCode::PageDown);
        assert_eq!(render(&mut app), last);
        press(&mut app, KeyCode::Char('['));
        assert!(render(&mut app).contains("5–6 of 8"));
        press(&mut app, KeyCode::PageUp);
        assert_eq!(render(&mut app), second);
    }

    #[test]
    fn resize_and_removal_clamp_to_a_page_that_still_exists() {
        let mut app = crate::AppState::new(true, Default::default());
        app.my_prs = (1..=9)
            .map(|id| sample_bucket_my_pr(&id.to_string(), None, None, None))
            .collect();
        let small = Rect::new(0, 0, 100, 13);
        app.inbox_page = super::inbox_page(small, &app);
        while app.inbox_page.next.is_some() {
            app.inbox_page.turn(true);
            app.inbox_page = super::inbox_page(small, &app);
        }
        assert_eq!(app.inbox_page.indices(), 9..=9);
        let large = super::inbox_page(Rect::new(0, 0, 100, 50), &app);
        assert_eq!(large.indices(), 1..=9);
        assert!(large.previous.is_none() && large.next.is_none());
        app.my_prs.truncate(3);
        assert_eq!(super::inbox_page(small, &app).indices(), 3..=3);
        app.my_prs.clear();
        assert!(super::inbox_page(small, &app).indices().is_empty());
    }

    #[test]
    fn commands_cannot_target_hidden_preview_entries() {
        let prs: Vec<_> = (1..=8)
            .map(|id| {
                sample_bucket_my_pr(
                    &id.to_string(),
                    None,
                    Some(ReviewStatus::ReviewRequired),
                    None,
                )
            })
            .collect();
        let indices = [1, 2, 3, 4, 5, 6, 9].into_iter().collect();
        let notifications = vec![sample_bucket_notification(
            "99",
            "mention",
            "Issue",
            Vec::new(),
            None,
            None,
            None,
        )];
        let pending = super::build_pending_map_for_indices("1-9o", &notifications, &prs, &indices);
        assert_eq!(pending.len(), 7);
        assert!(!pending.contains_key(&7));
        assert!(!pending.contains_key(&8));
        assert!(pending.contains_key(&9));
        let grouped = super::build_pending_map_for_indices("?o", &notifications, &prs, &indices);
        assert_eq!(grouped.len(), 6);
        assert!(!grouped.contains_key(&7));
    }

    fn discussion_update(
        thread: ReviewThread,
        activity: DiscussionActivity,
    ) -> DiscussionInboxUpdate {
        DiscussionInboxUpdate {
            pr_url: "https://github.com/acme/widgets/pull/1".to_string(),
            viewer_login: "viewer".to_string(),
            snapshot: PullRequestDiscussion {
                pull_request_id: "PR_1".to_string(),
                owner: "acme".to_string(),
                repository: "widgets".to_string(),
                number: 1,
                author: None,
                head_oid: "abcdef123456".to_string(),
                fetched_at: Utc.with_ymd_and_hms(2026, 7, 16, 12, 0, 0).unwrap(),
                threads: vec![thread],
            },
            activity: vec![activity],
            complete: true,
        }
    }

    fn review_thread(resolved: bool, comments: Vec<DiscussionComment>) -> ReviewThread {
        ReviewThread {
            id: "thread-1".to_string(),
            location: ReviewLocation {
                path: "src/lib.rs".to_string(),
                line: Some(42),
                start_line: None,
            },
            is_resolved: resolved,
            resolved_by: resolved.then(|| Actor {
                login: "maintainer".to_string(),
            }),
            is_outdated: false,
            comments,
        }
    }

    fn discussion_comment(id: &str, author: &str, body: &str, minute: u32) -> DiscussionComment {
        let timestamp = Utc.with_ymd_and_hms(2026, 7, 16, 12, minute, 0).unwrap();
        DiscussionComment {
            id: id.to_string(),
            author: Some(Actor {
                login: author.to_string(),
            }),
            body: body.to_string(),
            created_at: timestamp,
            updated_at: timestamp,
            reply_to: None,
        }
    }

    #[test]
    fn hidden_entries_cannot_be_targeted_by_number() {
        let notifications = vec![
            sample_bucket_notification("1", "mention", "Issue", Vec::new(), None, None, None),
            sample_bucket_notification("2", "mention", "Issue", Vec::new(), None, None, None),
        ];

        let visible = build_visible_pending_map("1d", &notifications, &[], 1);
        let hidden = build_visible_pending_map("2d", &notifications, &[], 1);

        assert_eq!(visible.get(&1), Some(&vec![Action::Done]));
        assert!(hidden.is_empty());
    }

    #[test]
    fn visible_entry_count_excludes_buckets_without_room_for_a_row() {
        let prs = (1..=3)
            .map(|id| sample_bucket_my_pr(&id.to_string(), None, None, None))
            .collect::<Vec<_>>();
        let sections = build_bucket_sections(&[], &[], &prs, &[]);
        for (height, expected) in [(2, 0), (4, 1), (7, 2)] {
            let (page, _) =
                super::layout_page(Rect::new(0, 0, 80, height), &sections, &HashMap::new(), 1);
            assert_eq!(page.indices().count(), expected);
        }
    }

    #[test]
    fn new_resolved_thread_preview_shows_state_and_latest_comment() {
        let thread = review_thread(
            true,
            vec![
                discussion_comment("root", "alice", "Initial note", 0),
                discussion_comment("reply", "bob", "Fixed in the latest push", 1),
            ],
        );
        let update = discussion_update(
            thread,
            DiscussionActivity::RelevantThreadAdded {
                thread_id: "thread-1".to_string(),
            },
        );

        let (text, style) = activity_line(&update.activity[0], &update);

        assert_eq!(
            text,
            "└─ ✓ Resolved thread · src/lib.rs:42 · bob: Fixed in the latest push"
        );
        assert_eq!(style, Style::default().fg(Color::Green));
    }

    #[test]
    fn reply_preview_uses_matching_comment_and_collapses_whitespace() {
        let thread = review_thread(
            false,
            vec![
                discussion_comment("root", "alice", "Initial note", 0),
                discussion_comment("reply", "bob", "Please update\n  this check", 1),
            ],
        );
        let update = discussion_update(
            thread,
            DiscussionActivity::ReplyAdded {
                thread_id: "thread-1".to_string(),
                comment_id: "reply".to_string(),
            },
        );

        let (text, style) = activity_line(&update.activity[0], &update);

        assert_eq!(
            text,
            "└─ ● New reply · src/lib.rs:42 · bob: Please update this check"
        );
        assert_eq!(style, Style::default().fg(Color::Yellow));
    }

    #[test]
    fn edited_comment_preview_uses_matching_comment() {
        let thread = review_thread(
            false,
            vec![
                discussion_comment("edited", "alice", "Updated suggestion", 0),
                discussion_comment("other", "bob", "Different comment", 1),
            ],
        );
        let update = discussion_update(
            thread,
            DiscussionActivity::CommentEdited {
                thread_id: "thread-1".to_string(),
                comment_id: "edited".to_string(),
            },
        );

        let (text, style) = activity_line(&update.activity[0], &update);

        assert_eq!(
            text,
            "└─ ~ Comment edited · src/lib.rs:42 · alice: Updated suggestion"
        );
        assert_eq!(style, Style::default().fg(Color::Magenta));
    }

    #[test]
    fn build_pending_map_matches_parser() {
        let my_prs = Vec::new();
        let notifications = vec![
            Notification {
                id: "thread-1".to_string(),
                node_id: "node-1".to_string(),
                subject_id: None,
                unread: true,
                reason: "mention".to_string(),
                updated_at: "2024-01-01T00:00:00Z".to_string(),
                subject: Subject {
                    title: "Fix bug".to_string(),
                    url: "https://github.com/acme/widgets/pull/1".to_string(),
                    kind: "PullRequest".to_string(),
                    author: None,
                    status: Vec::new(),
                    ci_status: None,
                    review_status: None,
                    merge_state_status: None,
                    head_ref: None,
                },
                repository: Repository {
                    name: "widgets".to_string(),
                    full_name: "acme/widgets".to_string(),
                    merge_settings: None,
                },
                url: "https://github.com/acme/widgets/pull/1".to_string(),
            },
            Notification {
                id: "thread-2".to_string(),
                node_id: "node-2".to_string(),
                subject_id: None,
                unread: true,
                reason: "mention".to_string(),
                updated_at: "2024-01-01T00:00:00Z".to_string(),
                subject: Subject {
                    title: "Fix docs".to_string(),
                    url: "https://github.com/acme/widgets/issues/2".to_string(),
                    kind: "Issue".to_string(),
                    author: None,
                    status: vec![SubjectStatus::Closed],
                    ci_status: None,
                    review_status: None,
                    merge_state_status: None,
                    head_ref: None,
                },
                repository: Repository {
                    name: "widgets".to_string(),
                    full_name: "acme/widgets".to_string(),
                    merge_settings: None,
                },
                url: "https://github.com/acme/widgets/issues/2".to_string(),
            },
        ];

        let map = build_pending_map("1o2r", &notifications, &my_prs);
        assert_eq!(map.get(&1), Some(&vec![Action::Open]));
        assert_eq!(map.get(&2), Some(&vec![Action::Read]));
    }

    #[test]
    fn build_pending_map_allows_review_for_my_prs() {
        let notifications = Vec::new();
        let my_prs = vec![MyPullRequest {
            base_ref: None,
            head_repository: None,
            id: "pr-1".to_string(),
            updated_at: "2024-01-01T00:00:00Z".to_string(),
            subject: Subject {
                title: "My PR".to_string(),
                url: "https://github.com/acme/widgets/pull/99".to_string(),
                kind: "PullRequest".to_string(),
                author: None,
                status: Vec::new(),
                ci_status: None,
                review_status: None,
                merge_state_status: None,
                head_ref: None,
            },
            repository: Repository {
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                merge_settings: None,
            },
            url: "https://github.com/acme/widgets/pull/99".to_string(),
        }];

        let map = build_pending_map("1p", &notifications, &my_prs);
        assert_eq!(map.get(&1), Some(&vec![Action::ReviewCodex]));

        let map = build_pending_map("1P", &notifications, &my_prs);
        assert!(map.is_empty());
    }

    #[test]
    fn build_pending_map_targets_review_status() {
        let my_prs = Vec::new();
        let notifications = vec![
            Notification {
                id: "thread-1".to_string(),
                node_id: "node-1".to_string(),
                subject_id: None,
                unread: true,
                reason: "review_requested".to_string(),
                updated_at: "2024-01-01T00:00:00Z".to_string(),
                subject: Subject {
                    title: "Pending review".to_string(),
                    url: "https://github.com/acme/widgets/pull/1".to_string(),
                    kind: "PullRequest".to_string(),
                    author: None,
                    status: Vec::new(),
                    ci_status: None,
                    review_status: Some(ReviewStatus::ReviewRequired),
                    merge_state_status: None,
                    head_ref: None,
                },
                repository: Repository {
                    name: "widgets".to_string(),
                    full_name: "acme/widgets".to_string(),
                    merge_settings: None,
                },
                url: "https://github.com/acme/widgets/pull/1".to_string(),
            },
            Notification {
                id: "thread-2".to_string(),
                node_id: "node-2".to_string(),
                subject_id: None,
                unread: true,
                reason: "review_requested".to_string(),
                updated_at: "2024-01-01T00:00:00Z".to_string(),
                subject: Subject {
                    title: "Merged PR".to_string(),
                    url: "https://github.com/acme/widgets/pull/2".to_string(),
                    kind: "PullRequest".to_string(),
                    author: None,
                    status: vec![SubjectStatus::Merged],
                    ci_status: None,
                    review_status: Some(ReviewStatus::ReviewRequired),
                    merge_state_status: None,
                    head_ref: None,
                },
                repository: Repository {
                    name: "widgets".to_string(),
                    full_name: "acme/widgets".to_string(),
                    merge_settings: None,
                },
                url: "https://github.com/acme/widgets/pull/2".to_string(),
            },
            Notification {
                id: "thread-3".to_string(),
                node_id: "node-3".to_string(),
                subject_id: None,
                unread: true,
                reason: "review_requested".to_string(),
                updated_at: "2024-01-01T00:00:00Z".to_string(),
                subject: Subject {
                    title: "Draft PR".to_string(),
                    url: "https://github.com/acme/widgets/pull/3".to_string(),
                    kind: "PullRequest".to_string(),
                    author: None,
                    status: vec![SubjectStatus::Draft],
                    ci_status: None,
                    review_status: Some(ReviewStatus::ReviewRequired),
                    merge_state_status: None,
                    head_ref: None,
                },
                repository: Repository {
                    name: "widgets".to_string(),
                    full_name: "acme/widgets".to_string(),
                    merge_settings: None,
                },
                url: "https://github.com/acme/widgets/pull/3".to_string(),
            },
            Notification {
                id: "thread-4".to_string(),
                node_id: "node-4".to_string(),
                subject_id: None,
                unread: true,
                reason: "review_requested".to_string(),
                updated_at: "2024-01-01T00:00:00Z".to_string(),
                subject: Subject {
                    title: "Approved".to_string(),
                    url: "https://github.com/acme/widgets/pull/4".to_string(),
                    kind: "PullRequest".to_string(),
                    author: None,
                    status: Vec::new(),
                    ci_status: None,
                    review_status: Some(ReviewStatus::Approved),
                    merge_state_status: None,
                    head_ref: None,
                },
                repository: Repository {
                    name: "widgets".to_string(),
                    full_name: "acme/widgets".to_string(),
                    merge_settings: None,
                },
                url: "https://github.com/acme/widgets/pull/4".to_string(),
            },
            Notification {
                id: "thread-5".to_string(),
                node_id: "node-5".to_string(),
                subject_id: None,
                unread: true,
                reason: "review_requested".to_string(),
                updated_at: "2024-01-01T00:00:00Z".to_string(),
                subject: Subject {
                    title: "Changes requested".to_string(),
                    url: "https://github.com/acme/widgets/pull/5".to_string(),
                    kind: "PullRequest".to_string(),
                    author: None,
                    status: Vec::new(),
                    ci_status: None,
                    review_status: Some(ReviewStatus::ChangesRequested),
                    merge_state_status: None,
                    head_ref: None,
                },
                repository: Repository {
                    name: "widgets".to_string(),
                    full_name: "acme/widgets".to_string(),
                    merge_settings: None,
                },
                url: "https://github.com/acme/widgets/pull/5".to_string(),
            },
        ];

        let pending = build_pending_map("?o", &notifications, &my_prs);
        assert_eq!(pending.get(&1), Some(&vec![Action::Open]));
        assert!(!pending.contains_key(&3));
        assert!(!pending.contains_key(&5));

        let pending = build_pending_map("ao", &notifications, &my_prs);
        assert_eq!(pending.get(&4), Some(&vec![Action::Open]));

        let pending = build_pending_map("xo", &notifications, &my_prs);
        assert_eq!(pending.get(&2), Some(&vec![Action::Open]));
    }

    #[test]
    fn build_pending_map_targets_conflicts() {
        let my_prs = Vec::new();
        let notifications = vec![
            sample_bucket_notification(
                "1",
                "mention",
                "PullRequest",
                Vec::new(),
                None,
                Some(ReviewStatus::Approved),
                Some(MergeStateStatus::Dirty),
            ),
            sample_bucket_notification(
                "2",
                "mention",
                "PullRequest",
                Vec::new(),
                None,
                Some(ReviewStatus::ChangesRequested),
                Some(MergeStateStatus::Dirty),
            ),
        ];

        let pending = build_pending_map("!o", &notifications, &my_prs);
        assert_eq!(pending.get(&1), Some(&vec![Action::Open]));
        assert_eq!(pending.get(&2), Some(&vec![Action::Open]));
    }

    #[test]
    fn build_pending_map_filters_branch_for_non_pr() {
        let my_prs = Vec::new();
        let notifications = vec![Notification {
            id: "thread-1".to_string(),
            node_id: "node-1".to_string(),
            subject_id: None,
            unread: true,
            reason: "mention".to_string(),
            updated_at: "2024-01-01T00:00:00Z".to_string(),
            subject: Subject {
                title: "Issue".to_string(),
                url: "https://github.com/acme/widgets/issues/1".to_string(),
                kind: "Issue".to_string(),
                author: None,
                status: Vec::new(),
                ci_status: None,
                review_status: None,
                merge_state_status: None,
                head_ref: None,
            },
            repository: Repository {
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                merge_settings: None,
            },
            url: "https://github.com/acme/widgets/issues/1".to_string(),
        }];

        let pending = build_pending_map("1b", &notifications, &my_prs);
        assert!(pending.is_empty());
    }

    #[test]
    fn build_pending_map_allows_branch_for_pr() {
        let my_prs = Vec::new();
        let notifications = vec![Notification {
            id: "thread-1".to_string(),
            node_id: "node-1".to_string(),
            subject_id: Some("pr-1".to_string()),
            unread: true,
            reason: "mention".to_string(),
            updated_at: "2024-01-01T00:00:00Z".to_string(),
            subject: Subject {
                title: "PR".to_string(),
                url: "https://github.com/acme/widgets/pull/1".to_string(),
                kind: "PullRequest".to_string(),
                author: None,
                status: Vec::new(),
                ci_status: None,
                review_status: None,
                merge_state_status: None,
                head_ref: Some("feature/branch".to_string()),
            },
            repository: Repository {
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                merge_settings: None,
            },
            url: "https://github.com/acme/widgets/pull/1".to_string(),
        }];

        let pending = build_pending_map("1b", &notifications, &my_prs);
        assert_eq!(pending.get(&1), Some(&vec![Action::Branch]));
    }

    #[test]
    fn build_pending_map_targets_multiple_statuses() {
        let my_prs = Vec::new();
        let notifications = vec![Notification {
            id: "thread-1".to_string(),
            node_id: "node-1".to_string(),
            subject_id: None,
            unread: true,
            reason: "mention".to_string(),
            updated_at: "2024-01-01T00:00:00Z".to_string(),
            subject: Subject {
                title: "Draft closed".to_string(),
                url: "https://github.com/acme/widgets/pull/1".to_string(),
                kind: "PullRequest".to_string(),
                author: None,
                status: vec![SubjectStatus::Draft, SubjectStatus::Closed],
                ci_status: None,
                review_status: None,
                merge_state_status: None,
                head_ref: None,
            },
            repository: Repository {
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                merge_settings: None,
            },
            url: "https://github.com/acme/widgets/pull/1".to_string(),
        }];

        let pending = build_pending_map("fo", &notifications, &my_prs);
        assert_eq!(pending.get(&1), Some(&vec![Action::Open]));

        let pending = build_pending_map("co", &notifications, &my_prs);
        assert_eq!(pending.get(&1), Some(&vec![Action::Open]));
    }

    #[test]
    fn build_pending_map_targets_unread() {
        let my_prs = Vec::new();
        let notifications = vec![
            Notification {
                id: "thread-1".to_string(),
                node_id: "node-1".to_string(),
                subject_id: None,
                unread: true,
                reason: "mention".to_string(),
                updated_at: "2024-01-01T00:00:00Z".to_string(),
                subject: Subject {
                    title: "Unread".to_string(),
                    url: "https://github.com/acme/widgets/pull/1".to_string(),
                    kind: "PullRequest".to_string(),
                    author: None,
                    status: Vec::new(),
                    ci_status: None,
                    review_status: None,
                    merge_state_status: None,
                    head_ref: None,
                },
                repository: Repository {
                    name: "widgets".to_string(),
                    full_name: "acme/widgets".to_string(),
                    merge_settings: None,
                },
                url: "https://github.com/acme/widgets/pull/1".to_string(),
            },
            Notification {
                id: "thread-2".to_string(),
                node_id: "node-2".to_string(),
                subject_id: None,
                unread: false,
                reason: "mention".to_string(),
                updated_at: "2024-01-01T00:00:00Z".to_string(),
                subject: Subject {
                    title: "Read".to_string(),
                    url: "https://github.com/acme/widgets/pull/2".to_string(),
                    kind: "PullRequest".to_string(),
                    author: None,
                    status: Vec::new(),
                    ci_status: None,
                    review_status: None,
                    merge_state_status: None,
                    head_ref: None,
                },
                repository: Repository {
                    name: "widgets".to_string(),
                    full_name: "acme/widgets".to_string(),
                    merge_settings: None,
                },
                url: "https://github.com/acme/widgets/pull/2".to_string(),
            },
        ];

        let pending = build_pending_map("uo", &notifications, &my_prs);
        assert_eq!(pending.get(&1), Some(&vec![Action::Open]));
        assert!(!pending.contains_key(&2));
    }

    #[test]
    fn build_pending_map_filters_actions_for_my_prs() {
        let notifications = vec![Notification {
            id: "thread-1".to_string(),
            node_id: "node-1".to_string(),
            subject_id: Some("pr-1".to_string()),
            unread: false,
            reason: "mention".to_string(),
            updated_at: "2024-01-01T00:00:00Z".to_string(),
            subject: Subject {
                title: "PR notification".to_string(),
                url: "https://github.com/acme/widgets/pull/1".to_string(),
                kind: "PullRequest".to_string(),
                author: None,
                status: Vec::new(),
                ci_status: None,
                review_status: None,
                merge_state_status: None,
                head_ref: None,
            },
            repository: Repository {
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                merge_settings: None,
            },
            url: "https://github.com/acme/widgets/pull/1".to_string(),
        }];

        let my_prs = vec![MyPullRequest {
            base_ref: None,
            head_repository: None,
            id: "pr-2".to_string(),
            updated_at: "2024-01-01T00:00:00Z".to_string(),
            subject: Subject {
                title: "My PR".to_string(),
                url: "https://github.com/acme/widgets/pull/2".to_string(),
                kind: "PullRequest".to_string(),
                author: None,
                status: Vec::new(),
                ci_status: None,
                review_status: None,
                merge_state_status: None,
                head_ref: None,
            },
            repository: Repository {
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                merge_settings: None,
            },
            url: "https://github.com/acme/widgets/pull/2".to_string(),
        }];

        let pending = build_pending_map("1dq", &notifications, &my_prs);
        assert_eq!(pending.get(&1), Some(&vec![Action::Unsubscribe]));

        let pending = build_pending_map("1o", &notifications, &my_prs);
        assert_eq!(pending.get(&1), Some(&vec![Action::Open]));
    }

    #[test]
    fn build_pending_map_ignores_unknown_action_on_notification() {
        let my_prs = Vec::new();
        let notifications = vec![Notification {
            id: "thread-1".to_string(),
            node_id: "node-1".to_string(),
            subject_id: None,
            unread: false,
            reason: "mention".to_string(),
            updated_at: "2024-01-01T00:00:00Z".to_string(),
            subject: Subject {
                title: "Issue".to_string(),
                url: "https://github.com/acme/widgets/issues/1".to_string(),
                kind: "Issue".to_string(),
                author: None,
                status: Vec::new(),
                ci_status: None,
                review_status: None,
                merge_state_status: None,
                head_ref: None,
            },
            repository: Repository {
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                merge_settings: None,
            },
            url: "https://github.com/acme/widgets/issues/1".to_string(),
        }];

        let pending = build_pending_map("1s", &notifications, &my_prs);
        assert!(pending.is_empty());
    }

    #[test]
    fn build_pending_map_targets_approved_pending_ci_entries() {
        let notifications = vec![
            sample_bucket_notification(
                "1",
                "mention",
                "PullRequest",
                Vec::new(),
                Some(CiStatus::Pending),
                Some(ReviewStatus::Approved),
                Some(MergeStateStatus::Blocked),
            ),
            sample_bucket_notification(
                "2",
                "mention",
                "PullRequest",
                Vec::new(),
                Some(CiStatus::Pending),
                Some(ReviewStatus::Approved),
                Some(MergeStateStatus::Blocked),
            ),
        ];
        let my_prs = vec![sample_bucket_my_pr(
            "3",
            Some(CiStatus::Pending),
            Some(ReviewStatus::Approved),
            Some(MergeStateStatus::Blocked),
        )];

        let pending = build_pending_map("wo", &notifications, &my_prs);
        assert_eq!(pending.get(&1), Some(&vec![Action::Open]));
        assert_eq!(pending.get(&2), Some(&vec![Action::Open]));
        assert_eq!(pending.get(&3), Some(&vec![Action::Open]));
    }

    #[test]
    fn notification_bucket_classifies_review_requested_prs() {
        let notification = sample_bucket_notification(
            "1",
            "review_requested",
            "PullRequest",
            Vec::new(),
            None,
            Some(ReviewStatus::ReviewRequired),
            None,
        );

        assert_eq!(
            notification_bucket(&BucketItem::Notification(&notification)),
            NotificationBucket::NeedsReview
        );
    }

    #[test]
    fn notification_bucket_classifies_ready_to_merge_prs() {
        let notification = sample_bucket_notification(
            "2",
            "mention",
            "PullRequest",
            Vec::new(),
            None,
            Some(ReviewStatus::Approved),
            Some(MergeStateStatus::Clean),
        );

        assert_eq!(
            notification_bucket(&BucketItem::Notification(&notification)),
            NotificationBucket::ReadyToMerge
        );
    }

    #[test]
    fn notification_bucket_classifies_needs_action_prs() {
        let notification = sample_bucket_notification(
            "3",
            "mention",
            "PullRequest",
            Vec::new(),
            Some(CiStatus::Failure),
            Some(ReviewStatus::ReviewRequired),
            None,
        );

        assert_eq!(
            notification_bucket(&BucketItem::Notification(&notification)),
            NotificationBucket::NeedsAction
        );
    }

    #[test]
    fn notification_bucket_classifies_waiting_on_ci_prs() {
        let notification = sample_bucket_notification(
            "4",
            "mention",
            "PullRequest",
            Vec::new(),
            Some(CiStatus::Pending),
            Some(ReviewStatus::Approved),
            Some(MergeStateStatus::Blocked),
        );

        assert_eq!(
            notification_bucket(&BucketItem::Notification(&notification)),
            NotificationBucket::WaitingOnCi
        );
    }

    #[test]
    fn build_bucket_sections_uses_rendered_sequential_indices() {
        let notifications = vec![
            sample_bucket_notification(
                "1",
                "review_requested",
                "PullRequest",
                Vec::new(),
                None,
                Some(ReviewStatus::ReviewRequired),
                None,
            ),
            sample_bucket_notification(
                "2",
                "mention",
                "PullRequest",
                Vec::new(),
                Some(CiStatus::Failure),
                Some(ReviewStatus::Approved),
                Some(MergeStateStatus::Clean),
            ),
            sample_bucket_notification(
                "4",
                "mention",
                "PullRequest",
                Vec::new(),
                Some(CiStatus::Pending),
                Some(ReviewStatus::Approved),
                Some(MergeStateStatus::Blocked),
            ),
            sample_bucket_notification("3", "mention", "Issue", Vec::new(), None, None, None),
        ];
        let notification_times = vec![
            "1m".to_string(),
            "2m".to_string(),
            "4m".to_string(),
            "3m".to_string(),
        ];
        let my_prs = vec![sample_bucket_my_pr(
            "9",
            None,
            Some(ReviewStatus::Approved),
            Some(MergeStateStatus::HasHooks),
        )];
        let my_pr_times = vec!["9m".to_string()];

        let sections =
            build_bucket_sections(&notifications, &notification_times, &my_prs, &my_pr_times);

        assert_eq!(sections.len(), 7);
        assert_eq!(sections[0].bucket, NotificationBucket::MyPrs);
        assert_eq!(sections[0].entries[0].index, 1);
        assert_eq!(sections[0].entries[0].relative_time, "9m");
        assert!(sections[1].entries.is_empty());
        assert_eq!(sections[2].bucket, NotificationBucket::NeedsAction);
        assert_eq!(sections[2].entries[0].index, 2);
        assert_eq!(sections[3].bucket, NotificationBucket::WaitingOnCi);
        assert_eq!(sections[3].entries[0].index, 3);
        assert_eq!(sections[3].entries[0].relative_time, "4m");
        assert_eq!(sections[4].bucket, NotificationBucket::NeedsReview);
        assert_eq!(sections[4].entries[0].index, 4);
        assert_eq!(sections[4].entries[0].relative_time, "1m");
        assert_eq!(sections[5].bucket, NotificationBucket::Other);
        assert_eq!(sections[5].entries[0].index, 5);
        assert_eq!(sections[6].bucket, NotificationBucket::Draft);
        assert!(sections[6].entries.is_empty());
    }

    #[test]
    fn split_bucket_area_prioritizes_earlier_sections() {
        let notifications = vec![
            sample_bucket_notification(
                "1",
                "review_requested",
                "PullRequest",
                Vec::new(),
                None,
                Some(ReviewStatus::ReviewRequired),
                None,
            ),
            sample_bucket_notification(
                "2",
                "mention",
                "PullRequest",
                Vec::new(),
                Some(CiStatus::Failure),
                Some(ReviewStatus::Approved),
                Some(MergeStateStatus::Clean),
            ),
            sample_bucket_notification("3", "mention", "Issue", Vec::new(), None, None, None),
            sample_bucket_notification(
                "6",
                "mention",
                "PullRequest",
                Vec::new(),
                Some(CiStatus::Pending),
                Some(ReviewStatus::Approved),
                Some(MergeStateStatus::Blocked),
            ),
            sample_bucket_notification(
                "4",
                "mention",
                "PullRequest",
                vec![SubjectStatus::Draft],
                None,
                None,
                Some(MergeStateStatus::Draft),
            ),
            sample_bucket_notification(
                "5",
                "mention",
                "PullRequest",
                vec![SubjectStatus::Draft],
                None,
                None,
                Some(MergeStateStatus::Draft),
            ),
        ];
        let notification_times = vec![
            "1m".to_string(),
            "2m".to_string(),
            "3m".to_string(),
            "6m".to_string(),
            "4m".to_string(),
            "5m".to_string(),
        ];
        let my_prs = vec![sample_bucket_my_pr(
            "9",
            None,
            Some(ReviewStatus::Approved),
            Some(MergeStateStatus::Clean),
        )];
        let my_pr_times = vec!["9m".to_string()];

        let sections =
            build_bucket_sections(&notifications, &notification_times, &my_prs, &my_pr_times);
        let heights: Vec<u16> = super::layout_page(
            Rect {
                x: 0,
                y: 0,
                width: 120,
                height: 20,
            },
            &sections,
            &HashMap::new(),
            1,
        )
        .1
        .into_iter()
        .map(|(_, slice)| slice.area.height)
        .collect();

        assert_eq!(heights, vec![4, 4, 4, 4, 4]);
    }

    #[test]
    fn split_bucket_area_caps_sections_to_rendered_height() {
        let notifications = vec![
            sample_bucket_notification(
                "1",
                "review_requested",
                "PullRequest",
                Vec::new(),
                None,
                Some(ReviewStatus::ReviewRequired),
                None,
            ),
            sample_bucket_notification(
                "2",
                "mention",
                "PullRequest",
                Vec::new(),
                Some(CiStatus::Failure),
                Some(ReviewStatus::Approved),
                Some(MergeStateStatus::Clean),
            ),
            sample_bucket_notification("3", "mention", "Issue", Vec::new(), None, None, None),
            sample_bucket_notification(
                "6",
                "mention",
                "PullRequest",
                Vec::new(),
                Some(CiStatus::Pending),
                Some(ReviewStatus::Approved),
                Some(MergeStateStatus::Blocked),
            ),
            sample_bucket_notification(
                "4",
                "mention",
                "PullRequest",
                vec![SubjectStatus::Draft],
                None,
                None,
                Some(MergeStateStatus::Draft),
            ),
            sample_bucket_notification(
                "5",
                "mention",
                "PullRequest",
                vec![SubjectStatus::Draft],
                None,
                None,
                Some(MergeStateStatus::Draft),
            ),
        ];
        let notification_times = vec![
            "1m".to_string(),
            "2m".to_string(),
            "3m".to_string(),
            "6m".to_string(),
            "4m".to_string(),
            "5m".to_string(),
        ];
        let my_prs = vec![sample_bucket_my_pr(
            "9",
            None,
            Some(ReviewStatus::Approved),
            Some(MergeStateStatus::Clean),
        )];
        let my_pr_times = vec!["9m".to_string()];

        let sections =
            build_bucket_sections(&notifications, &notification_times, &my_prs, &my_pr_times);
        let heights: Vec<u16> = super::layout_page(
            Rect {
                x: 0,
                y: 0,
                width: 120,
                height: 60,
            },
            &sections,
            &HashMap::new(),
            1,
        )
        .1
        .into_iter()
        .map(|(_, slice)| slice.area.height)
        .collect();

        assert_eq!(heights, vec![4, 4, 4, 4, 4, 7]);
        assert_eq!(heights.iter().sum::<u16>(), 27);
    }

    #[test]
    fn notification_bucket_keeps_approved_non_mergeable_prs_in_other() {
        let pr = sample_bucket_my_pr("5", None, Some(ReviewStatus::Approved), None);

        assert_eq!(
            notification_bucket(&BucketItem::MyPullRequest(&pr)),
            NotificationBucket::Other
        );
    }

    #[test]
    fn notification_bucket_classifies_waiting_on_ci_my_prs() {
        let pr = sample_bucket_my_pr(
            "6",
            Some(CiStatus::Pending),
            Some(ReviewStatus::Approved),
            Some(MergeStateStatus::Blocked),
        );

        assert_eq!(
            notification_bucket(&BucketItem::MyPullRequest(&pr)),
            NotificationBucket::WaitingOnCi
        );
    }

    #[test]
    fn notification_bucket_classifies_draft_prs_separately() {
        let notification = sample_bucket_notification(
            "7",
            "mention",
            "PullRequest",
            vec![SubjectStatus::Draft],
            None,
            Some(ReviewStatus::ReviewRequired),
            Some(MergeStateStatus::Draft),
        );

        assert_eq!(
            notification_bucket(&BucketItem::Notification(&notification)),
            NotificationBucket::Draft
        );
    }

    #[test]
    fn truncate_with_suffix_respects_max() {
        assert_eq!(truncate_with_suffix("short", 10), "short");
        assert_eq!(truncate_with_suffix("1234567890", 2), "12");
        assert_eq!(
            truncate_with_suffix("this is a long title", 10),
            "this is.."
        );
    }

    #[test]
    fn render_repo_and_author_shows_author_when_space_allows() {
        let (repo, author, used) = render_repo_and_author("acme/widgets", Some("octocat"), 32);

        assert_eq!(repo, "acme/widgets");
        assert_eq!(author.as_deref(), Some("octocat"));
        assert_eq!(used, "acme/widgets · octocat".chars().count());
    }

    #[test]
    fn render_repo_and_author_hides_author_when_too_narrow() {
        let (repo, author, used) = render_repo_and_author("acme/widgets", Some("octocat"), 6);

        assert_eq!(repo, "acme..");
        assert_eq!(author, None);
        assert_eq!(used, 6);
    }

    #[test]
    fn layout_widths_fit_in_area() {
        let widths = layout_widths(
            40,
            12,
            &LayoutMax {
                max_title: 26,
                max_repo: 18,
                max_kind: 11,
                max_time: 3,
                max_ci: 1,
                max_review: 1,
            },
        );
        let used = widths.prefix + widths.title;
        assert!(used <= 40);
        assert!(widths.title <= 40);
        assert!(widths.index >= 2);
        assert!(widths.kind >= 1);
        assert!(widths.time >= 1);
    }

    #[test]
    fn layout_widths_prefers_header_when_title_is_shorter() {
        let widths = layout_widths(
            80,
            9,
            &LayoutMax {
                max_title: 20,
                max_repo: 32,
                max_kind: 11,
                max_time: 3,
                max_ci: 1,
                max_review: 0,
            },
        );
        assert_eq!(widths.repo, 32);
        assert_eq!(widths.title, 51);
    }

    #[test]
    fn collect_layout_max_uses_both_sections() {
        let notifications = vec![Notification {
            id: "thread-1".to_string(),
            node_id: "node-1".to_string(),
            subject_id: None,
            unread: true,
            reason: "mention".to_string(),
            updated_at: "2024-01-01T00:00:00Z".to_string(),
            subject: Subject {
                title: "Short".to_string(),
                url: "https://github.com/acme/widgets/pull/1".to_string(),
                kind: "PullRequest".to_string(),
                author: Some("octocat".to_string()),
                status: vec![SubjectStatus::Draft],
                ci_status: None,
                review_status: None,
                merge_state_status: None,
                head_ref: None,
            },
            repository: Repository {
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                merge_settings: None,
            },
            url: "https://github.com/acme/widgets/pull/1".to_string(),
        }];
        let my_prs = vec![MyPullRequest {
            base_ref: None,
            head_repository: None,
            id: "pr-1".to_string(),
            updated_at: "2024-01-01T00:00:00Z".to_string(),
            subject: Subject {
                title: "A much longer title from My PRs".to_string(),
                url: "https://github.com/acme/widgets/pull/99".to_string(),
                kind: "Issue".to_string(),
                author: None,
                status: Vec::new(),
                ci_status: Some(CiStatus::Failure),
                review_status: Some(ReviewStatus::Approved),
                merge_state_status: None,
                head_ref: None,
            },
            repository: Repository {
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                merge_settings: None,
            },
            url: "https://github.com/acme/widgets/pull/99".to_string(),
        }];
        let layout_max = collect_layout_max(
            &notifications,
            &["3m".to_string()],
            &my_prs,
            &["44m".to_string()],
        );

        assert_eq!(
            layout_max.max_title,
            "A much longer title from My PRs".chars().count()
        );
        assert_eq!(layout_max.max_kind, "PullRequest".chars().count());
        assert_eq!(layout_max.max_time, "44m".chars().count());
        assert_eq!(layout_max.max_ci, 1);
        assert_eq!(layout_max.max_review, 1);
    }

    #[test]
    fn base_notification_style_treats_read_as_gray() {
        assert_eq!(
            base_notification_style(false),
            Style::default().fg(READ_NOTIFICATION_COLOR)
        );
        assert_eq!(base_notification_style(true), Style::default());
    }

    #[test]
    fn review_indicator_shows_status() {
        let notification = Notification {
            id: "thread-3".to_string(),
            node_id: "node-3".to_string(),
            subject_id: None,
            unread: true,
            reason: "review_requested".to_string(),
            updated_at: "2024-01-01T00:00:00Z".to_string(),
            subject: Subject {
                title: "Review me".to_string(),
                url: "https://github.com/acme/widgets/pull/3".to_string(),
                kind: "PullRequest".to_string(),
                author: None,
                status: Vec::new(),
                ci_status: None,
                review_status: Some(ReviewStatus::ReviewRequired),
                merge_state_status: None,
                head_ref: None,
            },
            repository: Repository {
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                merge_settings: None,
            },
            url: "https://github.com/acme/widgets/pull/3".to_string(),
        };

        let indicator = review_indicator(&notification.subject).expect("review indicator");
        assert_eq!(indicator.text, "?");
    }

    #[test]
    fn review_indicator_shows_conflicts() {
        let notification = Notification {
            id: "thread-3b".to_string(),
            node_id: "node-3b".to_string(),
            subject_id: None,
            unread: true,
            reason: "review_requested".to_string(),
            updated_at: "2024-01-01T00:00:00Z".to_string(),
            subject: Subject {
                title: "Conflicted".to_string(),
                url: "https://github.com/acme/widgets/pull/33".to_string(),
                kind: "PullRequest".to_string(),
                author: None,
                status: Vec::new(),
                ci_status: None,
                review_status: Some(ReviewStatus::Approved),
                merge_state_status: Some(MergeStateStatus::Dirty),
                head_ref: None,
            },
            repository: Repository {
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                merge_settings: None,
            },
            url: "https://github.com/acme/widgets/pull/33".to_string(),
        };

        let indicator = review_indicator(&notification.subject).expect("review indicator");
        assert_eq!(indicator.text, "!");
        assert_eq!(
            indicator.style,
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
        );
    }

    #[test]
    fn review_indicator_suppresses_pending_when_closed() {
        let notification = Notification {
            id: "thread-4".to_string(),
            node_id: "node-4".to_string(),
            subject_id: None,
            unread: true,
            reason: "review_requested".to_string(),
            updated_at: "2024-01-01T00:00:00Z".to_string(),
            subject: Subject {
                title: "Closed PR".to_string(),
                url: "https://github.com/acme/widgets/pull/4".to_string(),
                kind: "PullRequest".to_string(),
                author: None,
                status: vec![SubjectStatus::Closed],
                ci_status: None,
                review_status: Some(ReviewStatus::ReviewRequired),
                merge_state_status: None,
                head_ref: None,
            },
            repository: Repository {
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                merge_settings: None,
            },
            url: "https://github.com/acme/widgets/pull/4".to_string(),
        };

        assert!(review_indicator(&notification.subject).is_none());
    }

    #[test]
    fn review_indicator_suppresses_pending_when_draft() {
        let notification = Notification {
            id: "thread-5".to_string(),
            node_id: "node-5".to_string(),
            subject_id: None,
            unread: true,
            reason: "review_requested".to_string(),
            updated_at: "2024-01-01T00:00:00Z".to_string(),
            subject: Subject {
                title: "Draft PR".to_string(),
                url: "https://github.com/acme/widgets/pull/5".to_string(),
                kind: "PullRequest".to_string(),
                author: None,
                status: vec![SubjectStatus::Draft],
                ci_status: None,
                review_status: Some(ReviewStatus::ReviewRequired),
                merge_state_status: None,
                head_ref: None,
            },
            repository: Repository {
                name: "widgets".to_string(),
                full_name: "acme/widgets".to_string(),
                merge_settings: None,
            },
            url: "https://github.com/acme/widgets/pull/5".to_string(),
        };

        assert!(review_indicator(&notification.subject).is_none());
    }

    #[test]
    fn status_lines_fit_widths() {
        for width in [20u16, 40, 80, 120] {
            let lines = build_status_lines(width, None);
            assert!(!lines.is_empty());
            for line in lines {
                assert!(line.chars().count() <= width as usize);
            }
        }
    }

    #[test]
    fn status_lines_append_status_when_space_allows() {
        let status = "Executed 3 actions";
        let lines = build_status_lines(400, Some(status));
        assert!(lines.len() >= 2);
        assert_eq!(lines[0], status);
    }

    #[test]
    fn status_lines_truncate_status_when_too_long() {
        let status = "Executed 123 actions with a very long error summary";
        let width = 20u16;
        let lines = build_status_lines(width, Some(status));
        let first = lines.first().expect("status line");
        assert!(first.chars().count() <= width as usize);
        assert!(first.starts_with("Executed"));
    }

    #[test]
    fn legend_includes_ignore_label() {
        let lines = build_status_lines(200, None);
        let joined = lines.join(" ");
        assert!(joined.contains("unsub/ignore"));
    }

    #[test]
    fn select_legend_lines_prefers_full_when_width_allows() {
        let combined = format!("{}  |  {}", COMMANDS_FULL, TARGETS_FULL);
        let width = combined.chars().count();
        let lines = select_legend_lines(width);
        assert_eq!(lines, vec![combined]);
    }

    #[test]
    fn pending_style_uses_last_action() {
        let actions = vec![Action::Read, Action::Unsubscribe];
        let style = pending_style(Some(&actions));
        assert_eq!(style, Style::default().fg(Color::Red));
    }

    #[test]
    fn action_marker_shows_spinner_when_executing() {
        let marker = action_marker(true, true);
        assert_eq!(marker.text, "↻");
        assert_eq!(
            marker.style,
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        );
    }

    #[test]
    fn status_prefix_formats_label_and_style() {
        let subject = Subject {
            title: "Draft PR".to_string(),
            url: "https://github.com/acme/widgets/pull/1".to_string(),
            kind: "PullRequest".to_string(),
            author: None,
            status: vec![SubjectStatus::Draft],
            ci_status: None,
            review_status: None,
            merge_state_status: None,
            head_ref: None,
        };

        let labels = status_prefixes(&subject);
        assert_eq!(labels.len(), 1);
        assert_eq!(labels[0].text, "[Draft] ");
        assert_eq!(
            labels[0].style,
            Style::default()
                .fg(Color::Gray)
                .add_modifier(Modifier::BOLD)
        );
    }

    #[test]
    fn status_prefix_renders_multiple_labels_in_order() {
        let subject = Subject {
            title: "Draft closed PR".to_string(),
            url: "https://github.com/acme/widgets/pull/2".to_string(),
            kind: "PullRequest".to_string(),
            author: None,
            status: vec![SubjectStatus::Closed, SubjectStatus::Draft],
            ci_status: None,
            review_status: None,
            merge_state_status: None,
            head_ref: None,
        };

        let labels = status_prefixes(&subject);
        assert_eq!(labels.len(), 2);
        assert_eq!(labels[0].text, "[Draft] ");
        assert_eq!(labels[1].text, "[Closed] ");
    }

    #[test]
    fn ci_indicator_formats_failure() {
        let subject = Subject {
            title: "PR".to_string(),
            url: "https://github.com/acme/widgets/pull/2".to_string(),
            kind: "PullRequest".to_string(),
            author: None,
            status: Vec::new(),
            ci_status: Some(CiStatus::Failure),
            review_status: None,
            merge_state_status: None,
            head_ref: None,
        };

        let indicator = ci_indicator(&subject).expect("ci indicator");
        assert_eq!(indicator.text, "✗");
        assert_eq!(
            indicator.style,
            Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
        );
    }

    #[test]
    fn kind_color_maps_issue() {
        assert_eq!(kind_color("Issue"), Color::Yellow);
    }
}
