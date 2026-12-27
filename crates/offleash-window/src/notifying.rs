//! Tells through the system what agents did, while the user works in another program.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{App, Context, SystemNotification, Task, Window};
use offleash_core::news::{News, NewsKind, NewsReader};
use offleash_core::settings::SettingsFile;
use offleash_core::window::{WindowRequest, WindowRequests};
use rust_i18n::t;

use crate::background::{TIME_UNTIL_RETRY, run_in_background};

pub fn keep_notifying<View: 'static>(
    data_folder: Arc<Path>,
    window: &Window,
    cx: &mut Context<View>,
) -> Task<()> {
    open_after_click(data_folder.clone(), cx);
    cx.spawn_in(window, async move |_, cx| {
        let mut reader = None;
        loop {
            let data_folder = data_folder.clone();
            let reading = run_in_background(cx, move || read_news(reader, &data_folder));
            // A mistake in the settings or a busy database is told about elsewhere, and gets another try.
            let Some((again, news, pause)) = reading.await else {
                reader = None;
                cx.background_executor().timer(TIME_UNTIL_RETRY).await;
                continue;
            };
            reader = Some(again);
            let told = cx.update(|window, cx| {
                // Whoever has Offleash in front sees it there.
                if !window.is_window_active() {
                    for news in news {
                        cx.show_system_notification(as_notification(&news));
                    }
                }
            });
            if told.is_err() {
                return;
            }
            cx.background_executor().timer(pause).await;
        }
    })
}

/// With how long to wait until the next time.
fn read_news(
    reader: Option<NewsReader>,
    data_folder: &Path,
) -> Option<(NewsReader, Vec<News>, Duration)> {
    let settings = SettingsFile::in_folder(data_folder).read().ok()?;
    let mut reader = match reader {
        Some(reader) => reader,
        None => NewsReader::open(data_folder).ok()?,
    };
    let notifications = &settings.notifications;
    let shortest_work = Duration::from_secs(notifications.shortest_work_seconds);
    // It is read all the same, or everything since then would be news after turning it on.
    let mut news = reader.read(shortest_work).ok()?;
    if !notifications.show {
        news.clear();
    }
    Some((
        reader,
        news,
        Duration::from_millis(settings.refresh_milliseconds),
    ))
}

fn as_notification(news: &News) -> SystemNotification {
    let folder = news.worktree.folder();
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    let title = news.session.clone().unwrap_or_else(|| name.into_owned());
    let body = match news.kind {
        NewsKind::NeedsUser(count) => t!("notification.needs_user", count = count),
        NewsKind::Answered(count) => t!("notification.answered", count = count),
        NewsKind::Stopped => t!("notification.stopped"),
    };
    SystemNotification {
        // The next one about the same worktree takes its place.
        tag: folder.to_string_lossy().into_owned().into(),
        title: title.into(),
        body: body.to_string().into(),
        actions: Vec::new(),
    }
}

fn open_after_click(data_folder: Arc<Path>, cx: &App) {
    cx.on_system_notification_response(move |clicked, cx| {
        let request = WindowRequest {
            worktree: Some(PathBuf::from(clicked.tag.as_ref())),
            ..WindowRequest::default()
        };
        let data_folder = data_folder.clone();
        let asking = run_in_background(cx, move || {
            // The window tells about a problem with the database itself.
            let _ = WindowRequests::open(&data_folder).and_then(|requests| requests.ask(&request));
        });
        asking.detach();
    });
}
