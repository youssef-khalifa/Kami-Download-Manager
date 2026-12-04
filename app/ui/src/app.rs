//! The main window: error banner, add form, download list and a status line.

use leptos::prelude::*;
use leptos::task::spawn_local;
use sluice_protocol::ErrorBody;
use sluice_protocol::ui::{AppInfo, DownloadView, DownloadsChanged, ListDownloads};

use crate::api;
use crate::bridge;
use crate::components::add_form::AddForm;
use crate::components::download_list::DownloadList;
use crate::i18n::{error_text, status_line, t};

/// What the window knows about downloads, shared with the components through context.
/// Every change (a command result or a `downloads:changed` event) goes through `upsert` and
/// `remove`, which are idempotent, so the order in which the two arrive never matters.
#[derive(Clone, Copy)]
pub struct Downloads {
    /// Newest first (descending id).
    pub items: RwSignal<Vec<DownloadView>>,
    pub next_before_id: RwSignal<Option<i64>>,
    pub loading: RwSignal<bool>,
    pub error: RwSignal<Option<ErrorBody>>,
}

impl Downloads {
    fn new() -> Self {
        Self {
            items: RwSignal::new(Vec::new()),
            next_before_id: RwSignal::new(None),
            loading: RwSignal::new(true),
            error: RwSignal::new(None),
        }
    }

    pub fn upsert(&self, view: DownloadView) {
        self.items.update(|items| upsert_sorted(items, view));
    }

    pub fn remove(&self, id: i64) {
        self.items
            .update(|items| items.retain(|item| item.id != id));
    }

    pub fn show_error(&self, error: ErrorBody) {
        self.error.set(Some(error));
    }

    fn apply(&self, change: DownloadsChanged) {
        if change.resync {
            self.reload();
            return;
        }
        self.items.update(|items| {
            for view in change.upserted {
                upsert_sorted(items, view);
            }
            items.retain(|item| !change.removed.contains(&item.id));
        });
    }

    fn reload(&self) {
        self.fetch(None);
    }

    pub fn load_more(&self) {
        if let Some(before_id) = self.next_before_id.get_untracked() {
            self.fetch(Some(before_id));
        }
    }

    fn fetch(&self, before_id: Option<i64>) {
        let this = *self;
        this.loading.set(true);
        spawn_local(async move {
            let request = ListDownloads {
                before_id,
                ..Default::default()
            };
            match api::list_downloads(&request).await {
                Ok(page) => {
                    this.items.update(|items| {
                        if before_id.is_none() {
                            items.clear();
                        }
                        for view in page.items {
                            upsert_sorted(items, view);
                        }
                    });
                    this.next_before_id.set(page.next_before_id);
                }
                Err(error) => this.show_error(error),
            }
            this.loading.set(false);
        });
    }
}

fn upsert_sorted(items: &mut Vec<DownloadView>, view: DownloadView) {
    // Descending order: a probe with a higher id sorts before `view`.
    match items.binary_search_by(|probe| view.id.cmp(&probe.id)) {
        Ok(index) => items[index] = view,
        Err(index) => items.insert(index, view),
    }
}

#[component]
pub fn App() -> impl IntoView {
    let downloads = Downloads::new();
    provide_context(downloads);
    let info = RwSignal::new(None::<AppInfo>);
    let browsers = RwSignal::new(0_u32);

    spawn_local(async move {
        // Subscribe before the first load, so nothing that changes during it is missed.
        if let Err(error) = api::on_downloads_changed(move |change| downloads.apply(change)).await {
            downloads.show_error(error);
        }
        if let Err(error) =
            api::on_browsers_changed(move |change| browsers.set(change.browsers_connected)).await
        {
            downloads.show_error(error);
        }
        downloads.reload();
        match api::app_info().await {
            Ok(app) => {
                browsers.set(app.browsers_connected);
                info.set(Some(app));
            }
            Err(error) => downloads.show_error(error),
        }
    });

    let preview =
        (!bridge::in_tauri()).then(|| view! { <p class="preview-note">{t().preview_note}</p> });

    view! {
        <div class="app">
            <header class="app-header">
                <h1 class="app-title">{t().app_title}</h1>
                {preview}
            </header>
            <main class="app-main">
                <ErrorBanner />
                <AddForm />
                <DownloadList />
            </main>
            <footer class="app-footer" aria-live="polite">
                {move || info.get().map(|app| status_line(&app.version, browsers.get()))}
            </footer>
        </div>
    }
}

#[component]
fn ErrorBanner() -> impl IntoView {
    let downloads = expect_context::<Downloads>();
    view! {
        <Show when=move || downloads.error.with(Option::is_some)>
            <div class="banner banner-error" role="alert">
                <p class="banner-text">{move || downloads.error.get().map(|error| error_text(error.code))}</p>
                <button type="button" class="button button-quiet" on:click=move |_| downloads.error.set(None)>
                    {t().dismiss}
                </button>
            </div>
        </Show>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sluice_protocol::{DownloadSource, DownloadStatus};

    fn view(id: i64) -> DownloadView {
        DownloadView {
            id,
            url: format!("https://example.org/{id}.zip"),
            file_name: format!("{id}.zip"),
            save_dir: r"C:\Downloads".into(),
            status: DownloadStatus::Queued,
            source: DownloadSource::Manual,
            browser: None,
            queue_id: Some(1),
            total_bytes: None,
            received_bytes: 0,
            error: None,
            created_at: id,
            completed_at: None,
            stream: None,
        }
    }

    #[test]
    fn upsert_keeps_newest_first_and_replaces_in_place() {
        let mut items = Vec::new();
        for id in [2, 5, 1, 4] {
            upsert_sorted(&mut items, view(id));
        }
        assert_eq!(
            items.iter().map(|item| item.id).collect::<Vec<_>>(),
            [5, 4, 2, 1]
        );
        let mut done = view(4);
        done.status = DownloadStatus::Completed;
        upsert_sorted(&mut items, done);
        assert_eq!(items.len(), 4);
        assert_eq!(items[1].status, DownloadStatus::Completed);
    }
}
